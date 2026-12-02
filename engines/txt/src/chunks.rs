//! 切块（v0.4.0，`docs/design.md` §4.4）：单元按原文顺序拼成不超过 N 字的块，块多大由 App 定（知识库、向量、聊天记录）。
//!
//! - 字数照 [`Unit::chars`]（不算空白）。
//! - 标题开一块（标题在块的开头）；换了一节（Markdown、认出章回的 txt 的标题路径，EPUB 的章或书脊项）也开一块。
//! - 加上下一个单元就超了，这一块收住。一个单元自己就超了：在句末切成几截（每截不超过 N 字，找不到句末就在第 N 字处切），一截一块。
//! - 没有字的单元（EPUB 只有分页点的块）不进字，算进前一块（开头的算进后一块）。
//! - 块的编号 `key`：块里第一个有字的单元的 `key`；切开的单元第 2 截起加 `~2`、`~3`。文件别处改了，块的第一段没改，编号就不变，
//!   App 按它对回同一块。

use std::ops::Range;

use serde::Serialize;

use crate::{Document, Loc, Unit, UnitKind};

/// 一块：几个相邻的单元拼起来，或者一个太长的单元切出的一截。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Chunk {
    /// 第几个到第几个单元（`Document::units` 的下标，左闭右开）。
    pub units: Range<usize>,
    /// 一个单元切成几截时：这一截在那个单元 `text` 里的字节区间；整单元拼的是 `None`。
    pub part: Option<Range<usize>>,
    /// 拼好的字：单元之间空一行。
    pub text: String,
    /// 不算空白的字数（不超过切的时候给的 N）。
    pub chars: usize,
    /// 块开头那一点的位置（第一个单元的起点；切开的单元收窄到这一截的起点）。
    pub start: Loc,
    /// 块结尾那一点的位置（最后一个单元的终点：最后一行、最后一个分页点之后的页码）。
    pub end: Loc,
    /// 稳定编号（见模块说明）。
    pub key: String,
}

impl Chunk {
    /// 给模型和人看的写法，和 [`Loc::label`] 一个样子：「第 120–135 行」「第一章 › 一、背景，第 3–5 段（第 40–52 行）」
    /// 「第二章，第 5–8 段，第 22–23 页」「#12–#20 00:12:03,400 → 00:12:30,100」。
    pub fn label(&self) -> String {
        span_label(&self.start, &self.end)
    }
}

impl Document {
    /// 切块：单元拼成每块不超过 `max_chars` 字（不算空白）的块，块的规矩见 [`crate::Chunk`] 所在的模块说明。
    /// `max_chars` 是 0 时按 1 算。
    pub fn chunks(&self, max_chars: usize) -> Vec<Chunk> {
        chunk(&self.units, max_chars.max(1))
    }
}

/// 换节的标记：不同就开一块。txt、RTF、字幕没有节。
fn scope(loc: &Loc) -> Option<(&[String], u32)> {
    match loc {
        Loc::Section { path, .. } => Some((path.as_slice(), 0)),
        Loc::Epub { chapter, spine, .. } => Some((std::slice::from_ref(chapter), *spine)),
        _ => None,
    }
}

fn same_scope(a: &Loc, b: &Loc) -> bool {
    match (scope(a), scope(b)) {
        (Some((pa, sa)), Some((pb, sb))) => match (a, b) {
            // EPUB：同一章（目录标题）就算一节，跨了书脊项的同一章也连着拼；章名是空的（目录之前）按书脊项分
            (Loc::Epub { .. }, Loc::Epub { .. }) => pa == pb && (!pa[0].is_empty() || sa == sb),
            // Markdown：标题路径一样。标题自己的路径带着它自己，下面的段落也带着
            _ => pa == pb,
        },
        (None, None) => true,
        _ => false,
    }
}

fn start_of(u: &Unit) -> Loc {
    u.locate(0..0)
}

fn end_of(u: &Unit) -> Loc {
    u.locate(u.text.len()..u.text.len())
}

struct Open {
    first: usize,
    /// 第一个有字的单元
    keyed: Option<usize>,
    last: usize,
    chars: usize,
}

