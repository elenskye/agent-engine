//! 统一的 find（engine-core 的 `Finder`）：逐单元找，命中后用 `Unit::locate` 把字节区间收窄成行号、标题路径和段、字幕条。
//!
//! 范围（`Span`）先挑单元：按行的两头只看范围里的行，从一行中间起的只看那个字以后。
//! Markdown 比的是去掉行内标记后的文字（`markdown::Plain`），交回的前后文也是去掉标记的，位置照原文。

use engine_core::find::{Finder, Found, Query};

use crate::markdown::Plain;
use crate::{Cancel, Document, Error, Format, Loc, Span};

/// 在 `doc` 里找 `query`；`span` 只在一部分里找。位置是 [`Loc`]（`label()` 是给模型的写法）。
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
    let mut finder = Finder::new(query);
    for (n, (i, text, offset)) in doc.scoped(span)?.into_iter().enumerate() {
        if n % 256 == 0 {
            cancel.check()?;
        }
        let unit = &doc.units[i];
        // 整个单元都在范围里的 Markdown：去掉行内标记再找
        if doc.format == Format::Markdown && offset == 0 && text.len() == unit.text.len() {
            let plain = Plain::new(text);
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
        let col = Span::lines("1").unwrap().from_column(5);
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
