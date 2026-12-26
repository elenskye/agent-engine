//! 读一段：按范围（行、节、字幕条、时间、纸书页码）挑单元，拼成给模型的文字，太长就截在单元边上，交回接着读的范围。
//!
//! `txt_read` 就是这一层加参数校验；`txt_find` 的范围也用 `Document::select`。EPUB 的读法在 `read_epub.rs`。

use std::ops::Range;

use serde::ser::{Serialize, SerializeMap, Serializer};

use crate::error::clip;
use crate::{Document, Error, Loc, Unit, UnitKind, timestamp};

/// 一次默认读多少字。
pub const READ_CHARS: usize = 20_000;

/// 读的范围，对应 `txt_read` 的四种范围参数。
#[derive(Debug, Clone, PartialEq, Eq)]
#[non_exhaustive]
pub enum Span {
    /// 起止行（含），从 1 起。txt、RTF、Markdown。
    Lines { first: u32, last: u32 },
    /// 一节（含下面的小节）：标题路径（「第一章 › 一、背景」，也认 `>`、`/`，可以只写后几级）或目录序号（「2.1」）。Markdown。
    Section(String),
    /// 第几条到第几条（含）。字幕。
    Cues { first: u32, last: u32 },
    /// 时间段（毫秒）：和它有重叠的字幕都算。字幕。
    Time { start_ms: u64, end_ms: u64 },
    /// 从第 `line` 行的第 `column` 个字（从 1 起）读到第 `last` 行。一行太长、上次读到它中间时，`next` 交这个。
    Column { line: u32, column: u32, last: u32 },
    /// 纸书页码（含），按页码表的顺序：`first` 到 `last`，`last` 是 `None` 就读到最后。EPUB。
    Pages { first: String, last: Option<String> },
    /// EPUB 接着读：从书脊第 `spine` 项的第 `block` 块（都从 1 起，没有字的块也算）的第 `column` 个字（从 1 起）读起，
    /// 读到 `within`（一节或几页）的末尾，`None` 读到书末。上次没读完时 `next` 交这个。
    Resume {
        spine: u32,
        block: u32,
        column: u32,
        within: Option<Box<Span>>,
    },
}

impl Span {
    /// `"10-200"`、`"10"`、`"10-"`（读到最后）。
    pub fn lines(s: &str) -> Result<Span, Error> {
        let (first, last) = numbers(s, "行号")?;
        Ok(Span::Lines { first, last })
    }

    /// 标题路径或目录序号。
    pub fn section(s: &str) -> Span {
        Span::Section(s.trim().to_string())
    }

    /// `"1-50"`、`"12"`、`"12-"`。
    pub fn cues(s: &str) -> Result<Span, Error> {
        let (first, last) = numbers(s, "字幕序号")?;
        Ok(Span::Cues { first, last })
    }

    /// `"00:10:00-00:20:00"`、`"10:00-20:00"`、`"00:10:00,500-00:11:00"`。
    pub fn time(s: &str) -> Result<Span, Error> {
        let bad = || {
            Error::BadRange(format!(
                "时间「{}」看不懂，写成 00:10:00-00:20:00",
                s.trim()
            ))
        };
        let (a, b) = s.split_once(['-', '–', '~']).ok_or_else(bad)?;
        let parse = |t: &str| crate::subtitles::time(t.trim().trim_start_matches('>').trim());
        let (start_ms, end_ms) = (parse(a).ok_or_else(bad)?, parse(b).ok_or_else(bad)?);
        if end_ms <= start_ms {
            return Err(bad());
        }
        Ok(Span::Time { start_ms, end_ms })
    }

    /// `"110-115"`、`"iv-x"`、`"110"`、`"110-"`（读到最后）。页码照页码表里的写法，不分大小写。
    pub fn pages(s: &str) -> Result<Span, Error> {
        let bad = || {
            Error::BadRange(format!(
                "页码「{}」看不懂，写成 110-115 或 iv-x",
                clip(s.trim(), 20)
            ))
        };
        let s = s.trim();
        let (a, b) = match s.split_once(['-', '–', '—', '~', '～']) {
            Some((a, b)) => (a.trim(), Some(b.trim())),
            None => (s, None),
        };
        if a.is_empty() || a.chars().count() > 16 || b.is_some_and(|b| b.chars().count() > 16) {
            return Err(bad());
        }
        let last = match b {
            None => Some(a.to_string()),
            Some("") => None,
            Some(b) => Some(b.to_string()),
        };
        Ok(Span::Pages {
            first: a.to_string(),
            last,
        })
    }