fn chunk(units: &[Unit], max: usize) -> Vec<Chunk> {
    let mut out: Vec<Chunk> = Vec::new();
    let mut open: Option<Open> = None;
    let close = |open: &mut Option<Open>, out: &mut Vec<Chunk>| {
        let Some(o) = open.take() else { return };
        let Some(k) = o.keyed else {
            // 只有没字的单元：算进前一块
            if let Some(prev) = out.last_mut() {
                prev.units.end = o.last + 1;
            }
            return;
        };
        let text = units[k..=o.last]
            .iter()
            .filter(|u| u.chars() > 0)
            .map(|u| u.text.trim())
            .collect::<Vec<_>>()
            .join("\n\n");
        out.push(Chunk {
            units: o.first..o.last + 1,
            part: None,
            text,
            chars: o.chars,
            start: start_of(&units[k]),
            end: end_of(&units[o.last]),
            key: units[k].key.clone(),
        });
    };
    for (i, u) in units.iter().enumerate() {
        let n = u.chars();
        if n == 0 {
            match open.as_mut() {
                Some(o) => o.last = i,
                None => match out.last_mut() {
                    Some(prev) if prev.part.is_none() => prev.units.end = i + 1,
                    _ => {
                        open = Some(Open {
                            first: i,
                            keyed: None,
                            last: i,
                            chars: 0,
                        })
                    }
                },
            }
            continue;
        }
        // 前面只有没字的单元（keyed 是空的）：不收，并进这一块
        let breaks = open.as_ref().is_some_and(|o| {
            o.keyed.is_some_and(|k| {
                matches!(u.kind, UnitKind::Heading { .. })
                    || !same_scope(&units[k].loc, &u.loc)
                    || o.chars + n > max
            })
        });
        if breaks {
            close(&mut open, &mut out);
        }
        if n > max {
            // 前面只有没字的单元：并进这个单元的第一截
            let first = open.take().map_or(i, |o| o.first);
            split(units, i, first, max, &mut out);
            continue;
        }
        match open.as_mut() {
            Some(o) => {
                o.keyed.get_or_insert(i);
                o.last = i;
                o.chars += n;
            }
            None => {
                open = Some(Open {
                    first: i,
                    keyed: Some(i),
                    last: i,
                    chars: n,
                })
            }
        }
    }
    close(&mut open, &mut out);
    out
}

/// 一个单元切成几截，每截不超过 `max` 字：在 `max` 字以内找最后一个句末切开，找不到就在第 `max` 字处切。
fn split(units: &[Unit], i: usize, first: usize, max: usize, out: &mut Vec<Chunk>) {
    let u = &units[i];
    let text = u.text.as_str();
    let mut start = 0;
    let mut n = 0;
    while start < text.len() {
        let rest = &text[start..];
        let end = start + cut(rest, max);
        let piece = text[start..end].trim();
        if !piece.is_empty() {
            n += 1;
            out.push(Chunk {
                units: if n == 1 { first..i + 1 } else { i..i + 1 },
                part: Some(start..end),
                text: piece.to_string(),
                chars: piece.chars().filter(|c| !c.is_whitespace()).count(),
                start: u.locate(start..start),
                end: u.locate(end..end),
                key: if n == 1 {
                    u.key.clone()
                } else {
                    format!("{}~{n}", u.key)
                },
            });
        }
        start = end;
    }
}

/// `s` 开头最多 `max` 字（不算空白）的那一截在哪里收住（字节位置）：最后一个句末之后，没有句末就在第 `max` 字之后。
fn cut(s: &str, max: usize) -> usize {
    let mut count = 0;
    let mut limit = s.len();
    for (b, c) in s.char_indices() {
        if !c.is_whitespace() {
            if count == max {
                limit = b;
                break;
            }
            count += 1;
        }
    }
    if limit == s.len() {
        return s.len();
    }
    match crate::text::last_sentence_end(&s[..limit]) {
        // 句末太靠前（不到一半）就不在那里切，免得切出很碎的一截
        Some(e) if e > 0 && s[..e].chars().filter(|c| !c.is_whitespace()).count() * 2 >= max => e,
        _ => limit,
    }
}

