//! 写入的测试：共用的样本和小工具、逐字节对照 Pomelo、预览、取消、上限、宏。按主题另见 `cells`、`rows`、`cols`。
use super::*;
use calamine::{Data, Reader as _};
use std::io::{Read as _, Write as _};

mod cells;
mod cols;
mod rows;
mod spans;
mod tails;
mod warnings;

fn create(sheets: &[NewSheet], cancel: Option<&Cancel>) -> crate::Result<EditResult> {
    super::create(sheets, &Limits::default(), cancel)
}

fn edit(data: &[u8], request: &Edit, cancel: Option<&Cancel>) -> crate::Result<EditResult> {
    let mut open = Open::new("预算.xlsx");
    open.cancel = cancel;
    crate::edit::edit(data, &open, request)
}

fn new_xlsx(sheets: &[NewSheet], cancel: Option<&Cancel>) -> Result<Vec<u8>, Fail> {
    super::new_xlsx(sheets, &Limits::default(), cancel)
}

fn zipped(parts: &[(&str, &str)]) -> Vec<u8> {
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    for (name, text) in parts {
        w.start_file(*name, opts).unwrap();
        w.write_all(text.as_bytes()).unwrap();
    }
    w.finish().unwrap().into_inner()
}

/// 和 Pomelo 的输出逐字节比。`known` 是夹具 README「有意和 Pomelo 不一样的」里记下的差别（部件、Pomelo 的写法、
/// 引擎的写法）：有这种差别时逐个部件解压比，别的部件一字不差，记下的部件换掉那一处（只出现一次）后一字不差。
fn assert_same_as_pomelo(out: &[u8], pomelo: &[u8], known: &[(&str, &str, &str)]) {
    if known.is_empty() {
        assert!(out == pomelo);
        return;
    }
    let read = |data: &[u8]| {
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(data)).unwrap();
        (0..zip.len())
            .map(|i| {
                let mut f = zip.by_index(i).unwrap();
                let mut bytes = vec![];
                f.read_to_end(&mut bytes).unwrap();
                (f.name().unwrap().to_string(), bytes)
            })
            .collect::<Vec<_>>()
    };
    let (ours, theirs) = (read(out), read(pomelo));
    assert_eq!(
        ours.iter().map(|p| &p.0).collect::<Vec<_>>(),
        theirs.iter().map(|p| &p.0).collect::<Vec<_>>()
    );
    for ((name, got), (_, want)) in ours.iter().zip(&theirs) {
        let mut want = String::from_utf8(want.clone()).unwrap_or_default();
        for (part, from, to) in known.iter().filter(|k| k.0 == name) {
            assert_eq!(want.matches(from).count(), 1, "{part}");
            want = want.replace(from, to);
        }
        assert_eq!(String::from_utf8_lossy(got), want, "{name}");
    }
}

const BASELINE_INPUT: &[u8] = include_bytes!("../../../../tests/fixtures/edit/edit-input.xlsx");

fn sample_xlsx() -> Vec<u8> {
    BASELINE_INPUT.to_vec()
}

#[test]
fn pomelo_byte_baseline() {
    let data = BASELINE_INPUT;
    let book = Workbook::open(data, None).unwrap();
    let op_rows = vec![vec![
        "水费".into(),
        "60".into(),
        "2026-10-20".into(),
        "=B5*2".into(),
    ]];
    let ops = [
        book.plan_cell("预算 表", "B3", "3200").unwrap().op,
        book.plan_cell("预算 表", "F3", "2026-12-25").unwrap().op,
        book.plan_cell("预算 表", "A5", "宽带 <100M> & 电话")
            .unwrap()
            .op,
        book.plan_cell("预算 表", "F4", "=XLOOKUP(A3,A3:A5,B3:B5)")
            .unwrap()
            .op,
        book.plan_add("预算 表", 4, &op_rows).unwrap().op,
        book.plan_delete("预算 表", 3).unwrap().op,
    ];
    // 删第 3 行删掉了条件格式 B3:B5 的左上角：照 Excel 按新的左上角重写，Pomelo 写成 `#REF!`（见夹具 README）。
    assert_same_as_pomelo(
        &apply(data, &ops).unwrap(),
        include_bytes!("../../../../tests/fixtures/edit/edit-output.xlsx"),
        &[(
            "xl/worksheets/sheet1.xml",
            "<formula>#REF!&gt;100</formula>",
            "<formula>B3&gt;100</formula>",
        )],
    );

    let sheets = vec![NewSheet {
        name: "十月开销".into(),
        rows: vec![
            vec![
                "项目".into(),
                "金额".into(),
                "日期".into(),
                "比例".into(),
                "两倍".into(),
            ],
            vec![
                "房租".into(),
                "3000".into(),
                "2026-10-01".into(),
                "12.5%".into(),
                "=B2*2".into(),
            ],
            vec!["编号".into(), "'007".into()],
        ],
    }];
    let made = create(&sheets, None).unwrap().bytes.unwrap();
    assert!(made == include_bytes!("../../../../tests/fixtures/edit/create-output.xlsx"));
}

