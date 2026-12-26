//! 表上的对象：概况列条件格式、数据验证、备注、超链接、筛选和定义的名称（样本 `objects.xlsx`）。
#![cfg(feature = "samples")]

use engine_excel::{Book, Fixed, Open, samples};
use serde_json::{Value, json};

fn objects() -> Book {
    Book::open(&samples::objects_xlsx(), &Open::new("objects.xlsx")).unwrap()
}

#[test]
fn whole_book_counts_on_each_sheet_line() {
    let text = objects().outline().unwrap().text();
    let lines: Vec<&str> = text.lines().collect();
    assert_eq!(lines[0], ".xlsx，3 张表；定义的名称 4 个。");
    assert!(lines[1].ends_with(
        "隐藏的行 5 行；条件格式 3 条、数据验证 2 处、备注 2 条、超链接 2 个、筛选 A1:D9"
    ));
    assert_eq!(lines[2], "- 「汇总」2 行，到第 2 行、B 列；猜不出表头");
    assert_eq!(
        lines[3],
        "- 「扩展」4 行，到第 4 行、A 列（有扩展的条件格式等扩展内容、新式批注，只能改格子、不能加行删行）；表头第 1 行：A 数值；条件格式 2 条、备注 1 条"
    );
    // 不写 sheet：不列每条、不列名称
    assert!(!text.contains("定义的名称："));
    assert!(!text.contains("  条件格式"));
}

#[test]
fn one_sheet_lists_every_object() {
    let text = objects().outline_sheet("名单").unwrap().text();
    let tail = "
  条件格式 3 条：
    1. C2:C9 值 > 90（底色 #C6EFCE）
    2. D2:D9 包含「否」（字色 #9C0006）
    3. C2:C9 色阶 #F8696B → #63BE7B
  数据验证：C2:C9 整数 0 到 100；D2:D9 列表 是,否
  备注：A2「组长」（编者）；B5「兼职」（编者）
  超链接：E2 https://example.invalid/zhang；E3 → 汇总!A1
  筛选 A1:D9：部门 = 销售（藏了 5 行）
定义的名称：分数 = 名单!$C$2:$C$9；税率 = 0.13；起点 = 名单!$A$1（只在「名单」）；Print_Area（打印区域）= 名单!$A$1:$E$9（只在「名单」）";
    assert!(text.ends_with(tail), "{text}");
    // 写了 sheet：表那一行不再带计数
    assert!(!text.contains("条件格式 3 条、"));

    let ext = objects().outline_sheet("扩展").unwrap().text();
    assert!(
        ext.contains("\n    1. A2:A4 值 < 2（字色 #9C0006）\n    2. A2:A4 数据条（扩展，只能看）")
    );
    // 新式批注只列一次（旧式的占位不算）
    assert!(
        ext.contains("\n  备注：A1「要核对」（新式批注）\n"),
        "{ext}"
    );
}

