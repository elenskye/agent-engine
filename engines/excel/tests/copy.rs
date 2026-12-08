//! `excel_sheet` 复制表带对象（1.2.0 第 6 期，`docs/decisions/0017`）：图表改指新表、图片共用数据、备注的 VML 换块、
//! 表格对象改名、背景图；还拒绝的几种；核对拦得住写坏的。
#![cfg(feature = "samples")]

use engine_excel::sheets::{CopySheet, SheetEdit, edit};
use engine_excel::{Book, Open, samples, verify};
use std::io::Read;

fn open() -> Open<'static> {
    Open::new("表.xlsx")
}

fn part(bytes: &[u8], name: &str) -> Option<String> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut f = zip.by_name(name).ok()?;
    let mut s = String::new();
    f.read_to_string(&mut s).unwrap();
    Some(s)
}

fn names(bytes: &[u8]) -> Vec<String> {
    let zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    zip.file_names().map(|n| n.unwrap().into_owned()).collect()
}

/// 换掉几个部件、再加几个（别的照抄）。
fn with_parts(bytes: &[u8], replace: &[(&str, String)], add: &[(&str, Vec<u8>)]) -> Vec<u8> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut parts: Vec<(String, Vec<u8>)> = vec![];
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).unwrap();
        let mut b = vec![];
        f.read_to_end(&mut b).unwrap();
        let n = f.name().unwrap().to_string();
        if let Some((_, t)) = replace.iter().find(|(p, _)| *p == n) {
            b = t.as_bytes().to_vec();
        }
        parts.push((n, b));
    }
    for (n, b) in add {
        parts.push((n.to_string(), b.clone()));
    }
    let refs: Vec<(&str, &[u8])> = parts
        .iter()
        .map(|(n, b)| (n.as_str(), b.as_slice()))
        .collect();
    samples::zipped(&refs)
}

fn copy(sheet: &str, name: &str) -> SheetEdit {
    SheetEdit {
        copy: vec![CopySheet {
            sheet: sheet.into(),
            name: name.into(),
            after: None,
        }],
        ..SheetEdit::default()
    }
}

fn ok(source: &[u8], req: &SheetEdit) -> (Vec<u8>, engine_excel::edit::EditResult) {
    let mut result = edit(source, &open(), req).unwrap();
    assert!(result.rejected.is_empty(), "{:?}", result.rejected);
    (result.bytes.take().unwrap(), result)
}

fn rejected(source: &[u8], req: &SheetEdit) -> String {
    let result = edit(source, &open(), req).unwrap();
    assert!(result.bytes.is_none());
    result.rejected.join("\n")
}

/// 新文件里多出来的部件。
fn added(before: &[u8], after: &[u8]) -> Vec<String> {
    let old = names(before);
    names(after)
        .into_iter()
        .filter(|n| !old.contains(n))
        .collect()
}

#[test]
fn charts_are_copied_and_point_at_the_new_sheet_but_not_at_other_sheets() {
    let base = samples::charts_xlsx();
    // 第 2 张图改成指着「汇总」：复制后照旧指着「汇总」（照 Excel）
    let chart2 = part(&base, "xl/charts/chart2.xml")
        .unwrap()
        .replace("'销售'!", "汇总!");
    let source = with_parts(&base, &[("xl/charts/chart2.xml", chart2)], &[]);
    let (out, result) = ok(&source, &copy("销售", "销售 副本"));
    assert!(
        result
            .preview
            .iter()
            .any(|l| l == "图 1 的数据改指「销售 副本」"),
        "{:?}",
        result.preview
    );
    assert!(!result.preview.iter().any(|l| l.starts_with("图 2")));
    let new = added(&source, &out);
    assert!(
        new.contains(&"xl/drawings/drawing3.xml".to_string()),
        "{new:?}"
    );
    let c1 = part(&out, "xl/charts/chart4.xml").unwrap();
    assert!(c1.contains("<c:f>'销售 副本'!$B$2:$B$13</c:f>"), "{c1}");
    let c2 = part(&out, "xl/charts/chart5.xml").unwrap();
    assert!(
        c2.contains("<c:f>汇总!$C$2:$C$13</c:f>") && !c2.contains("副本"),
        "{c2}"
    );
    // 原表的图不动
    assert_eq!(
        part(&out, "xl/charts/chart1.xml"),
        part(&source, "xl/charts/chart1.xml")
    );
    let types = part(&out, "[Content_Types].xml").unwrap();
    for p in [
        "/xl/drawings/drawing3.xml",
        "/xl/charts/chart4.xml",
        "/xl/charts/chart5.xml",
    ] {
        assert!(types.contains(p), "{p}");
    }
    // 新表能读、两张图都在
    let listed = engine_excel::chart::list(&out, &open(), "销售 副本").unwrap();
    assert_eq!(listed.len(), 2);
    // items：跟着改的挂在 copy 那一项上
    let item = result.items.iter().find(|i| i.follow).unwrap();
    assert_eq!(
        (item.op.as_str(), item.index, item.at.as_str()),
        ("copy", 0, "1")
    );
}

