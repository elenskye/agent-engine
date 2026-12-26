//! Pomelo「见字如面」的 Markdown 写法（`docs/design.md` §3.7，`docs/decisions.md`「Pomelo 的 Markdown 写法」）：标签、柚子链接、Bear 的行内记号、提示框。
//!
//! 规则照抄 Pomelo：标签照 `modules/tags.rs` 的 `tokens`，柚子链接照 `modules/links.rs` 的 `found_in`、`target_of`、`shown`，
//! 高亮、下划线、图标、折叠记号、提示框照 `src/modules/articles/bear.ts`。哪里是代码由调用方用 pulldown-cmark 定
//! （Pomelo 按行认围栏和反引号，差别见 `docs/decisions.md`「Pomelo 的 Markdown 写法」），这里只拿到代码已经涂掉的文字。

use std::ops::Range;

use crate::CalloutKind;

/// 标签最多几个字（Pomelo `TAG_MAX`）。
pub(crate) const TAG_MAX: usize = 50;

/// 柚子链接里的模块名（Pomelo `links.rs` 的 `KINDS`）：`模块名/名字` 显示成名字。
const MODULES: [&str; 5] = ["见字如面", "念念不忘", "摸鱼读读", "好奇看看", "玩物有志"];

/// Bear 高亮里的五种色块，紧跟在 `==` 后面。
const PATCHES: [&str; 5] = ["🟢", "🔴", "🔵", "🟡", "🟣"];

/// `text` 里这些区间的字换成空格（换行照留），字节位置不变；区间两头不在字边上的，扩到整个字。
pub(crate) fn mask(text: &str, ranges: &[Range<usize>]) -> String {
    let mut bytes = text.as_bytes().to_vec();
    for r in ranges {
        let mut start = r.start.min(text.len());
        while !text.is_char_boundary(start) {
            start -= 1;
        }
        let mut end = r.end.clamp(start, text.len());
        while !text.is_char_boundary(end) {
            end += 1;
        }
        for b in &mut bytes[start..end] {
            if *b != b'\n' {
                *b = b' ';
            }
        }
    }
    String::from_utf8(bytes).expect("整个字都换成了空格")
}

fn valid_tag(t: &str) -> bool {
    !t.is_empty() && !t.starts_with('/') && !t.contains("//") && t.chars().count() <= TAG_MAX
}

/// 正文里的 `#标签`（代码已经涂掉），去重、按出现顺序：`#` 在开头或空白后，到空白或下一个 `#` 为止，尾部的 `/` 去掉。
pub(crate) fn tags(masked: &str) -> Vec<String> {
    let mut out: Vec<String> = vec![];
    let mut prev: Option<char> = None;
    let mut it = masked.char_indices().peekable();
    while let Some((i, c)) = it.next() {
        if c == '#' && prev.is_none_or(char::is_whitespace) {
            let start = i + 1;
            let mut end = start;
            while let Some(&(j, d)) = it.peek() {
                if d.is_whitespace() || d == '#' {
                    break;
                }
                end = j + d.len_utf8();
                it.next();
            }
            let tag = masked[start..end].trim_end_matches('/');
            if valid_tag(tag) && !out.iter().any(|t| t == tag) {
                out.push(tag.to_string());
            }
            prev = masked[..end].chars().next_back();
            continue;
        }
        prev = Some(c);
    }
    out
}

/// 一个柚子链接：`[[目标]]`、`[[目标|字]]`、`![[目标]]`。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Wiki {
    /// 整个记号（嵌入从 `!` 起）在原文里的区间。
    pub range: Range<usize>,
    pub embed: bool,
    /// 目标，转义去掉、首尾空白去掉。
    pub target: String,
    /// `|` 后面的字（空的算没有）。
    pub alias: Option<String>,
}