    /// EPUB 接着读的地方 `"3:12"`（书脊第 3 项的第 12 块），读到 `within` 的末尾（`txt_read` 的 `from` 参数，和 `section` 或 `pages` 一起用）。
    pub fn resume(at: &str, within: Option<Span>) -> Result<Span, Error> {
        let bad = || {
            Error::BadRange(format!(
                "接着读的地方「{}」看不懂，照上次结果里 next 的参数原样传",
                clip(at.trim(), 20)
            ))
        };
        let (a, b) = at.trim().split_once(':').ok_or_else(bad)?;
        let spine: u32 = a.trim().parse().map_err(|_| bad())?;
        let block: u32 = b.trim().parse().map_err(|_| bad())?;
        if spine == 0 || block == 0 || matches!(within, Some(Span::Resume { .. })) {
            return Err(bad());
        }
        Ok(Span::Resume {
            spine,
            block,
            column: 1,
            within: within.map(Box::new),
        })
    }

    /// 加 `column`（`txt_read` 的 `column` 参数）：按行读时从第一行的第几个字起，EPUB 接着读时从那一块的第几个字起。
    /// `column` 是 1 或别的范围时原样交回。
    pub fn at_column(self, column: u32) -> Span {
        match self {
            Span::Lines { first, last } if column > 1 => Span::Column {
                line: first,
                column,
                last,
            },
            Span::Resume {
                spine,
                block,
                within,
                ..
            } => Span::Resume {
                spine,
                block,
                column: column.max(1),
                within,
            },
            other => other,
        }
    }
}

/// 序列化成 `txt_read` 的参数，直接当 `next` 用：`{"lines": "201-500"}`、`{"lines": "1-1", "column": 2001}`、
/// `{"section": "…"}`、`{"cues": "51-80"}`、`{"time": "00:20:00,000-00:30:00,000"}`、
/// EPUB 的 `{"pages": "110-115", "from": "3:12"}`、`{"from": "3:12", "column": 2001}`。
impl Serialize for Span {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        let mut m = s.serialize_map(None)?;
        self.entries(&mut m)?;
        m.end()
    }
}

impl Span {
    fn entries<M: SerializeMap>(&self, m: &mut M) -> Result<(), M::Error> {
        match self {
            Span::Lines { first, last } => {
                m.serialize_entry("lines", &range_text(*first, *last))?
            }
            Span::Section(t) => m.serialize_entry("section", t)?,
            Span::Cues { first, last } => m.serialize_entry("cues", &range_text(*first, *last))?,
            Span::Time { start_ms, end_ms } => m.serialize_entry(
                "time",
                &format!("{}-{}", timestamp(*start_ms), timestamp(*end_ms)),
            )?,
            Span::Column { line, column, last } => {
                m.serialize_entry("lines", &range_text(*line, *last))?;
                m.serialize_entry("column", column)?;
            }
            Span::Pages { first, last } => m.serialize_entry(
                "pages",
                &match last {
                    Some(l) if l == first => first.clone(),
                    Some(l) => format!("{first}-{l}"),
                    None => format!("{first}-"),
                },
            )?,
            Span::Resume {
                spine,
                block,
                column,
                within,
            } => {
                if let Some(w) = within {
                    w.entries(m)?;
                }
                m.serialize_entry("from", &format!("{spine}:{block}"))?;
                if *column > 1 {
                    m.serialize_entry("column", column)?;
                }
            }
        }
        Ok(())
    }
}

fn range_text(first: u32, last: u32) -> String {
    if first == last {
        first.to_string()
    } else {
        format!("{first}-{last}")
    }
}

fn numbers(s: &str, what: &str) -> Result<(u32, u32), Error> {
    let bad = || Error::BadRange(format!("{what}「{}」看不懂，写成 10-200", s.trim()));
    let s = s.trim();
    let (a, b) = match s.split_once(['-', '–', '~', ':']) {
        Some((a, b)) => (a.trim(), b.trim()),
        None => (s, s),
    };
    let first: u32 = a.parse().map_err(|_| bad())?;
    let last: u32 = if b.is_empty() {
        u32::MAX
    } else {
        b.parse().map_err(|_| bad())?
    };
    if first == 0 || last < first {
        return Err(bad());
    }
    Ok((first, last))
}

/// 读出来的一段。
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize)]
pub struct Excerpt {
    /// 给模型的文字：每个单元前一行位置标记（「〔第 12–14 行〕」「#12 00:12:03,400 → 00:12:06,100」），单元之间空一行。
    pub text: String,
    /// 交出的单元在 `Document::units` 里的下标。
    pub units: Range<usize>,
    /// 交出的字数（单元的文字，不算位置标记）。
    pub chars: usize,
    /// 没读完：接着读的范围。
    pub next: Option<Span>,
}

