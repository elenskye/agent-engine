//! 阿里云百炼客户端：5 分钟直传（[`Flash`]）与长文件异步任务（[`LongFile`]）。

use std::{
    fmt, fs,
    path::Path,
    sync::Arc,
    time::{Duration, Instant},
};

use base64::{Engine, engine::general_purpose::STANDARD};
use engine_core::{Cancel, call::Zeroizing};
use serde_json::{Value, json};
use ureq::http::Uri;

use crate::backend::{Identity, Raw, Request as PieceRequest};

use super::{
    Answer, CloudError, Failure, Kind, Pieces, Region, ResultUrl, Task, TaskOptions,
    classify::{
        Provider, classify_http_free, classify_http_paid, classify_send_error,
        classify_send_error_free, sanitize_code,
    },
    encode::{encode_piece_m4a, multipart_head_tail, normalized_language},
    flash_identity, long_identity, paid_timeout,
    parse::{parse_bailian_flash, parse_bailian_long_result, parse_non_neg_seconds},
    transport::{Body, Fault, Method, Request, SendError, Transport, is_valid_oss_host},
};

const FLASH_MAX_DATA_URL_BYTES: usize = 10 * 1024 * 1024;
const FLASH_DATA_URL_PREFIX: &str = "data:audio/mp4;base64,";
const LONG_MAX_FILE_BYTES: u64 = 1024 * 1024 * 1024;
const MAX_UPLOAD_RETRIES: usize = 3;
const DEFAULT_POLICY_TTL_SECS: u64 = 300;
const POLICY_SAFETY_MARGIN: Duration = Duration::from_secs(5);
const MAX_TASK_ID_LEN: usize = 128;

pub struct Flash {
    key: Zeroizing<String>,
    base: String,
    identity: Identity,
    transport: Arc<dyn Transport>,
}

impl fmt::Debug for Flash {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Flash")
            .field("identity", &self.identity)
            .finish_non_exhaustive()
    }
}

impl Flash {
    pub fn new(key: Zeroizing<String>, region: Region, transport: Arc<dyn Transport>) -> Self {
        Self {
            key,
            base: region.bailian_base().into(),
            identity: flash_identity(region),
            transport,
        }
    }

    #[cfg(any(test, feature = "samples"))]
    pub fn with_base(
        key: Zeroizing<String>,
        region: Region,
        base: impl Into<String>,
        transport: Arc<dyn Transport>,
    ) -> Self {
        Self {
            key,
            base: base.into(),
            identity: flash_identity(region),
            transport,
        }
    }
}

impl Pieces for Flash {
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
            FLASH_MAX_DATA_URL_BYTES,
            request.cancel,
        )?;
        let encoded_b64_len = encoded.bytes.len().div_ceil(3).saturating_mul(4);
        if FLASH_DATA_URL_PREFIX.len() + encoded_b64_len > FLASH_MAX_DATA_URL_BYTES {
            return Err(Failure::NotAccepted {
                error: CloudError::new(Kind::TooLarge, "编码后的音频超过 10 MB 上限"),
                retry_after: None,
                sent: false,
                again: false,
            });
        }
        let mut data_url = String::with_capacity(FLASH_DATA_URL_PREFIX.len() + encoded_b64_len);
        data_url.push_str(FLASH_DATA_URL_PREFIX);
        STANDARD.encode_string(&encoded.bytes, &mut data_url);
        if data_url.len() > FLASH_MAX_DATA_URL_BYTES {
            return Err(Failure::NotAccepted {
                error: CloudError::new(Kind::TooLarge, "编码后的音频超过 10 MB 上限"),
                retry_after: None,
                sent: false,
                again: false,
            });
        }

        let mut parameters = json!({ "format": "m4a" });
        if let Some(lang) = normalized_language(request.language) {
            parameters["language_hints"] = json!([lang]);
        }
        let body = json!({
            "model": self.identity.model,
            "input": {
                "messages": [{
                    "role": "user",
                    "content": [{
                        "type": "input_audio",
                        "input_audio": { "data": data_url }
                    }]
                }]
            },
            "parameters": parameters,
        })
        .to_string();

        if request.cancel.is_cancelled() {
            return Err(Failure::NotAccepted {
                error: CloudError::new(Kind::Cancelled, "已取消"),
                retry_after: None,
                sent: false,
                again: false,
            });
        }

        let url = format!(
            "{}/api/v1/services/aigc/multimodal-generation/generation",
            self.base.trim_end_matches('/')
        );
        let timeout = paid_timeout(timeout)?;
        let response = self
            .transport
            .send(Request {
                method: Method::Post,
                url: &url,
                key: Some(&self.key),
                headers: &[
                    ("Content-Type", "application/json"),
                    ("X-DashScope-SSE", "disable"),
                ],
                body: Body::Bytes(body.as_bytes()),
                timeout,
                cancel: None,
            })
            .map_err(classify_send_error)?;

        if !(200..300).contains(&response.status) {
            return Err(classify_http_paid(Provider::Bailian, &response, &self.key));
        }

        parse_bailian_flash(&response.body, encoded.delay_ms, encoded.duration_ms)
            .ok_or_else(|| Failure::Unknown(CloudError::new(Kind::Service, "云端响应格式异常")))
    }
}