impl Wiki {
    /// 读的时候显示的字：`|` 后面的字，没有就是名字（`模块名/名字` 只留名字）。Pomelo `shown`。
    pub fn shown(&self) -> String {
        self.alias
            .clone()
            .unwrap_or_else(|| name_of(&self.target).to_string())
    }
}

/// 目标里的名字：`摸鱼读读/夜航西飞` → `夜航西飞`；不是这五个模块开头的整个都是名字（文章标题）。Pomelo `target_of`。
pub(crate) fn name_of(target: &str) -> &str {
    let t = target.trim();
    for m in MODULES {
        if let Some(rest) = t.strip_prefix(m).and_then(|r| r.strip_prefix('/'))
            && !rest.trim().is_empty()
        {
            return rest.trim();
        }
    }
    t
}

/// 原文里的柚子链接，按出现顺序（`masked` 是代码涂掉的原文，找记号用它，取字用原文）。Pomelo `found_in`。
pub(crate) fn wikis(text: &str, masked: &str) -> Vec<Wiki> {
    let mut out = vec![];
    let mut at = 0;
    while let Some(i) = masked[at..].find("[[").map(|i| at + i) {
        let Some(j) = masked[i + 2..].find("]]").map(|j| i + 2 + j) else {
            break;
        };
        let inner = &text[i + 2..j];
        if !inner.contains('\n') {
            // 到第一个没转义的 `|` 为止；`\` 加 ASCII 标点是转义
            let (mut target, mut cut, mut k) = (String::new(), inner.len(), 0);
            while k < inner.len() {
                let c = inner[k..].chars().next().unwrap_or(' ');
                if c == '\\'
                    && inner[k + 1..]
                        .chars()
                        .next()
                        .is_some_and(|n| n.is_ascii_punctuation())
                {
                    let n = inner[k + 1..].chars().next().unwrap_or(' ');
                    target.push(n);
                    k += 1 + n.len_utf8();
                    continue;
                }
                if c == '|' {
                    cut = k;
                    break;
                }
                target.push(c);
                k += c.len_utf8();
            }
            let embed = text[..i].ends_with('!');
            // 嵌入的 `|300`、`|300x200` 是尺寸，不是显示的字
            let alias = (cut < inner.len())
                .then(|| inner[cut + 1..].trim().to_string())
                .filter(|a| !a.is_empty() && !(embed && crate::obsidian::is_size(a)));
            if !target.trim().is_empty() {
                out.push(Wiki {
                    range: i - usize::from(embed)..j + 2,
                    embed,
                    target: target.trim().to_string(),
                    alias,
                });
            }
        }
        at = j + 2;
    }
    out
}

/// find 比的字里要去掉的 Bear 记号（`masked` 是代码、公式、柚子链接都涂掉的原文）：
/// `==` 和后面的色块、`~下划线~` 的 `~`、`:pm-图标:`、折叠记号 `<!-- {"fold":true} -->`。按行认（Bear 一行一行画）。
pub(crate) fn marks(masked: &str) -> Vec<Range<usize>> {
    let mut out = vec![];
    let mut base = 0;
    for line in masked.split_inclusive('\n') {
        let l = line.trim_end_matches('\n');
        highlights(l, base, &mut out);
        underlines(l, base, &mut out);
        icons(l, base, &mut out);
        folds(l, base, &mut out);
        base += line.len();
    }
    out.sort_by_key(|r| r.start);
    out
}

fn ends_in_space(s: &str) -> bool {
    s.chars().next_back().is_none_or(char::is_whitespace)
}

