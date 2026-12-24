//! 按正则找（`txt_find` 的 `regex`，`docs/decisions.md`「正则在原样的文字上找」）：比原文（不归一化），`^`、`$` 按行，Markdown 比原文的记号。

use engine_txt::testing::{Span, find};
use engine_txt::{Cancel, Document, Error, Match, Options, Query, from_bytes};

fn doc(name: &str, text: &str) -> Document {
    from_bytes(text.as_bytes(), Some(name), &Options::default()).unwrap()
}

fn regex(d: &Document, pattern: &str, span: Option<&Span>) -> Result<Vec<(String, String)>, Error> {
    let mut q = Query::new(pattern);
    q.regex = true;
    let found = find(d, &q, span, &Cancel::new())?;
    assert!(found.hits.iter().all(|h| h.how == Match::Regex));
    Ok(found
        .hits
        .into_iter()
        .map(|h| (h.location.label(), h.matched))
        .collect())
}

#[test]
fn anchors_work_per_line() {
    let d = doc("a.txt", "第一章 春\n正文\n第二章 夏\n");
    let hits = regex(&d, r"^第.章", None).unwrap();
    assert_eq!(
        hits,
        [
            ("第 1 行".to_string(), "第一章".to_string()),
            ("第 3 行".to_string(), "第二章".to_string())
        ]
    );
    // `.` 不跨行
    assert!(regex(&d, "春.正文", None).unwrap().is_empty());
}

#[test]
fn no_normalization() {
    // 全角、繁体不归一化：正则按原文比
    let d = doc("a.txt", "ＡＢＣ 橋\n");
    assert!(regex(&d, "ABC", None).unwrap().is_empty());
    assert!(regex(&d, "桥", None).unwrap().is_empty());
    assert_eq!(regex(&d, "橋", None).unwrap().len(), 1);
}

#[test]
fn markdown_matches_the_raw_markup() {
    let d = doc("a.md", "# 一\n\n有**粗体**和`代码`。\n");
    let hits = regex(&d, r"\*\*.+?\*\*", None).unwrap();
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].1, "**粗体**");
}

#[test]
fn ranges_limit_the_search() {
    let d = doc("a.txt", "a1\na2\na3\n");
    let hits = regex(&d, r"a\d", Some(&Span::lines("2-3").unwrap())).unwrap();
    assert_eq!(hits.len(), 2);
}

#[test]
fn bad_patterns_are_bad_args() {
    let d = doc("a.txt", "x\n");
    let e = regex(&d, "桥(", None).unwrap_err();
    assert_eq!(e.kind(), "bad_args");
    assert!(e.retry());
}

#[test]
fn long_lines_cut_into_pieces_are_searched_whole() {
    let line = format!("{}。{}", "甲".repeat(1990), "乙".repeat(1500));
    let d = doc("a.txt", &format!("{line}\n"));
    assert!(d.units.len() > 1, "这一行要切成几块");
    let hits = regex(&d, "甲。乙", None).unwrap();
    assert_eq!(hits, [("第 1 行".to_string(), "甲。乙".to_string())]);
    let hits = regex(&d, "^甲", None).unwrap();
    assert_eq!(hits.len(), 1);
    // 后一块的开头不是行首
    assert!(regex(&d, "^乙", None).unwrap().is_empty());
}

#[test]
fn a_range_from_the_middle_of_a_line_is_not_a_line_start() {
    // column 用在单独一段的一行上（接着读长行时的写法）
    let d = doc("a.txt", "第一章第二章\n\n第三章\n");
    let from = Span::lines("1-3").unwrap().at_column(4);
    let hits = regex(&d, "^第.章", Some(&from)).unwrap();
    assert_eq!(hits, [("第 3 行".to_string(), "第三章".to_string())]);
    let hits = regex(&d, "第.章", Some(&from)).unwrap();
    assert_eq!(hits.len(), 2);
    // 从起点前一个字起的一处不算
    let hits = regex(&d, "章第", Some(&from)).unwrap();
    assert!(hits.is_empty());
}

#[test]
fn text_before_the_range_does_not_swallow_a_hit() {
    // 范围外的换行、字只当上文，不进命中
    let d = doc("a.txt", "first\nabc\n");
    let line = Span::lines("2").unwrap();
    for pattern in [r"\s*abc", r"^abc", r"\babc\b"] {
        let hits = regex(&d, pattern, Some(&line)).unwrap();
        assert_eq!(hits, [("第 2 行".into(), "abc".into())], "{pattern}");
    }
    let d = doc("a.txt", "第一章第二章\n");
    let from = Span::lines("1").unwrap().at_column(4);
    let hits = regex(&d, "章?第二章", Some(&from)).unwrap();
    assert_eq!(hits, [("第 1 行".into(), "第二章".into())]);
    // 英文字从中间起不算词头
    let d = doc("a.txt", "xabc abc\n");
    let from = Span::lines("1").unwrap().at_column(2);
    assert_eq!(regex(&d, r"\babc", Some(&from)).unwrap().len(), 1);
    // 长行从后一块起：那块的开头也不是行首
    let long = format!("{}。{}", "甲".repeat(1990), "乙".repeat(1500));
    let d = doc("a.txt", &format!("{long}\n"));
    let from = Span::lines("1").unwrap().at_column(1992);
    assert!(regex(&d, "^乙", Some(&from)).unwrap().is_empty());
    assert_eq!(regex(&d, "。?乙", Some(&from)).unwrap().len(), 20);
}
