//! Vision 的单页识别、坐标、读序和自动分类。

#![cfg(all(target_os = "macos", feature = "samples"))]

use std::time::Instant;

use engine_pdf::samples::{self, Sample, raw_pdf};
use engine_pdf::{
    Cancel, Content, Document, Error, Flow, NoTextReason, Ocr, OcrOptions, OcrReason, ReadOptions,
    read_each,
};

#[test]
fn recognizes_only_the_expected_mixed_pages() {
    let doc = Document::from_bytes(&Sample::Mixed.generate().unwrap()).unwrap();
    let opts = ReadOptions {
        ocr: Ocr::auto(),
        ..ReadOptions::default()
    };
    let mut classes = Vec::new();
    let summary = read_each(
        &doc,
        &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10],
        &opts,
        &Cancel::new(),
        |page| {
            classes.push(match page.content {
                Content::Text(_) => "text",
                Content::Ocr(result) => {
                    assert_eq!(result.why, OcrReason::NoTextLayer);
                    assert!((0.0..=1.0).contains(&result.confidence));
                    if let Some(expected) = Sample::Mixed.source_text(page.index) {
                        let limit = if page.index == 2 { 0.02 } else { 0.05 };
                        check_character_error_rate(&expected, &result.text, limit);
                    }
                    "ocr"
                }
                Content::Blank => "blank",
                Content::NoText {
                    reason: NoTextReason::NothingRecognized,
                    partial,
                } => {
                    assert!(partial.trim().is_empty());
                    "no_text"
                }
                other => panic!("第 {} 页分类不符：{other:?}", page.index),
            });
            Flow::Continue
        },
    )
    .unwrap();
    assert_eq!(
        classes,
        [
            "text", "ocr", "blank", "text", "ocr", "no_text", "text", "ocr", "blank", "text"
        ]
    );
    assert_eq!(
        (summary.text, summary.ocr, summary.blank, summary.no_text),
        (4, 3, 2, 1)
    );
}

#[test]
fn reads_two_column_scan_left_then_right() {
    let sample = Sample::ScannedTwoColumn;
    let doc = Document::from_bytes(&sample.generate().unwrap()).unwrap();
    let result = doc.ocr(1, &OcrOptions::default()).unwrap();
    check_character_error_rate(&sample.source_text(1).unwrap(), &result.text, 0.05);
    let blocks: Vec<_> = result.text.split("\n\n").collect();
    assert_eq!(blocks.len(), 4, "{}", result.text);
    assert!(
        blocks
            .iter()
            .zip(["01", "02", "03", "04"])
            .all(|(block, prefix)| block.starts_with(prefix)),
        "{}",
        result.text
    );
    assert!(result.lines[..4].iter().all(|line| line.bounds.x < 306.0));
    assert!(result.lines[4..].iter().all(|line| line.bounds.x > 306.0));
}

#[test]
fn maps_rotated_crop_to_original_pdf_coordinates() {
    let bytes = raw_pdf(
        "",
        &[(
            "/MediaBox [0 0 600 800] /CropBox [40 50 560 740] /Rotate 90",
            "BT /F1 32 Tf 0 1 -1 0 180 100 Tm (Rotated page) Tj ET",
        )],
    );
    let doc = Document::from_bytes(&bytes).unwrap();
    let options = OcrOptions {
        languages: vec!["en-US".into()],
    };
    let result = doc.ocr(1, &options).unwrap();
    assert_eq!(result.why, OcrReason::Requested);
    assert_eq!(result.text, "Rotated page");
    let bounds = result.lines[0].bounds;
    assert!((150.0..185.0).contains(&bounds.x), "{bounds:?}");
    assert!((97.0..105.0).contains(&bounds.y), "{bounds:?}");
    assert!(bounds.height > bounds.width * 3.0, "{bounds:?}");
    assert!(matches!(
        doc.ocr(2, &options),
        Err(Error::PageOutOfRange { page: 2, total: 1 })
    ));
}

#[test]
fn scan_helper_turns_a_text_page_into_an_image_page_that_ocr_reads_back() {
    let source = Document::from_bytes(&Sample::TextEn.generate().unwrap()).unwrap();
    let scan = Document::from_bytes(&samples::scan(&source, 2).unwrap()).unwrap();
    assert_eq!(scan.page_count(), 1);
    assert!(
        scan.text(1).unwrap().trim().is_empty(),
        "仿扫描件不能带文字层"
    );
    let ocr = scan.ocr(1, &OcrOptions::default()).unwrap();
    check_character_error_rate(&source.text(2).unwrap(), &ocr.text, 0.02);
}

