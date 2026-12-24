//! 位置：原文件里的物理位置（行号、标题路径 + 段、书脊项 + 段、字幕第几条），从 1 起。
//!
//! 读、目录、find 共用；`label` 是给模型和人看的写法（`docs/design.md` §4.1）。

use std::ops::Range;

use serde::Serialize;

/// 一个单元（或命中处）在原文件里的位置。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[non_exhaustive]
pub enum Loc {
    /// txt、RTF：起止行（RTF 指 `textutil` 转出来的文字的行）。
    Lines { first: u32, last: u32 },
    /// Markdown：标题路径 + 本节第几段（标题本身是 0）+ 起止行。
    Section {
        path: Vec<String>,
        paragraph: u32,
        first: u32,
        last: u32,
    },
    /// EPUB：书脊第几项和文件名、所在章（目录标题）、章里第几段、页码表的页码。
    Epub {
        spine: u32,
        file: String,
        chapter: String,
        paragraph: u32,
        page: Option<String>,
    },
    /// 字幕：第几条 + 起止时间（毫秒）。
    Cue {
        index: u32,
        start_ms: u64,
        end_ms: u64,
    },
}

impl Loc {
    /// 给模型和人看的写法：「第 120 行」「第一章 › 一、背景，第 3 段（第 40 行）」
    /// 「第二章，第 14 段，第 110 页」「#12 00:12:03,400 → 00:12:06,100」。
    pub fn label(&self) -> String {
        match self {
            Loc::Lines { first, last } => lines(*first, *last),
            Loc::Section {
                path,
                paragraph,
                first,
                last,
            } => {
                let head = if path.is_empty() {
                    "（第一个标题之前）".to_string()
                } else {
                    path.join(" › ")
                };
                if *paragraph == 0 {
                    format!("{head}（标题，{}）", lines(*first, *last))
                } else {
                    format!("{head}，第 {paragraph} 段（{}）", lines(*first, *last))
                }
            }
            Loc::Epub {
                file,
                chapter,
                paragraph,
                page,
                ..
            } => {
                // 目录之前、没有目录的书：用文件名
                let head = if chapter.is_empty() {
                    file.rsplit('/').next().unwrap_or(file)
                } else {
                    chapter
                };
                let mut s = if *paragraph == 0 {
                    head.to_string()
                } else {
                    format!("{head}，第 {paragraph} 段")
                };
                if let Some(p) = page {
                    s.push_str(&format!("，第 {p} 页"));
                }
                s
            }
            Loc::Cue {
                index,
                start_ms,
                end_ms,
            } => format!("#{index} {} → {}", timestamp(*start_ms), timestamp(*end_ms)),
        }
    }
}

/// 「第 N 行」「第 N–M 行」。
pub(crate) fn lines(first: u32, last: u32) -> String {
    if first == last {
        format!("第 {first} 行")
    } else {
        format!("第 {first}–{last} 行")
    }
}

/// 毫秒写成 srt 的样子：`00:12:03,400`。
pub fn timestamp(ms: u64) -> String {
    let (h, rest) = (ms / 3_600_000, ms % 3_600_000);
    let (m, rest) = (rest / 60_000, rest % 60_000);
    let (s, milli) = (rest / 1000, rest % 1000);
    format!("{h:02}:{m:02}:{s:02},{milli:03}")
}

/// 把单元的位置收窄到单元文字里的一个字节区间（find 命中后用）。
///
/// 行号按区间前面的换行数推；EPUB 的页码取区间起点之前最近的分页点。区间越界或不在字边上时先收回到合法的位置。
pub(crate) fn narrow(
    loc: &Loc,
    text: &str,
    breaks: &[crate::PageBreak],
    range: Range<usize>,
) -> Loc {
    let start = floor_boundary(text, range.start.min(text.len()));
    let end = floor_boundary(text, range.end.min(text.len())).max(start);
    // 区间的最后一个字所在的行：区间以换行结尾时不算下一行。
    let last_byte = if end > start {
        floor_boundary(text, end - 1)
    } else {
        start
    };
    let before_start = newlines(&text[..start]);
    let before_end = newlines(&text[..last_byte]);
    match loc {
        Loc::Lines { first, .. } => Loc::Lines {
            first: first + before_start,
            last: first + before_end,
        },
        Loc::Section {
            path,
            paragraph,
            first,
            ..
        } => Loc::Section {
            path: path.clone(),
            paragraph: *paragraph,
            first: first + before_start,
            last: first + before_end,
        },
        Loc::Epub {
            spine,
            file,
            chapter,
            paragraph,
            page,
        } => {
            let at = breaks
                .iter()
                .rev()
                .find(|b| b.at <= start)
                .map(|b| b.page.clone());
            Loc::Epub {
                spine: *spine,
                file: file.clone(),
                chapter: chapter.clone(),
                paragraph: *paragraph,
                page: at.or_else(|| page.clone()),
            }
        }
        Loc::Cue { .. } => loc.clone(),
    }
}