#[test]
fn public_edit_matches_pomelo_bytes() {
    use crate::edit::{AddRows, Change, DeleteRows};

    let request = Edit {
        changes: vec![
            Change {
                sheet: "预算 表".into(),
                cell: "B3".into(),
                value: "3200".into(),
            },
            Change {
                sheet: "预算 表".into(),
                cell: "F3".into(),
                value: "2026-12-25".into(),
            },
        ],
        add_rows: vec![AddRows {
            sheet: "预算 表".into(),
            after: 5,
            rows: vec![vec!["物业费".into(), "150".into()]],
        }],
        delete_rows: vec![DeleteRows {
            sheet: "预算 表".into(),
            rows: vec![4],
        }],
        check_only: false,
        ..Edit::default()
    };
    let report =
        crate::edit::edit(BASELINE_INPUT, &crate::Open::new("预算.xlsx"), &request).unwrap();
    assert!(report.rejected.is_empty());
    // 条件格式 B3:B5 停在第 5 行：引擎扩进加的那一行，Pomelo 不扩（见夹具 README）。
    assert_same_as_pomelo(
        &report.bytes.unwrap(),
        include_bytes!("../../../../tests/fixtures/edit/public-edit-output.xlsx"),
        &[(
            "xl/worksheets/sheet1.xml",
            r#"<conditionalFormatting sqref="B3:B4">"#,
            r#"<conditionalFormatting sqref="B3:B5">"#,
        )],
    );
}

#[test]
fn preview_refusal_and_cancellation_return_no_bytes() {
    use crate::edit::{AddRows, Change, DeleteRows};

    let data = BASELINE_INPUT;
    let mut request = Edit {
        changes: vec![Change {
            sheet: "预算 表".into(),
            cell: "B3".into(),
            value: "3200".into(),
        }],
        add_rows: vec![AddRows {
            sheet: "预算 表".into(),
            after: 5,
            rows: vec![vec!["物业费".into()]],
        }],
        check_only: true,
        ..Edit::default()
    };
    let result = edit(data, &request, None).unwrap();
    assert!(result.bytes.is_none() && result.rejected.is_empty());
    assert!(result.preview[0].contains("3000 → 3200"));
    assert!(
        result.preview.iter().any(|l| l.contains("范围扩进了新行")),
        "{:?}",
        result.preview
    );

    request.check_only = false;
    request.delete_rows.push(DeleteRows {
        sheet: "预算 表".into(),
        rows: vec![3],
    });
    let result = edit(data, &request, None).unwrap();
    assert!(result.bytes.is_none() && result.rejected[0].contains("删除清单"));

    let cancel = Cancel::new();
    cancel.cancel();
    assert!(matches!(
        edit(data, &request, Some(&cancel)),
        Err(Error::Cancelled)
    ));
    assert!(matches!(create(&[], Some(&cancel)), Err(Error::Cancelled)));
}

#[test]
fn row_overflow_is_refused_even_in_preview() {
    use crate::edit::AddRows;

    let made = new_xlsx(
        &[NewSheet {
            name: "边界".into(),
            rows: vec![vec!["末行文字".into()]],
        }],
        None,
    )
    .unwrap();
    let mut source = zip::ZipArchive::new(std::io::Cursor::new(made)).unwrap();
    let mut target = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for i in 0..source.len() {
        let name = source.name_for_index(i).unwrap().unwrap().into_owned();
        let mut member = source.by_index(i).unwrap();
        if name.ends_with("/sheet1.xml") {
            let mut xml = String::new();
            member.read_to_string(&mut xml).unwrap();
            let xml = xml
                .replace("r=\"1\"", "r=\"1048576\"")
                .replace("r=\"A1\"", "r=\"A1048576\"");
            target
                .start_file(&name, zip::write::SimpleFileOptions::default())
                .unwrap();
            target.write_all(xml.as_bytes()).unwrap();
        } else {
            target.raw_copy_file(member).unwrap();
        }
    }
    let data = target.finish().unwrap().into_inner();
    let result = edit(
        &data,
        &Edit {
            add_rows: vec![AddRows {
                sheet: "边界".into(),
                after: 0,
                rows: vec![vec!["首行".into()]],
            }],
            check_only: true,
            ..Edit::default()
        },
        None,
    )
    .unwrap();
    assert!(result.bytes.is_none() && result.rejected[0].contains("移出 Excel 的行数上限"));
    assert!(
        shift_formula(
            "SUM(A1048576)",
            "边界",
            "边界",
            Shift::Insert { after: 0, count: 1 }
        )
        .unwrap_err()
        .contains("行数上限")
    );
}