#[test]
fn data_has_the_same_objects() {
    let book = objects();
    let o = serde_json::to_value(book.outline_sheet("名单").unwrap()).unwrap();
    let s = &o["sheets"][0];
    assert_eq!(
        s["counts"],
        json!({ "conditional": 3, "validations": 2, "notes": 2, "links": 2 })
    );
    assert_eq!(
        s["filter"],
        json!({ "range": "A1:D9", "columns": [{ "col": "B", "name": "部门", "condition": "= 销售" }], "hidden": 5 })
    );
    assert_eq!(
        s["conditional"][0],
        json!({ "rule": 1, "range": "C2:C9", "type": "cell", "text": "C2:C9 值 > 90（底色 #C6EFCE）", "priority": 1 })
    );
    let types: Vec<&str> = s["conditional"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["type"].as_str().unwrap())
        .collect();
    assert_eq!(types, ["cell", "text", "color_scale"]);
    assert_eq!(
        s["validations"][1],
        json!({ "range": "D2:D9", "type": "list", "text": "列表 是,否" })
    );
    assert_eq!(
        s["notes"][0],
        json!({ "cell": "A2", "text": "组长", "author": "编者" })
    );
    assert_eq!(
        s["links"],
        json!([{ "cell": "E2", "url": "https://example.invalid/zhang" }, { "cell": "E3", "to": "汇总!A1" }])
    );
    // 名称：全部（含隐藏的），不受 sheet 影响
    let names = o["names"].as_array().unwrap();
    assert_eq!(names.len(), 5);
    assert_eq!(
        names[0],
        json!({ "name": "分数", "refers_to": "名单!$C$2:$C$9" })
    );
    assert_eq!(
        names[4],
        json!({ "name": "_xlnm._FilterDatabase", "refers_to": "名单!$A$1:$D$9", "sheet": "名单", "builtin": true, "hidden": true })
    );

    let ext = serde_json::to_value(book.outline_sheet("扩展").unwrap()).unwrap();
    let ext = &ext["sheets"][0];
    assert_eq!(ext["conditional"][1]["readonly"], json!(true));
    assert_eq!(ext["conditional"][1]["type"], json!("data_bar"));
    assert_eq!(ext["conditional"][1]["priority"], json!(1));
    assert_eq!(ext["conditional"][0].get("readonly"), None);
    assert_eq!(
        ext["notes"],
        json!([{ "cell": "A1", "text": "要核对", "author": "审稿人", "threaded": true }])
    );

    // 不写 sheet：只有计数和筛选
    let whole = serde_json::to_value(book.outline().unwrap()).unwrap();
    let first = &whole["sheets"][0];
    assert!(first["counts"].is_object() && first["filter"].is_object());
    assert_eq!(first.get("conditional"), None);
    assert_eq!(whole["sheets"][1].get("filter"), None);
}

#[test]
fn only_threaded_comments_keep_rows_fixed() {
    let book = objects();
    assert!(book.sheet("名单").unwrap().fixed.is_empty());
    assert_eq!(
        book.sheet("扩展").unwrap().fixed,
        [Fixed::Extension, Fixed::Comments]
    );
    assert_eq!(Fixed::Comments.label(), "新式批注");
}

#[test]
fn names_are_always_in_data() {
    let csv = samples::csv_samples();
    let (name, bytes) = &csv[0];
    for (name, bytes) in [
        (*name, bytes.clone()),
        ("report2003.xls", samples::xml2003_xls()),
    ] {
        let book = Book::open(bytes.as_slice(), &Open::new(name)).unwrap();
        let o: Value = serde_json::to_value(book.outline().unwrap()).unwrap();
        assert_eq!(o["names"], json!([]), "{name}");
        assert_eq!(o["sheets"][0].get("counts"), None, "{name}");
    }
}

#[test]
fn other_samples_list_their_objects() {
    let budget = Book::open(&samples::budget_xlsx(), &Open::new("budget.xlsx")).unwrap();
    let text = budget.outline_sheet("预算 表").unwrap().text();
    assert!(text.contains("\n    1. B3:B5 公式 =B3>100"), "{text}");
    assert!(
        text.ends_with("\n定义的名称：合计格 = '预算 表'!$B$6"),
        "{text}"
    );

    // Excel 存过的：隐藏的 _FilterDatabase 不算进开头的个数
    let fixed = std::fs::read("samples/fixed/structure.xlsx").unwrap();
    let book = Book::open(&fixed, &Open::new("structure.xlsx")).unwrap();
    let text = book.outline_sheet("数据").unwrap().text();
    assert!(text.starts_with(".xlsx，7 张表。"), "{text}");
    assert!(
        text.contains("\n  数据验证：B4:B8 整数 0 到 100000"),
        "{text}"
    );
    assert!(
        text.contains("\n  超链接：A4 https://example.invalid/rent"),
        "{text}"
    );
    assert!(
        text.contains("\n  筛选 A3:D8：只有下拉箭头，没有条件（藏了 1 行）"),
        "{text}"
    );

    // 旧式备注不再挡增删行
    let markers = Book::open(&samples::markers_xlsx(), &Open::new("markers.xlsx")).unwrap();
    let text = markers.outline_sheet("有批注").unwrap().text();
    assert!(!text.contains("不能加行删行"), "{text}");
    assert!(text.contains("\n  备注：A1「一条批注」"), "{text}");
}

