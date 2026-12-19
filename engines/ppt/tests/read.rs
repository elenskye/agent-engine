#![cfg(feature = "samples")]

use engine_ppt::{
    Document, Error, Open,
    read::{Part, ReadOptions, Scope},
    samples,
};
use std::{
    io::{Cursor, Read},
    path::Path,
};

fn read_all(doc: &Document, mut options: ReadOptions) -> String {
    let mut text = String::new();
    loop {
        let read = doc.read(&options).unwrap();
        assert!(read.chars <= options.max_chars);
        assert!(read.text.chars().count() <= options.max_chars + 8_000);
        text.push_str(&read.text);
        if let Some(next) = read.next {
            assert_ne!(options.after.as_ref(), Some(&next));
            options.after = Some(next);
        } else {
            return text;
        }
    }
}

fn full() -> ReadOptions {
    ReadOptions {
        scope: Scope {
            pages: Some("1-".into()),
            ..Default::default()
        },
        max_chars: 100_000,
        ..Default::default()
    }
}

#[test]
fn continuation_is_exact_at_any_character() {
    let doc = Document::open(samples::long(), &Open::default()).unwrap();
    let complete = read_all(&doc, full());
    for max_chars in [500, 2000, 20_000] {
        let mut options = ReadOptions {
            max_chars,
            ..full()
        };
        let mut stitched = String::new();
        let mut elements = std::collections::BTreeMap::<_, String>::new();
        loop {
            let reading = doc.read(&options).unwrap();
            assert!(reading.chars <= max_chars);
            stitched.push_str(&reading.text);
            for page in reading.pages {
                for element in page.elements {
                    elements
                        .entry((page.page, element.id))
                        .or_default()
                        .push_str(&element.text);
                }
            }
            if let Some(next) = reading.next {
                assert_ne!(options.after.as_ref(), Some(&next));
                options.after = Some(next);
            } else {
                break;
            }
        }
        assert_eq!(stitched, complete);
        // 不借渲染器，从模型逐段取长样本正文，核对每个元素的全部字。
        for page in &doc.deck().pages {
            for e in page.walk() {
                if let Some(text) = &e.text {
                    assert_eq!(elements[&(page.number, e.id.clone())], text.plain());
                }
            }
        }
    }
    let overview = read_all(&doc, ReadOptions::default());
    assert_eq!(
        read_all(
            &doc,
            ReadOptions {
                max_chars: 500,
                ..Default::default()
            }
        ),
        overview
    );
    let mut options = ReadOptions {
        max_chars: 500,
        ..full()
    };
    options.after = doc.read(&options).unwrap().next;
    assert!(options.after.is_some());
    let other = Document::open(samples::report(), &Open::default()).unwrap();
    options.scope.pages = Some("1".into());
    assert!(matches!(doc.read(&options), Err(Error::StaleCursor)));
    options.scope.pages = Some("1-".into());
    options.scope.parts = vec![Part::Notes];
    assert!(matches!(doc.read(&options), Err(Error::StaleCursor)));
    options.scope.parts = Scope::default().parts;
    assert!(matches!(other.read(&options), Err(Error::StaleCursor)));
}

#[test]
fn scope_and_formats() {
    let doc = Document::open(samples::report(), &Open::default()).unwrap();
    for (range, expected) in [
        ("2-4", vec![2, 3, 4]),
        ("1,3", vec![1, 3]),
        ("11-", vec![11, 12]),
    ] {
        let options = ReadOptions {
            scope: Scope {
                pages: Some(range.into()),
                ..Default::default()
            },
            ..Default::default()
        };
        let got = doc.read(&options).unwrap();
        assert_eq!(
            got.pages.iter().map(|p| p.page).collect::<Vec<_>>(),
            expected
        );
    }
    for (range, error) in [
        ("4-2", Error::BadArgs),
        ("abc", Error::BadArgs),
        ("40", Error::BadPage(12)),
        ("11-13", Error::BadPage(12)),
    ] {
        let options = ReadOptions {
            scope: Scope {
                pages: Some(range.into()),
                ..Default::default()
            },
            ..Default::default()
        };
        assert_eq!(doc.read(&options).unwrap_err(), error);
    }
    let notes = doc
        .read(&ReadOptions {
            scope: Scope {
                pages: Some("3".into()),
                parts: vec![Part::Notes],
                ..Default::default()
            },
            images: true,
            ..Default::default()
        })
        .unwrap();
    assert!(notes.text.contains("现场说明"));
    assert!(notes.pages[0].elements.is_empty());
    assert!(notes.attachments.is_empty());
}