/// 百炼长文件客户端：上传、交任务、轮询、取结果分步调用。
pub struct LongFile {
    key: Zeroizing<String>,
    base: String,
    identity: Identity,
    transport: Arc<dyn Transport>,
    #[cfg(any(test, feature = "samples"))]
    allow_loopback_origin: Option<String>,
}

impl fmt::Debug for LongFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("LongFile")
            .field("identity", &self.identity)
            .finish_non_exhaustive()
    }
}

struct UploadPolicy {
    host: String,
    upload_dir: String,
    access_key_id: Zeroizing<String>,
    signature: Zeroizing<String>,
    policy: Zeroizing<String>,
    object_acl: String,
    forbid_overwrite: String,
    security_token: Option<Zeroizing<String>>,
    max_file_bytes: u64,
    fetched_at: Instant,
    ttl: Duration,
}

impl LongFile {
    pub fn new(key: Zeroizing<String>, region: Region, transport: Arc<dyn Transport>) -> Self {
        Self {
            key,
            base: region.bailian_base().into(),
            identity: long_identity(region),
            transport,
            #[cfg(any(test, feature = "samples"))]
            allow_loopback_origin: None,
        }
    }

    #[cfg(any(test, feature = "samples"))]
    pub fn with_base(
        key: Zeroizing<String>,
        region: Region,
        base: impl Into<String>,
        transport: Arc<dyn Transport>,
    ) -> Self {
        let base = base.into();
        let loopback = loopback_origin(&base);
        Self {
            key,
            base,
            identity: long_identity(region),
            transport,
            allow_loopback_origin: loopback,
        }
    }

    pub fn identity(&self) -> &Identity {
        &self.identity
    }

    pub(crate) fn encode(
        &self,
        pcm: &mut dyn crate::pcm::Pcm,
        range: std::ops::Range<crate::time::Frame>,
        path: &Path,
        cancel: &Cancel,
    ) -> Result<crate::decode::Exported, crate::Error> {
        super::encode::export_m4a(self.transport.as_ref(), pcm, range, path, cancel)
    }

    /// 不花钱。要凭证 → 传 OSS → 交回 `oss://` 地址。
    pub fn upload(
        &self,
        file: &Path,
        timeout: &dyn Fn() -> Duration,
        cancel: &Cancel,
    ) -> Result<String, CloudError> {
        self.upload_with_clock(file, timeout, cancel, &crate::job::SystemClock::default())
    }