/// `==(?=\S)(色块)?(.*?\S)==`
fn highlights(l: &str, base: usize, out: &mut Vec<Range<usize>>) {
    let close = |from: usize| -> Option<usize> {
        // 里面至少一个字，最后一个字不是空白
        let first = l[from..].chars().next()?;
        let mut s = from + first.len_utf8();
        loop {
            let q = s + l[s..].find("==")?;
            if !ends_in_space(&l[from..q]) {
                return Some(q);
            }
            s = q + 1;
        }
    };
    let mut i = 0;
    while let Some(a) = l[i..].find("==").map(|p| i + p) {
        let after = a + 2;
        if l[after..].chars().next().is_none_or(char::is_whitespace) {
            i = a + 1;
            continue;
        }
        let patch = PATCHES
            .iter()
            .find(|p| l[after..].starts_with(**p))
            .map_or(0, |p| p.len());
        let found = (patch > 0)
            .then(|| close(after + patch).map(|q| (patch, q)))
            .flatten()
            .or_else(|| close(after).map(|q| (0, q)));
        match found {
            Some((patch, q)) => {
                out.push(base + a..base + after + patch);
                out.push(base + q..base + q + 2);
                i = q + 2;
            }
            None => i = a + 1,
        }
    }
}

/// `(?<!~)~(?=[^\s~])([^~]*?[^\s~])~(?!~)`
fn underlines(l: &str, base: usize, out: &mut Vec<Range<usize>>) {
    let mut i = 0;
    while let Some(a) = l[i..].find('~').map(|p| i + p) {
        i = a + 1;
        if l[..a].ends_with('~') {
            continue;
        }
        if l[a + 1..]
            .chars()
            .next()
            .is_none_or(|c| c.is_whitespace() || c == '~')
        {
            continue;
        }
        let Some(k) = l[a + 1..].find('~').map(|p| a + 1 + p) else {
            continue;
        };
        if ends_in_space(&l[a + 1..k]) || l[k + 1..].starts_with('~') {
            continue;
        }
        out.push(base + a..base + a + 1);
        out.push(base + k..base + k + 1);
        i = k + 1;
    }
}