fn newlines(s: &str) -> u32 {
    s.bytes().filter(|b| *b == b'\n').count() as u32
}

fn floor_boundary(s: &str, mut i: usize) -> usize {
    while i > 0 && !s.is_char_boundary(i) {
        i -= 1;
    }
    i
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::PageBreak;

    #[test]
    fn labels() {
        assert_eq!(
            Loc::Lines {
                first: 120,
                last: 120
            }
            .label(),
            "第 120 行"
        );
        assert_eq!(
            Loc::Lines {
                first: 120,
                last: 135
            }
            .label(),
            "第 120–135 行"
        );
        let sec = Loc::Section {
            path: vec!["第一章".into(), "一、背景".into()],
            paragraph: 3,
            first: 40,
            last: 42,
        };
        assert_eq!(sec.label(), "第一章 › 一、背景，第 3 段（第 40–42 行）");
        let head = Loc::Section {
            path: vec!["第一章".into()],
            paragraph: 0,
            first: 1,
            last: 1,
        };
        assert_eq!(head.label(), "第一章（标题，第 1 行）");
        let epub = Loc::Epub {
            spine: 3,
            file: "ch2.xhtml".into(),
            chapter: "第二章".into(),
            paragraph: 14,
            page: Some("110".into()),
        };
        assert_eq!(epub.label(), "第二章，第 14 段，第 110 页");
        let before_toc = Loc::Epub {
            spine: 1,
            file: "OEBPS/text/cover.xhtml".into(),
            chapter: String::new(),
            paragraph: 2,
            page: None,
        };
        assert_eq!(before_toc.label(), "cover.xhtml，第 2 段");
        let heading = Loc::Epub {
            spine: 2,
            file: "c1.xhtml".into(),
            chapter: "第一章".into(),
            paragraph: 0,
            page: Some("iv".into()),
        };
        assert_eq!(heading.label(), "第一章，第 iv 页");
        let cue = Loc::Cue {
            index: 12,
            start_ms: 723_400,
            end_ms: 726_100,
        };
        assert_eq!(cue.label(), "#12 00:12:03,400 → 00:12:06,100");
    }

    #[test]
    fn serializes_with_kind_tag() {
        let v = serde_json::to_value(Loc::Lines { first: 1, last: 2 }).unwrap();
        assert_eq!(
            v,
            serde_json::json!({ "kind": "lines", "first": 1, "last": 2 })
        );
    }

    #[test]
    fn narrow_counts_lines_before_the_range() {
        let text = "第一行\n第二行有字\n第三行";
        let loc = Loc::Lines {
            first: 10,
            last: 12,
        };
        let at = text.find("有字").unwrap();
        assert_eq!(
            narrow(&loc, text, &[], at..at + "有字".len()),
            Loc::Lines {
                first: 11,
                last: 11
            }
        );
        // 区间跨两行。
        let from = text.find("二行").unwrap();
        let to = text.find("三").unwrap() + "三".len();
        assert_eq!(
            narrow(&loc, text, &[], from..to),
            Loc::Lines {
                first: 11,
                last: 12
            }
        );
        // 以换行结尾不算下一行。
        let nl = text.find('\n').unwrap();
        assert_eq!(
            narrow(&loc, text, &[], 0..nl + 1),
            Loc::Lines {
                first: 10,
                last: 10
            }
        );
        // 越界、不在字边上。
        assert_eq!(
            narrow(&loc, text, &[], 1..10_000),
            Loc::Lines {
                first: 10,
                last: 12
            }
        );
    }

    #[test]
    fn narrow_epub_takes_the_last_page_break() {
        let text = "前面一段话。后面一段话。";
        let mid = text.find("后面").unwrap();
        let breaks = vec![PageBreak {
            at: mid,
            page: "111".into(),
        }];
        let loc = Loc::Epub {
            spine: 2,
            file: "a.xhtml".into(),
            chapter: "一".into(),
            paragraph: 5,
            page: Some("110".into()),
        };
        let Loc::Epub { page, .. } = narrow(&loc, text, &breaks, 0..3) else {
            unreachable!()
        };
        assert_eq!(page.as_deref(), Some("110"));
        let Loc::Epub { page, .. } = narrow(&loc, text, &breaks, mid..mid + 3) else {
            unreachable!()
        };
        assert_eq!(page.as_deref(), Some("111"));
    }
}
