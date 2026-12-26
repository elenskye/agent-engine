//! Obsidian 的写法（`docs/design.md` §3.8）：`%%注释%%`、块编号 `^id`、嵌入的尺寸。提示框的种类在 `pomelo.rs` 的
//! `callout`（种类名在 `CalloutKind::parse`），高亮、标签、嵌入和 Pomelo 是同一套。
//!
//! 哪里是代码、公式由调用方用 pulldown-cmark 定，这里只拿到它们已经涂掉的文字（`masked`）。

use std::ops::Range;

/// 是不是嵌入的尺寸（`![[图.png|300]]`、`|300x200`）：是的话不是显示的字。
pub(crate) fn is_size(alias: &str) -> bool {
    let digits = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
    match alias.split_once(['x', 'X']) {
        Some((w, h)) => digits(w) && digits(h),
        None => digits(alias),
    }
}

/// 前面有奇数个反斜杠的是转义。
fn escaped(s: &str, at: usize) -> bool {
    s[..at].bytes().rev().take_while(|&b| b == b'\\').count() % 2 == 1
}

/// `at` 前面在这一行里是不是只有引用、列表的记号和空白。
fn opens_line(s: &str, at: usize) -> bool {
    let line = s[..at].rfind('\n').map_or(0, |i| i + 1);
    let mut rest = s[line..at].trim_start();
    while !rest.is_empty() {
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        let cut = if rest.starts_with('>') {
            1
        } else if rest.starts_with("- ") || rest.starts_with("* ") || rest.starts_with("+ ") {
            2
        } else if digits > 0
            && (rest[digits..].starts_with(". ") || rest[digits..].starts_with(") "))
        {
            digits + 2
        } else {
            return false;
        };
        rest = rest[cut..].trim_start();
    }
    true
}

/// 注释 `%%…%%`（含两头的记号）。两个 `%%` 依次配对；同一行里的算行内注释，跨行的要开头那个 `%%` 在行首
/// （引用、列表记号之后也算）。配不上对、或者从行中间开到别的行的不算，原样当正文。
pub(crate) fn comments(masked: &str) -> Vec<Range<usize>> {
    let next = |from: usize| -> Option<usize> {
        let mut i = from;
        while let Some(a) = masked[i..].find("%%").map(|p| i + p) {
            if !escaped(masked, a) {
                return Some(a);
            }
            i = a + 1;
        }
        None
    };
    let mut out = vec![];
    let mut i = 0;
    while let Some(a) = next(i) {
        let Some(b) = next(a + 2) else { break };
        if !masked[a..b].contains('\n') || opens_line(masked, a) {
            out.push(a..b + 2);
        }
        i = b + 2;
    }
    out
}

/// 注释两头的记号。
pub(crate) fn markers(comments: &[Range<usize>]) -> impl Iterator<Item = Range<usize>> {
    comments
        .iter()
        .flat_map(|c| [c.start..c.start + 2, c.end - 2..c.end])
}

/// 块编号：一行末尾的 `^字母数字和短横`，前面是空白或行首。交回 `^` 在单元文字里的位置和带 `^` 的编号。
/// `every_line`（列表项）每一行都看，别的只看最后一行。
pub(crate) fn block_ids(masked: &str, every_line: bool) -> Vec<(usize, &str)> {
    let mut out = vec![];
    let mut base = 0;
    let lines: Vec<&str> = masked.split_inclusive('\n').collect();
    for (n, line) in lines.iter().enumerate() {
        if every_line || n + 1 == lines.len() {
            let l = line.trim_end();
            if let Some(at) = l.rfind('^') {
                let id = &l[at + 1..];
                let before = &l[..at];
                if !id.is_empty()
                    && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
                    && before.chars().next_back().is_none_or(char::is_whitespace)
                {
                    out.push((base + at, &l[at..]));
                }
            }
        }
        base += line.len();
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes() {
        assert!(is_size("300") && is_size("300x200") && is_size("10X2"));
        for s in ["", "x", "300x", "图", "3 00", "2026-11-02", "300px"] {
            assert!(!is_size(s), "{s}");
        }
    }

    #[test]
    fn comment_pairs() {
        let found = |s: &str| -> Vec<String> {
            comments(s).into_iter().map(|r| s[r].to_string()).collect()
        };
        assert_eq!(found("a %%b%% c %%d%%"), ["%%b%%", "%%d%%"]);
        assert_eq!(found("%%\n多行\n\n两段\n%%\n"), ["%%\n多行\n\n两段\n%%"]);
        assert_eq!(found("> - %% 开头\n结束 %%"), ["%% 开头\n结束 %%"]);
        // 配不上对的、行中间开到别的行的、转义的
        assert!(found("只有一个 %% 记号").is_empty());
        assert!(found("占 50%%\n又 60%%").is_empty());
        assert_eq!(found("占 50%%\n又 60%%，%%注%%"), ["%%注%%"]);
        assert!(found("\\%%不是\\%%").is_empty());
    }

    #[test]
    fn block_id_at_line_ends() {
        assert_eq!(block_ids("一段话 ^abc-1", false), [(10, "^abc-1")]);
        assert_eq!(block_ids("^table", false), [(0, "^table")]);
        assert_eq!(block_ids("- a ^x1\n- b ^y2  ", true).len(), 2);
        assert_eq!(block_ids("甲 ^a\n乙", false), []);
        for s in ["x^2", "脚注[^1]", "^ 空", "尾 ^a_b", "尾 ^中"] {
            assert!(block_ids(s, false).is_empty(), "{s}");
        }
    }
}
