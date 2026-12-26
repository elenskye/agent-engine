//! 大表只改几格（`docs/decisions.md`「大表」）：只读、只核对用得着的行，写出来的和整张读的一样（除了没动的行留着
//! 原来的 `spans` 和空白），该拒绝的一样拒绝；没点名的行动了一个字，核对就不过。
//!
//! 真实文件的对拍（手动跑）：
//! `ENGINE_EXCEL_REAL=$PWD/local/excel cargo test --release -p engine-excel --features samples --test cut -- --ignored --nocapture`
#![cfg(feature = "samples")]

mod common;

use common::zip::{part_text as part, with_part};
use engine_excel::edit::{Change, Edit, EditResult, edit, with_big_sheet};
use engine_excel::{Book, Error, Format, Open, SheetKind, samples, verify};
use quick_xml::events::Event;
use std::collections::BTreeMap;
use std::path::Path;

/// 每个部件的字节，照名字。
fn parts(bytes: &[u8]) -> BTreeMap<String, Vec<u8>> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    (0..zip.len())
        .map(|i| {
            let mut f = zip.by_index(i).unwrap();
            let mut b = vec![];
            std::io::Read::read_to_end(&mut f, &mut b).unwrap();
            (f.name().unwrap().to_string(), b)
        })
        .collect()
}

/// 表 XML 的每个标签和字：行上的 `spans`、行和行之间的空白不算，空行写成一种。
fn plain(xml: &str) -> Vec<String> {
    let mut r = quick_xml::Reader::from_str(xml);
    let mut out: Vec<String> = vec![];
    loop {
        let at = r.buffer_position() as usize;
        let event = r.read_event().unwrap();
        let raw = &xml[at..r.buffer_position() as usize];
        match event {
            Event::Eof => return out,
            Event::Start(e) | Event::Empty(e) if e.local_name().as_ref() == "row" => {
                let mut attrs: Vec<String> = e
                    .attributes()
                    .flatten()
                    .filter(|a| a.key.as_ref() != "spans")
                    .map(|a| format!("{}={}", a.key.as_ref(), a.value))
                    .collect();
                attrs.sort();
                out.push(format!("row {}", attrs.join(" ")));
            }
            Event::End(e) if e.local_name().as_ref() == "row" => {}
            Event::Text(_) if raw.trim().is_empty() => {}
            _ => out.push(raw.to_string()),
        }
    }
}

/// 两种读法各改一遍：结果要一样；交出的文件照整份核对，过不过也一样（带前缀的样本没先改写，两边都不过）。
fn both(bytes: &[u8], name: &str, request: &Edit) -> Result<EditResult, Error> {
    let open = Open::new(name);
    let whole = with_big_sheet(usize::MAX, || edit(bytes, &open, request));
    let less = with_big_sheet(0, || edit(bytes, &open, request));
    let (whole, less) = match (whole, less) {
        (Ok(a), Ok(b)) => (a, b),
        (Err(a), Err(b)) => {
            assert_eq!(a, b, "{name} {request:?}");
            return Err(a);
        }
        (a, b) => panic!("{name} {request:?}：整张 {:?}，局部 {:?}", a.err(), b.err()),
    };
    assert_eq!(whole.rejected, less.rejected, "{name} {request:?}");
    assert_eq!(whole.preview, less.preview, "{name} {request:?}");
    assert_eq!(whole.warnings, less.warnings, "{name} {request:?}");
    let (Some(a), Some(b)) = (&whole.bytes, &less.bytes) else {
        assert_eq!(whole.bytes.is_some(), less.bytes.is_some());
        return Ok(less);
    };
    let checked = with_big_sheet(usize::MAX, || verify::compare(bytes, b, request, &open));
    let was = with_big_sheet(usize::MAX, || verify::compare(bytes, a, request, &open));
    assert_eq!(checked, was, "{name} {request:?}");
    let (a, b) = (parts(a), parts(b));
    assert!(a.keys().eq(b.keys()));
    for (part, x) in &a {
        let y = &b[part];
        if x != y {
            assert!(part.contains("sheet"), "{name} {part} 不一样");
            let (x, y) = (str::from_utf8(x).unwrap(), str::from_utf8(y).unwrap());
            assert!(plain(x) == plain(y), "{name} {part} 不一样 {request:?}");
        }
    }
    Ok(less)
}

/// 一份文件要试的改动：每张表开头、中间、最后几行和表外的格子，换着写数、字、公式、百分比、清空。
fn tries(bytes: &[u8], name: &str) -> Vec<Change> {
    let book = Book::open(bytes, &Open::new(name)).unwrap();
    let outline = book.outline().unwrap();
    let values = ["12.5", "'新的字", "=1+1", "", "30%", "2026-01-02"];
    let mut out = vec![];
    for s in outline
        .sheets
        .iter()
        .filter(|s| s.kind == SheetKind::Worksheet)
    {
        let (last, wide) = (s.last_row.max(1), s.last_col.max(1));
        let mut rows = vec![1, 2, 3, 5, last / 2 + 1, last, last + 3];
        rows.sort_unstable();
        rows.dedup();
        for (k, row) in rows.into_iter().enumerate() {
            for (j, col) in [1, wide / 2 + 1, wide + 1].into_iter().enumerate() {
                out.push(Change {
                    sheet: s.name.clone(),
                    cell: engine_excel::addr::cell_name(col, row),
                    value: values[(k * 2 + j) % values.len()].into(),
                });
            }
        }
    }
    out.dedup_by(|a, b| a.sheet == b.sheet && a.cell == b.cell);
    out
}

