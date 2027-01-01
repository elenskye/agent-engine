//! 错误：工具交给模型的出错种类见 `tools/*.json` 的 `errors`。`Display` 是一句简短中文，不带密钥、Cookie 和服务原文。

use std::fmt;

/// 引擎的错误。取正文只会交 [`Error::NotWeb`]；别的是抓取（`fetch`）和付费服务的。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// 不是 http(s)、带用户名密码、没有主机。
    BadUrl,
    /// 本机或内网地址（App 没放开时）。
    PrivateAddress,
    /// 系统 DNS 给的是代理软件的假地址（198.18.0.0/15，fake-ip），没能核实真实地址是不是公网。
    ProxyAddress,
    /// 跳到了别的网站，没跟过去。`to` 是新网址。
    RedirectElsewhere {
        to: String,
    },
    /// 跳转超过上限（默认 5 次）。
    /// 从 https 跳到了不加密的 http（同一个网站也不跟）。`to` 是新网址。
    InsecureRedirect {
        to: String,
    },
    TooManyRedirects,
    /// 找不到这个网站（域名解析不了）。
    UnknownHost,
    /// 404、500 这类。
    HttpStatus {
        status: u16,
    },
    /// 不是网页：PDF、图片、Office 文件、压缩包、音视频。
    NotWeb(Binary),
    /// 抽不出正文（工具层在正文为空时交，`extract` 本身不交）。
    NoArticle,
    /// 网站回的是挡程序的验证页（`by` 是哪一家，认不出是 `unknown`；工具层见到 `Article::bot_check` 时交）。
    BotCheck {
        by: &'static str,
    },
    /// find 的 `under` 指的小标题网页里没有。
    NoHeading,
    /// 超过大小上限（抓取用；交回前面那部分，不算失败）。
    TooLarge,
    /// 原件超过大小上限，无法作为附件交回。
    FileTooLarge,
    /// 回复头说原件超过大小上限（`bytes`、`limit` 是字节数），没有下载。
    OriginalTooLarge {
        what: Binary,
        bytes: u64,
        limit: u64,
    },
    /// 连不上。
    Network,
    /// 超时。
    Timeout,
    /// 服务拒绝鉴权或 App 没给密钥。
    Auth,
    /// 服务不接受这些参数。
    BadRequest,
    /// DeepSeek 查询的筛选条件已用完字数上限。
    SearchFiltersTooLong,
    /// Tavily 爬站、地图的 403：这个网站它不支持。
    UnsupportedSite,
    /// 余额、额度或套餐用量已达上限。
    Quota,
    /// OpenAlex 的每日额度已用完。
    OpenAlexDailyBudget,
    /// 服务限流。
    RateLimited,
    /// 服务出错。
    Service,
    /// 服务收了请求、回了 200，内容却残缺读不出来：多半已经收费，照报价估着记账。
    BadReply,
    /// 收到成功响应头后取消，按报价记一次。
    PaidCancelled,
    /// 已停止。
    Cancelled,
    /// 模型要取的网址没在对话里出现过（App 给了 `SeenUrls` 时，工具层交）。
    NotSeen {
        url: String,
    },
    /// 在 App 的禁止名单里（`rule` 是哪一条），或不在允许名单里（`allowlist`）。`url` 是挡住的那一跳。
    Blocked {
        url: String,
        rule: String,
        allowlist: bool,
    },
    /// 模型发起的取页，网站的 robots.txt 不让。`rule` 是哪一条（「Disallow: /private/（User-agent: *）」）。
    RobotsDisallowed {
        rule: String,
    },
    /// 模型发起的取页，网站的 robots.txt 暂时取不到（5xx、连不上），照 RFC 9309 先不读。
    RobotsUnreachable {
        why: String,
    },
    /// 渲染没成：超时、出错、渲染后还是没有正文、跳到了别的网站。`why` 是一句中文原因。
    RenderFailed {
        why: String,
    },
    /// 这台机器、这个配置不能渲染：不在 Mac 上、没开 feature `render`，或 App 没交渲染器。
    Unsupported,
    /// App 交的后备也没取到：`name` 是后备的名字，`why` 是 App 给的原因。
    FallbackFailed {
        name: String,
        why: String,
    },
}

