//! 一次抓取里临时收的 cookie（v0.5，`docs/decisions/0011`）：网站在跳转里设的（`Set-Cookie`）带给同一可注册域名的下一跳，
//! 这次抓完就丢：不存、不进缓存、不带给别的网站。只认名字和值，`Domain`、`Path`、`Secure`、`Max-Age`、`Expires` 照规矩
//! （RFC 6265 的简化：不认 `SameSite`，不认属性以外的东西）。

use url::Url;

#[derive(Debug, Clone, PartialEq, Eq)]
struct Cookie {
    name: String,
    value: String,
    /// 小写，不带开头的点。
    domain: String,
    /// 没写 `Domain`：只给设它的那个主机。
    host_only: bool,
    path: String,
    secure: bool,
}

/// 一次抓取的 cookie。
#[derive(Debug, Default)]
pub(crate) struct Jar {
    cookies: Vec<Cookie>,
}

impl Jar {
    /// 收下这一跳回复里的 `Set-Cookie`（`from` 是这一跳的网址）。设给别的可注册域名、公共后缀的不收。
    pub(crate) fn take(
        &mut self,
        from: &Url,
        set_cookies: impl IntoIterator<Item = impl AsRef<str>>,
    ) {
        let Some(host) = from
            .host_str()
            .map(|h| h.trim_end_matches('.').to_ascii_lowercase())
        else {
            return;
        };
        for line in set_cookies {
            let Some((c, expired)) = parse(line.as_ref(), &host, from) else {
                continue;
            };
            self.cookies
                .retain(|o| !(o.name == c.name && o.domain == c.domain && o.path == c.path));
            if !expired {
                self.cookies.push(c);
            }
        }
    }

    /// 给这一跳的 `Cookie` 头（没有就是 `None`）。
    pub(crate) fn header(&self, to: &Url) -> Option<String> {
        let host = to.host_str()?.trim_end_matches('.').to_ascii_lowercase();
        let path = to.path();
        let https = to.scheme() == "https";
        let mut sent: Vec<&Cookie> = self
            .cookies
            .iter()
            .filter(|c| {
                let domain_ok = if c.host_only {
                    host == c.domain
                } else {
                    domain_match(&host, &c.domain)
                };
                domain_ok && path_match(path, &c.path) && (https || !c.secure)
            })
            .collect();
        if sent.is_empty() {
            return None;
        }
        // 路径长的在前（RFC 6265 5.4）
        sent.sort_by_key(|c| std::cmp::Reverse(c.path.len()));
        Some(
            sent.iter()
                .map(|c| format!("{}={}", c.name, c.value))
                .collect::<Vec<_>>()
                .join("; "),
        )
    }

    #[cfg(test)]
    pub(crate) fn is_empty(&self) -> bool {
        self.cookies.is_empty()
    }
}

/// 读一行 `Set-Cookie`：`None` 是不收；第二项是已经过期（要删掉同名的）。
fn parse(line: &str, host: &str, from: &Url) -> Option<(Cookie, bool)> {
    let mut parts = line.split(';');
    let (name, value) = parts.next()?.split_once('=')?;
    let name = name.trim();
    let value = value.trim().trim_matches('"');
    if name.is_empty() || name.contains(char::is_whitespace) {
        return None;
    }
    let mut domain: Option<String> = None;
    let mut path: Option<String> = None;
    let mut secure = false;
    let mut expired = false;
    for attr in parts {
        let (k, v) = attr.split_once('=').unwrap_or((attr, ""));
        let k = k.trim().to_ascii_lowercase();
        let v = v.trim();
        match k.as_str() {
            "domain" if !v.is_empty() => {
                domain = Some(v.trim_start_matches('.').to_ascii_lowercase());
            }
            "path" if v.starts_with('/') => path = Some(v.to_string()),
            "secure" => secure = true,
            "max-age" => expired |= v.parse::<i64>().is_ok_and(|n| n <= 0),
            "expires" => expired |= past(v),
            _ => {}
        }
    }
    let host_only = domain.is_none();
    let domain = domain.unwrap_or_else(|| host.to_string());
    // Domain 要盖住设它的主机，不能是公共后缀（`com`、`github.io`），也就不会跨可注册域名
    if !host_only && (!domain_match(host, &domain) || crate::fetch::is_public_suffix(&domain)) {
        return None;
    }
    let path = path.unwrap_or_else(|| default_path(from.path()));
    let cookie = Cookie {
        name: name.to_string(),
        value: value.to_string(),
        domain,
        host_only,
        path,
        secure,
    };
    Some((cookie, expired))
}