/// 起止两点合起来的写法。
fn span_label(a: &Loc, b: &Loc) -> String {
    match (a, b) {
        (Loc::Lines { first, .. }, Loc::Lines { last, .. }) => lines(*first, *last),
        (
            Loc::Section {
                path,
                paragraph: p,
                first,
                ..
            },
            Loc::Section {
                paragraph: q, last, ..
            },
        ) => {
            let head = if path.is_empty() {
                "（第一个标题之前）".to_string()
            } else {
                path.join(" › ")
            };
            let (p, q) = ((*p).max(1), *q);
            if q == 0 {
                format!("{head}（标题，{}）", lines(*first, *last))
            } else {
                format!("{head}，{}（{}）", paragraphs(p, q), lines(*first, *last))
            }
        }
        (
            Loc::Epub {
                file,
                chapter,
                paragraph: p,
                page: pa,
                ..
            },
            Loc::Epub {
                paragraph: q,
                page: pb,
                ..
            },
        ) => {
            let head = if chapter.is_empty() {
                file.rsplit('/').next().unwrap_or(file)
            } else {
                chapter
            };
            let mut s = head.to_string();
            if *q > 0 {
                s.push_str(&format!("，{}", paragraphs((*p).max(1), *q)));
            }
            match (pa, pb) {
                (Some(x), Some(y)) if x != y => s.push_str(&format!("，第 {x}–{y} 页")),
                (Some(x), _) | (None, Some(x)) => s.push_str(&format!("，第 {x} 页")),
                _ => {}
            }
            s
        }
        (
            Loc::Cue {
                index: i, start_ms, ..
            },
            Loc::Cue {
                index: j, end_ms, ..
            },
        ) => {
            let n = if i == j {
                format!("#{i}")
            } else {
                format!("#{i}–#{j}")
            };
            format!(
                "{n} {} → {}",
                crate::timestamp(*start_ms),
                crate::timestamp(*end_ms)
            )
        }
        _ => a.label(),
    }
}

fn lines(first: u32, last: u32) -> String {
    if first == last {
        format!("第 {first} 行")
    } else {
        format!("第 {first}–{last} 行")
    }
}