/// 换掉（没有就加上）包里的几个部件。
fn with_parts(bytes: &[u8], changes: &[(&str, &str)]) -> Vec<u8> {
    use std::io::Read;
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut parts: Vec<(String, Vec<u8>)> = vec![];
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).unwrap();
        let mut b = vec![];
        f.read_to_end(&mut b).unwrap();
        parts.push((f.name().unwrap().to_string(), b));
    }
    for (name, text) in changes {
        match parts.iter_mut().find(|(n, _)| n == name) {
            Some(p) => p.1 = text.as_bytes().to_vec(),
            None => parts.push((name.to_string(), text.as_bytes().to_vec())),
        }
    }
    let refs: Vec<(&str, &[u8])> = parts
        .iter()
        .map(|(n, b)| (n.as_str(), b.as_slice()))
        .collect();
    samples::zipped(&refs)
}

#[test]
fn unreadable_notes_show_in_the_outline_as_the_edit_refuses() {
    const VML: &str = "xl/drawings/vmlDrawing1.vml";
    let good_vml = "<xml xmlns:v=\"urn:schemas-microsoft-com:vml\" xmlns:x=\"urn:schemas-microsoft-com:office:excel\"><v:shape><x:ClientData ObjectType=\"Note\"><x:Row>0</x:Row><x:Column>0</x:Column></x:ClientData></v:shape></xml>";
    let base = with_parts(&samples::markers_xlsx(), &[(VML, good_vml)]);
    let open = Open::new("markers.xlsx");
    let fixed = |b: &[u8]| Book::open(b, &open).unwrap().sheet("有批注").unwrap().fixed;
    assert!(!fixed(&base).contains(&Fixed::OddNotes));
    let add = serde_json::from_value::<engine_excel::edit::Edit>(json!({
        "add_rows": [{ "sheet": "有批注", "after": 1, "rows": [["新"]] }]
    }))
    .unwrap();

    // comments 部件截断一半、VML 里 <br> 没闭合：概况标出来，改的一侧拒绝，说法一致
    let mut comments = String::new();
    {
        use std::io::Read;
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(&base)).unwrap();
        zip.by_name("xl/comments1.xml")
            .unwrap()
            .read_to_string(&mut comments)
            .unwrap();
    }
    let half = &comments[..comments.len() / 2];
    let broken_vml = good_vml.replace("<v:shape>", "<v:shape><br>");
    for bad in [
        with_parts(&base, &[("xl/comments1.xml", half)]),
        with_parts(&base, &[(VML, &broken_vml)]),
    ] {
        let f = fixed(&bad);
        assert!(f.contains(&Fixed::OddNotes), "{f:?}");
        let label = Fixed::OddNotes.label();
        assert_eq!(label, "读不懂的备注");
        let o = Book::open(&bad, &open)
            .unwrap()
            .outline_sheet("有批注")
            .unwrap();
        assert!(o.text().contains(label), "{}", o.text());
        let v = serde_json::to_value(&o).unwrap();
        assert!(v.to_string().contains("odd_notes"), "{v}");
        let refused = engine_excel::edit::edit(&bad, &open, &add).unwrap();
        assert!(refused.bytes.is_none());
        assert!(
            refused.rejected.iter().any(|r| r.contains(label)),
            "{:?}",
            refused.rejected
        );
    }
}