    pub(crate) fn upload_with_clock(
        &self,
        file: &Path,
        timeout: &dyn Fn() -> Duration,
        cancel: &Cancel,
        clock: &dyn crate::job::Clock,
    ) -> Result<String, CloudError> {
        check_cancel(cancel)?;
        let file_len = fs::metadata(file)
            .map_err(|_| CloudError::new(Kind::Service, "读取待上传音频失败"))?
            .len();
        if file_len == 0 {
            return Err(CloudError::new(Kind::BadAudio, "待上传音频为空"));
        }
        if file_len > LONG_MAX_FILE_BYTES {
            return Err(CloudError::new(Kind::TooLarge, "待上传音频超过 1 GB 上限"));
        }

        let mut policy = self.fetch_policy(timeout, cancel, clock)?;
        let mut policy_refreshed = false;
        let mut retries = 0usize;
        let mut attempt = 0usize;

        loop {
            check_cancel(cancel)?;
            if file_len > policy.max_file_bytes {
                return Err(CloudError::new(Kind::TooLarge, "待上传音频超过云端上限"));
            }
            let elapsed = policy.fetched_at.elapsed();
            let effective_ttl = policy.ttl.saturating_sub(POLICY_SAFETY_MARGIN);
            if elapsed >= effective_ttl && !policy_refreshed {
                policy_refreshed = true;
                policy = self.fetch_policy(timeout, cancel, clock)?;
                continue;
            }

            let remaining = remaining_budget(timeout)?;
            // 每次换一个名字：凭证不许覆盖，上一次断在半路、其实传成了的会占着旧名。
            attempt += 1;
            let object_key = format!("{}/audio-{attempt}.m4a", policy.upload_dir);
            let mut fields = vec![
                ("OSSAccessKeyId", policy.access_key_id.as_str()),
                ("Signature", policy.signature.as_str()),
                ("policy", policy.policy.as_str()),
                ("x-oss-object-acl", policy.object_acl.as_str()),
                ("x-oss-forbid-overwrite", policy.forbid_overwrite.as_str()),
                ("key", object_key.as_str()),
                ("success_action_status", "200"),
            ];
            if let Some(token) = policy.security_token.as_ref() {
                fields.push(("x-oss-security-token", token.as_str()));
            }
            let (content_type, head, tail) = multipart_head_tail(&fields, "audio.m4a", "audio/mp4")
                .ok_or_else(|| CloudError::new(Kind::Service, "上传凭证字段无效"))?;

            let reply = self.transport.send(Request {
                method: Method::Post,
                url: &policy.host,
                key: None,
                headers: &[("Content-Type", &content_type)],
                body: Body::File {
                    head: &head,
                    file,
                    tail: &tail,
                },
                timeout: remaining,
                cancel: Some(cancel),
            });

            match reply {
                Ok(resp) if (200..300).contains(&resp.status) => {
                    return Ok(format!("oss://{object_key}"));
                }
                Ok(resp) if resp.status == 403 && !policy_refreshed => {
                    policy_refreshed = true;
                    policy = self.fetch_policy(timeout, cancel, clock)?;
                }
                Ok(resp) if resp.status == 429 || (500..600).contains(&resp.status) => {
                    if retries < MAX_UPLOAD_RETRIES {
                        retries += 1;
                        retry_pause(retries, resp.retry_after, timeout, cancel, clock)?;
                        continue;
                    }
                    return Err(classify_http_free(Provider::Bailian, &resp, &self.key));
                }
                Ok(resp) => {
                    // OSS 4xx 不透传凭证或响应原文。
                    return Err(match resp.status {
                        413 => CloudError::new(Kind::TooLarge, "待上传音频超过云端上限"),
                        403 => CloudError::new(Kind::Auth, "临时存储上传被拒绝"),
                        408 => CloudError::new(Kind::Timeout, "上传临时存储超时"),
                        _ => CloudError::new(
                            Kind::Service,
                            format!("上传临时存储失败（HTTP {}）", resp.status),
                        ),
                    });
                }
                Err(SendError::Cancelled) => {
                    return Err(CloudError::new(Kind::Cancelled, "已取消"));
                }
                Err(err) if is_retryable_send(err) && retries < MAX_UPLOAD_RETRIES => {
                    retries += 1;
                    retry_pause(retries, None, timeout, cancel, clock)?;
                }
                Err(err) => return Err(classify_send_error_free(err)),
            }
        }
    }