fn paragraphs(p: u32, q: u32) -> String {
    if p == q {
        format!("第 {p} 段")
    } else {
        format!("第 {p}–{q} 段")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Format, Meta};

    fn doc(units: Vec<Unit>) -> Document {
        let keys = engine_core::stable_id::assign(units.iter().map(|u| u.text.as_str()));
        Document {
            format: Format::Text,
            meta: Meta::default(),
            outline: vec![],
            units: units
                .into_iter()
                .zip(keys)
                .map(|(mut u, k)| {
                    u.key = k;
                    u
                })
                .collect(),
        }
    }

    fn para(line: u32, text: &str) -> Unit {
        Unit::new(
            Loc::Lines {
                first: line,
                last: line,
            },
            UnitKind::Paragraph,
            text,
        )
    }

    fn md(path: &[&str], paragraph: u32, line: u32, kind: UnitKind, text: &str) -> Unit {
        Unit::new(
            Loc::Section {
                path: path.iter().map(|s| s.to_string()).collect(),
                paragraph,
                first: line,
                last: line,
            },
            kind,
            text,
        )
    }

    #[test]
    fn short_units_are_joined_up_to_the_limit() {
        let d = doc(vec![
            para(1, "一二三四五"),
            para(3, "六七八九十"),
            para(5, "甲乙丙丁戊"),
        ]);
        let c = d.chunks(10);
        assert_eq!(c.len(), 2);
        assert_eq!(c[0].text, "一二三四五\n\n六七八九十");
        assert_eq!((c[0].units.clone(), c[0].chars), (0..2, 10));
        assert_eq!(c[0].label(), "第 1–3 行");
        assert_eq!(c[0].key, d.units[0].key);
        assert_eq!(c[1].label(), "第 5 行");
        assert!(c.iter().all(|c| c.chars <= 10));
    }

    #[test]
    fn headings_and_sections_start_a_chunk() {
        let h = UnitKind::Heading { level: 1 };
        let p = UnitKind::Paragraph;
        let d = doc(vec![
            md(&[], 1, 1, p, "前言。"),
            md(&["一"], 0, 3, h, "一"),
            md(&["一"], 1, 5, p, "第一段。"),
            md(&["一"], 2, 7, p, "第二段。"),
            md(&["一", "甲"], 0, 9, UnitKind::Heading { level: 2 }, "甲"),
            md(&["一", "甲"], 1, 11, p, "甲的段落。"),
        ]);
        let c = d.chunks(100);
        let texts: Vec<&str> = c.iter().map(|c| c.text.as_str()).collect();
        assert_eq!(
            texts,
            ["前言。", "一\n\n第一段。\n\n第二段。", "甲\n\n甲的段落。"]
        );
        assert_eq!(c[0].label(), "（第一个标题之前），第 1 段（第 1 行）");
        assert_eq!(c[1].label(), "一，第 1–2 段（第 3–7 行）");
        assert_eq!(c[2].label(), "一 › 甲，第 1 段（第 9–11 行）");
    }

    #[test]
    fn a_long_unit_is_cut_at_sentence_ends() {
        let long = "这是第一句话。这是第二句话。这是第三句话。这是第四句话。";
        let d = doc(vec![para(1, "开头"), para(3, long), para(5, "结尾")]);
        let c = d.chunks(14);
        let texts: Vec<&str> = c.iter().map(|c| c.text.as_str()).collect();
        assert_eq!(
            texts,
            [
                "开头",
                "这是第一句话。这是第二句话。",
                "这是第三句话。这是第四句话。",
                "结尾"
            ]
        );
        let k = &d.units[1].key;
        assert_eq!(c[1].key, *k);
        assert_eq!(c[2].key, format!("{k}~2"));
        assert_eq!(c[1].part, Some(0..42));
        assert!(c.iter().all(|c| c.chars <= 14));
        // 没有句末：在第 N 字处切
        let d = doc(vec![para(1, "一二三四五六七八九十甲乙")]);
        let c = d.chunks(5);
        assert_eq!(
            c.iter().map(|c| c.text.as_str()).collect::<Vec<_>>(),
            ["一二三四五", "六七八九十", "甲乙"]
        );
    }

    #[test]
    fn every_char_is_in_exactly_one_chunk() {
        let d = doc(vec![
            para(1, "A short line."),
            para(2, &"Sentence one. ".repeat(40)),
            para(3, ""),
            para(4, "Last."),
        ]);
        for max in [1, 7, 30, 200, 10_000] {
            let c = d.chunks(max);
            let got: String = c
                .iter()
                .flat_map(|c| c.text.chars())
                .filter(|c| !c.is_whitespace())
                .collect();
            let want: String = d
                .units
                .iter()
                .flat_map(|u| u.text.chars())
                .filter(|c| !c.is_whitespace())
                .collect();
            assert_eq!(got, want, "max {max}");
            assert!(c.iter().all(|c| c.chars <= max), "max {max}");
            // 单元的区间按顺序、没有空当、盖住全部
            let mut at = 0;
            for x in &c {
                assert!(x.units.start <= at, "max {max}：区间有空当");
                at = at.max(x.units.end);
            }
            assert_eq!(at, d.units.len());
        }
    }

    #[test]
    fn keys_stay_when_other_units_change() {
        let a = doc(vec![
            para(1, "第一段的字。"),
            para(2, "第二段的字。"),
            para(3, "第三段的字。"),
        ]);
        let b = doc(vec![
            para(1, "改过的第一段。"),
            para(2, "第二段的字。"),
            para(3, "第三段的字。"),
        ]);
        let (ka, kb): (Vec<String>, Vec<String>) = (
            a.chunks(10).into_iter().map(|c| c.key).collect(),
            b.chunks(10).into_iter().map(|c| c.key).collect(),
        );
        assert_ne!(ka[0], kb[0]);
        assert_eq!(ka[1..], kb[1..]);
    }

    #[test]
    fn cues_and_epub_spans() {
        let cue = |i: u32, s: u64, e: u64, t: &str| {
            Unit::new(
                Loc::Cue {
                    index: i,
                    start_ms: s,
                    end_ms: e,
                },
                UnitKind::Cue,
                t,
            )
        };
        let d = doc(vec![
            cue(1, 1_000, 2_000, "你好"),
            cue(2, 2_500, 4_000, "再见"),
        ]);
        assert_eq!(
            d.chunks(100)[0].label(),
            "#1–#2 00:00:01,000 → 00:00:04,000"
        );
        let ep = |p: u32, page: &str, t: &str| {
            let mut u = Unit::new(
                Loc::Epub {
                    spine: 3,
                    file: "OEBPS/c2.xhtml".into(),
                    chapter: "第二章".into(),
                    paragraph: p,
                    page: Some(page.into()),
                },
                UnitKind::Paragraph,
                t,
            );
            if p == 2 {
                u.breaks.push(crate::PageBreak {
                    at: 3,
                    page: "23".into(),
                });
            }
            u
        };
        let d = doc(vec![ep(1, "22", "第一段"), ep(2, "22", "第二段")]);
        assert_eq!(d.chunks(100)[0].label(), "第二章，第 1–2 段，第 22–23 页");
    }
}
