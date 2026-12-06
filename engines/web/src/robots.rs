//! robots.txt（RFC 9309，v0.5，`docs/decisions/0011`）：只管模型发起的取页。规则自己写，不引依赖。
//!
//! - 按 User-Agent 的产品名（App 的 UA 第一段，如 `Pith`）找组，不分大小写；找不到用 `*` 的组；同名的几组合起来。
//! - 同一组里最长的规则胜，一样长时允许胜；认 `*` 和 `$`；空的 `Disallow:` 不算；`/robots.txt` 总能取。
//! - 只读前 500 KiB。取不到时怎么算在 `fetch` 里（4xx 当全都允许，5xx、连不上当全都不允许）。

/// 最多读多少字节（RFC 9309 至少 500 KiB）。
pub(crate) const MAX_BYTES: usize = 500 * 1024;

/// 一个网站对我们的规矩。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Robots {
    /// 照这几条规则（我们那一组的，或 `*` 的）。
    Rules { agent: String, rules: Vec<Rule> },
    /// 取不到（4xx、跳转太多）：全都允许。
    AllowAll,
    /// 暂时取不到（5xx、429）：全都不允许。`why` 是给人看的原因。
    Unreachable { why: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Rule {
    allow: bool,
    /// 比较用的写法（编码统一过）。
    pattern: String,
    /// 原样，给人看。
    raw: String,
}

/// 查的结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Verdict {
    Allowed,
    /// 哪一条规则不让（「Disallow: /private/（User-agent: *）」）。
    Disallowed(String),
    /// robots.txt 暂时取不到。
    Unreachable(String),
}

/// 取到的 robots.txt（缓存里存的就是它，1.2.0）：每次照调用方 User-Agent 的产品名解析，几个调用方共用一份不串。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum Source {
    /// 原文（最多 [`MAX_BYTES`]）。
    Text { text: String },
    /// 取不到（4xx、跳转太多）：全都允许。
    AllowAll,
    /// 暂时取不到（5xx、429、连不上）：全都不允许。
    Unreachable { why: String },
}

impl Source {
    pub(crate) fn text(bytes: &[u8]) -> Self {
        Self::Text {
            text: String::from_utf8_lossy(&bytes[..bytes.len().min(MAX_BYTES)]).into_owned(),
        }
    }

    /// 照 `token`（产品名）解析。
    pub(crate) fn parse(&self, token: &str) -> Robots {
        match self {
            Self::Text { text } => Robots::parse(text.as_bytes(), token),
            Self::AllowAll => Robots::AllowAll,
            Self::Unreachable { why } => Robots::Unreachable { why: why.clone() },
        }
    }
}

impl Robots {
    /// 读 robots.txt，取 `token`（产品名，小写）那一组的规则。
    pub(crate) fn parse(bytes: &[u8], token: &str) -> Self {
        let text = String::from_utf8_lossy(&bytes[..bytes.len().min(MAX_BYTES)]);
        let token = token.to_ascii_lowercase();
        // 每组：几个 user-agent、几条规则
        let mut groups: Vec<(Vec<String>, Vec<Rule>)> = Vec::new();
        let mut in_agents = false;
        for line in text.lines() {
            let line = line.split('#').next().unwrap_or("").trim();
            let Some((key, value)) = line.split_once(':') else {
                continue;
            };
            let key = key.trim().to_ascii_lowercase();
            let value = value.trim();
            match key.as_str() {
                "user-agent" => {
                    if !in_agents {
                        groups.push((Vec::new(), Vec::new()));
                        in_agents = true;
                    }
                    let name = value
                        .split(|c: char| c.is_whitespace() || c == '/')
                        .next()
                        .unwrap_or("")
                        .to_ascii_lowercase();
                    if let Some(g) = groups.last_mut() {
                        g.0.push(name);
                    }
                }
                "allow" | "disallow" => {
                    in_agents = false;
                    let Some(g) = groups.last_mut() else {
                        continue;
                    };
                    if value.is_empty() {
                        continue;
                    }
                    let allow = key == "allow";
                    g.1.push(Rule {
                        allow,
                        pattern: encode(value),
                        raw: format!("{}: {value}", if allow { "Allow" } else { "Disallow" }),
                    });
                }
                _ => {
                    // sitemap、crawl-delay 这类不影响分组以外的事；不结束 user-agent 那几行
                }
            }
        }
        let pick = |name: &str| -> Vec<Rule> {
            groups
                .iter()
                .filter(|(agents, _)| agents.iter().any(|a| a == name))
                .flat_map(|(_, rules)| rules.iter().cloned())
                .collect()
        };
        let named = groups
            .iter()
            .any(|(agents, _)| !token.is_empty() && agents.contains(&token));
        if named {
            Robots::Rules {
                agent: token.clone(),
                rules: pick(&token),
            }
        } else {
            Robots::Rules {
                agent: "*".into(),
                rules: pick("*"),
            }
        }
    }