#[test]
fn pictures_share_their_data_and_groups_come_along() {
    let source = samples::gallery_xlsx();
    let (out, result) = ok(&source, &copy("月度", "月度 副本"));
    let new = added(&source, &out);
    assert!(!new.iter().any(|n| n.contains("media/")), "{new:?}");
    let rels = new
        .iter()
        .find(|n| n.starts_with("xl/drawings/_rels/"))
        .unwrap();
    let rels = part(&out, rels).unwrap();
    assert!(rels.contains("Target=\"../media/image1.png\""), "{rels}");
    assert_eq!(
        result
            .preview
            .iter()
            .filter(|l| l.contains("的数据改指「月度 副本」"))
            .count(),
        3,
        "{:?}",
        result.preview
    );
}

#[test]
fn notes_get_a_fresh_vml_block() {
    let source = samples::objects_xlsx();
    let (out, _) = ok(&source, &copy("名单", "名单 副本"));
    let vml = part(&out, "xl/drawings/vmlDrawing3.vml").unwrap();
    assert!(
        vml.contains("data=\"2\"") && vml.contains("_x0000_s2049"),
        "{vml}"
    );
    assert!(!vml.contains("_x0000_s1025"));
    assert_eq!(
        part(&out, "xl/comments3.xml"),
        part(&source, "xl/comments1.xml")
    );
    let book = Book::open(&out, &open()).unwrap();
    let notes = |s: &str| {
        let o = serde_json::to_value(book.outline_sheet(s).unwrap()).unwrap();
        o["sheets"][0]["notes"].clone()
    };
    assert_eq!(notes("名单 副本"), notes("名单"));
    assert_eq!(notes("名单 副本").as_array().unwrap().len(), 2);
}

#[test]
fn tables_get_a_new_name_and_id_and_formulas_follow() {
    let source = samples::tables_xlsx();
    let (out, result) = ok(&source, &copy("明细", "明细 副本"));
    assert!(
        result
            .preview
            .contains(&"表格对象「明细」复制成「明细2」".to_string())
    );
    let t = part(&out, "xl/tables/table3.xml").unwrap();
    assert!(
        t.contains("id=\"3\" name=\"明细2\" displayName=\"明细2\""),
        "{t}"
    );
    assert!(
        t.contains("<calculatedColumnFormula>明细2[[#This Row],[单价]]"),
        "{t}"
    );
    let copy_xml = part(&out, "xl/worksheets/sheet4.xml").unwrap();
    assert!(copy_xml.contains("SUBTOTAL(109,明细2[小计])"), "{copy_xml}");
    // 原表上的不变
    assert!(
        part(&out, "xl/tables/table1.xml")
            .unwrap()
            .contains("name=\"明细\"")
    );
    let book = Book::open(&out, &open()).unwrap();
    assert!(
        book.tables()
            .iter()
            .any(|t| t.name == "明细2" && t.sheet == "明细 副本")
    );

    // 名字和定义的名称重了取下一个；两张都复制时接着往下取
    let wb = part(&source, "xl/workbook.xml").unwrap().replace(
        "</sheets>",
        "</sheets><definedNames><definedName name=\"明细2\">明细!$A$1</definedName></definedNames>",
    );
    let named = with_parts(&source, &[("xl/workbook.xml", wb)], &[]);
    let mut req = copy("明细", "副本一");
    req.copy.push(CopySheet {
        sheet: "明细".into(),
        name: "副本二".into(),
        after: None,
    });
    let (_, result) = ok(&named, &req);
    let lines: Vec<&String> = result
        .preview
        .iter()
        .filter(|l| l.starts_with("表格对象"))
        .collect();
    assert_eq!(
        lines,
        [
            "表格对象「明细」复制成「明细3」",
            "表格对象「明细」复制成「明细4」"
        ]
    );

    // 加了数字像格子地址的改加 `_`
    let t1 = part(&source, "xl/tables/table1.xml").unwrap().replace(
        "name=\"明细\" displayName=\"明细\"",
        "name=\"AB\" displayName=\"AB\"",
    );
    let sheet = part(&source, "xl/worksheets/sheet1.xml")
        .unwrap()
        .replace("明细[", "AB[");
    let ab = with_parts(
        &source,
        &[
            ("xl/tables/table1.xml", t1.replace("明细[", "AB[")),
            ("xl/worksheets/sheet1.xml", sheet),
        ],
        &[],
    );
    let (out, result) = ok(&ab, &copy("明细", "明细 副本"));
    assert!(
        result
            .preview
            .contains(&"表格对象「AB」复制成「AB_2」".to_string()),
        "{:?}",
        result.preview
    );
    assert!(
        part(&out, "xl/worksheets/sheet4.xml")
            .unwrap()
            .contains("AB_2[")
    );
}