/// `:pm-([a-z0-9-]+):`
fn icons(l: &str, base: usize, out: &mut Vec<Range<usize>>) {
    let mut i = 0;
    while let Some(a) = l[i..].find(":pm-").map(|p| i + p) {
        let name = l[a + 4..]
            .bytes()
            .take_while(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
            .count();
        let end = a + 4 + name;
        if name > 0 && l[end..].starts_with(':') {
            out.push(base + a..base + end + 1);
            i = end + 1;
        } else {
            i = a + 1;
        }
    }
}

/// `<!--\s*\{"fold":true\}\s*-->`
fn folds(l: &str, base: usize, out: &mut Vec<Range<usize>>) {
    let mut i = 0;
    while let Some(a) = l[i..].find("<!--").map(|p| i + p) {
        i = a + 1;
        let rest = l[a + 4..].trim_start();
        let Some(rest) = rest.strip_prefix(r#"{"fold":true}"#) else {
            continue;
        };
        let Some(rest) = rest.trim_start().strip_prefix("-->") else {
            continue;
        };
        let end = l.len() - rest.len();
        out.push(base + a..base + end);
        i = end;
    }
}

/// 引用的第一行是不是提示框：`> [!NOTE]` 这类（种类见 [`CalloutKind::parse`]，不分大小写，后面可以跟
/// `+` / `-` 表示展开、折起）。交回种类和记号在这一行里的区间。Bear 的 `QUOTE`、`CALLOUT`。
pub(crate) fn callout(first_line: &str) -> Option<(CalloutKind, Range<usize>)> {
    // 开头的空白和一个或几个 `>`（各自可以跟一个空格或制表符）
    let mut i = first_line.len() - first_line.trim_start().len();
    let mut quotes = 0;
    while first_line[i..].starts_with('>') {
        i += 1;
        quotes += 1;
        if first_line[i..].starts_with([' ', '\t']) {
            i += 1;
        }
    }
    let rest = first_line[i..].strip_prefix("[!")?;
    let close = rest.find(']')?;
    let kind = CalloutKind::parse(&rest[..close]).filter(|_| quotes > 0)?;
    let mut end = i + 2 + close + 1;
    if first_line[end..].starts_with(['+', '-']) {
        end += 1;
    }
    Some((kind, i..end))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tags_follow_pomelo() {
        let t = "#读书 正文\n#是/子 和 #c #a//b #/x # 标题 #尾巴/ a#不算 #历史#接着";
        assert_eq!(tags(t), ["读书", "是/子", "c", "尾巴", "历史"]);
        let long = format!("#{}", "字".repeat(51));
        assert!(tags(&long).is_empty());
        assert!(tags("# 标题\n## 小标题\n[x](#a) http://a.b/#c").is_empty());
    }

    #[test]
    fn wiki_links_follow_pomelo() {
        let t = "读 [[摸鱼读读/夜航西飞]] 和 ![[念念不忘/2026-11-02 21:14]]，[[A\\|B|那篇]] [[ ]] [[x|  ]]";
        let w = wikis(t, t);
        let got: Vec<_> = w
            .iter()
            .map(|x| (x.embed, x.target.as_str(), x.alias.as_deref(), x.shown()))
            .collect();
        assert_eq!(
            got,
            [
                (false, "摸鱼读读/夜航西飞", None, "夜航西飞".to_string()),
                (
                    true,
                    "念念不忘/2026-11-02 21:14",
                    None,
                    "2026-11-02 21:14".to_string()
                ),
                (false, "A|B", Some("那篇"), "那篇".to_string()),
                (false, "x", None, "x".to_string()),
            ]
        );
        assert_eq!(&t[w[1].range.clone()], "![[念念不忘/2026-11-02 21:14]]");
        assert_eq!(name_of("见字如面/关于慢慢来"), "关于慢慢来");
        assert_eq!(name_of("摸鱼读读/"), "摸鱼读读/");
        // 涂掉的（代码里的）不算，没关上的到此为止
        let first = t.find("[[").unwrap()..t.find("]]").unwrap() + 2;
        let masked = mask(t, &[first]);
        assert_eq!(wikis(t, &masked).len(), 3);
        assert!(wikis("[[a\nb]] [[c", "[[a\nb]] [[c").is_empty());
    }

    #[test]
    fn bear_marks() {
        let cut = |s: &str| -> String {
            let mut out = String::new();
            let mut last = 0;
            for r in marks(s) {
                out.push_str(&s[last..r.start]);
                last = r.end;
            }
            out + &s[last..]
        };
        assert_eq!(
            cut("有==🟢最亮的一句==和==没颜色=="),
            "有最亮的一句和没颜色"
        );
        assert_eq!(cut("a == b == c，== x=="), "a == b == c，== x==");
        assert_eq!(cut("==🟢=="), "🟢");
        assert_eq!(
            cut("~下划线~和~~删除~~，~/a 和 ~/b"),
            "下划线和~~删除~~，~/a 和 ~/b"
        );
        assert_eq!(
            cut("图标 :pm-star: 和 :pm-: :PM-x:"),
            "图标  和 :pm-: :PM-x:"
        );
        assert_eq!(cut("## 标题<!-- {\"fold\":true} -->"), "## 标题");
        assert_eq!(cut("<!-- 别的注释 -->"), "<!-- 别的注释 -->");
        // 一行一行认，不跨行
        assert_eq!(cut("==a\nb=="), "==a\nb==");
    }

    #[test]
    fn callouts() {
        let (k, r) = callout("> [!NOTE]").unwrap();
        assert_eq!((k, r), (CalloutKind::Note, 2..9));
        assert_eq!(
            callout(">[!caution]- 折起来").unwrap(),
            (CalloutKind::Caution, 1..12)
        );
        assert_eq!(callout("> > [!TIP]").unwrap().0, CalloutKind::Tip);
        assert!(callout("> [!OTHER]").is_none());
        assert!(callout("[!NOTE]").is_none());
        assert!(callout("> 普通引用").is_none());
    }
}