    fn fetch_policy(
        &self,
        timeout: &dyn Fn() -> Duration,
        cancel: &Cancel,
        clock: &dyn crate::job::Clock,
    ) -> Result<UploadPolicy, CloudError> {
        let url = format!(
            "{}/api/v1/uploads?action=getPolicy&model={}",
            self.base.trim_end_matches('/'),
            self.identity.model
        );
        let mut retries = 0usize;
        loop {
            check_cancel(cancel)?;
            let remaining = remaining_budget(timeout)?;
            let reply = self.transport.send(Request {
                method: Method::Get,
                url: &url,
                key: Some(&self.key),
                headers: &[("Content-Type", "application/json")],
                body: Body::Empty,
                timeout: remaining,
                cancel: Some(cancel),
            });
            match reply {
                Ok(resp) if (200..300).contains(&resp.status) => {
                    return self.parse_policy(&resp.body);
                }
                Ok(resp) if resp.status == 429 || (500..600).contains(&resp.status) => {
                    let err = classify_http_paid(Provider::Bailian, &resp, &self.key);
                    let retryable = match &err {
                        Failure::NotAccepted { again, .. } => *again,
                        Failure::Unknown(_) => true,
                    };
                    if retryable && retries < MAX_UPLOAD_RETRIES {
                        retries += 1;
                        retry_pause(retries, resp.retry_after, timeout, cancel, clock)?;
                        continue;
                    }
                    return Err(super::classify::failure_to_cloud_error(err));
                }
                Ok(resp) => return Err(classify_http_free(Provider::Bailian, &resp, &self.key)),
                Err(SendError::Cancelled) => {
                    return Err(CloudError::new(Kind::Cancelled, "已取消"));
                }
                Err(err) if is_retryable_send(err) && retries < MAX_UPLOAD_RETRIES => {
                    retries += 1;
                    retry_pause(retries, None, timeout, cancel, clock)?;
                }
                Err(err) => return Err(classify_send_error_free(err)),
            }
        }
    }

    fn parse_policy(&self, body: &[u8]) -> Result<UploadPolicy, CloudError> {
        let val: Value = serde_json::from_slice(body)
            .map_err(|_| CloudError::new(Kind::Service, "上传凭证格式异常"))?;
        let data = val
            .get("data")
            .and_then(Value::as_object)
            .ok_or_else(|| CloudError::new(Kind::Service, "上传凭证缺少数据"))?;

        let str_field = |name: &str| -> Result<String, CloudError> {
            let s = data
                .get(name)
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty() && !s.contains(['\r', '\n']))
                .ok_or_else(|| CloudError::new(Kind::Service, "上传凭证缺少必要字段"))?;
            Ok(s.to_owned())
        };

        let host = str_field("upload_host")?;
        self.validate_oss_url(&host)?;

        let upload_dir = str_field("upload_dir")?;
        let upload_dir = upload_dir.trim_end_matches('/').to_owned();
        if !valid_upload_dir(&upload_dir) {
            return Err(CloudError::new(Kind::Service, "上传目录路径无效"));
        }

        let forbid_overwrite = match data.get("x_oss_forbid_overwrite") {
            Some(Value::String(s)) if !s.is_empty() && !s.contains(['\r', '\n']) => s.clone(),
            Some(Value::Bool(b)) => b.to_string(),
            _ => return Err(CloudError::new(Kind::Service, "上传凭证缺少必要字段")),
        };