#[test]
fn background_pictures_are_shared() {
    let source = samples::charts_xlsx();
    let rels = part(&source, "xl/worksheets/_rels/sheet1.xml.rels").unwrap().replace(
        "</Relationships>",
        "<Relationship Id=\"rId9\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/image\" Target=\"../media/bg.png\"/></Relationships>",
    );
    let sheet = part(&source, "xl/worksheets/sheet1.xml").unwrap().replace(
        "<drawing r:id=\"rId1\"/>",
        "<drawing r:id=\"rId1\"/><picture r:id=\"rId9\"/>",
    );
    let types = part(&source, "[Content_Types].xml").unwrap().replace(
        "<Default Extension=\"xml\"",
        "<Default Extension=\"png\" ContentType=\"image/png\"/><Default Extension=\"xml\"",
    );
    let source = with_parts(
        &source,
        &[
            ("xl/worksheets/_rels/sheet1.xml.rels", rels),
            ("xl/worksheets/sheet1.xml", sheet),
            ("[Content_Types].xml", types),
        ],
        &[("xl/media/bg.png", samples::logo_png())],
    );
    let (out, _) = ok(&source, &copy("销售", "销售 副本"));
    let rels = part(&out, "xl/worksheets/_rels/sheet3.xml.rels").unwrap();
    assert!(
        rels.contains("Id=\"rId9\"") && rels.contains("Target=\"../media/bg.png\""),
        "{rels}"
    );
    assert!(!added(&source, &out).iter().any(|n| n.contains("media/")));
}

#[test]
fn what_still_cannot_be_copied_says_which_kind() {
    // 新式批注
    let got = rejected(&samples::objects_xlsx(), &copy("扩展", "扩展 副本"));
    assert!(got.contains("表「扩展」有新式批注，复制不了"), "{got}");
    // 控件：VML 里不是备注的框
    let source = samples::objects_xlsx();
    let vml = part(&source, "xl/drawings/vmlDrawing1.vml")
        .unwrap()
        .replacen("ObjectType=\"Note\"", "ObjectType=\"Checkbox\"", 1);
    let ctrl = with_parts(&source, &[("xl/drawings/vmlDrawing1.vml", vml)], &[]);
    let got = rejected(&ctrl, &copy("名单", "名单 副本"));
    assert!(got.contains("有控件，复制不了"), "{got}");
    // 数据透视图
    let source = samples::charts_xlsx();
    let chart = part(&source, "xl/charts/chart1.xml").unwrap().replacen(
        "<c:chart>",
        "<c:pivotSource><c:name>[a.xlsx]透视!数据透视表1</c:name><c:fmtId val=\"0\"/></c:pivotSource><c:chart>",
        1,
    );
    let pivot = with_parts(&source, &[("xl/charts/chart1.xml", chart)], &[]);
    let got = rejected(&pivot, &copy("销售", "销售 副本"));
    assert!(got.contains("有数据透视图，复制不了"), "{got}");
    // 切片器
    let rels = part(&source, "xl/worksheets/_rels/sheet1.xml.rels").unwrap().replace(
        "</Relationships>",
        "<Relationship Id=\"rId8\" Type=\"http://schemas.microsoft.com/office/2007/relationships/slicer\" Target=\"../slicers/slicer1.xml\"/></Relationships>",
    );
    let slicer = with_parts(
        &source,
        &[("xl/worksheets/_rels/sheet1.xml.rels", rels)],
        &[("xl/slicers/slicer1.xml", b"<slicers/>".to_vec())],
    );
    let got = rejected(&slicer, &copy("销售", "销售 副本"));
    assert!(got.contains("有切片器，复制不了"), "{got}");
    // 透视表（原来就拒绝）
    let got = rejected(&samples::sheets_xlsx(), &copy("透视", "副本"));
    assert!(got.contains("有数据透视表，复制不了"), "{got}");
}