#[test]
fn unreadable_vml_without_notes_shows_in_the_outline_as_the_edit_refuses() {
    // 「有批注」那张表去掉 comments 的关系，只留 legacyDrawing 指着的 VML，VML 不是规整的 XML
    let base = samples::markers_xlsx();
    let rels_part = {
        use std::io::Read;
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(&base)).unwrap();
        let mut found = None;
        for i in 0..zip.len() {
            let mut f = zip.by_index(i).unwrap();
            let mut t = String::new();
            if f.name().unwrap().ends_with(".rels") {
                f.read_to_string(&mut t).unwrap();
                if t.contains("comments1.xml") {
                    found = Some(f.name().unwrap().to_string());
                }
            }
        }
        found.unwrap()
    };
    let rels = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?><Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/vmlDrawing\" Target=\"../drawings/vmlDrawing1.vml\"/></Relationships>";
    let broken = "<xml xmlns:v=\"urn:schemas-microsoft-com:vml\"><v:shape><br></v:shape></xml>";
    let bad = with_parts(
        &base,
        &[
            (rels_part.as_str(), rels),
            ("xl/drawings/vmlDrawing1.vml", broken),
        ],
    );
    let open = Open::new("markers.xlsx");
    let book = Book::open(&bad, &open).unwrap();
    let f = book.sheet("有批注").unwrap().fixed;
    assert!(f.contains(&Fixed::OddNotes), "{f:?}");
    let label = Fixed::OddNotes.label();
    let text = book.outline_sheet("有批注").unwrap().text();
    assert!(text.contains(label), "{text}");
    let add = serde_json::from_value::<engine_excel::edit::Edit>(json!({
        "add_rows": [{ "sheet": "有批注", "after": 1, "rows": [["新"]] }]
    }))
    .unwrap();
    let refused = engine_excel::edit::edit(&bad, &open, &add).unwrap();
    assert!(refused.bytes.is_none());
    assert!(
        refused.rejected.iter().any(|r| r.contains(label)),
        "{:?}",
        refused.rejected
    );

    // 表上没有 legacyDrawing 指着它（比如页眉页脚的 VML）：不标，改的一侧也不因它拒绝
    // （这份样本的部件只有个壳，过不了写出后的核对，只看拒绝的原因）
    let sheet_part = rels_part
        .replace("_rels/", "")
        .trim_end_matches(".rels")
        .to_string();
    let sheet_xml = {
        use std::io::Read;
        let mut zip = zip::ZipArchive::new(std::io::Cursor::new(&bad)).unwrap();
        let mut t = String::new();
        zip.by_name(&sheet_part)
            .unwrap()
            .read_to_string(&mut t)
            .unwrap();
        t
    };
    let loose = with_parts(
        &bad,
        &[(
            sheet_part.as_str(),
            &sheet_xml.replace("<legacyDrawing r:id=\"rId2\"/>", ""),
        )],
    );
    let book = Book::open(&loose, &open).unwrap();
    assert!(
        !book
            .sheet("有批注")
            .unwrap()
            .fixed
            .contains(&Fixed::OddNotes)
    );
    if let Ok(done) = engine_excel::edit::edit(&loose, &open, &add) {
        assert!(
            !done.rejected.iter().any(|r| r.contains(label)),
            "{:?}",
            done.rejected
        );
    }
}

/// 表单控件：改的一侧和概况说同一个原因；VML 只差一个没闭合的标签也认得出控件；没有 `legacyDrawing` 指着的不算。
#[test]
fn form_controls_get_the_same_reason_on_both_sides() {
    const VML: &str = "xl/drawings/vmlDrawing1.vml";
    let shape = |kind: &str, junk: &str| {
        format!(
            "<xml xmlns:v=\"urn:schemas-microsoft-com:vml\" xmlns:x=\"urn:schemas-microsoft-com:office:excel\"><v:shape>{junk}<x:ClientData ObjectType=\"{kind}\"><x:Row>0</x:Row><x:Column>0</x:Column></x:ClientData></v:shape></xml>"
        )
    };
    let base = samples::markers_xlsx();
    let open = Open::new("markers.xlsx");
    let add = serde_json::from_value::<engine_excel::edit::Edit>(json!({
        "add_rows": [{ "sheet": "有批注", "after": 1, "rows": [["新"]] }]
    }))
    .unwrap();
    for (vml, why) in [
        (shape("Checkbox", ""), Fixed::FormControl),
        (shape("Checkbox", "<br>"), Fixed::FormControl),
        (shape("Note", "<br>"), Fixed::OddNotes),
        ("<xml".to_string(), Fixed::OddNotes),
    ] {
        let bad = with_parts(&base, &[(VML, &vml)]);
        let fixed = Book::open(&bad, &open)
            .unwrap()
            .sheet("有批注")
            .unwrap()
            .fixed;
        let vml_reasons: Vec<&Fixed> = fixed
            .iter()
            .filter(|f| matches!(f, Fixed::FormControl | Fixed::OddNotes))
            .collect();
        assert_eq!(vml_reasons, [&why], "{vml}");
        let refused = engine_excel::edit::edit(&bad, &open, &add).unwrap();
        assert!(refused.bytes.is_none());
        let text = refused.rejected.join("\n");
        for one in [Fixed::FormControl, Fixed::OddNotes] {
            assert_eq!(text.contains(one.label()), one == why, "{text}");
        }
    }
}