        let security_token = data
            .get("security_token")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty() && !s.contains(['\r', '\n']))
            .map(|s| Zeroizing::new(s.to_owned()));

        let ttl_secs = data
            .get("expire_in_seconds")
            .and_then(Value::as_u64)
            .filter(|&s| s > 0)
            .unwrap_or(DEFAULT_POLICY_TTL_SECS);
        let max_file_bytes = data
            .get("max_file_size_mb")
            .and_then(Value::as_u64)
            .filter(|&mb| mb > 0)
            .and_then(|mb| mb.checked_mul(1024 * 1024))
            .map_or(LONG_MAX_FILE_BYTES, |n| n.min(LONG_MAX_FILE_BYTES));

        Ok(UploadPolicy {
            host,
            upload_dir,
            access_key_id: Zeroizing::new(str_field("oss_access_key_id")?),
            signature: Zeroizing::new(str_field("signature")?),
            policy: Zeroizing::new(str_field("policy")?),
            object_acl: str_field("x_oss_object_acl")?,
            forbid_overwrite,
            security_token,
            max_file_bytes,
            fetched_at: Instant::now(),
            ttl: Duration::from_secs(ttl_secs),
        })
    }

    /// 花钱的一步。交回任务编号。
    pub fn submit(
        &self,
        oss_url: &str,
        options: &TaskOptions<'_>,
        timeout: Duration,
    ) -> Result<String, Failure> {
        let timeout = paid_timeout(&|| timeout)?;
        if !oss_url.starts_with("oss://") || oss_url.len() <= 6 || oss_url.contains(['\r', '\n']) {
            return Err(Failure::NotAccepted {
                error: CloudError::new(Kind::Service, "临时存储地址无效"),
                retry_after: None,
                sent: false,
                again: false,
            });
        }
        let mut parameters = json!({ "diarization_enabled": true });
        if let Some(count) = options.speaker_count {
            parameters["speaker_count"] = json!(count);
        }
        if let Some(lang) = normalized_language(options.language) {
            parameters["language_hints"] = json!([lang]);
        }
        let body = json!({
            "model": self.identity.model,
            "input": { "file_urls": [oss_url] },
            "parameters": parameters,
        })
        .to_string();

        let url = format!(
            "{}/api/v1/services/audio/asr/transcription",
            self.base.trim_end_matches('/')
        );
        let response = self
            .transport
            .send(Request {
                method: Method::Post,
                url: &url,
                key: Some(&self.key),
                headers: &[
                    ("Content-Type", "application/json"),
                    ("X-DashScope-Async", "enable"),
                    ("X-DashScope-OssResourceResolve", "enable"),
                ],
                body: Body::Bytes(body.as_bytes()),
                timeout,
                cancel: None,
            })
            .map_err(classify_send_error)?;

        if !(200..300).contains(&response.status) {
            return Err(classify_http_paid(Provider::Bailian, &response, &self.key));
        }

        let val: Value = serde_json::from_slice(&response.body)
            .map_err(|_| Failure::Unknown(CloudError::new(Kind::Service, "云端响应格式异常")))?;
        let task_id = val["output"]["task_id"]
            .as_str()
            .filter(|s| valid_task_id(s))
            .ok_or_else(|| {
                Failure::Unknown(CloudError::new(Kind::Service, "云端返回的任务编号无效"))
            })?;
        Ok(task_id.to_owned())
    }

    /// 不花钱，查一次任务状态。
    pub fn poll(&self, task: &str, timeout: Duration, cancel: &Cancel) -> Result<Task, CloudError> {
        check_cancel(cancel)?;
        if !valid_task_id(task) {
            return Err(CloudError::new(Kind::Service, "任务编号无效"));
        }
        let url = format!("{}/api/v1/tasks/{task}", self.base.trim_end_matches('/'));
        let response = self
            .transport
            .send(Request {
                method: Method::Get,
                url: &url,
                key: Some(&self.key),
                headers: &[],
                body: Body::Empty,
                timeout,
                cancel: Some(cancel),
            })
            .map_err(classify_send_error_free)?;

        if response.status == 404 {
            return Ok(Task::Missing);
        }
        if !(200..300).contains(&response.status) {
            return Err(classify_http_free(Provider::Bailian, &response, &self.key));
        }

        let val: Value = serde_json::from_slice(&response.body)
            .map_err(|_| CloudError::new(Kind::Service, "任务状态响应格式异常"))?;
        let output = val
            .get("output")
            .and_then(Value::as_object)
            .ok_or_else(|| CloudError::new(Kind::Service, "任务状态响应缺少 output"))?;
        let status = output
            .get("task_status")
            .and_then(Value::as_str)
            .ok_or_else(|| CloudError::new(Kind::Service, "任务状态响应缺少 task_status"))?;

        let sanitize = |raw| sanitize_code(raw, &self.key);
        let first_result = output
            .get("results")
            .and_then(Value::as_array)
            .and_then(|arr| arr.first());
        let seconds = parse_non_neg_seconds(&val["usage"]["duration"])
            .or_else(|| first_result.and_then(|r| parse_non_neg_seconds(&r["usage"]["duration"])));

        let subtask_code = first_result
            .and_then(|r| r.get("code"))
            .and_then(Value::as_str);
        let output_code = output.get("code").and_then(Value::as_str);
        let top_code = val.get("code").and_then(Value::as_str);
        let is_silent = [subtask_code, output_code, top_code]
            .into_iter()
            .flatten()
            .any(|c| c.contains("SUCCESS_WITH_NO_VALID_FRAGMENT"));

        match status {
            "PENDING" => Ok(Task::Waiting { running: false }),
            "RUNNING" => Ok(Task::Waiting { running: true }),
            "UNKNOWN" => Ok(Task::Missing),
            "CANCELED" => {
                let code = output_code
                    .and_then(sanitize)
                    .unwrap_or_else(|| "CANCELED".into());
                Ok(Task::Failed { code })
            }
            "FAILED" => {
                if is_silent {
                    return Ok(Task::Silent { seconds });
                }
                let code = subtask_code
                    .or(output_code)
                    .or(top_code)
                    .and_then(sanitize)
                    .unwrap_or_else(|| "FAILED".into());
                Ok(Task::Failed { code })
            }
            "SUCCEEDED" => {
                let result =
                    first_result.ok_or_else(|| CloudError::new(Kind::Service, "任务结果读不懂"))?;
                match result.get("subtask_status").and_then(Value::as_str) {
                    Some("SUCCEEDED" | "FAILED") if is_silent => Ok(Task::Silent { seconds }),
                    Some("SUCCEEDED") => {
                        let url = result
                            .get("transcription_url")
                            .and_then(Value::as_str)
                            .ok_or_else(|| {
                                CloudError::new(Kind::Service, "任务结果缺少下载链接")
                            })?;
                        self.validate_oss_url(url)?;
                        Ok(Task::Done {
                            url: ResultUrl::new(url.to_owned()),
                            seconds,
                        })
                    }
                    Some("FAILED") => {
                        let code = subtask_code
                            .or(output_code)
                            .and_then(sanitize)
                            .unwrap_or_else(|| "SUBTASK_FAILED".into());
                        Ok(Task::Failed { code })
                    }
                    _ => Err(CloudError::new(Kind::Service, "任务结果读不懂")),
                }
            }
            _ => Err(CloudError::new(Kind::Service, "任务返回未知状态")),
        }
    }

    /// 不花钱，取一次结果；`delay_ms` 从每个时间里扣（不足扣到 0）。链接失效了交回 `None`，要再查一次任务。
    pub fn fetch(
        &self,
        url: &ResultUrl,
        delay_ms: u64,
        timeout: Duration,
        cancel: &Cancel,
    ) -> Result<Option<Raw>, CloudError> {
        check_cancel(cancel)?;
        self.validate_oss_url(url.as_str())?;
        let response = self
            .transport
            .send(Request {
                method: Method::Get,
                url: url.as_str(),
                key: None,
                headers: &[],
                body: Body::Empty,
                timeout,
                cancel: Some(cancel),
            })
            .map_err(classify_send_error_free)?;

        if matches!(response.status, 403 | 404 | 410) {
            return Ok(None);
        }
        if !(200..300).contains(&response.status) {
            return Err(classify_http_free(Provider::Bailian, &response, &self.key));
        }

        parse_bailian_long_result(&response.body, delay_ms)
            .map(Some)
            .ok_or_else(|| CloudError::new(Kind::Service, "转写结果格式异常"))
    }

    fn validate_oss_url(&self, url: &str) -> Result<(), CloudError> {
        let uri: Uri = url
            .parse()
            .map_err(|_| CloudError::new(Kind::Service, "云端返回的存储地址无效"))?;
        let authority = uri
            .authority()
            .ok_or_else(|| CloudError::new(Kind::Service, "云端返回的存储地址无效"))?;
        if authority.as_str().contains('@') {
            return Err(CloudError::new(Kind::Service, "云端返回的存储地址无效"));
        }
        #[cfg(any(test, feature = "samples"))]
        if let Some(expected) = &self.allow_loopback_origin
            && uri.scheme_str() == Some("http")
            && authority.as_str() == expected
        {
            return Ok(());
        }
        if uri.scheme_str() != Some("https")
            || uri.port_u16().is_some()
            || authority.as_str().contains(':')
        {
            return Err(CloudError::new(Kind::Service, "云端返回的存储地址无效"));
        }
        let host = uri
            .host()
            .ok_or_else(|| CloudError::new(Kind::Service, "云端返回的存储地址无效"))?;
        if !is_valid_oss_host(host) {
            return Err(CloudError::new(Kind::Service, "云端返回的存储主机不受信任"));
        }
        Ok(())
    }
}