/// 写坏一处，核对要拦下。
fn verify_fails(source: &[u8], req: &SheetEdit, part_name: &str, bad: impl Fn(String) -> String) {
    let (out, _) = ok(source, req);
    assert!(verify::compare_sheets(source, &out, req, &open()).is_ok());
    let text = part(&out, part_name).unwrap();
    let broken = with_parts(&out, &[(part_name, bad(text))], &[]);
    assert!(
        verify::compare_sheets(source, &broken, req, &open()).is_err(),
        "{part_name} 写坏了没拦下"
    );
}

#[test]
fn verify_catches_broken_copies() {
    let charts = samples::charts_xlsx();
    let req = copy("销售", "销售 副本");
    // 图没改指新表
    verify_fails(&charts, &req, "xl/charts/chart4.xml", |x| {
        x.replace("'销售 副本'!", "'销售'!")
    });
    // 图的别处被改了
    verify_fails(&charts, &req, "xl/charts/chart4.xml", |x| {
        x.replacen("<c:f>", "<c:tx/><c:f>", 1)
    });
    let tables = samples::tables_xlsx();
    let req = copy("明细", "明细 副本");
    // 表格对象和原来的重名、id 重了
    verify_fails(&tables, &req, "xl/tables/table3.xml", |x| {
        x.replace("明细2", "明细")
    });
    verify_fails(&tables, &req, "xl/tables/table3.xml", |x| {
        x.replace("id=\"3\"", "id=\"1\"")
    });
    let objects = samples::objects_xlsx();
    let req = copy("名单", "名单 副本");
    // VML 的块和别的重了
    verify_fails(&objects, &req, "xl/drawings/vmlDrawing3.vml", |x| {
        x.replace("data=\"2\"", "data=\"1\"")
            .replace("_x0000_s20", "_x0000_s10")
    });
    // 备注的字变了
    verify_fails(&objects, &req, "xl/comments3.xml", |x| {
        x.replacen("<t", "<t xml:space=\"preserve\"", 1)
    });
}

/// 真实文件全量核对找出的（1.2.0 第 6 期）：图形上跳到工作簿里某处的超链接（drawing 的关系 `Target="#表!A1"`，
/// 不是部件）原来当成认不出的部件，复制报「工作表坏了」。现在照抄，核对也认。
#[test]
fn drawing_links_into_the_book_are_kept() {
    let source = samples::charts_xlsx();
    let rels = part(&source, "xl/drawings/_rels/drawing1.xml.rels").unwrap().replace(
        "</Relationships>",
        "<Relationship Id=\"rId9\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink\" Target=\"#'销售'!A1\"/></Relationships>",
    );
    let source = with_parts(
        &source,
        &[("xl/drawings/_rels/drawing1.xml.rels", rels)],
        &[],
    );
    let (out, _) = ok(&source, &copy("销售", "销售 副本"));
    let new = added(&source, &out)
        .into_iter()
        .find(|n| n.starts_with("xl/drawings/_rels/"))
        .unwrap();
    let rels = part(&out, &new).unwrap();
    assert!(
        rels.contains("Target=\"#&apos;销售&apos;!A1\"") || rels.contains("Target=\"#'销售'!A1\""),
        "{rels}"
    );
}