impl Document {
    /// 范围里的单元（下标）。范围不存在报 `BadRange`，说明里写清一共多少。
    pub(crate) fn select_span(&self, span: &Span) -> Result<Range<usize>, Error> {
        if self.format == crate::Format::Epub {
            return self.epub_bounds(Some(span)).map(|b| b.range);
        }
        let units = &self.units;
        let found = |r: Option<Range<usize>>, why: String| {
            r.filter(|r| !r.is_empty()).ok_or(Error::BadRange(why))
        };
        match span {
            Span::Lines { first, last } => {
                if units.iter().any(|u| !has_lines(&u.loc)) {
                    return Err(Error::BadRange(match units.first().map(|u| &u.loc) {
                        Some(Loc::Cue { .. }) => "字幕没有行号，用 cues 或 time".into(),
                        _ => "这份文件没有行号，用 section".into(),
                    }));
                }
                if *first > self.meta.lines {
                    return Err(Error::BadRange(format!(
                        "第 {first} 行，一共 {} 行",
                        self.meta.lines
                    )));
                }
                let hit =
                    |u: &Unit| line_span(&u.loc).is_some_and(|(a, b)| a <= *last && b >= *first);
                let r = units
                    .iter()
                    .position(hit)
                    .map(|s| s..s + units[s..].iter().take_while(|u| hit(u)).count());
                found(
                    r,
                    format!("第 {first}–{} 行之间是空行", (*last).min(self.meta.lines)),
                )
            }
            Span::Column { line, column, last } => {
                let r = self.select_span(&Span::Lines {
                    first: *line,
                    last: *last,
                })?;
                // 跳过这一行里在 column 之前就完了的块
                let skip = r
                    .clone()
                    .take_while(|&i| {
                        self.on_line(i, *line)
                            && self.column_of(i) + self.units[i].text.chars().count()
                                < *column as usize
                    })
                    .count();
                found(
                    Some(r.start + skip..r.end),
                    format!("第 {line} 行没有第 {column} 个字"),
                )
            }
            Span::Section(s) => {
                if self.outline.is_empty() {
                    return Err(Error::BadRange("这份文件没有目录，用 lines".into()));
                }
                let (heading, level) = self
                    .find_heading(s)
                    .ok_or_else(|| Error::BadRange(format!("没有标题「{s}」")))?;
                let end = units[heading + 1..]
                    .iter()
                    .position(|u| matches!(u.kind, UnitKind::Heading { level: l } if l <= level))
                    .map_or(units.len(), |p| heading + 1 + p);
                Ok(heading..end)
            }
            Span::Cues { first, last } => {
                let max = self
                    .cue_count()
                    .ok_or_else(|| Error::BadRange("只有字幕能按条读，用 lines".into()))?;
                if *first > max {
                    return Err(Error::BadRange(format!("第 {first} 条，一共 {max} 条")));
                }
                let hit = |u: &Unit| matches!(u.loc, Loc::Cue { index, .. } if index >= *first && index <= *last);
                let r = units
                    .iter()
                    .position(hit)
                    .map(|s| s..s + units[s..].iter().take_while(|u| hit(u)).count());
                found(r, format!("第 {first}–{} 条都是空的", (*last).min(max)))
            }
            Span::Pages { .. } => Err(Error::BadRange(
                "只有 EPUB 有纸书页码，用 lines 或 section".into(),
            )),
            Span::Resume { .. } => Err(Error::BadRange(
                "只有 EPUB 用 from 接着读，照上次结果里 next 的参数原样传".into(),
            )),
            Span::Time { start_ms, end_ms } => {
                self.cue_count()
                    .ok_or_else(|| Error::BadRange("只有字幕能按时间读".into()))?;
                let hit = |u: &Unit| in_time(Some(span), u);
                let first = units.iter().position(hit);
                let last = units.iter().rposition(hit);
                let r = first.zip(last).map(|(a, b)| a..b + 1);
                found(
                    r,
                    format!(
                        "{} 到 {} 之间没有字幕",
                        timestamp(*start_ms),
                        timestamp(*end_ms)
                    ),
                )
            }
        }
    }

    /// 按行的范围是不是只落在 front matter 那几行里（front matter 不是单元）。
    pub(crate) fn within_front_matter(&self, span: Option<&Span>) -> bool {
        matches!(
            (&self.meta.front_matter, span),
            (Some(f), Some(Span::Lines { first, last } | Span::Column {line:first,last,..}))
                if *last > f.first && *first < f.last && *last <= f.last
        )
    }

    /// 读 front matter 的几行（`lines` 只指到它时）：原文照交。
    fn read_front_matter(&self, span: Option<&Span>, max_chars: usize) -> Excerpt {
        let mut out = Excerpt {
            text: String::new(),
            units: 0..0,
            chars: 0,
            next: None,
        };
        let (
            Some(f),
            Some(
                Span::Lines { first, last }
                | Span::Column {
                    line: first, last, ..
                },
            ),
        ) = (&self.meta.front_matter, span)
        else {
            return out;
        };
        let from = (*first).max(f.first + 1);
        let to = (*last).min(f.last - 1);
        let column = match span {
            Some(Span::Column { column, .. }) => column.saturating_sub(1) as usize,
            _ => 0,
        };
        let body = line_slice(
            &f.raw,
            (from - f.first - 1) as usize,
            (to - f.first - 1) as usize,
        );
        let head = body.split('\n').next().unwrap_or_default();
        let body = &body[head
            .char_indices()
            .nth(column)
            .map_or(head.len(), |(i, _)| i)..];
        let loc = Loc::Lines {
            first: from,
            last: to,
        };
        let (mut text, mut loc, cut) = cut_lines(body, &loc, max_chars);
        if let Some((end, _)) = text.char_indices().nth(max_chars) {
            text = &text[..end];
            loc = Loc::Lines {
                first: from,
                last: from,
            };
            out.next = Some(Span::Column {
                line: from,
                column: (column + max_chars + 1) as u32,
                last: to,
            });
        } else if let Some(first) = cut {
            out.next = Some(Span::Lines { first, last: to });
        }
        out.chars = text.chars().count();
        out.text = format!("{}\n{text}", marker(&loc, column));
        out
    }

