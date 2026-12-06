//! EPUB 读的测试共用的（`tests/epub.rs`、`tests/real_files.rs`）。
#![allow(dead_code)]

use engine_txt::testing::{DocumentExt, Excerpt, Span};
use engine_txt::{Document, Loc};

pub fn plain(s: &str) -> String {
    s.chars().filter(|c| !c.is_whitespace()).collect()
}

/// 引擎写的位置标记：「〔第 3 段，第 2 字起，第 110 页〕」「〔第 110 页〕」（「第」后面有空格，原文里的〔第一编导读〕不算）
fn is_marker(l: &str) -> bool {
    let Some(inner) = l.strip_prefix('〔').and_then(|x| x.strip_suffix('〕')) else {
        return false;
    };
    inner.split('，').all(|p| {
        p.strip_prefix("第 ").is_some_and(|x| {
            x.strip_suffix(" 段")
                .or_else(|| x.strip_suffix(" 字起"))
                .or_else(|| x.strip_suffix(" 页"))
                .is_some_and(|v| !v.is_empty() && !v.contains(' '))
        })
    })
}

fn is_page_marker(l: &str) -> bool {
    is_marker(l) && !l.contains('，') && l.ends_with(" 页〕")
}

/// 读出来的字：去掉引擎写的位置标记、章的路径那一行（前后都是空行）、标题前的 `#`、段内的「〔第 111 页〕」和空白
pub fn body(e: &Excerpt) -> String {
    let lines: Vec<&str> = e.text.split('\n').collect();
    let mut out = String::new();
    for (k, l) in lines.iter().enumerate() {
        let prev = if k == 0 { "" } else { lines[k - 1] };
        let next = lines.get(k + 1).copied().unwrap_or("");
        if is_marker(l) {
            continue;
        }
        if l.starts_with('〔') && l.ends_with('〕') && prev.is_empty() && next.is_empty() {
            continue; // 章的路径
        }
        let mut rest: &str = l;
        if l.starts_with('#') && (prev.is_empty() || is_page_marker(prev)) {
            rest = l.trim_start_matches('#');
        }
        while let Some(p) = rest.find("〔第 ") {
            let tail = &rest[p..];
            match tail.find(" 页〕") {
                Some(q) if !tail[..q].contains('〕') => {
                    out.push_str(&rest[..p]);
                    rest = &tail[q + " 页〕".len()..];
                }
                _ => {
                    out.push_str(&rest[..p + "〔第 ".len()]);
                    rest = &tail["〔第 ".len()..];
                }
            }
        }
        out.push_str(rest);
    }
    plain(&out)
}

/// 顺着 next 读到底，交回读到的字和读了几次
pub fn read_all(d: &Document, span: Option<Span>, max: usize) -> (String, usize) {
    let mut got = String::new();
    let mut span = span;
    for round in 1.. {
        let e = d
            .read(span.as_ref(), max)
            .unwrap_or_else(|err| panic!("{span:?}：{err}"));
        got.push_str(&body(&e));
        match e.next {
            Some(n) => {
                assert_ne!(Some(&n), span.as_ref(), "原地打转");
                // next 要能原样当参数传回来
                let v = serde_json::to_value(&n).unwrap();
                assert!(v.get("from").is_some(), "{v}");
                span = Some(n);
            }
            None => return (got, round),
        }
        assert!(round < 100_000, "读不完");
    }
    unreachable!()
}

/// 书里的分页点：（单元，字节位置，页码）
pub fn marks(d: &Document) -> Vec<(usize, usize, String)> {
    d.units
        .iter()
        .enumerate()
        .flat_map(|(i, u)| u.breaks.iter().map(move |b| (i, b.at, b.page.clone())))
        .collect()
}

/// 不经引擎自己算：第 first 页的分页点到 last 页后面的下一个分页点（没有就到那一份正文的末尾）之间的字
pub fn page_text(d: &Document, first: &str, last: &str) -> String {
    let m = marks(d);
    let a = m.iter().position(|x| x.2 == first).unwrap();
    let b = a + m[a..].iter().position(|x| x.2 == last).unwrap();
    let (ua, aa) = (m[a].0, m[a].1);
    let (ub, bb) = match m.get(b + 1) {
        Some(x) => (x.0, x.1),
        None => {
            let spine = spine(&d.units[m[b].0].loc);
            let end = (m[b].0..d.units.len())
                .find(|&i| self::spine(&d.units[i].loc) != spine)
                .unwrap_or(d.units.len());
            (end, 0)
        }
    };
    let mut s = String::new();
    for i in ua..d.units.len().min(ub + 1) {
        let t = &d.units[i].text;
        let from = if i == ua { aa } else { 0 };
        let to = if i == ub { bb } else { t.len() };
        if from < to {
            s.push_str(&t[from..to]);
        }
    }
    plain(&s)
}

fn spine(loc: &Loc) -> u32 {
    match loc {
        Loc::Epub { spine, .. } => *spine,
        _ => 0,
    }
}