#[cfg(any(test, feature = "samples"))]
fn loopback_origin(base: &str) -> Option<String> {
    let uri: Uri = base.parse().ok()?;
    let authority = uri.authority()?;
    if uri.scheme_str() == Some("http")
        && uri.host() == Some("127.0.0.1")
        && !authority.as_str().contains('@')
        && uri.port_u16().is_some_and(|p| p > 0)
    {
        Some(authority.as_str().to_owned())
    } else {
        None
    }
}

pub(crate) fn valid_task_id(task: &str) -> bool {
    !task.is_empty()
        && task.len() <= MAX_TASK_ID_LEN
        && task
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn valid_upload_dir(dir: &str) -> bool {
    !dir.is_empty()
        && !dir.starts_with('/')
        && !dir.contains("..")
        && !dir
            .bytes()
            .any(|b| b.is_ascii_control() || matches!(b, b' ' | b'"' | b'?' | b'#' | b'\\'))
}

fn check_cancel(cancel: &Cancel) -> Result<(), CloudError> {
    cancel
        .check()
        .map_err(|_| CloudError::new(Kind::Cancelled, "已取消"))
}

fn remaining_budget(timeout: &dyn Fn() -> Duration) -> Result<Duration, CloudError> {
    let rem = timeout();
    if rem.is_zero() {
        Err(CloudError::new(Kind::Timeout, "上传已到时限"))
    } else {
        Ok(rem)
    }
}

fn is_retryable_send(err: SendError) -> bool {
    matches!(
        err,
        SendError::NotSent(Fault::Network | Fault::Timeout)
            | SendError::Unknown(Fault::Network | Fault::Timeout)
    )
}

fn retry_pause(
    attempt: usize,
    retry_after: Option<Duration>,
    timeout: &dyn Fn() -> Duration,
    cancel: &Cancel,
    clock: &dyn crate::job::Clock,
) -> Result<(), CloudError> {
    let remaining = remaining_budget(timeout)?;
    let default_delay = Duration::from_millis(250u64.saturating_mul(1u64 << attempt.min(4)));
    let delay = retry_after.unwrap_or(default_delay.min(Duration::from_secs(2)));
    if delay >= remaining {
        return Err(CloudError::new(Kind::Timeout, "上传重试剩余时间不足"));
    }
    let deadline = clock.now() + delay;
    while clock.now() < deadline {
        check_cancel(cancel)?;
        remaining_budget(timeout)?;
        let left = deadline.saturating_sub(clock.now());
        clock.sleep(left.min(Duration::from_millis(20)));
    }
    Ok(())
}