    /// 读一段：`span` 为空就从头读；最多 `max_chars` 字，截在单元边上（一个单元就超了的，截在行边上）。
    // 按时间筛选的字幕可能乱序，续取时仍要在余下的条号范围内逐条检查时间。
    pub(crate) fn read_span(
        &self,
        span: Option<&Span>,
        max_chars: usize,
        resume: Option<&Span>,
    ) -> Result<Excerpt, Error> {
        let max_chars = max_chars.max(1);
        if self.format == crate::Format::Epub {
            return self.read_epub(span, max_chars);
        }
        if self.within_front_matter(span) {
            return Ok(self.read_front_matter(span, max_chars));
        }
        let range = match resume.or(span) {
            Some(s) => self.select_span(s)?,
            None => 0..self.units.len(),
        };
        // 按行读时，两头的单元只取范围里的行；从一行中间读起的，第一块从那个字起
        let clamp = match span {
            Some(Span::Lines { first, last }) => Some((*first, *last)),
            Some(Span::Column { line, last, .. }) => Some((*line, *last)),
            _ => None,
        };
        let start_column = match span {
            Some(Span::Column { line, column, .. }) => Some((*line, *column as usize)),
            _ => None,
        };
        let mut out = String::new();
        let mut chars = 0;
        let mut next = None;
        let mut end = range.start;
        // 从一节的中间开始读 Markdown 时，先写这一节的标题路径
        if let Some(Loc::Section {
            path, paragraph, ..
        }) = self.units.get(range.start).map(|u| &u.loc)
            && *paragraph > 0
            && !path.is_empty()
        {
            out.push_str(&format!("〔{}〕\n\n", path.join(" › ")));
        }
        for i in range.clone() {
            let unit = &self.units[i];
            if !in_time(span, unit) {
                continue;
            }
            let (mut text, loc) = clamped(unit, clamp);
            // 这一块在它那一行里从第几个字起（从 0 起）
            let mut column = if line_span(&loc).is_some_and(|(a, b)| a == b) {
                self.column_of(i)
            } else {
                0
            };
            if let Some((line, want)) = start_column
                && i == range.start
                && self.on_line(i, line)
                && want > column + 1
            {
                let skip = want - 1 - column;
                text = text
                    .char_indices()
                    .nth(skip)
                    .map_or(&text[text.len()..], |(b, _)| &text[b..]);
                column += skip;
            }
            let n = text.chars().count();
            if chars > 0 && chars + n > max_chars {
                next = self.continuation(resume.or(span), i, None);
                break;
            }
            let (text, loc, cut) = if n > max_chars {
                cut_lines(text, &loc, max_chars)
            } else {
                (text, loc, None)
            };
            if !out.is_empty() && !out.ends_with("\n\n") {
                out.push_str("\n\n");
            }
            out.push_str(&marker(&loc, column));
            out.push('\n');
            out.push_str(text);
            chars += text.chars().count();
            end = i + 1;
            if let Some(line) = cut {
                next = self.continuation(resume.or(span), i, Some(line));
                break;
            }
        }
        Ok(Excerpt {
            text: out,
            units: range.start..end,
            chars,
            next,
        })
    }

    /// 从第 `i` 个单元（或它的第 `line` 行）接着读的范围。
    fn continuation(&self, span: Option<&Span>, i: usize, line: Option<u32>) -> Option<Span> {
        let unit = &self.units[i];
        match &unit.loc {
            Loc::Cue { index, .. } => {
                let last = match span {
                    Some(Span::Cues { last, .. }) => *last,
                    _ => self.cue_count().unwrap_or(*index),
                };
                Some(Span::Cues {
                    first: *index,
                    last: last.min(self.cue_count().unwrap_or(*index)),
                })
            }
            loc => {
                let (first, single) = line_span(loc).map(|(a, b)| (a, a == b))?;
                let column = self.column_of(i);
                let first = line.unwrap_or(first);
                let last = match span {
                    Some(Span::Lines { last, .. }) => (*last).min(self.meta.lines),
                    // 一节读到它的最后一个单元
                    Some(Span::Section(_)) => self
                        .select_span(span?)
                        .ok()
                        .and_then(|r| line_span(&self.units[r.end - 1].loc))
                        .map_or(self.meta.lines, |(_, b)| b),
                    Some(Span::Column { last, .. }) => (*last).min(self.meta.lines),
                    _ => self.meta.lines,
                };
                // 停在一行切开的两块之间：从这一块的第一个字接着读
                if line.is_none() && single && column > 0 {
                    return Some(Span::Column {
                        line: first,
                        column: column as u32 + 1,
                        last,
                    });
                }
                Some(Span::Lines { first, last })
            }
        }
    }