    /// 这个路径（含 `?` 后面的）能不能取。
    pub(crate) fn check(&self, path: &str) -> Verdict {
        let (agent, rules) = match self {
            Robots::AllowAll => return Verdict::Allowed,
            Robots::Unreachable { why } => return Verdict::Unreachable(why.clone()),
            Robots::Rules { agent, rules } => (agent, rules),
        };
        if path == "/robots.txt" {
            return Verdict::Allowed;
        }
        let path = encode(path);
        let best = rules
            .iter()
            .filter(|r| matches(&r.pattern, &path))
            .max_by(|a, b| {
                a.pattern
                    .len()
                    .cmp(&b.pattern.len())
                    .then(a.allow.cmp(&b.allow))
            });
        match best {
            Some(r) if !r.allow => Verdict::Disallowed(format!("{}（User-agent: {agent}）", r.raw)),
            _ => Verdict::Allowed,
        }
    }
}

/// 规则和路径统一编码：中文这类非 ASCII 的字编成 `%XX`，`%xx` 改成大写，`%` 编过的不保留字（字母、数字、`-._~`）解开。
fn encode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'%'
            && i + 2 < bytes.len()
            && bytes[i + 1].is_ascii_hexdigit()
            && bytes[i + 2].is_ascii_hexdigit()
        {
            let hex = &s[i + 1..i + 3];
            let v = u8::from_str_radix(hex, 16).unwrap_or(0);
            if v.is_ascii_alphanumeric() || matches!(v, b'-' | b'.' | b'_' | b'~') {
                out.push(v as char);
            } else {
                out.push('%');
                out.push_str(&hex.to_ascii_uppercase());
            }
            i += 3;
            continue;
        }
        if b.is_ascii() {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
        i += 1;
    }
    out
}