impl Error {
    /// 给工具层的种类名（engine-core 的 `ToolError.kind`）。
    pub fn kind(&self) -> &'static str {
        match self {
            Self::BadUrl => "bad_url",
            Self::PrivateAddress => "private_address",
            Self::ProxyAddress => "proxy_address",
            Self::RedirectElsewhere { .. } => "redirect_elsewhere",
            Self::InsecureRedirect { .. } => "redirect_elsewhere",
            Self::TooManyRedirects => "too_many_redirects",
            Self::UnknownHost => "unknown_host",
            Self::HttpStatus { .. } => "http_status",
            Self::NotWeb(_) => "not_web",
            Self::NoArticle => "no_article",
            Self::BotCheck { .. } => "bot_check",
            Self::NoHeading => "no_heading",
            Self::TooLarge => "too_large",
            Self::FileTooLarge | Self::OriginalTooLarge { .. } => "file_too_large",
            Self::Network => "network",
            Self::Timeout => "timeout",
            Self::Auth => "auth",
            Self::BadRequest | Self::SearchFiltersTooLong => "bad_args",
            Self::UnsupportedSite => "unsupported_site",
            Self::Quota | Self::OpenAlexDailyBudget => "quota",
            Self::RateLimited => "rate_limited",
            Self::Service | Self::BadReply => "service",
            Self::Cancelled | Self::PaidCancelled => "cancelled",
            Self::NotSeen { .. } => "url_not_seen",
            Self::Blocked { .. } => "url_blocked",
            Self::RobotsDisallowed { .. } | Self::RobotsUnreachable { .. } => "robots_disallowed",
            Self::RenderFailed { .. } | Self::Unsupported => "render_failed",
            Self::FallbackFailed { .. } => "fallback_failed",
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BadUrl => f.write_str("这不是一个能读的 http(s) 网址。"),
            Self::PrivateAddress => f.write_str("本机和内网地址不读。"),
            Self::ProxyAddress => f.write_str("系统代理给的是假地址，没能核实这个网站的真实地址。"),
            Self::RedirectElsewhere { to } => {
                write!(f, "这个网址跳到了别的网站（{to}），没跟过去。")
            }
            Self::InsecureRedirect { to } => {
                write!(
                    f,
                    "这个网址从 https 跳到了不加密的 http（{to}），没跟过去。"
                )
            }
            Self::TooManyRedirects => f.write_str("这个网址跳转太多次，停下了。"),
            Self::UnknownHost => f.write_str("找不到这个网站（域名解析不了）。"),
            Self::HttpStatus { status } => write!(f, "网站回了 HTTP {status}。"),
            Self::NotWeb(what) => {
                let label = what.label();
                let gap = if label.starts_with(|c: char| c.is_ascii()) {
                    " "
                } else {
                    ""
                };
                write!(f, "这是{gap}{label}，不是网页。")
            }
            Self::NoArticle => f.write_str("这个网页里没读到正文。"),
            Self::BotCheck { by: "unknown" } => f.write_str("网站回的是挡程序的验证页，不是正文。"),
            Self::BotCheck { by } => write!(f, "网站回的是挡程序的验证页（{by}），不是正文。"),
            Self::NoHeading => f.write_str("网页里没有这个小标题。"),
            Self::TooLarge => f.write_str("网页太大，只收了前面一部分。"),
            Self::FileTooLarge => f.write_str("文件超过大小上限。"),
            Self::OriginalTooLarge { what, bytes, limit } => write!(
                f,
                "这份文件（{}）有 {}，超过 {} 的上限，没有下载。",
                what.label(),
                size(*bytes),
                size(*limit)
            ),
            Self::Network => f.write_str("连不上这个网站。"),
            Self::Timeout => f.write_str("读网页超时了。"),
            Self::Auth => f.write_str("搜索服务的密钥不对、没给或没有权限。"),
            Self::BadRequest => f.write_str("搜索服务不接受这些参数。"),
            Self::SearchFiltersTooLong => f.write_str("DeepSeek 的筛选条件太长，查询最多 128 字。"),
            Self::UnsupportedSite => f.write_str("搜索服务不支持这个网站。"),
            Self::Quota => f.write_str("搜索服务的额度用完了。"),
            Self::OpenAlexDailyBudget => f.write_str("今天 OpenAlex 的 $1 用完了，UTC 零点重置。"),
            Self::RateLimited => f.write_str("搜索服务限流了，等一会儿再试。"),
            Self::Service => f.write_str("搜索服务出错了。"),
            Self::BadReply => f.write_str("服务回的内容残缺，读不出来。"),
            Self::Cancelled | Self::PaidCancelled => f.write_str("已停止。"),
            Self::NotSeen { url } => {
                write!(f, "这个网址没在对话里出现过，没有去取（{url}）。")
            }
            Self::Blocked {
                url,
                allowlist: true,
                ..
            } => write!(f, "这个网址不在 App 的允许名单里，没有去取（{url}）。"),
            Self::Blocked { url, rule, .. } => {
                write!(
                    f,
                    "这个网址在 App 的禁止名单里（{rule}），没有去取（{url}）。"
                )
            }
            Self::RobotsDisallowed { rule } => {
                write!(f, "这个网站的 robots.txt 不让程序读这个网址（{rule}）。")
            }
            Self::RobotsUnreachable { why } => write!(
                f,
                "这个网站的 robots.txt 暂时取不到（{why}），照规矩先不读。"
            ),
            Self::RenderFailed { why } => write!(f, "用 WebKit 渲染这个网页没成：{why}"),
            Self::Unsupported => {
                f.write_str("这里不能用 WebKit 渲染（只有 Mac 上有，App 也要打开渲染）。")
            }
            Self::FallbackFailed { name, why } => write!(f, "App 的后备（{name}）也没取到：{why}"),
        }
    }
}

impl std::error::Error for Error {}

