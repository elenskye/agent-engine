//! 见字如面的写法和 Pomelo 对照（`docs/decisions.md`「Pomelo 的 Markdown 写法」）：标签、柚子链接。
//!
//! 下面的函数照抄自 Pomelo（只读，`b35b3f6` 2026-11-24 的 `src-tauri/src/modules/tags.rs`、`links.rs`），只换了
//! `tags::mask_code` 的路径，排版照本仓库的 rustfmt。比的是 engine-txt 交出的 `meta.tags` 和单元里的柚子链接、嵌入。
//! 生成样本每次都跑；真实文件设了 `ENGINE_TXT_LOCAL` 才跑：
//! `ENGINE_TXT_LOCAL=$PWD/local cargo test --features samples --test pomelo -- --nocapture`

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use engine_txt::{LinkKind, Options, samples};

// ---------- Pomelo `modules/tags.rs` ----------

const TAG_MAX: usize = 50;

fn valid_tag(t: &str) -> bool {
    !t.is_empty() && !t.starts_with('/') && !t.contains("//") && t.chars().count() <= TAG_MAX
}

struct Token {
    #[allow(dead_code)]
    hash: usize,
    #[allow(dead_code)]
    end: usize,
    tag: String,
}

fn mask_code(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let blank = |s: &str, out: &mut String| {
        out.extend(s.chars().map(|c| {
            if c == '\n' {
                "\n".to_string()
            } else {
                " ".repeat(c.len_utf8())
            }
        }))
    };
    let mut fence: Option<String> = None;
    for line in text.split_inclusive('\n') {
        let t = line.trim_start();
        let marker: String = t.chars().take_while(|&c| c == '`' || c == '~').collect();
        if let Some(f) = &fence {
            blank(line, &mut out);
            if t.starts_with(f.as_str())
                && t.trim_end().chars().all(|c| c == f.chars().next().unwrap())
            {
                fence = None;
            }
            continue;
        }
        if marker.len() >= 3 && marker.chars().all(|c| c == marker.chars().next().unwrap()) {
            fence = Some(marker);
            blank(line, &mut out);
            continue;
        }
        // code spans: a run of backticks up to the same run
        let mut rest = line;
        while let Some(i) = rest.find('`') {
            out.push_str(&rest[..i]);
            let run = rest[i..].bytes().take_while(|&b| b == b'`').count();
            let after = &rest[i + run..];
            let close = after.match_indices(&"`".repeat(run)).find(|(j, _)| {
                !after[j + run..].starts_with('`') && (*j == 0 || !after[..*j].ends_with('`'))
            });
            match close {
                Some((j, _)) => {
                    blank(&rest[i..i + run + j + run], &mut out);
                    rest = &after[j + run..];
                }
                None => {
                    out.push_str(&rest[i..i + run]);
                    rest = after;
                }
            }
        }
        out.push_str(rest);
    }
    out
}

fn tokens(text: &str, markdown: bool) -> Vec<Token> {
    let masked;
    let text = if markdown {
        masked = mask_code(text);
        masked.as_str()
    } else {
        text
    };
    let mut out = Vec::new();
    let mut prev: Option<char> = None;
    let mut it = text.char_indices().peekable();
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
            let tag = text[start..end].trim_end_matches('/');
            if valid_tag(tag) {
                out.push(Token {
                    hash: i,
                    end,
                    tag: tag.to_string(),
                });
            }
            prev = text[..end].chars().next_back();
            continue;
        }
        prev = Some(c);
    }
    out
}

fn tag_spans(text: &str, markdown: bool) -> Vec<(usize, usize, String)> {
    tokens(text, markdown)
        .into_iter()
        .map(|t| (t.hash + 1, t.hash + 1 + t.tag.len(), t.tag))
        .collect()
}

fn tags_in(text: &str, markdown: bool) -> Vec<String> {
    let mut seen = HashSet::new();
    tag_spans(text, markdown)
        .into_iter()
        .map(|(_, _, t)| t)
        .filter(|t| seen.insert(t.clone()))
        .collect()
}

// ---------- Pomelo `modules/links.rs` ----------

const KINDS: &[(&str, &str)] = &[
    ("articles", "见字如面"),
    ("notes", "念念不忘"),
    ("books", "摸鱼读读"),
    ("films", "好奇看看"),
    ("games", "玩物有志"),
];

#[allow(clippy::collapsible_if)] // 照抄，不改写法
fn target_of(raw: &str) -> (&'static str, String) {
    let t = raw.trim();
    for (k, l) in KINDS {
        if let Some(rest) = t.strip_prefix(l).and_then(|r| r.strip_prefix('/')) {
            if !rest.trim().is_empty() {
                return (k, rest.trim().to_string());
            }
        }
    }
    ("articles", t.to_string())
}

#[derive(Debug, Clone, PartialEq)]
struct Found {
    embed: bool,
    target: String,
    alias: Option<String>,
    span: (usize, usize),
}