    /// 范围里每个单元要看的那一段：按行的两头只取范围里的行，从一行中间起的第一块从那个字起。
    /// 交回（单元下标、文字、它在单元文字里的字节起点）；`txt_find` 在这些文字里找。
    pub(crate) fn scoped(&self, span: Option<&Span>) -> Result<Vec<(usize, &str, usize)>, Error> {
        if self.format == crate::Format::Epub {
            return self.epub_scoped(span);
        }
        let range = match span {
            Some(s) => self.select_span(s)?,
            None => 0..self.units.len(),
        };
        let clamp = match span {
            Some(Span::Lines { first, last }) => Some((*first, *last)),
            Some(Span::Column { line, last, .. }) => Some((*line, *last)),
            _ => None,
        };
        let mut out = vec![];
        for i in range.clone() {
            let unit = &self.units[i];
            if !in_time(span, unit) {
                continue;
            }
            let (mut text, _) = clamped(unit, clamp);
            if let Some(Span::Column { line, column, .. }) = span {
                let col = self.column_of(i);
                if i == range.start && self.on_line(i, *line) && *column as usize > col + 1 {
                    let skip = *column as usize - 1 - col;
                    text = text
                        .char_indices()
                        .nth(skip)
                        .map_or(&text[text.len()..], |(b, _)| &text[b..]);
                }
            }
            if text.is_empty() {
                continue;
            }
            let offset = text.as_ptr() as usize - unit.text.as_ptr() as usize;
            out.push((i, text, offset));
        }
        Ok(out)
    }

    /// 第 `i` 个单元是不是只在第 `line` 行（一行切开的块）。
    fn on_line(&self, i: usize, line: u32) -> bool {
        line_span(&self.units[i].loc) == Some((line, line))
    }

    /// 一行切开的块：它在那一行里从第几个字起（从 0 起）。不是切开的块是 0。
    fn column_of(&self, i: usize) -> usize {
        let Some((line, line2)) = line_span(&self.units[i].loc) else {
            return 0;
        };
        if line != line2 {
            return 0;
        }
        self.units[..i]
            .iter()
            .rev()
            .take_while(|u| line_span(&u.loc) == Some((line, line)))
            .map(|u| u.text.chars().count())
            .sum()
    }

    fn cue_count(&self) -> Option<u32> {
        let mut max = None;
        for u in &self.units {
            match u.loc {
                Loc::Cue { index, .. } => max = Some(index),
                _ => return None,
            }
        }
        max.or(if self.format == crate::Format::Subtitles {
            Some(0)
        } else {
            None
        })
    }

    /// 标题路径（可以只写后几级）、目录序号或章回号（「第3回」「chapter 3」）→ 标题单元的下标和层级。
    fn find_heading(&self, s: &str) -> Option<(usize, u8)> {
        let s = s.trim();
        let heading_at = |first: u32| {
            self.units.iter().position(|u| {
                matches!(u.kind, UnitKind::Heading { .. })
                    && line_span(&u.loc).is_some_and(|(a, _)| a == first)
            })
        };
        // 目录序号「2.1」
        if !s.is_empty()
            && s.split('.')
                .all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_digit()))
        {
            let mut items = &self.outline;
            let mut item = None;
            for n in s.split('.') {
                let k: usize = n.parse().ok()?;
                let it = items.get(k.checked_sub(1)?)?;
                item = Some(it);
                items = &it.children;
            }
            let it = item?;
            return heading_at(line_span(&it.loc)?.0).map(|i| (i, it.level));
        }
        // 比的时候不分大小写，连着的空白（含全角空格）算一个
        let norm = |p: &str| {
            p.split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .to_lowercase()
        };
        let want: Vec<String> = s
            .split(['›', '>', '/'])
            .map(norm)
            .filter(|p| !p.is_empty())
            .collect();
        if want.is_empty() {
            return None;
        }
        let headings = || {
            self.units
                .iter()
                .enumerate()
                .filter_map(|(i, u)| match (&u.kind, &u.loc) {
                    (UnitKind::Heading { level }, Loc::Section { path, .. }) => {
                        Some((i, *level, path))
                    }
                    _ => None,
                })
        };
        let matches = |full: bool| {
            headings().find_map(|(i, level, path)| {
                let path: Vec<String> = path.iter().map(|p| norm(p)).collect();
                let ok = if full {
                    path == want
                } else {
                    path.ends_with(&want)
                };
                ok.then_some((i, level))
            })
        };
        // 「第3回」「chapter 3」：和标题的章回号比（「第三回 托内兄如海荐西宾」「CHAPTER III.」）
        let numbered = || {
            let q = crate::chapters::marker(want.last()?, true)?;
            q.number?;
            headings().find_map(|(i, level, path)| {
                let m = crate::chapters::marker(path.last()?, true)?;
                (m.kind == q.kind && m.number == q.number).then_some((i, level))
            })
        };
        matches(true).or_else(|| matches(false)).or_else(numbered)
    }
}

