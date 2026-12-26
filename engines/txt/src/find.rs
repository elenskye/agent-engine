//! 统一的 find（engine-core 的 `Finder`）：逐单元找，命中后用 `Unit::locate` 把字节区间收窄成行号、标题路径和段、字幕条。
//!
//! 范围（`Span`）先挑单元：按行的两头只看范围里的行，从一行中间起的只看那个字以后。
//! Markdown 比的是去掉行内标记后的文字（`markdown::Plain`），交回的前后文也是去掉标记的，位置照原文。
//! 按正则找（`Query.regex`）时在每个单元原样的文字上找，Markdown 也带记号（`docs/decisions.md`「正则在原样的文字上找」）。

use std::ops::Range;

use engine_core::find::{Finder, Found, Query};

use crate::markdown::Plain;
use crate::{Cancel, Document, Error, Format, Loc, Span};

/// 在 `doc` 里找 `query`；`span` 只在一部分里找。位置是 [`Loc`]（`label()` 是给模型的写法）。测试用（单元测试和 `testing`）。
#[cfg(any(test, feature = "samples"))]
pub fn find(
    doc: &Document,
    query: &Query,
    span: Option<&Span>,
    cancel: &Cancel,
) -> Result<Found<Loc>, Error> {
    find_by(doc, query, span, cancel, |_, loc| loc)
}

/// 同 [`find`]，命中的位置由 `at(单元, 收窄后的位置)` 给（工具要连着单元的稳定编号交回）。
pub(crate) fn find_by<L>(
    doc: &Document,
    query: &Query,
    span: Option<&Span>,
    cancel: &Cancel,
    at: impl Fn(&crate::Unit, Loc) -> L,
) -> Result<Found<L>, Error> {
    if query.regex {
        return find_regex(doc, query, span, cancel, at);
    }
    let mut finder = Finder::new(query);
    let front = front_scope(doc, span);
    if let Some((unit, range)) = &front {
        finder.scan(&unit.text[range.clone()], unit.source, |r| {
            at(
                unit,
                unit.locate(r.start + range.start..r.end + range.start),
            )
        });
    }
    for (n, (i, text, offset)) in body(doc, span, front.is_some())?.into_iter().enumerate() {
        if n % 256 == 0 {
            cancel.check()?;
        }
        let unit = &doc.units[i];
        // 整个单元都在范围里的 Markdown：去掉行内标记再找
        if doc.format == Format::Markdown && offset == 0 && text.len() == unit.text.len() {
            let plain = Plain::of(unit);
            finder.scan(&plain.text, unit.source, |r| {
                at(unit, unit.locate(plain.raw(r, text)))
            });
        } else {
            finder.scan(text, unit.source, |r| {
                at(unit, unit.locate(r.start + offset..r.end + offset))
            });
        }
    }
    cancel.check()?;
    Ok(finder.finish())
}

/// 范围里的 front matter：属性当一段（`markdown::front_unit`）和范围盖住的那几行。
fn front_scope(doc: &Document, span: Option<&Span>) -> Option<(crate::Unit, Range<usize>)> {
    let unit = crate::markdown::front_unit(doc)?;
    let Loc::Lines { first, .. } = unit.loc else {
        return None;
    };
    let range = match span {
        None => 0..unit.text.len(),
        Some(Span::Lines { first: a, last: b }) => {
            let (mut at, mut from, mut to) = (0, None, 0);
            for (k, line) in unit.text.split('\n').enumerate() {
                let n = first + k as u32;
                if n >= *a && n <= *b {
                    from.get_or_insert(at);
                    to = at + line.len();
                }
                at += line.len() + 1;
            }
            from?..to
        }
        _ => return None,
    };
    Some((unit, range))
}

/// 正文里范围内的单元；范围指到了 front matter、又没带上正文时是空的。
fn body<'a>(
    doc: &'a Document,
    span: Option<&Span>,
    front: bool,
) -> Result<Vec<(usize, &'a str, usize)>, Error> {
    match doc.scoped(span) {
        Err(Error::BadRange(_)) if front => Ok(vec![]),
        other => other,
    }
}