fn found_in(text: &str, markdown: bool) -> Vec<Found> {
    let masked = if markdown {
        mask_code(text)
    } else {
        text.to_string()
    };
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(i) = masked[at..].find("[[").map(|i| at + i) {
        let Some(j) = masked[i + 2..].find("]]").map(|j| i + 2 + j) else {
            break;
        };
        let inner = &text[i + 2..j];
        if !inner.contains('\n') {
            // up to the first `|` not escaped; escapes undone
            let (mut target, mut cut, mut k) = (String::new(), inner.len(), 0);
            let b = inner.as_bytes();
            while k < b.len() {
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
            let alias = (cut < inner.len())
                .then(|| inner[cut + 1..].trim().to_string())
                .filter(|a| !a.is_empty());
            if !target.trim().is_empty() {
                out.push(Found {
                    embed: text[..i].ends_with('!'),
                    target: target.trim().to_string(),
                    alias,
                    span: (i + 2, i + 2 + cut),
                });
            }
        }
        at = j + 2;
    }
    out
}

// ---------- 对照 ----------

/// （嵌入，目标，显示的字）
type Wiki = (bool, String, String);

fn pomelo(text: &str) -> (Vec<String>, Vec<Wiki>) {
    let links = found_in(text, true)
        .into_iter()
        .map(|f| {
            let shown = f.alias.clone().unwrap_or_else(|| target_of(&f.target).1);
            (f.embed, f.target, shown)
        })
        .collect();
    (tags_in(text, true), links)
}

fn ours(text: &str) -> (Vec<String>, Vec<Wiki>) {
    let d = engine_txt::from_bytes(text.as_bytes(), Some("x.md"), &Options::default()).unwrap();
    let links = d
        .units
        .iter()
        .flat_map(|u| &u.links)
        .filter(|l| matches!(l.kind, LinkKind::Wiki | LinkKind::Embed))
        .map(|l| (l.kind == LinkKind::Embed, l.target.clone(), l.text.clone()))
        .collect();
    (d.meta.tags, links)
}

/// 一份文档两边不一样的地方，一处一行。
fn differences(text: &str) -> Vec<String> {
    let (tp, lp) = pomelo(text);
    let (to, lo) = ours(text);
    let mut out = vec![];
    for t in tp.iter().filter(|t| !to.contains(t)) {
        out.push(format!("只有 Pomelo 认的标签 #{t}"));
    }
    for t in to.iter().filter(|t| !tp.contains(t)) {
        out.push(format!("只有 engine-txt 认的标签 #{t}"));
    }
    if out.is_empty() && tp != to {
        out.push(format!("标签的顺序：Pomelo {tp:?}，engine-txt {to:?}"));
    }
    for l in lp.iter().filter(|l| !lo.contains(l)) {
        out.push(format!("只有 Pomelo 认的链接 {l:?}"));
    }
    for l in lo.iter().filter(|l| !lp.contains(l)) {
        out.push(format!("只有 engine-txt 认的链接 {l:?}"));
    }
    out
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            walk(&p, out);
        } else if p.extension().is_some_and(|x| x == "md") {
            out.push(p);
        }
    }
}

#[test]
fn samples_match_pomelo() {
    for s in samples::generate() {
        if !s.name.ends_with(".md") {
            continue;
        }
        let text = String::from_utf8(s.bytes.clone()).unwrap();
        assert_eq!(differences(&text), Vec::<String>::new(), "{}", s.name);
        let (tags, links) = ours(&text);
        if let Some(want) = &s.expect.tags {
            assert_eq!(tags, *want, "{}", s.name);
        }
        if let Some(want) = &s.expect.links {
            let wikis: Vec<_> = want
                .iter()
                .filter(|(k, _, _)| matches!(k, LinkKind::Wiki | LinkKind::Embed))
                .map(|(k, t, x)| (*k == LinkKind::Embed, t.to_string(), x.to_string()))
                .collect();
            assert_eq!(links, wikis, "{}", s.name);
        }
    }
}

/// 认代码的办法不一样时两边会不一样（Pomelo 按行认围栏、反引号；engine-txt 照 CommonMark）。每种写一个最小的例子。
#[test]
fn where_code_is_read_differently() {
    let cases = [
        (
            "缩进四格的代码块",
            "正文\n\n    #include <stdio.h>\n",
            vec!["只有 Pomelo 认的标签 #include"],
        ),
        (
            "front matter 里的注释",
            "---\ntitle: x\n#注释\n---\n\n#正文\n",
            vec!["只有 Pomelo 认的标签 #注释"],
        ),
        (
            "表格里反引号中间有 `|`（GFM 先按 `|` 分格子，反引号就配不上了）",
            "| a |\n| - |\n| `a|b [[x]]` |\n",
            vec!["只有 engine-txt 认的链接 (false, \"x\", \"x\")"],
        ),
    ];
    for (what, text, want) in cases {
        assert_eq!(differences(text), want, "{what}");
    }
}

#[test]
fn real_notes_match_pomelo() {
    let Some(local) = std::env::var_os("ENGINE_TXT_LOCAL").map(PathBuf::from) else {
        eprintln!("没设 ENGINE_TXT_LOCAL，跳过");
        return;
    };
    let mut files = vec![];
    walk(&local.join("md"), &mut files);
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"));
    for f in [
        "README.md",
        "../../ROADMAP.md",
        "../../HANDOFF.md",
        "../../CHANGELOG.md",
    ] {
        files.push(repo.join(f));
    }
    walk(&repo.join("docs"), &mut files);
    files.sort();
    let (mut tags, mut links, mut bad) = (0, 0, vec![]);
    for p in &files {
        let text = std::fs::read_to_string(p).unwrap().replace("\r\n", "\n");
        let (t, l) = ours(&text);
        tags += t.len();
        links += l.len();
        let name = p
            .strip_prefix(&local)
            .or_else(|_| p.strip_prefix(repo))
            .unwrap()
            .display()
            .to_string();
        for d in differences(&text) {
            bad.push((p.starts_with(&local), format!("{name}：{d}")));
        }
    }
    for (_, b) in &bad {
        eprintln!("{b}");
    }
    eprintln!(
        "{} 份文档，engine-txt 认出 {tags} 个标签、{links} 个柚子链接和嵌入；和 Pomelo 不一样的 {} 处",
        files.len(),
        bad.len()
    );
    // 站主的笔记和公开文档一处都不许不一样；本仓库的文档只报出来（会改）
    assert!(bad.iter().all(|(local, _)| !local));
}