/// 按时间读时，这一条和时间段有没有重叠（文件里没按时间排的字幕，夹在中间的不重叠的跳过）。
fn in_time(span: Option<&Span>, unit: &Unit) -> bool {
    match (span, &unit.loc) {
        (
            Some(Span::Time { start_ms, end_ms }),
            Loc::Cue {
                start_ms: a,
                end_ms: b,
                ..
            },
        ) => crate::subtitles::overlaps(*a, *b, *start_ms, *end_ms),
        _ => true,
    }
}

fn has_lines(loc: &Loc) -> bool {
    line_span(loc).is_some()
}

fn line_span(loc: &Loc) -> Option<(u32, u32)> {
    match loc {
        Loc::Lines { first, last } | Loc::Section { first, last, .. } => Some((*first, *last)),
        _ => None,
    }
}

fn with_lines(loc: &Loc, first: u32, last: u32) -> Loc {
    match loc {
        Loc::Lines { .. } => Loc::Lines { first, last },
        Loc::Section {
            path, paragraph, ..
        } => Loc::Section {
            path: path.clone(),
            paragraph: *paragraph,
            first,
            last,
        },
        other => other.clone(),
    }
}

/// 按行读时只取范围里的行（单元的文字一行对原文一行；长行切开的块整块交）。
fn clamped(unit: &Unit, clamp: Option<(u32, u32)>) -> (&str, Loc) {
    let (Some((a, b)), Some((first, last))) = (clamp, line_span(&unit.loc)) else {
        return (&unit.text, unit.loc.clone());
    };
    if first == last || (a <= first && b >= last) {
        return (&unit.text, unit.loc.clone());
    }
    let from = a.max(first);
    let to = b.min(last);
    let text = line_slice(&unit.text, (from - first) as usize, (to - first) as usize);
    (text, with_lines(&unit.loc, from, to))
}

/// 第 `from`–`to` 行（从 0 起，含）的原文切片。
fn line_slice(text: &str, from: usize, to: usize) -> &str {
    let starts: Vec<usize> = std::iter::once(0)
        .chain(text.match_indices('\n').map(|(i, _)| i + 1))
        .collect();
    let start = starts.get(from).copied().unwrap_or(text.len());
    let end = starts.get(to + 1).map_or(text.len(), |e| e - 1);
    &text[start..end.max(start)]
}

/// 一个单元就超过上限：多行的截在不超过上限的最后一个整行（至少一行），交回下一行的行号；一行的整块交。
fn cut_lines<'a>(text: &'a str, loc: &Loc, max_chars: usize) -> (&'a str, Loc, Option<u32>) {
    let Some((first, last)) = line_span(loc) else {
        return (text, loc.clone(), None);
    };
    if first == last {
        return (text, loc.clone(), None);
    }
    let mut count = 0;
    let mut keep = 0;
    for (k, line) in text.split('\n').enumerate() {
        count += line.chars().count() + usize::from(k > 0);
        if count > max_chars && k > 0 {
            break;
        }
        keep = k;
    }
    if first + keep as u32 >= last {
        return (text, loc.clone(), None);
    }
    let to = first + keep as u32;
    (
        line_slice(text, 0, keep),
        with_lines(loc, first, to),
        Some(to + 1),
    )
}