/// 字节数写成给人看的：「2.1 MB」「12 KB」。
pub(crate) fn size(bytes: u64) -> String {
    if bytes >= 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / 1024.0 / 1024.0)
    } else {
        format!("{} KB", bytes.div_ceil(1024))
    }
}

/// 不是网页的东西是什么。App 拿它决定交给哪个引擎（PDF 给 engine-pdf，Word 给 engine-word……）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Binary {
    Pdf,
    Image,
    /// .docx、.doc
    Word,
    /// .xlsx、.xls
    Excel,
    /// .pptx、.ppt
    PowerPoint,
    Epub,
    /// zip、gzip、7z、rar 这类
    Archive,
    Audio,
    Video,
    /// 认不出来的二进制
    Other,
}

impl Binary {
    /// 英文短名（工具结果的结构化数据里用）。
    pub fn key(self) -> &'static str {
        match self {
            Self::Pdf => "pdf",
            Self::Image => "image",
            Self::Word => "word",
            Self::Excel => "excel",
            Self::PowerPoint => "powerpoint",
            Self::Epub => "epub",
            Self::Archive => "archive",
            Self::Audio => "audio",
            Self::Video => "video",
            Self::Other => "other",
        }
    }

    /// 给人看的名字。
    pub fn label(self) -> &'static str {
        match self {
            Self::Pdf => "PDF",
            Self::Image => "图片",
            Self::Word => "Word 文档",
            Self::Excel => "Excel 表格",
            Self::PowerPoint => "PowerPoint 演示文稿",
            Self::Epub => "EPUB 电子书",
            Self::Archive => "压缩包",
            Self::Audio => "音频",
            Self::Video => "视频",
            Self::Other => "不认识的二进制文件",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn display_is_one_short_chinese_sentence() {
        assert_eq!(
            Error::NotWeb(Binary::Pdf).to_string(),
            "这是 PDF，不是网页。"
        );
        assert_eq!(
            Error::NotWeb(Binary::Image).to_string(),
            "这是图片，不是网页。"
        );
        assert_eq!(
            Error::NotWeb(Binary::Word).to_string(),
            "这是 Word 文档，不是网页。"
        );
        assert_eq!(
            Error::RedirectElsewhere {
                to: "https://example.org/a".into()
            }
            .to_string(),
            "这个网址跳到了别的网站（https://example.org/a），没跟过去。"
        );
        assert_eq!(
            Error::OriginalTooLarge {
                what: Binary::Archive,
                bytes: 734_003_200,
                limit: 10 << 20,
            }
            .to_string(),
            "这份文件（压缩包）有 700.0 MB，超过 10.0 MB 的上限，没有下载。"
        );
        assert_eq!(
            (size(2_202_009).as_str(), size(10).as_str()),
            ("2.1 MB", "1 KB")
        );
        assert_eq!(
            Error::HttpStatus { status: 404 }.to_string(),
            "网站回了 HTTP 404。"
        );
    }

    #[test]
    fn kinds_match_the_design() {
        let all = [
            (Error::BadUrl, "bad_url"),
            (Error::PrivateAddress, "private_address"),
            (Error::ProxyAddress, "proxy_address"),
            (
                Error::RedirectElsewhere { to: String::new() },
                "redirect_elsewhere",
            ),
            (
                Error::InsecureRedirect { to: String::new() },
                "redirect_elsewhere",
            ),
            (Error::TooManyRedirects, "too_many_redirects"),
            (Error::UnknownHost, "unknown_host"),
            (Error::HttpStatus { status: 500 }, "http_status"),
            (Error::NotWeb(Binary::Other), "not_web"),
            (Error::NoArticle, "no_article"),
            (Error::BotCheck { by: "Cloudflare" }, "bot_check"),
            (Error::BotCheck { by: "unknown" }, "bot_check"),
            (Error::NoHeading, "no_heading"),
            (Error::TooLarge, "too_large"),
            (Error::FileTooLarge, "file_too_large"),
            (
                Error::OriginalTooLarge {
                    what: Binary::Pdf,
                    bytes: 3 << 20,
                    limit: 1 << 20,
                },
                "file_too_large",
            ),
            (Error::Network, "network"),
            (Error::Timeout, "timeout"),
            (Error::Auth, "auth"),
            (Error::BadRequest, "bad_args"),
            (Error::UnsupportedSite, "unsupported_site"),
            (Error::Quota, "quota"),
            (Error::RateLimited, "rate_limited"),
            (Error::Service, "service"),
            (Error::BadReply, "service"),
            (Error::Cancelled, "cancelled"),
            (
                Error::RenderFailed {
                    why: "超时了。".into(),
                },
                "render_failed",
            ),
            (Error::Unsupported, "render_failed"),
            (
                Error::FallbackFailed {
                    name: "Claude web_fetch".into(),
                    why: "没有密钥。".into(),
                },
                "fallback_failed",
            ),
        ];
        for (error, kind) in all {
            assert_eq!(error.kind(), kind);
            assert!(error.to_string().ends_with('。'), "{error}");
        }
    }
}