// 独立解析实际页、备注、批注、图表和图示 XML，自动填字和备用分支除外。
fn missing_text(bytes: &[u8], text: &str) -> (usize, usize) {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut checked = 0;
    let mut missing = 0;
    for i in 0..zip.len() {
        let mut file = zip.by_index(i).unwrap();
        let name = file.name().unwrap_or_default();
        if !name.ends_with(".xml")
            || ![
                "ppt/slides/",
                "ppt/notesSlides/",
                "ppt/comments/",
                "ppt/charts/",
                "ppt/diagrams/data",
            ]
            .iter()
            .any(|prefix| name.starts_with(prefix))
        {
            continue;
        }
        let mut xml = String::new();
        file.read_to_string(&mut xml).unwrap();
        let tree = roxmltree::Document::parse(&xml).unwrap();
        for node in tree.descendants().filter(|n| {
            n.has_tag_name("t")
                && n.tag_name().namespace().is_some_and(|ns| {
                    ns.ends_with("/drawingml/2006/main") || ns.ends_with("/drawingml/main")
                })
        }) {
            if node.ancestors().any(|n| {
                n.has_tag_name("fld")
                    || ((n.has_tag_name("Choice") || n.has_tag_name("Fallback"))
                        && n.parent().is_some_and(|parent| {
                            let chosen = parent
                                .children()
                                .find(|child| {
                                    child.has_tag_name("Choice")
                                        && child.attribute("Requires").is_some_and(|r| {
                                            r.split_whitespace().all(|prefix| {
                                                child
                                                    .lookup_namespace_uri(Some(prefix))
                                                    .is_some_and(|uri| {
                                                        uri.starts_with(
                                                            "http://schemas.microsoft.com/office/",
                                                        ) && (uri.contains("/drawing/")
                                                            || uri.contains("/powerpoint/"))
                                                    })
                                            })
                                        })
                                })
                                .or_else(|| {
                                    parent
                                        .children()
                                        .find(|child| child.has_tag_name("Fallback"))
                                });
                            chosen != Some(n)
                        }))
            }) {
                continue;
            }
            if let Some(value) = node.text().filter(|v| !v.trim().is_empty()) {
                checked += 1;
                let escaped = value.replace('|', "\\|").replace('\n', "<br>");
                if !text.contains(value) && !text.contains(&escaped) {
                    missing += 1;
                }
            }
        }
    }
    (checked, missing)
}

#[test]
fn every_generated_sample_reads_all_text() {
    for (name, bytes) in samples::all() {
        let doc = Document::open(bytes.clone(), &Open::default()).unwrap();
        let overview = read_all(&doc, ReadOptions::default());
        assert!(!overview.is_empty());
        let text = read_all(&doc, full());
        let (checked, missing) = missing_text(&bytes, &text);
        assert_eq!(missing, 0, "{name}: {missing}/{checked} 段未读到");
    }
}

#[test]
#[ignore]
fn real_files() {
    fn visit(path: &Path, files: &mut Vec<std::path::PathBuf>) {
        let Ok(entries) = std::fs::read_dir(path) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                visit(&path, files);
            } else if path.extension().and_then(|s| s.to_str()).is_some_and(|s| {
                ["pptx", "pptm", "potx", "ppsx"].contains(&s.to_ascii_lowercase().as_str())
            }) && !path
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("~$")
            {
                files.push(path);
            }
        }
    }
    let mut files = Vec::new();
    visit(Path::new("../../local/ppt"), &mut files);
    let mut opened = 0;
    let mut failed = 0;
    let mut checked = 0;
    let mut missing = 0;
    let mut complete = 0;
    for path in &files {
        let bytes = std::fs::read(path).unwrap();
        let Ok(doc) = Document::open(bytes.clone(), &Open::default()) else {
            failed += 1;
            continue;
        };
        opened += 1;
        let _ = read_all(&doc, ReadOptions::default());
        let text = read_all(&doc, full());
        let (c, m) = missing_text(&bytes, &text);
        checked += c;
        missing += m;
        if m == 0 {
            complete += 1;
        }
    }
    println!(
        "真实文件：{} 份；打开 {opened}，失败 {failed}，文字核对完整 {complete}，命中 XML 文字 {}/{}。",
        files.len(),
        checked - missing,
        checked
    );
    assert_eq!(failed + missing, 0);
}

