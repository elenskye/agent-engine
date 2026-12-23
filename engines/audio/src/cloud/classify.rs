//! 传输错误与 HTTP 状态码归类：区分确定未受理（可沿用编号重发）与结果不明（禁止自动重发）。

use serde_json::Value;

use super::{
    CloudError, Failure, Kind,
    transport::{Fault, Response, SendError},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Provider {
    OpenAi,
    Bailian,
}

/// 只放行看起来像错误码的：字母开头，只有字母和 `.`、`_`、`-`，不含这次用的 Key。
/// 服务的错误码都不带数字，真的 Key、网址、签名都带。
pub(crate) fn sanitize_code(raw: &str, key: &str) -> Option<String> {
    let code = raw.trim();
    (code.len() <= 64
        && code.starts_with(|c: char| c.is_ascii_alphabetic())
        && code
            .bytes()
            .all(|b| b.is_ascii_alphabetic() || matches!(b, b'.' | b'_' | b'-'))
        && (key.is_empty() || !code.contains(key)))
    .then(|| code.to_owned())
}

pub(crate) fn with_code(base: &str, code: Option<&str>) -> String {
    match code {
        Some(code) => format!("{base}（{code}）"),
        None => base.to_owned(),
    }
}

fn extract_error_info(provider: Provider, body: &[u8], key: &str) -> (Option<String>, bool) {
    let Ok(val) = serde_json::from_slice::<Value>(body) else {
        return (None, false);
    };
    let sanitize_code = |raw| sanitize_code(raw, key);
    match provider {
        Provider::OpenAi => {
            let err = &val["error"];
            let code = err["code"]
                .as_str()
                .and_then(sanitize_code)
                .or_else(|| err["type"].as_str().and_then(sanitize_code));
            let audio_400 = err["param"].as_str() == Some("file")
                || code.as_deref().is_some_and(looks_like_audio_code)
                || err["message"].as_str().is_some_and(looks_like_audio_msg);
            (code, audio_400)
        }
        Provider::Bailian => {
            let code = val["code"]
                .as_str()
                .and_then(sanitize_code)
                .or_else(|| val["output"]["code"].as_str().and_then(sanitize_code));
            let audio_400 = code.as_deref().is_some_and(looks_like_audio_code)
                || val["message"].as_str().is_some_and(looks_like_audio_msg);
            (code, audio_400)
        }
    }
}

fn looks_like_audio_code(code: &str) -> bool {
    let lower = code.to_ascii_lowercase();
    lower.contains("audio")
        || lower.contains("decode")
        || lower.contains("format")
        || lower.contains("media")
        || lower.contains("corrupt")
}

fn looks_like_audio_msg(msg: &str) -> bool {
    let lower = msg.to_ascii_lowercase();
    lower.contains("audio file")
        || lower.contains("could not be decoded")
        || lower.contains("invalid file format")
        || lower.contains("unrecognized file format")
        || lower.contains("unsupported format")
        || lower.contains("audio is too short")
        || lower.contains("corrupted")
}

pub(crate) fn is_quota_code(provider: Provider, code: &str) -> bool {
    match provider {
        Provider::OpenAi => {
            // 组织、项目、单把 Key 各有一个花费上限，码只差前缀。
            matches!(
                code,
                "insufficient_quota"
                    | "credit_balance_exhausted"
                    | "organization_usage_limit_exceeded"
            ) || code.ends_with("_spend_limit_exceeded")
                || code.starts_with("billing_")
        }
        Provider::Bailian => {
            // Throttling.AllocationQuota 是可恢复限流，不算额度耗尽。
            matches!(code, "AllocationQuota.FreeTierOnly" | "Arrearage")
        }
    }
}

fn is_overload_503(provider: Provider, code: &str) -> bool {
    match provider {
        Provider::OpenAi => {
            matches!(
                code,
                "slow_down" | "server_overloaded" | "engine_overloaded"
            )
        }
        Provider::Bailian => false,
    }
}

pub(crate) fn classify_send_error(err: SendError) -> Failure {
    match err {
        SendError::Cancelled => Failure::NotAccepted {
            error: CloudError::new(Kind::Cancelled, "已取消"),
            retry_after: None,
            sent: false,
            again: false,
        },
        SendError::NotSent(Fault::Network) => Failure::NotAccepted {
            error: CloudError::new(Kind::Network, "连不上云端服务"),
            retry_after: None,
            sent: false,
            again: true,
        },
        SendError::NotSent(Fault::Timeout) => Failure::NotAccepted {
            error: CloudError::new(Kind::Timeout, "连接云端服务超时"),
            retry_after: None,
            sent: false,
            again: true,
        },
        SendError::NotSent(Fault::TooLarge) => Failure::NotAccepted {
            error: CloudError::new(Kind::TooLarge, "请求内容超过上限"),
            retry_after: None,
            sent: false,
            again: false,
        },
        SendError::NotSent(Fault::Invalid) => Failure::NotAccepted {
            error: CloudError::new(Kind::Service, "云端请求无效"),
            retry_after: None,
            sent: false,
            again: false,
        },
        SendError::Unknown(Fault::Network) => {
            Failure::Unknown(CloudError::new(Kind::Network, "云端连接中断"))
        }
        SendError::Unknown(Fault::Timeout) => {
            Failure::Unknown(CloudError::new(Kind::Timeout, "等待云端响应超时"))
        }
        SendError::Unknown(Fault::TooLarge) => {
            Failure::Unknown(CloudError::new(Kind::TooLarge, "云端响应超过上限"))
        }
        SendError::Unknown(Fault::Invalid) => {
            Failure::Unknown(CloudError::new(Kind::Service, "云端响应异常"))
        }
    }
}

pub(crate) fn classify_http_paid(provider: Provider, response: &Response, key: &str) -> Failure {
    let status = response.status;
    let (code, audio_400) = extract_error_info(provider, &response.body, key);
    let code_ref = code.as_deref();

    match status {
        429 => {
            if code_ref.is_some_and(|c| is_quota_code(provider, c)) {
                Failure::NotAccepted {
                    error: CloudError::new(Kind::Quota, with_code("云端额度已用完", code_ref)),
                    retry_after: None,
                    sent: true,
                    again: false,
                }
            } else {
                Failure::NotAccepted {
                    error: CloudError::new(Kind::RateLimited, with_code("云端请求限流", code_ref)),
                    retry_after: response.retry_after,
                    sent: true,
                    again: true,
                }
            }
        }
        401 | 403 => {
            if code_ref.is_some_and(|c| is_quota_code(provider, c)) {
                Failure::NotAccepted {
                    error: CloudError::new(
                        Kind::Quota,
                        with_code("云端账户欠费或无额度", code_ref),
                    ),
                    retry_after: None,
                    sent: true,
                    again: false,
                }
            } else {
                Failure::NotAccepted {
                    error: CloudError::new(Kind::Auth, with_code("云端密钥无效或无权限", code_ref)),
                    retry_after: None,
                    sent: true,
                    again: false,
                }
            }
        }
        // 499：网关说我们先断开了，服务那头做没做不知道
        408 | 499 => Failure::Unknown(CloudError::new(
            Kind::Timeout,
            format!("云端请求超时（HTTP {status}）"),
        )),
        413 => Failure::NotAccepted {
            error: CloudError::new(Kind::TooLarge, with_code("音频超过云端大小上限", code_ref)),
            retry_after: None,
            sent: true,
            again: false,
        },
        400 => {
            if audio_400 {
                Failure::NotAccepted {
                    error: CloudError::new(Kind::BadAudio, with_code("云端无法解析音频", code_ref)),
                    retry_after: None,
                    sent: true,
                    again: false,
                }
            } else {
                Failure::NotAccepted {
                    error: CloudError::new(Kind::Service, with_code("云端拒绝请求", code_ref)),
                    retry_after: None,
                    sent: true,
                    again: false,
                }
            }
        }
        402 | 404..=407 | 409..=412 | 414..=428 | 430..=498 => Failure::NotAccepted {
            error: CloudError::new(
                Kind::Service,
                with_code(&format!("云端拒绝请求（HTTP {status}）"), code_ref),
            ),
            retry_after: None,
            sent: true,
            again: false,
        },
        503 => {
            if let Some(c) = code_ref
                && is_overload_503(provider, c)
            {
                let kind = if c == "slow_down" {
                    Kind::RateLimited
                } else {
                    Kind::Service
                };
                Failure::NotAccepted {
                    error: CloudError::new(kind, with_code("云端服务过载未处理", Some(c))),
                    retry_after: response.retry_after,
                    sent: true,
                    again: true,
                }
            } else {
                Failure::Unknown(CloudError::new(
                    Kind::Service,
                    "云端服务暂不可用（HTTP 503）",
                ))
            }
        }
        504 => Failure::Unknown(CloudError::new(Kind::Timeout, "云端网关超时（HTTP 504）")),
        500..=599 => Failure::Unknown(CloudError::new(
            Kind::Service,
            format!("云端服务出错（HTTP {status}）"),
        )),
        300..=399 => Failure::Unknown(CloudError::new(
            Kind::Service,
            format!("云端返回意外跳转（HTTP {status}）"),
        )),
        _ => Failure::Unknown(CloudError::new(
            Kind::Service,
            format!("云端返回异常状态（HTTP {status}）"),
        )),
    }
}

pub(crate) fn failure_to_cloud_error(failure: Failure) -> CloudError {
    match failure {
        Failure::NotAccepted { error, .. } | Failure::Unknown(error) => error,
    }
}

pub(crate) fn classify_send_error_free(err: SendError) -> CloudError {
    failure_to_cloud_error(classify_send_error(err))
}

pub(crate) fn classify_http_free(provider: Provider, response: &Response, key: &str) -> CloudError {
    let mut error = failure_to_cloud_error(classify_http_paid(provider, response, key));
    error.retry_after = response.retry_after;
    error
}