fn cells(changes: Vec<Change>) -> Edit {
    Edit {
        changes,
        ..Edit::default()
    }
}

#[test]
fn samples_come_out_the_same_either_way() {
    let mut done = 0;
    for s in samples::all() {
        let open = Open::new(s.path);
        let xlsx = matches!(
            engine_excel::sniff(&s.bytes, s.path),
            Ok(Format::Xlsx | Format::Xlsm)
        );
        if !xlsx || Book::open(&s.bytes, &open).is_err() {
            continue;
        }
        let mut good = vec![];
        let ok = |list: &[Change]| {
            both(&s.bytes, s.path, &cells(list.to_vec())).is_ok_and(|r| r.bytes.is_some())
        };
        for some in tries(&s.bytes, s.path).chunks(6) {
            // 有一处拒绝就整批不交：再一处一处试
            let one_by_one = !ok(some);
            good.extend(
                some.iter()
                    .filter(|c| !one_by_one || ok(std::slice::from_ref(c)))
                    .cloned(),
            );
        }
        // 能改的一批一起改
        let all = both(&s.bytes, s.path, &cells(good.clone()));
        done += usize::from(!good.is_empty() && all.is_ok_and(|r| r.bytes.is_some()));
    }
    assert!(done > 5, "{done}");
}

#[test]
fn a_touched_row_that_nobody_asked_for_fails_the_check() {
    let source = samples::big_xlsx(60, 4);
    let book = Book::open(&source, &Open::new("大.xlsx")).unwrap();
    let request = cells(vec![Change {
        sheet: book.sheets[0].name.clone(),
        cell: "B7".into(),
        value: "123".into(),
    }]);
    let open = Open::new("大.xlsx");
    with_big_sheet(0, || {
        let out = edit(&source, &open, &request).unwrap().bytes.unwrap();
        verify::compare(&source, &out, &request, &open).unwrap();
        let name = "xl/worksheets/sheet1.xml";
        let xml = part(&out, name);
        let row = |r: u32| {
            let from = xml.find(&format!("<row r=\"{r}\"")).unwrap();
            let to = from + xml[from..].find("</row>").unwrap() + 6;
            &xml[from..to]
        };
        let cell = {
            let r = row(40);
            let from = r.find("<v>").unwrap();
            r[from..from + r[from..].find("</v>").unwrap() + 4].to_string()
        };
        for (what, bad) in [
            (
                "改了别的行",
                xml.replace(row(40), &row(40).replace(&cell, "<v>7777</v>")),
            ),
            ("少一行", xml.replace(row(40), "")),
            ("没改点名的", xml.replace("<v>123</v>", "<v>124</v>")),
        ] {
            assert_ne!(bad, xml, "{what}");
            assert!(
                verify::compare(&source, &with_part(&out, name, &bad), &request, &open).is_err(),
                "{what}"
            );
        }
    });
}

#[test]
#[ignore = "要 local/excel 的真实文件"]
fn real_files_come_out_the_same_either_way() {
    let root = std::env::var("ENGINE_EXCEL_REAL").expect("ENGINE_EXCEL_REAL=<目录>");
    let mut stack = vec![Path::new(&root).to_path_buf()];
    let (mut files, mut same, mut refused) = (0, 0, 0);
    while let Some(dir) = stack.pop() {
        for e in std::fs::read_dir(dir).unwrap().flatten() {
            let path = e.path();
            if path.is_dir() {
                stack.push(path);
                continue;
            }
            let name = path.file_name().unwrap().to_string_lossy().to_string();
            let bytes = std::fs::read(&path).unwrap();
            let xlsx = matches!(
                engine_excel::sniff(&bytes, &name),
                Ok(Format::Xlsx | Format::Xlsm)
            );
            if !xlsx || Book::open(&bytes, &Open::new(&name)).is_err() {
                continue;
            }
            files += 1;
            // 大文件整张读一次要几秒：一批一起改，不逐个试
            let list = tries(&bytes, &name);
            let step = if bytes.len() > 1_000_000 { 7 } else { 3 };
            for some in list.chunks(step) {
                match both(&bytes, &name, &cells(some.to_vec())) {
                    Ok(r) if r.bytes.is_some() => same += 1,
                    _ => refused += 1,
                }
            }
        }
    }
    println!("{files} 份，{same} 批交文件、两种读法一样，{refused} 批两边一样拒绝");
}