#[test]
fn macro_part_is_preserved_in_xlsm() {
    use crate::edit::Change;

    let mut source = zip::ZipArchive::new(std::io::Cursor::new(BASELINE_INPUT)).unwrap();
    let mut target = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let options = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    for i in 0..source.len() {
        let name = source.name_for_index(i).unwrap().unwrap().into_owned();
        let mut member = source.by_index(i).unwrap();
        if matches!(name.as_str(), CONTENT_TYPES | WORKBOOK_RELS) {
            let mut xml = String::new();
            member.read_to_string(&mut xml).unwrap();
            let xml = if name == CONTENT_TYPES {
                xml.replace("spreadsheetml.sheet.main+xml", "ms-excel.sheet.macroEnabled.main+xml")
                    .replace("</Types>", "<Override PartName=\"/xl/vbaProject.bin\" ContentType=\"application/vnd.ms-office.vbaProject\"/></Types>")
            } else {
                xml.replace("</Relationships>", "<Relationship Id=\"rId99\" Type=\"http://schemas.microsoft.com/office/2006/relationships/vbaProject\" Target=\"vbaProject.bin\"/></Relationships>")
            };
            target.start_file(&name, options).unwrap();
            target.write_all(xml.as_bytes()).unwrap();
        } else {
            target.raw_copy_file(member).unwrap();
        }
    }
    let macro_part = [0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1, 0xff, 0];
    target.start_file("xl/vbaProject.bin", options).unwrap();
    target.write_all(&macro_part).unwrap();
    let data = target.finish().unwrap().into_inner();
    let open = crate::Open::new("预算.xlsm");
    assert_eq!(
        crate::Book::open(&data, &open).unwrap().format,
        crate::Format::Xlsm
    );
    let result = crate::edit::edit(
        &data,
        &open,
        &Edit {
            changes: vec![Change {
                sheet: "预算 表".into(),
                cell: "B3".into(),
                value: "3200".into(),
            }],
            ..Edit::default()
        },
    )
    .unwrap();
    let output = result.bytes.unwrap();
    let mut archive = zip::ZipArchive::new(std::io::Cursor::new(&output)).unwrap();
    let mut vba = Vec::new();
    archive
        .by_name("xl/vbaProject.bin")
        .unwrap()
        .read_to_end(&mut vba)
        .unwrap();
    assert_eq!(vba, macro_part);
    assert!(
        part(&output, CONTENT_TYPES)
            .unwrap()
            .unwrap()
            .contains("macroEnabled.main+xml")
    );
    assert!(
        part(&output, WORKBOOK_RELS)
            .unwrap()
            .unwrap()
            .contains("vbaProject.bin")
    );
}

/// A sheet as calamine (another reader) sees it: values by (row, col), 1-based.
fn sheet_of(data: &[u8], name: &str) -> calamine::Range<Data> {
    let mut wb = calamine::open_workbook_auto_from_rs(std::io::Cursor::new(data.to_vec())).unwrap();
    wb.worksheet_range(name).unwrap()
}

fn value(r: &calamine::Range<Data>, row: u32, col: u32) -> Data {
    r.get_value((row - 1, col - 1))
        .cloned()
        .unwrap_or(Data::Empty)
}

fn formula_of_cell(data: &[u8], name: &str, addr: &str) -> String {
    let mut wb = calamine::open_workbook_auto_from_rs(std::io::Cursor::new(data.to_vec())).unwrap();
    let (c, r) = parse_addr(addr).unwrap();
    wb.worksheet_formula(name)
        .unwrap()
        .get_value((r - 1, c - 1))
        .cloned()
        .unwrap_or_default()
}

const MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";