/// 密密一页小字，整页认不全，要切成好几块再认。
fn dense_page() -> Document {
    let mut content = String::from("BT /F1 5.5 Tf 6.2 TL 30 770 Td\n");
    for row in 0..120 {
        content.push_str(&format!(
            "(Row {row:03} the quick brown fox jumps over the lazy dog near the bright river while \
             seven small boats carry fresh bread and quiet letters to the old harbour town) Tj T*\n"
        ));
    }
    content.push_str("ET");
    Document::from_bytes(&raw_pdf("", &[("/MediaBox [0 0 612 792]", &content)])).unwrap()
}

#[test]
fn cancelling_stops_between_tiles() {
    let doc = dense_page();
    let opts = OcrOptions::default();
    // 先跑一遍把模型备好，后面才量得准。
    let full = doc.ocr(1, &opts).unwrap();
    assert!(full.lines.len() >= 100, "{}", full.lines.len());
    // 整台机器排队识别，别的程序也在认时用时不准，多试几次。
    let mut tries = Vec::new();
    for _ in 0..5 {
        let start = Instant::now();
        doc.ocr(1, &opts).unwrap();
        let whole = start.elapsed();
        let cancel = Cancel::new();
        let start = Instant::now();
        let result = std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(whole / 4);
                cancel.cancel();
            });
            doc.ocr_cancellable(1, &opts, &cancel)
        });
        let spent = start.elapsed();
        if matches!(result, Err(Error::Cancelled)) && spent < whole * 3 / 4 {
            return;
        }
        tries.push((whole, spent, result.is_ok()));
    }
    panic!("取消后还是等到认完（认完用时、取消后用时、没取消掉）：{tries:?}");
}

/// 倒着、横着、镜像的页：先后照转正以后的排，框仍是原页的位置。
#[test]
fn turned_and_mirrored_pages_read_in_order() {
    for (name, matrix, first) in [
        ("倒着", "-1 0 0 -1 560 300", (560.0, 300.0)),
        ("横着", "0 1 -1 0 300 60", (300.0, 60.0)),
        ("镜像", "-1 0 0 1 560 500", (560.0, 500.0)),
    ] {
        let mut content = format!("q {matrix} cm BT /F1 22 Tf 34 TL 0 0 Td\n");
        let words = ["alpha", "bravo", "charlie", "delta", "echo"];
        for word in words {
            content.push_str(&format!("(Paragraph {word} comes here) Tj T*\n"));
        }
        content.push_str("ET Q");
        let doc =
            Document::from_bytes(&raw_pdf("", &[("/MediaBox [0 0 620 760]", &content)])).unwrap();
        let result = doc.ocr(1, &OcrOptions::default()).unwrap();
        let at: Vec<_> = words
            .iter()
            .map(|word| {
                result
                    .text
                    .find(word)
                    .unwrap_or_else(|| panic!("{name} {}", result.text))
            })
            .collect();
        assert!(at.is_sorted(), "{name} {}", result.text);
        let b = result.lines[0].bounds;
        assert!(
            b.x - 25.0 <= first.0
                && first.0 <= b.x + b.width + 25.0
                && b.y - 25.0 <= first.1
                && first.1 <= b.y + b.height + 25.0,
            "{name} {b:?}"
        );
    }
}

fn check_character_error_rate(expected: &str, actual: &str, limit: f64) {
    let expected: Vec<char> = expected.chars().filter(|c| !c.is_whitespace()).collect();
    let mut distances: Vec<usize> = (0..=expected.len()).collect();
    for (index, found) in actual.chars().filter(|c| !c.is_whitespace()).enumerate() {
        let mut diagonal = distances[0];
        distances[0] = index + 1;
        for (column, &target) in expected.iter().enumerate() {
            let above = distances[column + 1];
            distances[column + 1] = (diagonal + usize::from(found != target))
                .min(above + 1)
                .min(distances[column] + 1);
            diagonal = above;
        }
    }
    let rate = distances[expected.len()] as f64 / expected.len() as f64;
    assert!(
        rate <= limit,
        "字错率 {:.2}% 超出门槛 {:.2}%：\n{actual}",
        rate * 100.0,
        limit * 100.0,
    );
}