/// 规则（`*` 任意几个字、末尾的 `$` 是结尾）对不对得上路径（从开头比）。
fn matches(pattern: &str, path: &str) -> bool {
    let (pattern, anchored) = match pattern.strip_suffix('$') {
        Some(p) => (p, true),
        None => (pattern, false),
    };
    let parts: Vec<&str> = pattern.split('*').collect();
    let first = parts[0];
    if !path.starts_with(first) {
        return false;
    }
    if parts.len() == 1 {
        return !anchored || path.len() == first.len();
    }
    let mut at = first.len();
    for middle in &parts[1..parts.len() - 1] {
        match path[at..].find(middle) {
            Some(i) => at += i + middle.len(),
            None => return false,
        }
    }
    let last = parts[parts.len() - 1];
    if anchored {
        path.len() >= at + last.len() && path.ends_with(last)
    } else {
        path[at..].contains(last)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn verdict(txt: &str, token: &str, path: &str) -> Verdict {
        Robots::parse(txt.as_bytes(), token).check(path)
    }

    fn allowed(txt: &str, path: &str) -> bool {
        verdict(txt, "pith", path) == Verdict::Allowed
    }

    #[test]
    fn our_group_wins_over_star_and_groups_merge() {
        let txt = "User-agent: *\nDisallow: /\n\nUser-agent: Pith\nUser-agent: other\nDisallow: /private/\n\nuser-agent: PITH/1.0\nAllow: /private/ok\n";
        assert!(allowed(txt, "/news/a.html"), "Pith 那一组只禁了 /private/");
        assert_eq!(
            verdict(txt, "pith", "/private/memo.html"),
            Verdict::Disallowed("Disallow: /private/（User-agent: pith）".into())
        );
        assert!(allowed(txt, "/private/ok"), "同名的几组合起来");
        assert_eq!(
            verdict(txt, "engine-web", "/news/a.html"),
            Verdict::Disallowed("Disallow: /（User-agent: *）".into()),
            "别的名字用 * 那一组"
        );
        assert!(
            allowed("User-agent: Googlebot\nDisallow: /\n", "/a"),
            "没有我们的、也没有 * 就都允许"
        );
        assert!(allowed(txt, "/robots.txt"));
    }

    #[test]
    fn longest_rule_wins_and_allow_wins_ties() {
        let txt = "User-agent: *\nDisallow: /docs\nAllow: /docs/public\nDisallow: /docs/public/secret\nAllow: /a\nDisallow: /a\n";
        assert!(!allowed(txt, "/docs/x"));
        assert!(allowed(txt, "/docs/public/x"));
        assert!(!allowed(txt, "/docs/public/secret/1"));
        assert!(allowed(txt, "/a/b"), "一样长时允许胜");
        assert!(
            allowed("User-agent: *\nDisallow:\n", "/anything"),
            "空的 Disallow 不算"
        );
    }

    #[test]
    fn wildcards_and_end_anchors() {
        let txt = "User-agent: *\nDisallow: /*.pdf$\nDisallow: /search*q=\nDisallow: /exact$\n";
        assert!(!allowed(txt, "/papers/a.pdf"));
        assert!(allowed(txt, "/papers/a.pdf?dl=1"), "$ 是结尾");
        assert!(!allowed(txt, "/search?lang=zh&q=x"));
        assert!(allowed(txt, "/search?lang=zh"));
        assert!(!allowed(txt, "/exact"));
        assert!(allowed(txt, "/exact/more"));
        assert!(matches("/a*b*c", "/a-x-b-y-c-z"));
        assert!(!matches("/a*b*c$", "/a-x-b-y-c-z"));
        assert!(matches("/a*c$", "/abcbc"));
    }

    #[test]
    fn encoding_is_compared_the_same_way() {
        let txt = "User-agent: *\nDisallow: /wiki/特殊\nDisallow: /%7euser/\n";
        assert!(!allowed(txt, "/wiki/%E7%89%B9%E6%AE%8A:x"));
        assert!(!allowed(txt, "/wiki/%e7%89%b9%e6%ae%8a"));
        assert!(!allowed(txt, "/~user/home"), "%7e 是不保留字，解开比");
        assert!(allowed(txt, "/wiki/other"));
        assert_eq!(encode("/%中%4"), "/%%E4%B8%AD%4", "半截的 % 不出错");
    }

    #[test]
    fn comments_and_odd_lines_are_skipped_and_size_is_capped() {
        let txt = "# hello\nUser-agent: * # everyone\nSitemap: https://x.example/s.xml\nDisallow: /tmp # temp\nnonsense line\n";
        assert!(!allowed(txt, "/tmp/a"));
        let mut big = "User-agent: *\n".to_string();
        big.push_str(&"#".repeat(MAX_BYTES));
        big.push_str("\nDisallow: /late\n");
        assert!(allowed(&big, "/late"), "500 KiB 以后的不读");
        assert_eq!(
            Robots::Unreachable {
                why: "HTTP 503".into()
            }
            .check("/a"),
            Verdict::Unreachable("HTTP 503".into())
        );
        assert_eq!(Robots::AllowAll.check("/a"), Verdict::Allowed);
    }
}