/// `host` 在 `domain` 下面（一样，或以「.domain」结尾）；IP 只认一样的。
fn domain_match(host: &str, domain: &str) -> bool {
    host == domain
        || (host.ends_with(domain)
            && host[..host.len() - domain.len()].ends_with('.')
            && host.parse::<std::net::IpAddr>().is_err())
}

fn path_match(path: &str, cookie_path: &str) -> bool {
    path == cookie_path
        || (path.starts_with(cookie_path)
            && (cookie_path.ends_with('/') || path[cookie_path.len()..].starts_with('/')))
}

/// 没写 `Path` 时：网址路径到最后一个 `/` 之前（RFC 6265 5.1.4）。
fn default_path(path: &str) -> String {
    match path.rfind('/') {
        Some(0) | None => "/".into(),
        Some(i) => path[..i].to_string(),
    }
}

/// `Expires` 已经过了：只认年份（四位数）比今年早的，别的写法当没过期（这一次抓取只有几秒，够用）。
fn past(v: &str) -> bool {
    let year = v
        .split(|c: char| !c.is_ascii_digit())
        .find(|p| p.len() == 4)
        .and_then(|p| p.parse::<i32>().ok());
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs() / 31_556_952) as i32
        + 1970;
    year.is_some_and(|y| y < now)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn u(s: &str) -> Url {
        Url::parse(s).unwrap()
    }

    #[test]
    fn domain_cookies_go_to_sibling_hosts_and_host_cookies_stay() {
        let mut jar = Jar::default();
        jar.take(
            &u("https://idp.nature.com/authorize?x=1"),
            [
                "idp_session=abc; Domain=.nature.com; Path=/; Secure; HttpOnly",
                "only_here=1; Path=/",
                "bad=1; Domain=example.org",
                "suffix=1; Domain=com",
            ],
        );
        assert_eq!(
            jar.header(&u("https://www.nature.com/articles/x"))
                .as_deref(),
            Some("idp_session=abc")
        );
        assert_eq!(
            jar.header(&u("https://idp.nature.com/other")).as_deref(),
            Some("idp_session=abc; only_here=1")
        );
        assert_eq!(
            jar.header(&u("http://www.nature.com/a")),
            None,
            "Secure 的不给 http"
        );
        assert_eq!(
            jar.header(&u("https://example.org/")),
            None,
            "设给别的网站的不收"
        );
        assert_eq!(jar.header(&u("https://evilnature.com/")), None);
    }

    #[test]
    fn public_suffix_domains_are_refused() {
        let mut jar = Jar::default();
        jar.take(&u("https://a.github.io/"), ["x=1; Domain=github.io"]);
        assert!(jar.is_empty(), "github.io 是公共后缀");
        jar.take(&u("https://a.github.io/"), ["x=1"]);
        assert_eq!(jar.header(&u("https://b.github.io/")), None);
        assert_eq!(
            jar.header(&u("https://a.github.io/")).as_deref(),
            Some("x=1")
        );
    }

    #[test]
    fn paths_expiry_and_replacement() {
        let mut jar = Jar::default();
        jar.take(
            &u("https://x.example.com/app/login"),
            ["a=1", "b=2; Path=/docs"],
        );
        assert_eq!(
            jar.header(&u("https://x.example.com/app/home")).as_deref(),
            Some("a=1"),
            "默认路径是 /app"
        );
        assert_eq!(jar.header(&u("https://x.example.com/apples")), None);
        assert_eq!(
            jar.header(&u("https://x.example.com/docs/a")).as_deref(),
            Some("b=2")
        );
        jar.take(&u("https://x.example.com/app/login"), ["a=3"]);
        assert_eq!(
            jar.header(&u("https://x.example.com/app/x")).as_deref(),
            Some("a=3"),
            "同名的换掉"
        );
        jar.take(&u("https://x.example.com/app/login"), ["a=; Max-Age=0"]);
        assert_eq!(
            jar.header(&u("https://x.example.com/app/x")),
            None,
            "过期的删掉"
        );
        jar.take(
            &u("https://x.example.com/"),
            ["c=1; Expires=Thu, 01 Jan 1970 00:00:00 GMT"],
        );
        assert_eq!(
            jar.header(&u("https://x.example.com/")),
            None,
            "Expires 过了的不收"
        );
        assert_eq!(
            jar.header(&u("https://x.example.com/docs/a")).as_deref(),
            Some("b=2")
        );
    }
}