/// 单元前面的位置标记。
fn marker(loc: &Loc, column: usize) -> String {
    match loc {
        Loc::Lines { first, .. } | Loc::Section { first, .. } if column > 0 => {
            format!("〔第 {first} 行，第 {} 字起〕", column + 1)
        }
        Loc::Lines { first, last } | Loc::Section { first, last, .. } => {
            if first == last {
                format!("〔第 {first} 行〕")
            } else {
                format!("〔第 {first}–{last} 行〕")
            }
        }
        Loc::Epub { .. } => format!("〔{}〕", loc.label()), // EPUB 不走这里（`read_epub.rs`）
        Loc::Cue { .. } => loc.label(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Options;

    fn doc(name: &str, s: &str) -> Document {
        crate::from_bytes(s.as_bytes(), Some(name), &Options::default()).unwrap()
    }

    #[test]
    fn parse_spans() {
        assert_eq!(
            Span::lines("10-200").unwrap(),
            Span::Lines {
                first: 10,
                last: 200
            }
        );
        assert_eq!(
            Span::lines(" 7 ").unwrap(),
            Span::Lines { first: 7, last: 7 }
        );
        assert_eq!(
            Span::lines("7-").unwrap(),
            Span::Lines {
                first: 7,
                last: u32::MAX
            }
        );
        assert_eq!(Span::lines("0-3").unwrap_err().kind(), "bad_range");
        assert_eq!(Span::lines("5-3").unwrap_err().kind(), "bad_range");
        assert_eq!(
            Span::time("00:10:00-00:20:00").unwrap(),
            Span::Time {
                start_ms: 600_000,
                end_ms: 1_200_000
            }
        );
        assert_eq!(
            Span::time("01:00-01:30.5").unwrap(),
            Span::Time {
                start_ms: 60_000,
                end_ms: 90_500
            }
        );
        assert!(Span::time("00:20:00-00:10:00").is_err());
        assert_eq!(
            serde_json::to_value(Span::Lines { first: 3, last: 9 }).unwrap(),
            serde_json::json!({ "lines": "3-9" })
        );
        assert_eq!(
            serde_json::to_value(Span::Time {
                start_ms: 1000,
                end_ms: 2000
            })
            .unwrap(),
            serde_json::json!({ "time": "00:00:01,000-00:00:02,000" })
        );
        let col = Span::lines("3-9").unwrap().at_column(2001);
        assert_eq!(
            col,
            Span::Column {
                line: 3,
                column: 2001,
                last: 9
            }
        );
        assert_eq!(
            serde_json::to_value(&col).unwrap(),
            serde_json::json!({ "lines": "3-9", "column": 2001 })
        );
        assert_eq!(
            Span::lines("3-9").unwrap().at_column(1),
            Span::Lines { first: 3, last: 9 }
        );
        let pages = |s: &str| Span::pages(s).unwrap();
        assert_eq!(
            pages("110-115"),
            Span::Pages {
                first: "110".into(),
                last: Some("115".into())
            }
        );
        assert_eq!(
            pages(" iv – x "),
            Span::Pages {
                first: "iv".into(),
                last: Some("x".into())
            }
        );
        assert_eq!(
            pages("110"),
            Span::Pages {
                first: "110".into(),
                last: Some("110".into())
            }
        );
        assert_eq!(
            pages("110-"),
            Span::Pages {
                first: "110".into(),
                last: None
            }
        );
        assert_eq!(Span::pages("-3").unwrap_err().kind(), "bad_range");
        assert_eq!(Span::pages(" ").unwrap_err().kind(), "bad_range");
        for (s, json) in [("110-115", "110-115"), ("110", "110"), ("iv-", "iv-")] {
            assert_eq!(
                serde_json::to_value(pages(s)).unwrap(),
                serde_json::json!({ "pages": json })
            );
        }
    }

    #[test]
    fn read_text_by_lines() {
        let d = doc("a.txt", "一\n二\n三\n\n四\n五\n");
        let e = d
            .read_span(Some(&Span::lines("2-5").unwrap()), READ_CHARS, None)
            .unwrap();
        assert_eq!(e.text, "〔第 2–3 行〕\n二\n三\n\n〔第 5 行〕\n四");
        assert_eq!((e.units.clone(), e.next.clone()), (0..2, None));
        assert_eq!(
            d.select_span(&Span::lines("9").unwrap())
                .unwrap_err()
                .to_string(),
            "没有这一段：第 9 行，一共 6 行。"
        );
        assert_eq!(
            d.select_span(&Span::lines("4").unwrap())
                .unwrap_err()
                .kind(),
            "bad_range"
        );
        assert_eq!(
            d.select_span(&Span::cues("1").unwrap()).unwrap_err().kind(),
            "bad_range"
        );
    }

    #[test]
    fn long_reads_stop_at_unit_edges_and_say_where_to_go_on() {
        let text: String = (1..=10)
            .map(|i| format!("第{i}段，十个字左右。\n\n"))
            .collect();
        let d = doc("a.txt", &text);
        let e = d.read_span(None, 25, None).unwrap();
        assert_eq!(e.units, 0..2);
        assert_eq!(e.next, Some(Span::Lines { first: 5, last: 20 }));
        let e2 = d.read_span(e.next.as_ref(), 25, None).unwrap();
        assert_eq!(e2.units, 2..4);
        assert!(e2.text.starts_with("〔第 5 行〕\n第3段"));
        // 一个单元就超过上限：截在行边上
        let big = doc(
            "b.txt",
            &format!(
                "{}\n",
                (1..=6)
                    .map(|i| format!("第{i}行"))
                    .collect::<Vec<_>>()
                    .join("\n")
            ),
        );
        let e = big.read_span(None, 7, None).unwrap();
        assert_eq!(e.text, "〔第 1–2 行〕\n第1行\n第2行");
        assert_eq!(e.next, Some(Span::Lines { first: 3, last: 6 }));
    }

    #[test]
    fn a_long_line_is_read_piece_by_piece_without_repeats() {
        // 一行约 6000 字，切成三四块；每次读 2500 字，接着读不重复、不漏
        let line: String = (1..=200)
            .map(|i| format!("第{i}句话写的是河边的风景，风从北边吹过来。"))
            .collect();
        let d = doc("a.txt", &format!("{line}\n下一行\n"));
        let mut got = String::new();
        let mut span = None;
        let mut rounds = 0;
        loop {
            let e = d.read_span(span.as_ref(), 2500, None).unwrap();
            for piece in e.text.split("\n\n") {
                got.push_str(piece.split_once('\n').unwrap().1);
            }
            rounds += 1;
            match e.next {
                Some(n) => span = Some(n),
                None => break,
            }
            assert!(rounds < 10, "停不下来");
        }
        assert_eq!(got, format!("{line}下一行"));
        let e = d
            .read_span(
                Some(&Span::Column {
                    line: 1,
                    column: 5,
                    last: 1,
                }),
                READ_CHARS,
                None,
            )
            .unwrap();
        assert!(e.text.starts_with("〔第 1 行，第 5 字起〕\n写的是"));
        assert!(e.text.contains("\n\n〔第 1 行，第 "));
    }

    #[test]
    fn read_markdown_sections() {
        let d = doc("a.md", "# 一\n\n甲\n\n## 子\n\n乙\n\n# 二\n\n丙\n");
        let s = d.select_span(&Span::section("一")).unwrap();
        assert_eq!(s, 0..4);
        assert_eq!(d.select_span(&Span::section("1.1")).unwrap(), 2..4);
        assert_eq!(d.select_span(&Span::section("一 › 子")).unwrap(), 2..4);
        assert_eq!(d.select_span(&Span::section("子")).unwrap(), 2..4);
        assert_eq!(d.select_span(&Span::section("二")).unwrap(), 4..6);
        assert_eq!(d.select_span(&Span::section("2")).unwrap(), 4..6);
        assert_eq!(
            d.select_span(&Span::section("三")).unwrap_err().to_string(),
            "没有这一段：没有标题「三」。"
        );
        let e = d
            .read_span(Some(&Span::section("一")), READ_CHARS, None)
            .unwrap();
        assert_eq!(
            e.text,
            "〔第 1 行〕\n# 一\n\n〔第 3 行〕\n甲\n\n〔第 5 行〕\n## 子\n\n〔第 7 行〕\n乙"
        );
        // 从一节中间开始读，先写标题路径
        let e = d
            .read_span(Some(&Span::lines("7-11").unwrap()), READ_CHARS, None)
            .unwrap();
        assert!(e.text.starts_with("〔一 › 子〕\n\n〔第 7 行〕\n乙"));
        let e = d.read_span(Some(&Span::section("一")), 2, None).unwrap();
        assert_eq!(e.next, Some(Span::Lines { first: 3, last: 7 }));
        assert_eq!(
            doc("a.txt", "x")
                .select_span(&Span::section("一"))
                .unwrap_err()
                .kind(),
            "bad_range"
        );
    }

    #[test]
    fn time_spans_skip_unsorted_cues_in_between() {
        let d = doc(
            "a.srt",
            "1\n00:00:01,000 --> 00:00:02,000\n一\n\n2\n00:09:00,000 --> 00:09:01,000\n乱序\n\n3\n00:00:03,000 --> 00:00:04,000\n三\n",
        );
        let e = d
            .read_span(
                Some(&Span::time("00:00:00-00:00:05").unwrap()),
                READ_CHARS,
                None,
            )
            .unwrap();
        assert_eq!(
            e.text,
            "#1 00:00:01,000 → 00:00:02,000\n一\n\n#3 00:00:03,000 → 00:00:04,000\n三"
        );
    }

    #[test]
    fn read_subtitles_by_cue_and_time() {
        let d = doc(
            "a.srt",
            "1\n00:00:01,000 --> 00:00:02,000\n一\n\n2\n00:00:03,000 --> 00:00:04,000\n二\n\n3\n00:00:05,000 --> 00:00:06,000\n三\n",
        );
        let e = d
            .read_span(Some(&Span::cues("2-3").unwrap()), READ_CHARS, None)
            .unwrap();
        assert_eq!(
            e.text,
            "#2 00:00:03,000 → 00:00:04,000\n二\n\n#3 00:00:05,000 → 00:00:06,000\n三"
        );
        assert_eq!(
            d.select_span(&Span::time("00:00:03.500-00:00:05.100").unwrap())
                .unwrap(),
            1..3
        );
        assert_eq!(
            d.select_span(&Span::cues("4").unwrap())
                .unwrap_err()
                .to_string(),
            "没有这一段：第 4 条，一共 3 条。"
        );
        assert_eq!(
            d.select_span(&Span::time("00:10:00-00:11:00").unwrap())
                .unwrap_err()
                .kind(),
            "bad_range"
        );
        let e = d.read_span(None, 1, None).unwrap();
        assert_eq!(e.next, Some(Span::Cues { first: 2, last: 3 }));
        assert_eq!(
            d.select_span(&Span::lines("1").unwrap())
                .unwrap_err()
                .to_string(),
            "没有这一段：字幕没有行号，用 cues 或 time。"
        );
    }
}
