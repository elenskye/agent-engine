//! EPUB 的读和找的范围（v0.3.0 Phase 4，设计稿 §3.3 第 8 条）：
//!
//! - `section`：目录序号（「2.1」）或标题路径（「Book One › CHAPTER II」，可以只写后几级，最后一级可以只写开头「第二章」）；
//!   一节到下一个同级或上级目录项为止。
//! - `pages`：纸书页码，按页码表（分页点在书里的顺序）挑；两头的单元在段内分页点截开。最后一页没有下一个分页点时读到那一份正文的末尾。
//! - 接着读（`Span::Resume`）：书脊第几项 + 第几块（+ 第几个字），读到原来范围的末尾。
//!
//! 读出来的样子：章变了先写一行章的路径「〔第一部 › 一〕」；标题写成 Markdown 的 `#`，页码变了时前一行写「〔第 110 页〕」；
//! 别的块前一行「〔第 3 段，第 110 页〕」（从块中间起加「第 N 字起」）；段内分页的地方插「〔第 111 页〕」。没有字的块不写。

use std::ops::Range;

use crate::read::{Excerpt, Span};
use crate::{Document, Error, Loc, OutlineItem, Unit, UnitKind};

/// 范围：单元下标，第一块从第几个字节起，最后一块到第几个字节（`None` 到块尾）。
pub(crate) struct Bounds {
    pub range: Range<usize>,
    head: usize,
    tail: Option<usize>,
}

fn chapter_of(u: &Unit) -> &str {
    match &u.loc {
        Loc::Epub { chapter, .. } => chapter,
        _ => "",
    }
}

fn spine_of(u: &Unit) -> u32 {
    match &u.loc {
        Loc::Epub { spine, .. } => *spine,
        _ => 0,
    }
}

/// 位置除了章以外一样（目录项的 `loc` 换过章名）
fn same_place(a: &Loc, b: &Loc) -> bool {
    match (a, b) {
        (
            Loc::Epub {
                spine: s1,
                paragraph: p1,
                page: g1,
                ..
            },
            Loc::Epub {
                spine: s2,
                paragraph: p2,
                page: g2,
                ..
            },
        ) => s1 == s2 && p1 == p2 && g1 == g2,
        _ => false,
    }
}

/// 第 `n` 个字（从 0 起）的字节位置
fn byte_of(text: &str, n: usize) -> usize {
    text.char_indices().nth(n).map_or(text.len(), |(b, _)| b)
}

/// 页码比较：去掉空白，不分大小写
fn same_page(a: &str, b: &str) -> bool {
    a.trim().eq_ignore_ascii_case(b.trim())
}

impl Document {
    /// 书里的分页点，按顺序：（单元下标，字节位置，页码）
    fn page_marks(&self) -> Vec<(usize, usize, &str)> {
        self.units
            .iter()
            .enumerate()
            .flat_map(|(i, u)| u.breaks.iter().map(move |b| (i, b.at, b.page.as_str())))
            .collect()
    }

    /// 「页码从 i 到 570，一共 566 页」
    fn pages_summary(&self) -> String {
        let marks = self.page_marks();
        match (marks.first(), marks.last()) {
            (Some(a), Some(b)) => {
                format!("这本书的页码从 {} 到 {}，一共 {} 页", a.2, b.2, marks.len())
            }
            _ => "这本书没有纸书页码".into(),
        }
    }

    /// 书脊第 `spine` 项的第 `block` 块 → 单元下标
    fn unit_at(&self, spine: u32, block: u32) -> Option<usize> {
        let first = self.units.iter().position(|u| spine_of(u) == spine)?;
        let i = first + block.checked_sub(1)? as usize;
        (i < self.units.len() && spine_of(&self.units[i]) == spine).then_some(i)
    }

    /// 单元下标 → （书脊第几项，这一项里第几块）
    fn block_of(&self, i: usize) -> (u32, u32) {
        let spine = spine_of(&self.units[i]);
        let first = self.units[..i]
            .iter()
            .rposition(|u| spine_of(u) != spine)
            .map_or(0, |p| p + 1);
        (spine, (i - first + 1) as u32)
    }