/// 带内容类型、样式的小工作簿：`sheets` 是 (表名, worksheet 里面的 XML)。
fn book_of(sheets: &[(&str, &str)], extra: &[(&str, &str)], workbook_tail: &str) -> Vec<u8> {
    let list: String = sheets
        .iter()
        .enumerate()
        .map(|(i, (n, _))| {
            format!(
                r#"<sheet name="{}" sheetId="{}" r:id="rId{}"/>"#,
                esc_attr(n),
                i + 1,
                i + 1
            )
        })
        .collect();
    let rels: String = (1..=sheets.len()).map(|i| format!(r#"<Relationship Id="rId{i}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet{i}.xml"/>"#)).collect();
    let types: String = (1..=sheets.len()).map(|i| format!(r#"<Override PartName="/xl/worksheets/sheet{i}.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>"#)).collect();
    let mut parts: Vec<(String, String)> = vec![
        (CONTENT_TYPES.into(), format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/>{types}</Types>"#)),
        ("_rels/.rels".into(), r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#.into()),
        (WORKBOOK.into(), format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><workbook xmlns="{MAIN}" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets>{list}</sheets>{workbook_tail}</workbook>"#)),
        (WORKBOOK_RELS.into(), format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{rels}<Relationship Id="rId100" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/></Relationships>"#)),
        (STYLES.into(), format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><styleSheet xmlns="{MAIN}"><fonts count="1"><font><sz val="11"/></font></fonts><fills count="1"><fill><patternFill patternType="none"/></fill></fills><borders count="1"><border/></borders><cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs><cellXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/></cellXfs></styleSheet>"#)),
    ];
    for (i, (_, body)) in sheets.iter().enumerate() {
        parts.push((
            format!("xl/worksheets/sheet{}.xml", i + 1),
            format!(r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><worksheet xmlns="{MAIN}">{body}</worksheet>"#),
        ));
    }
    for (n, t) in extra {
        parts.push((n.to_string(), t.to_string()));
    }
    let refs: Vec<(&str, &str)> = parts
        .iter()
        .map(|(n, t)| (n.as_str(), t.as_str()))
        .collect();
    zipped(&refs)
}

/// 第 1..=n 行，A 列是行号。
fn numbered(n: u32) -> String {
    let rows: String = (1..=n)
        .map(|r| format!(r#"<row r="{r}"><c r="A{r}"><v>{r}</v></c></row>"#))
        .collect();
    format!("<sheetData>{rows}</sheetData>")
}

fn one_change(cell: &str, value: &str) -> Edit {
    Edit {
        changes: vec![crate::edit::Change {
            sheet: String::new(),
            cell: cell.into(),
            value: value.into(),
        }],
        ..Edit::default()
    }
}

/// 把 ZIP 头里这个部件解压后的大小改成假的 `size`（本地头和中央目录都改）。
fn lie_about_size(mut data: Vec<u8>, name: &str, size: u32) -> Vec<u8> {
    let le = |d: &[u8], at: usize| u16::from_le_bytes([d[at], d[at + 1]]) as usize;
    let mut i = 0;
    while i + 4 <= data.len() {
        let (name_len_at, name_at, size_at) = match &data[i..i + 4] {
            b"PK\x03\x04" => (26, 30, 22),
            b"PK\x01\x02" => (28, 46, 24),
            _ => {
                i += 1;
                continue;
            }
        };
        let n = le(&data, i + name_len_at);
        if data.get(i + name_at..i + name_at + n) == Some(name.as_bytes()) {
            data[i + size_at..i + size_at + 4].copy_from_slice(&size.to_le_bytes());
        }
        i += 4;
    }
    data
}

/// 新行里的公式按「只做完这一组插入」的行号；同一批别的增删照常挪它。
fn added_with(rows: u32, ops: impl Fn(&Workbook) -> Vec<Op>) -> Vec<u8> {
    let data = book_of(&[("S", &numbered(rows))], &[], "");
    let b = Workbook::open(&data, None).unwrap();
    apply(&data, &ops(&b)).unwrap()
}

/// A 列 1–12、B1 一条合计；走公开入口（独立核对），交回 B1 写出的公式。
fn total_after(total: &str, adds: &[u32], deletes: &[u32]) -> String {
    let rows: String = (1..=12)
        .map(|r| {
            let b = if r == 1 {
                format!("<c r=\"B1\"><f>{total}</f></c>")
            } else {
                String::new()
            };
            format!(r#"<row r="{r}"><c r="A{r}"><v>{r}</v></c>{b}</row>"#)
        })
        .collect();
    let data = book_of(&[("S", &format!("<sheetData>{rows}</sheetData>"))], &[], "");
    let request = Edit {
        add_rows: adds
            .iter()
            .map(|&after| crate::edit::AddRows {
                sheet: String::new(),
                after,
                rows: vec![vec!["100".into()]],
            })
            .collect(),
        delete_rows: vec![crate::edit::DeleteRows {
            sheet: String::new(),
            rows: deletes.to_vec(),
        }],
        ..Edit::default()
    };
    let result = crate::edit::edit(&data, &crate::Open::new("x.xlsx"), &request).unwrap();
    assert!(result.rejected.is_empty(), "{:?}", result.rejected);
    formula_of_cell(&result.bytes.unwrap(), "S", "B1")
}