/// 按正则找：在单元原样的文字上找（Markdown 带记号，`docs/decisions.md`「正则在原样的文字上找」）。
///
/// - 一行太长切成的几块连起来找，跨块的也找得到；
/// - 范围从一行（或 EPUB 一块）中间起时，前面那一个字也交给正则当上文，`^`、`\b` 照原文判断（不会在范围起点算行首），
///   命中只从范围里起。
fn find_regex<L>(
    doc: &Document,
    query: &Query,
    span: Option<&Span>,
    cancel: &Cancel,
    at: impl Fn(&crate::Unit, Loc) -> L,
) -> Result<Found<L>, Error> {
    let mut finder = Finder::regex(query).map_err(Error::BadQuery)?;
    let front = front_scope(doc, span);
    if let Some((unit, range)) = &front {
        finder.scan_regex(&unit.text[range.clone()], 0, unit.source, |r| {
            at(
                unit,
                unit.locate(r.start + range.start..r.end + range.start),
            )
        });
    }
    let entries = body(doc, span, front.is_some())?;
    let line = |i: usize| match &doc.units[i].loc {
        Loc::Lines { first, last } | Loc::Section { first, last, .. } if first == last => {
            Some(*first)
        }
        _ => None,
    };
    let mut k = 0;
    while k < entries.len() {
        if k % 256 == 0 {
            cancel.check()?;
        }
        let (i, _, offset) = entries[k];
        // 同一行切开的几块：下标挨着、同一行、后一块从头起
        let mut j = k + 1;
        while j < entries.len()
            && line(i).is_some()
            && entries[j].0 == entries[j - 1].0 + 1
            && line(entries[j].0) == line(i)
            && entries[j].2 == 0
        {
            j += 1;
        }
        // 范围起点前面的那一个字（同一行里的）
        let before = if offset > 0 {
            doc.units[i].text[..offset].chars().next_back()
        } else if i > 0 && line(i).is_some() && line(i - 1) == line(i) {
            doc.units[i - 1].text.chars().next_back()
        } else {
            None
        };
        let mut joined = String::new();
        if let Some(c) = before {
            joined.push(c);
        }
        let cut = joined.len();
        let mut pieces = vec![]; // （在 joined 里从哪起，单元，单元里的偏移，长度）
        for &(u, t, off) in &entries[k..j] {
            pieces.push((joined.len(), u, off, t.len()));
            joined.push_str(t);
        }
        let unit = &doc.units[i];
        finder.scan_regex(&joined, cut, unit.source, |r| {
            let &(from, u, off, len) = pieces
                .iter()
                .rev()
                .find(|p| p.0 <= r.start)
                .unwrap_or(&pieces[0]);
            let start = r.start - from;
            let end = (r.end - from).min(len);
            let unit = &doc.units[u];
            at(unit, unit.locate(start + off..end + off))
        });
        k = j;
    }
    cancel.check()?;
    Ok(finder.finish())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Options;
    use engine_core::find::Match;

    fn doc(name: &str, s: &str) -> Document {
        crate::from_bytes(s.as_bytes(), Some(name), &Options::default()).unwrap()
    }

    fn labels(f: &Found<Loc>) -> Vec<String> {
        f.hits.iter().map(|h| h.location.label()).collect()
    }

    #[test]
    fn text_hits_narrow_to_lines() {
        let d = doc("a.txt", "第一段\n第二行有认知模型\n\n第二段：認知模型。\n");
        let f = find(&d, &Query::new("认知模型"), None, &Cancel::new()).unwrap();
        assert_eq!(labels(&f), vec!["第 2 行", "第 4 行"]);
        assert_eq!(f.hits[1].matched, "認知模型");
        // 只在第 4 行里找
        let f = find(
            &d,
            &Query::new("认知模型"),
            Some(&Span::lines("4").unwrap()),
            &Cancel::new(),
        )
        .unwrap();
        assert_eq!(f.total, 1);
        // 段里的一行被范围切掉时不算
        let f = find(
            &d,
            &Query::new("认知模型"),
            Some(&Span::lines("1").unwrap()),
            &Cancel::new(),
        )
        .unwrap();
        assert_eq!(f.total, 0);
    }

    #[test]
    fn markdown_ignores_inline_markup_and_keeps_paths() {
        let d = doc(
            "a.md",
            "# 一\n\n## 甲\n\n有**粗体**和`代码`，\n还有[链接](https://x)。\n",
        );
        let f = find(&d, &Query::new("有粗体和代码"), None, &Cancel::new()).unwrap();
        assert_eq!(labels(&f), vec!["一 › 甲，第 1 段（第 5 行）"]);
        assert_eq!(f.hits[0].matched, "有粗体和代码");
        let f = find(&d, &Query::new("还有链接"), None, &Cancel::new()).unwrap();
        assert_eq!(labels(&f), vec!["一 › 甲，第 1 段（第 6 行）"]);
        let f = find(
            &d,
            &Query::new("甲"),
            Some(&Span::section("1.1")),
            &Cancel::new(),
        )
        .unwrap();
        assert_eq!(labels(&f), vec!["一 › 甲（标题，第 3 行）"]);
    }

    #[test]
    fn subtitles_and_words() {
        let d = doc(
            "a.srt",
            "1\n00:00:01,000 --> 00:00:02,000\n岸边的柳树\n刚冒出新芽\n\n2\n00:00:03,000 --> 00:00:04,000\n桥下有人\n",
        );
        let f = find(&d, &Query::new("柳树刚冒出"), None, &Cancel::new()).unwrap();
        assert_eq!(labels(&f), vec!["#1 00:00:01,000 → 00:00:02,000"]);
        let f = find(&d, &Query::new("柳树 新芽"), None, &Cancel::new()).unwrap();
        assert_eq!((f.total, f.hits[0].how), (2, Match::Words));
        let f = find(
            &d,
            &Query::new("桥下"),
            Some(&Span::cues("1").unwrap()),
            &Cancel::new(),
        )
        .unwrap();
        assert_eq!(f.total, 0);
    }

    #[test]
    fn a_column_scope_skips_what_was_already_read() {
        let line: String = (1..=200).map(|i| format!("第{i}句。")).collect();
        let d = doc("a.txt", &line);
        let all = find(&d, &Query::new("第1句"), None, &Cancel::new())
            .unwrap()
            .total;
        let col = Span::lines("1").unwrap().at_column(5);
        let after = find(&d, &Query::new("第1句"), Some(&col), &Cancel::new())
            .unwrap()
            .total;
        assert_eq!(all, after + 1);
    }

    #[test]
    fn cancel_stops() {
        let d = doc("a.txt", "x");
        let c = Cancel::new();
        c.cancel();
        assert_eq!(
            find(&d, &Query::new("x"), None, &c).unwrap_err(),
            Error::Cancelled
        );
    }
}