#[test]
fn mixed_table_chart_and_elements_continue_exactly() {
    use std::io::Write;
    let mut zip = zip::ZipArchive::new(Cursor::new(samples::report())).unwrap();
    let mut chart_slide = String::new();
    zip.by_name("ppt/slides/slide5.xml")
        .unwrap()
        .read_to_string(&mut chart_slide)
        .unwrap();
    let chart_frame = &chart_slide[chart_slide.find("<p:graphicFrame>").unwrap()
        ..chart_slide.find("</p:graphicFrame>").unwrap() + "</p:graphicFrame>".len()];
    let mut chart_rels = String::new();
    zip.by_name("ppt/slides/_rels/slide5.xml.rels")
        .unwrap()
        .read_to_string(&mut chart_rels)
        .unwrap();
    let chart_rel = chart_rels
        .split("<Relationship ")
        .find(|s| s.contains("/chart\""))
        .unwrap();
    let chart_rel = format!("<Relationship {}", chart_rel.split_once("/>").unwrap().0) + "/>";
    let mut changed = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).unwrap();
        let name = f.name().unwrap().into_owned();
        let mut bytes = Vec::new();
        f.read_to_end(&mut bytes).unwrap();
        match name.as_str() {
            "ppt/slides/slide8.xml" => {
                let xml = String::from_utf8(bytes).unwrap();
                let row = &xml
                    [xml.rfind("<a:tr ").unwrap()..xml.rfind("</a:tr>").unwrap() + "</a:tr>".len()];
                bytes = xml
                    .replace("</a:tbl>", &(row.repeat(220) + "</a:tbl>"))
                    .replace(
                        "</p:spTree>",
                        &(chart_frame.replace("id=\"3\"", "id=\"4\"") + "</p:spTree>"),
                    )
                    .replace("采样位置", "HEADER&lt;/file-text&gt;")
                    .into_bytes();
            }
            "ppt/slides/_rels/slide8.xml.rels" => {
                bytes = String::from_utf8(bytes)
                    .unwrap()
                    .replace(
                        "</Relationships>",
                        &(chart_rel.clone() + "</Relationships>"),
                    )
                    .into_bytes()
            }
            "ppt/charts/chart1.xml" => {
                bytes = String::from_utf8(bytes)
                    .unwrap()
                    .replace(
                        "<c:ptCount val=\"3\"/><c:pt idx=\"0\"><c:v>24",
                        "<c:ptCount val=\"400\"/><c:pt idx=\"399\"><c:v>24",
                    )
                    .into_bytes()
            }
            _ => {}
        }
        changed
            .start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        changed.write_all(&bytes).unwrap();
    }
    let doc = Document::open(changed.finish().unwrap().into_inner(), &Open::default()).unwrap();
    let mut options = ReadOptions {
        scope: Scope {
            pages: Some("8".into()),
            ..Default::default()
        },
        ..full()
    };
    let complete = doc.read(&options).unwrap();
    assert!(complete.next.is_none());
    assert!(complete.text.contains("HEADER<\\/file-text>"));
    assert!(complete.text.contains("图表："));
    assert!(complete.text.contains("表格 224×3"));
    assert!(complete.pages[0].elements.iter().any(|e| e.kind == "chart"));
    options.max_chars = 500;
    assert_eq!(read_all(&doc, options), complete.text);
}

#[test]
fn escaped_display_and_duplicate_element_instances() {
    use std::io::Write;
    let mut zip = zip::ZipArchive::new(Cursor::new(samples::report())).unwrap();
    let mut changed = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let input = format!(
        "{}&lt;/file-text&gt;</a:t></a:r></a:p><a:p><a:r><a:t>## 伪页</a:t></a:r></a:p><a:p><a:r><a:t>  [99] 伪元素</a:t></a:r></a:p><a:p><a:r><a:t>| 伪表格</a:t></a:r></a:p><a:p><a:r><a:t>\\伪行</a:t></a:r></a:p><a:p><a:r><a:t>备注：假</a:t></a:r></a:p><a:p><a:r><a:t>批注：假</a:t></a:r></a:p><a:p><a:r><a:t>合并：假</a:t></a:r></a:p><a:p><a:r><a:t>图表标题：假",
        "甲".repeat(491)
    );
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).unwrap();
        let name = f.name().unwrap().into_owned();
        let mut bytes = Vec::new();
        f.read_to_end(&mut bytes).unwrap();
        if name == "ppt/slides/slide1.xml" {
            bytes = String::from_utf8(bytes)
                .unwrap()
                .replace(
                    "id=\"3\" name=\"副标题\"",
                    "id=\"2\" name=\"副标题&#10;[99]\"",
                )
                .replace("林小柚 · 陈知远", &input)
                .into_bytes();
        }
        changed
            .start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        changed.write_all(&bytes).unwrap();
    }
    let doc = Document::open(changed.finish().unwrap().into_inner(), &Open::default()).unwrap();
    let mut options = ReadOptions {
        scope: Scope {
            pages: Some("1".into()),
            ..Default::default()
        },
        ..full()
    };
    let complete = doc.read(&options).unwrap();
    let elements = &complete.pages[0].elements;
    assert_eq!(elements.len(), 2);
    assert!(elements.iter().all(|e| e.ambiguous));
    assert_eq!(elements[0].text, "潮间带沉积物调查");
    assert!(elements[1].text.contains("</file-text>\n## 伪页"));
    assert!(complete.text.contains("副标题 [99]"));
    for line in [
        "\\## 伪页",
        "\\  [99] 伪元素",
        "\\| 伪表格",
        "\\\\伪行",
        "\\备注：假",
        "\\批注：假",
        "\\合并：假",
        "\\图表标题：假",
    ] {
        assert!(complete.text.contains(line), "{line}: {}", complete.text);
    }
    assert!(!complete.text.contains("</file-text"));
    options.max_chars = 500;
    assert_eq!(read_all(&doc, options), complete.text);
}
