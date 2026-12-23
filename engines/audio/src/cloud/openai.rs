//! OpenAI `gpt-transcribe` 分片转写客户端。

use std::{fmt, sync::Arc, time::Duration};

use engine_core::call::Zeroizing;

use crate::backend::{Identity, Request as PieceRequest};

use super::{
    Answer, CloudError, Failure, Kind, Pieces,
    classify::{Provider, classify_http_paid, classify_send_error},
    encode::{encode_piece_m4a, multipart_bytes, normalized_language},
    openai_identity, paid_timeout,
    parse::parse_openai,
    transport::{Body, Method, Request, Transport},
};

const OPENAI_BASE: &str = "https://api.openai.com";
const OPENAI_MAX_FILE_BYTES: usize = 25 * 1024 * 1024;

pub struct OpenAi {
    key: Zeroizing<String>,
    base: String,
    identity: Identity,
    transport: Arc<dyn Transport>,
}

impl fmt::Debug for OpenAi {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OpenAi")
            .field("identity", &self.identity)
            .finish_non_exhaustive()
    }
}

impl OpenAi {
    pub fn new(key: Zeroizing<String>, transport: Arc<dyn Transport>) -> Self {
        Self {
            key,
            base: OPENAI_BASE.into(),
            identity: openai_identity(),
            transport,
        }
    }

    #[cfg(any(test, feature = "samples"))]
    pub fn with_base(
        key: Zeroizing<String>,
        base: impl Into<String>,
        transport: Arc<dyn Transport>,
    ) -> Self {
        Self {
            key,
            base: base.into(),
            identity: openai_identity(),
            transport,
        }
    }
}

impl Pieces for OpenAi {
    fn identity(&self) -> &Identity {
        &self.identity
    }

    fn send(
        &mut self,
        request: &PieceRequest<'_>,
        timeout: &dyn Fn() -> Duration,
    ) -> Result<Answer, Failure> {
        let encoded = encode_piece_m4a(
            self.transport.as_ref(),
            request.pcm,
            OPENAI_MAX_FILE_BYTES,
            request.cancel,
        )?;

        let mut fields: Vec<(&str, &str)> =
            vec![("model", &self.identity.model), ("response_format", "json")];
        // OpenAI Audio API multipart 数组字段沿用官方 OpenAPI / SDK 约定（同 timestamp_granularities[]、include[]）：languages[]。
        if let Some(lang) = normalized_language(request.language) {
            fields.push(("languages[]", lang));
        }
        let (content_type, body) =
            multipart_bytes(&fields, "piece.m4a", "audio/mp4", &encoded.bytes).ok_or_else(
                || Failure::NotAccepted {
                    error: CloudError::new(Kind::Service, "构造上传表单失败"),
                    retry_after: None,
                    sent: false,
                    again: false,
                },
            )?;

        // 付费请求发送前再查一次取消；发出后不传 cancel，避免掐断已受理请求。
        if request.cancel.is_cancelled() {
            return Err(Failure::NotAccepted {
                error: CloudError::new(Kind::Cancelled, "已取消"),
                retry_after: None,
                sent: false,
                again: false,
            });
        }

        let url = format!(
            "{}/v1/audio/transcriptions",
            self.base.trim_end_matches('/')
        );
        let timeout = paid_timeout(timeout)?;
        let response = self
            .transport
            .send(Request {
                method: Method::Post,
                url: &url,
                key: Some(&self.key),
                headers: &[("Content-Type", &content_type)],
                body: Body::Bytes(&body),
                timeout,
                cancel: None,
            })
            .map_err(classify_send_error)?;

        if !(200..300).contains(&response.status) {
            return Err(classify_http_paid(Provider::OpenAi, &response, &self.key));
        }

        parse_openai(&response.body, encoded.duration_ms)
            .ok_or_else(|| Failure::Unknown(CloudError::new(Kind::Service, "云端响应格式异常")))
    }
}
