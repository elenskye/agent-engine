//! 对话里出现过的网址（`SeenUrls`，`docs/decisions.md`「网址的规矩」）：模型只能取这里面的，不能把资料拼进网址里带出去。
//!
//! - App 持有、一个对话一份，放进工具包的 `Web::seen`；不给就不查。
//! - App 放用户发的网址（[`SeenUrls::add_text`] 从一段话里认）；工具包自动放它交回的网址（搜索结果、网页里的链接、
//!   下一页、图、跳转去的新网址……）。
//! - 比的是规范化以后的整串：协议、主机小写，去掉默认端口和 `#…`，路径照 `url` 的写法编码。

use std::collections::HashSet;
use std::sync::{Mutex, OnceLock};
use url::Url;

/// 一个对话里出现过的网址。几个线程共用一份。
#[derive(Debug, Default)]
pub struct SeenUrls {
    set: Mutex<HashSet<String>>,
}

impl SeenUrls {
    pub fn new() -> Self {
        Self::default()
    }

    /// 放一个网址（不是 http(s) 的不放）。交回是不是新放的。
    pub fn add(&self, url: &str) -> bool {
        match key(url) {
            Some(k) => self.lock().insert(k),
            None => false,
        }
    }

    /// 从一段话里认出 http(s) 网址都放进去（用户发的话、网页的正文）。交回新放了几个。
    pub fn add_text(&self, text: &str) -> usize {
        let urls = urls_in(text);
        let mut set = self.lock();
        urls.into_iter()
            .filter_map(|u| key(&u))
            .filter(|k| set.insert(k.clone()))
            .count()
    }

    /// 这个网址出现过。
    pub fn contains(&self, url: &str) -> bool {
        key(url).is_some_and(|k| self.lock().contains(&k))
    }

    pub fn len(&self) -> usize {
        self.lock().len()
    }

    pub fn is_empty(&self) -> bool {
        self.lock().is_empty()
    }

    pub fn clear(&self) {
        self.lock().clear();
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, HashSet<String>> {
        self.set.lock().unwrap_or_else(|e| e.into_inner())
    }
}

/// 比较用的写法：`url` 规范化、去掉 `#…`。不是 http(s) 的交 `None`。
pub(crate) fn key(raw: &str) -> Option<String> {
    let mut url = Url::parse(raw.trim()).ok()?;
    if !matches!(url.scheme(), "http" | "https") || url.host_str().is_none() {
        return None;
    }
    url.set_fragment(None);
    Some(url.to_string())
}

/// 一段话里的 http(s) 网址：到空白、引号、尖括号、中文标点为止；末尾的英文标点去掉，括号不成对的去掉末尾的「)」。
pub(crate) fn urls_in(text: &str) -> Vec<String> {
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    let re = RE.get_or_init(|| {
        regex::Regex::new(r#"(?i)https?://[^\s<>"'`\[\]{}，。；：！？、（）【】《》「」『』“”‘’]+"#)
            .unwrap()
    });
    re.find_iter(text)
        .map(|m| {
            let mut u = m.as_str();
            loop {
                let before = u;
                u = u.trim_end_matches(['.', ',', ';', ':', '!', '?', '*', '_', '~']);
                if u.ends_with(')') && u.matches('(').count() < u.matches(')').count() {
                    u = &u[..u.len() - 1];
                }
                if u == before {
                    break;
                }
            }
            u.to_string()
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn urls_compare_after_normalising() {
        let seen = SeenUrls::new();
        assert!(seen.add("HTTPS://News.Example.com:443/a#top"));
        assert!(seen.contains("https://news.example.com/a"));
        assert!(seen.contains("https://news.example.com/a#other"));
        assert!(
            !seen.contains("https://news.example.com/a?x=1"),
            "整串一样才算"
        );
        assert!(!seen.contains("https://news.example.com/a/b"));
        assert!(!seen.add("ftp://news.example.com/a"));
        assert!(seen.add("https://zh.wikipedia.org/wiki/地铁"));
        assert!(
            seen.contains("https://zh.wikipedia.org/wiki/%E5%9C%B0%E9%93%81"),
            "中文路径和编码过的一样"
        );
        assert_eq!(seen.len(), 2);
        seen.clear();
        assert!(seen.is_empty());
    }

    #[test]
    fn urls_are_found_in_text() {
        assert_eq!(
            urls_in(
                "看这个https://a.example/x，还有 (https://b.example/y). 和 https://en.wikipedia.org/wiki/Foo_(bar)。"
            ),
            [
                "https://a.example/x",
                "https://b.example/y",
                "https://en.wikipedia.org/wiki/Foo_(bar)"
            ]
        );
        assert_eq!(
            urls_in("[文档](https://docs.example.org/a?b=1&c=2) <https://c.example/z>"),
            ["https://docs.example.org/a?b=1&c=2", "https://c.example/z"]
        );
        let seen = SeenUrls::new();
        assert_eq!(
            seen.add_text("见 https://a.example/x 和 https://a.example/x#y"),
            1
        );
    }
}