    /// 目录项：目录序号「2.1」或标题路径（先找完全一样的，再找结尾一样的）
    fn outline_entry(&self, s: &str) -> Option<&OutlineItem> {
        let s = s.trim();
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
            return item;
        }
        let split = |p: &str| -> Vec<String> {
            p.split(['›', '>', '/'])
                .map(|x| x.trim().to_lowercase())
                .filter(|x| !x.is_empty())
                .collect()
        };
        let want = split(s);
        if want.is_empty() {
            return None;
        }
        let mut all = Vec::new();
        fn flatten<'a>(items: &'a [OutlineItem], out: &mut Vec<&'a OutlineItem>) {
            for it in items {
                out.push(it);
                flatten(&it.children, out);
            }
        }
        flatten(&self.outline, &mut all);
        let path = |it: &OutlineItem| -> Vec<String> {
            match &it.loc {
                Loc::Epub { chapter, .. } => chapter
                    .split(" › ")
                    .map(|x| x.trim().to_lowercase())
                    .filter(|x| !x.is_empty())
                    .collect(),
                _ => vec![],
            }
        };
        // 最后再找只写了标题开头的：「第二章」找「第二章 论分工的原由」（后面得是空白或标点，「CHAPTER I」不找「CHAPTER II」）
        let starts = |it: &OutlineItem| {
            let p = path(it);
            let (Some((last, rest)), Some((plast, prest))) = (want.split_last(), p.split_last())
            else {
                return false;
            };
            prest.ends_with(rest)
                && plast.starts_with(last.as_str())
                && plast[last.len()..]
                    .chars()
                    .next()
                    .is_some_and(|c| !c.is_alphanumeric())
        };
        all.iter()
            .find(|it| path(it) == want)
            .or_else(|| all.iter().find(|it| path(it).ends_with(&want)))
            .or_else(|| all.iter().find(|it| starts(it)))
            .copied()
    }

    /// 一节的单元：从目录项指到的那一块，到章的路径不再以这一节开头为止（下一个同级或上级目录项）
    fn epub_section(&self, s: &str) -> Result<Range<usize>, Error> {
        if self.outline.is_empty() {
            return Err(Error::BadRange(format!(
                "这本书没有目录，用 pages 或不给范围从头读（{}）",
                self.pages_summary()
            )));
        }
        let item = self.outline_entry(s).ok_or_else(|| {
            Error::BadRange(format!("目录里没有「{s}」，先用 txt_outline 看目录"))
        })?;
        let Loc::Epub { chapter: path, .. } = &item.loc else {
            return Err(Error::BadRange(format!("目录里没有「{s}」")));
        };
        let prefix = format!("{path} › ");
        let inside = |u: &Unit| {
            let c = chapter_of(u);
            c == path || c.starts_with(&prefix)
        };
        let units = &self.units;
        let start = units
            .iter()
            .position(|u| same_place(&u.loc, &item.loc) && inside(u))
            .or_else(|| units.iter().position(|u| same_place(&u.loc, &item.loc)))
            .ok_or_else(|| Error::BadRange(format!("目录项「{s}」指到的地方读不到")))?;
        let end = units[start + 1..]
            .iter()
            .position(|u| !inside(u))
            .map_or(units.len(), |p| start + 1 + p);
        Ok(start..end)
    }

    /// 几页：从第 `first` 页的分页点，到 `last` 页后面的下一个分页点（没有就到那一份正文的末尾）
    fn epub_pages(&self, first: &str, last: Option<&str>) -> Result<Bounds, Error> {
        if self.meta.page_source.is_none() {
            return Err(Error::BadRange("这本书没有纸书页码，用 section".into()));
        }
        let marks = self.page_marks();
        let missing = |p: &str| Error::BadRange(format!("没有第 {p} 页；{}", self.pages_summary()));
        let a = marks
            .iter()
            .position(|m| same_page(m.2, first))
            .ok_or_else(|| missing(first))?;
        let b = match last {
            Some(l) => {
                a + marks[a..]
                    .iter()
                    .position(|m| same_page(m.2, l))
                    .ok_or_else(|| {
                        if marks.iter().any(|m| same_page(m.2, l)) {
                            Error::BadRange(format!("第 {l} 页在第 {first} 页前面"))
                        } else {
                            missing(l)
                        }
                    })?
            }
            None => marks.len() - 1,
        };
        let (start, head, _) = marks[a];
        let (end, tail) = match marks.get(b + 1) {
            Some(&(i, 0, _)) => (i, None),
            Some(&(i, at, _)) => (i + 1, Some(at)),
            None => {
                // 最后一页：读到它那一份正文的末尾
                let i = marks[b].0;
                let spine = spine_of(&self.units[i]);
                let end = self.units[i..]
                    .iter()
                    .position(|u| spine_of(u) != spine)
                    .map_or(self.units.len(), |p| i + p);
                (end, None)
            }
        };
        // 空白页（两个分页点在同一处）：一个字也没有
        let (end, tail) = if end <= start {
            (start + 1, Some(head))
        } else {
            (end, tail)
        };
        Ok(Bounds {
            range: start..end,
            head,
            tail,
        })
    }

    /// EPUB 的范围。不给范围是整本书。
    pub(crate) fn epub_bounds(&self, span: Option<&Span>) -> Result<Bounds, Error> {
        let whole = Bounds {
            range: 0..self.units.len(),
            head: 0,
            tail: None,
        };
        let Some(span) = span else {
            return Ok(whole);
        };
        match span {
            Span::Section(s) => self.epub_section(s).map(|range| Bounds {
                range,
                head: 0,
                tail: None,
            }),
            Span::Pages { first, last } => self.epub_pages(first, last.as_deref()),
            Span::Resume {
                spine,
                block,
                column,
                within,
            } => {
                let b = match within.as_deref() {
                    Some(w) => self.epub_bounds(Some(w))?,
                    None => whole,
                };
                let i = self
                    .unit_at(*spine, *block)
                    .filter(|i| b.range.contains(i))
                    .ok_or_else(|| {
                        Error::BadRange(format!(
                            "接着读的地方「{spine}:{block}」不在范围里，照上次结果里 next 的参数原样传"
                        ))
                    })?;
                let text = &self.units[i].text;
                let mut head = byte_of(text, column.saturating_sub(1) as usize);
                if i == b.range.start {
                    head = head.max(b.head);
                }
                Ok(Bounds {
                    range: i..b.range.end,
                    head,
                    tail: b.tail,
                })
            }
            Span::Lines { .. } | Span::Column { .. } => Err(Error::BadRange(format!(
                "EPUB 没有行号，用 section（目录）或 pages（纸书页码；{}）",
                self.pages_summary()
            ))),
            Span::Cues { .. } | Span::Time { .. } => Err(Error::BadRange(
                "只有字幕能按条、按时间读，EPUB 用 section 或 pages".into(),
            )),
        }
    }

    /// 第 `i` 个单元在范围里的那一段（字节区间）
    fn piece(&self, b: &Bounds, i: usize) -> Range<usize> {
        let len = self.units[i].text.len();
        let from = if i == b.range.start {
            b.head.min(len)
        } else {
            0
        };
        let to = if i + 1 == b.range.end {
            b.tail.unwrap_or(len).min(len)
        } else {
            len
        };
        from..to.max(from)
    }

    /// `txt_find` 在 EPUB 上看的那些段：（单元下标，文字，字节起点）
    pub(crate) fn epub_scoped(
        &self,
        span: Option<&Span>,
    ) -> Result<Vec<(usize, &str, usize)>, Error> {
        let b = self.epub_bounds(span)?;
        Ok(b.range
            .clone()
            .filter_map(|i| {
                let r = self.piece(&b, i);
                let t = &self.units[i].text[r.clone()];
                (!t.is_empty()).then_some((i, t, r.start))
            })
            .collect())
    }

    /// 读 EPUB 的一段，最多 `max_chars` 字，截在块边上；一块就超了的截在句子边上，`next` 带上 `column`。
    pub(crate) fn read_epub(
        &self,
        span: Option<&Span>,
        max_chars: usize,
    ) -> Result<Excerpt, Error> {
        let b = self.epub_bounds(span)?;
        let within = match span {
            Some(Span::Resume { within, .. }) => within.as_deref().cloned(),
            other => other.cloned(),
        };
        let resume = |i: usize, column: usize| {
            let (spine, block) = self.block_of(i);
            Span::Resume {
                spine,
                block,
                column: column as u32,
                within: within.clone().map(Box::new),
            }
        };
        let mut out = String::new();
        let mut chars = 0;
        let mut next = None;
        let mut end = b.range.start;
        let mut shown: Option<&str> = None;
        // 上一次写出来的页码：标题的页码和它一样就不再写
        let mut last_page: Option<String> = None;
        for i in b.range.clone() {
            let u = &self.units[i];
            let r = self.piece(&b, i);
            let piece = &u.text[r.clone()];
            if piece.is_empty() {
                end = i + 1;
                continue;
            }
            let n = piece.chars().count();
            if chars > 0 && chars + n > max_chars {
                let column = u.text[..r.start].chars().count() + 1;
                next = Some(resume(i, column));
                break;
            }
            let cut = (n > max_chars).then(|| soft_cut(piece, max_chars));
            let piece = &piece[..cut.unwrap_or(piece.len())];
            // 章变了：先写章的路径
            let chapter = chapter_of(u);
            if shown != Some(chapter) {
                if !out.is_empty() {
                    out.push_str("\n\n");
                }
                let head = if chapter.is_empty() {
                    match &u.loc {
                        Loc::Epub { file, .. } => file.rsplit('/').next().unwrap_or(file),
                        _ => "",
                    }
                } else {
                    chapter
                };
                out.push_str(&format!("〔{head}〕"));
                shown = Some(chapter);
            }
            out.push_str("\n\n");
            let loc = u.locate(r.start..r.start);
            let page = match &loc {
                Loc::Epub { page, .. } => page.clone(),
                _ => None,
            };
            let column = u.text[..r.start].chars().count();
            let body = with_pages(u, r.start, piece);
            match u.kind {
                UnitKind::Heading { level } => {
                    if let Some(p) = &page
                        && last_page.as_ref() != Some(p)
                    {
                        out.push_str(&format!("〔第 {p} 页〕\n"));
                    }
                    out.push_str(&"#".repeat(level.clamp(1, 6) as usize));
                    out.push(' ');
                    out.push_str(&body.replace('\n', " "));
                }
                _ => {
                    let mut m = vec![];
                    if let Loc::Epub { paragraph, .. } = &loc
                        && *paragraph > 0
                    {
                        m.push(format!("第 {paragraph} 段"));
                    }
                    if column > 0 {
                        m.push(format!("第 {} 字起", column + 1));
                    }
                    if let Some(p) = &page {
                        m.push(format!("第 {p} 页"));
                    }
                    if !m.is_empty() {
                        out.push_str(&format!("〔{}〕\n", m.join("，")));
                    }
                    out.push_str(&body);
                }
            }
            if page.is_some() {
                last_page.clone_from(&page);
            }
            if let Some(b) = u
                .breaks
                .iter()
                .rfind(|b| b.at > r.start && b.at < r.start + piece.len())
            {
                last_page = Some(b.page.clone());
            }
            chars += piece.chars().count();
            end = i + 1;
            if let Some(c) = cut {
                next = Some(resume(i, u.text[..r.start + c].chars().count() + 1));
                break;
            }
        }
        Ok(Excerpt {
            text: out.trim_start_matches('\n').to_string(),
            units: b.range.start..end,
            chars,
            next,
        })
    }
}

/// 一块里的段内分页点插「〔第 111 页〕」（块开头的写在位置标记里，块末尾的不写）
fn with_pages(u: &Unit, start: usize, piece: &str) -> String {
    let end = start + piece.len();
    let mut out = String::with_capacity(piece.len() + 16);
    let mut last = start;
    for b in u.breaks.iter().filter(|b| b.at > start && b.at < end) {
        out.push_str(&u.text[last..b.at]);
        out.push_str(&format!("〔第 {} 页〕", b.page));
        last = b.at;
    }
    out.push_str(&u.text[last..end]);
    out
}

/// 一块就超过 `max` 字：在不超过 `max` 字的最后一个换行、句末标点或空白后面截开（太靠前就硬截），交回字节位置。
fn soft_cut(text: &str, max: usize) -> usize {
    let hard = byte_of(text, max);
    let head = &text[..hard];
    let at = head
        .rfind('\n')
        .map(|p| p + 1)
        .or_else(|| {
            head.char_indices()
                .rev()
                .find(|(_, c)| matches!(c, '。' | '！' | '？' | '；' | '…' | '.' | '!' | '?' | ';'))
                .map(|(p, c)| p + c.len_utf8())
        })
        .or_else(|| {
            head.char_indices()
                .rev()
                .find(|(_, c)| c.is_whitespace())
                .map(|(p, c)| p + c.len_utf8())
        });
    match at {
        Some(p) if head[..p].chars().count() * 2 >= max => p,
        _ => hard.max(text.chars().next().map_or(0, char::len_utf8)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn soft_cuts_prefer_sentence_ends() {
        let t = "第一句话。第二句话很长很长很长";
        let at = soft_cut(t, 8);
        assert_eq!(&t[..at], "第一句话。");
        assert_eq!(soft_cut("abcdefghij", 4), 4);
        assert_eq!(
            &"one two three four"[..soft_cut("one two three four", 10)],
            "one two "
        );
        // 至少一个字
        assert_eq!(soft_cut("中文", 0), "中".len());
    }
}
