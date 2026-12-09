//! `excel_sheet` 的 `names`（1.2.0 第 3 期）：定义的名称的新加（整份、局部）、改指向、改名（公式、条件格式、数据验证、
//! 超链接、别的名称、图表、表格对象的计算列跟着改）、删除（被用到就拒）、内置名称、名字的规矩、同一范围不重名、
//! 和同一批改表名、挪表一起用；都走公开入口（写入 + 独立核对），再拿写坏的输出试核对拦不拦得住。
#![cfg(feature = "samples")]

use engine_excel::sheets::{
    AddSheet, CopySheet, MoveSheet, NameEdit, RenameSheet, SheetEdit, edit,
};
use engine_excel::{Book, Error, Open, samples, verify};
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

/// 换掉包里的一个部件（别的照抄）。
fn with_part(bytes: &[u8], name: &str, text: &str) -> Vec<u8> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut parts: Vec<(String, Vec<u8>)> = vec![];
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).unwrap();
        let mut b = vec![];
        f.read_to_end(&mut b).unwrap();
        let n = f.name().unwrap().to_string();
        if n == name {
            b = text.as_bytes().to_vec();
        }
        parts.push((n, b));
    }
    let refs: Vec<(&str, &[u8])> = parts
        .iter()
        .map(|(n, b)| (n.as_str(), b.as_slice()))
        .collect();
    samples::zipped(&refs)
}

/// 部件里把 `from` 换成 `to`（必须有）。
fn patched(bytes: &[u8], name: &str, from: &str, to: &str) -> Vec<u8> {
    let xml = part(bytes, name).unwrap();
    assert!(xml.contains(from), "{name} 里没有 {from}");
    with_part(bytes, name, &xml.replace(from, to))
}

fn ok(source: &[u8], req: &SheetEdit) -> (Vec<u8>, engine_excel::edit::EditResult) {
    let mut result = edit(source, &open(), req).unwrap();
    assert!(result.rejected.is_empty(), "{:?}", result.rejected);
    let out = result.bytes.take().unwrap();
    assert_eq!(verify::compare_sheets(source, &out, req, &open()), Ok(()));
    (out, result)
}

fn rejected(source: &[u8], req: &SheetEdit) -> String {
    let result = edit(source, &open(), req).unwrap();
    assert!(result.bytes.is_none());
    assert!(!result.rejected.is_empty());
    result.rejected.join("\n")
}

fn names(items: Vec<NameEdit>) -> SheetEdit {
    SheetEdit {
        names: items,
        ..SheetEdit::default()
    }
}

fn add(name: &str, sheet: &str, refers_to: &str) -> NameEdit {
    NameEdit {
        name: name.into(),
        sheet: Some(sheet.into()),
        refers_to: Some(refers_to.into()),
        ..NameEdit::default()
    }
}

fn rename(name: &str, sheet: &str, to: &str) -> NameEdit {
    NameEdit {
        name: name.into(),
        sheet: Some(sheet.into()),
        to: Some(to.into()),
        ..NameEdit::default()
    }
}

fn delete(name: &str, sheet: &str) -> NameEdit {
    NameEdit {
        name: name.into(),
        sheet: Some(sheet.into()),
        delete: true,
        ..NameEdit::default()
    }
}

/// 读回来的名称：(名字, 指向, 局部的表)。
fn listed(bytes: &[u8]) -> Vec<(String, String, Option<String>)> {
    Book::open(bytes, &open())
        .unwrap()
        .outline()
        .unwrap()
        .names
        .into_iter()
        .map(|n| (n.name, n.refers_to, n.sheet))
        .collect()
}

#[test]
fn adds_global_and_local_names_and_changes_refers_and_comments() {
    let source = samples::objects_xlsx();
    let mut global = add("上限", "", "=100");
    global.comment = Some("满分".into());
    let mut change = add("税率", "", "=0.06");
    change.comment = Some("新税率".into());
    let req = names(vec![
        global,
        add("终点", "名单", "=名单!$e$9"),
        // 局部的可以和整份的同名
        add("分数", "汇总", "=名单!$C$2:$C$5"),
        change,
    ]);
    let (out, result) = ok(&source, &req);
    assert!(result.preview.iter().any(|l| l == "新加名称「上限」= 100"));
    assert!(result.preview.iter().any(|l| l.contains("改指向 0.06")));
    let all = listed(&out);
    for want in [
        ("上限", "100", None),
        ("终点", "名单!$E$9", Some("名单")),
        ("分数", "名单!$C$2:$C$5", Some("汇总")),
        ("分数", "名单!$C$2:$C$9", None),
        ("税率", "0.06", None),
    ] {
        let want = (
            want.0.to_string(),
            want.1.to_string(),
            want.2.map(str::to_string),
        );
        assert!(all.contains(&want), "{want:?} 不在 {all:?}");
    }
    let wb = part(&out, "xl/workbook.xml").unwrap();
    assert!(wb.contains(r#"<definedName name="上限" comment="满分">100</definedName>"#));
    assert!(wb.contains(r#"<definedName name="终点" localSheetId="0">名单!$E$9</definedName>"#));
    assert!(wb.contains(r#"<definedName name="税率" comment="新税率">0.06</definedName>"#));
    // 去掉备注
    let mut clear = NameEdit {
        name: "上限".into(),
        comment: Some(String::new()),
        ..NameEdit::default()
    };
    let (out2, _) = ok(&out, &names(vec![clear.clone()]));
    assert!(
        part(&out2, "xl/workbook.xml")
            .unwrap()
            .contains(r#"<definedName name="上限">100</definedName>"#)
    );
    // 没有的名称只给备注：拒绝
    clear.name = "没有".into();
    assert!(rejected(&out, &names(vec![clear])).contains("没有名称「没有」"));
}

#[test]
fn a_workbook_without_names_gets_defined_names_in_schema_order() {
    let source = samples::tables_xlsx();
    assert!(
        !part(&source, "xl/workbook.xml")
            .unwrap()
            .contains("definedNames")
    );
    let (out, _) = ok(&source, &names(vec![add("系数", "", "=1.1")]));
    let wb = part(&out, "xl/workbook.xml").unwrap();
    let at = wb.find("<definedNames>").unwrap();
    assert!(wb.find("</sheets>").unwrap() < at && at < wb.find("<calcPr").unwrap());
    // 表格对象的计算列用到它，改名跟着改
    let used = patched(
        &out,
        "xl/tables/table1.xml",
        "明细[[#This Row],[单价]]*明细[[#This Row],[数量]]",
        "明细[[#This Row],[单价]]*明细[[#This Row],[数量]]*系数",
    );
    let (out, result) = ok(&used, &names(vec![rename("系数", "", "倍数")]));
    assert!(
        part(&out, "xl/tables/table1.xml")
            .unwrap()
            .contains("明细[[#This Row],[数量]]*倍数</calculatedColumnFormula>")
    );
    assert!(
        result
            .preview
            .iter()
            .any(|l| l.contains("的名称「系数」跟着改成「倍数」")),
        "{:?}",
        result.preview
    );
    // 删的时候说出表格对象
    let why = rejected(&used, &names(vec![delete("系数", "")]));
    assert!(why.contains("计算列"), "{why}");
}

/// objects.xlsx 再在数据验证、超链接、别的名称、条件格式里用上「分数」，汇总 B2 写字符串里的「分数」。
fn objects_using_scores() -> Vec<u8> {
    let source = samples::objects_xlsx();
    let source = patched(
        &source,
        "xl/worksheets/sheet1.xml",
        "<formula2>100</formula2>",
        "<formula2>MAX(分数)</formula2>",
    );
    let source = patched(
        &source,
        "xl/worksheets/sheet1.xml",
        "location=\"汇总!A1\"",
        "location=\"分数\"",
    );
    let source = patched(
        &source,
        "xl/worksheets/sheet1.xml",
        "<formula>90</formula>",
        "<formula>AVERAGE(名单!分数)</formula>",
    );
    patched(
        &source,
        "xl/workbook.xml",
        "<definedName name=\"税率\">0.13</definedName>",
        "<definedName name=\"税率\">0.13*COUNT(分数)</definedName>",
    )
}

#[test]
fn renaming_follows_into_cells_rules_links_names_and_charts() {
    let source = objects_using_scores();
    let source = patched(
        &source,
        "xl/worksheets/sheet2.xml",
        "<f>COUNTA(名单!A2:A9)</f>",
        "<f>COUNTA(名单!A2:A9)&amp;\"分数\"&amp;INDIRECT(\"B1\")</f>",
    );
    let req = names(vec![rename("分数", "", "成绩")]);
    let (out, result) = ok(&source, &req);
    let summary = part(&out, "xl/worksheets/sheet2.xml").unwrap();
    assert!(summary.contains("<f>AVERAGE(成绩)</f>"));
    assert!(summary.contains("&amp;\"分数\"&amp;"), "字符串里的不改");
    let roster = part(&out, "xl/worksheets/sheet1.xml").unwrap();
    for want in [
        "<formula2>MAX(成绩)</formula2>",
        "location=\"成绩\"",
        "<formula>AVERAGE(名单!成绩)</formula>",
    ] {
        assert!(roster.contains(want), "{want}");
    }
    assert!(
        part(&out, "xl/workbook.xml")
            .unwrap()
            .contains("<definedName name=\"税率\">0.13*COUNT(成绩)</definedName>")
    );
    assert!(listed(&out).iter().any(|n| n.0 == "成绩"));
    // 跟着改的一张表一条（整份的名称写「工作簿里」），一共 5 处，都挂在改名那一项上
    let follow: Vec<_> = result.items.iter().filter(|i| i.follow).collect();
    assert_eq!(
        follow.iter().map(|i| i.count.unwrap_or(1)).sum::<u64>(),
        5,
        "{:?}",
        result.preview
    );
    assert!(follow.iter().all(|i| i.op == "names" && i.index == 0));
    assert!(
        result
            .preview
            .iter()
            .any(|l| l.starts_with("表「名单」里") && l.ends_with("的名称「分数」跟着改成「成绩」")),
        "{:?}",
        result.preview
    );
    assert!(result.warnings.iter().any(|w| w.contains("INDIRECT")));
    assert!(
        result
            .warnings
            .iter()
            .any(|w| w.contains("字符串里写着名称「分数」") && w.contains("没跟着改成「成绩」")),
        "{:?}",
        result.warnings
    );

    // 写坏的输出：数据验证里没跟着改，核对拦下
    let bad = patched(
        &out,
        "xl/worksheets/sheet1.xml",
        "<formula2>MAX(成绩)</formula2>",
        "<formula2>MAX(分数)</formula2>",
    );
    assert_eq!(
        verify::compare_sheets(&source, &bad, &req, &open()),
        Err(Error::VerifyFailed)
    );
    // 格子里没跟着改
    let bad = patched(
        &out,
        "xl/worksheets/sheet2.xml",
        "<f>AVERAGE(成绩)</f>",
        "<f>AVERAGE(分数)</f>",
    );
    assert_eq!(
        verify::compare_sheets(&source, &bad, &req, &open()),
        Err(Error::VerifyFailed)
    );
    // 名称清单不对
    let bad = patched(&out, "xl/workbook.xml", "name=\"成绩\"", "name=\"分数\"");
    assert_eq!(
        verify::compare_sheets(&source, &bad, &req, &open()),
        Err(Error::VerifyFailed)
    );
}

#[test]
fn local_names_resolve_by_sheet_and_charts_follow() {
    // sheets_xlsx：「税率」只在「汇总」（指向 参数!$A$1），「合计格」整份的；图表用 [0]!合计格
    let source = samples::sheets_xlsx();
    let source = patched(
        &source,
        "xl/charts/chart1.xml",
        "<c:f>'预算 表'!$B$2:$B$3</c:f>",
        "<c:f>[0]!合计格</c:f>",
    );
    let source = patched(
        &source,
        "xl/worksheets/sheet2.xml",
        "<f>SUM('预算 表'!B2:B3)*参数!A1</f>",
        "<f>SUM('预算 表'!B2:B3)*税率</f>",
    );
    // 「预算 表」上的 税率 不是「汇总」的局部名称；汇总!税率 才是
    let source = patched(
        &source,
        "xl/worksheets/sheet1.xml",
        "<f>SUM(B2:B3)</f>",
        "<f>SUM(B2:B3)+税率+汇总!税率+合计格</f>",
    );
    let req = names(vec![
        rename("税率", "汇总", "费率"),
        rename("合计格", "", "总计"),
    ]);
    let (out, _) = ok(&source, &req);
    assert!(
        part(&out, "xl/worksheets/sheet2.xml")
            .unwrap()
            .contains("<f>SUM('预算 表'!B2:B3)*费率</f>")
    );
    assert!(
        part(&out, "xl/worksheets/sheet1.xml")
            .unwrap()
            .contains("<f>SUM(B2:B3)+税率+汇总!费率+总计</f>")
    );
    assert!(
        part(&out, "xl/charts/chart1.xml")
            .unwrap()
            .contains("<c:f>[0]!总计</c:f>")
    );
    // 图表没跟着改：核对拦下
    let bad = patched(
        &out,
        "xl/charts/chart1.xml",
        "<c:f>[0]!总计</c:f>",
        "<c:f>[0]!合计格</c:f>",
    );
    assert_eq!(
        verify::compare_sheets(&source, &bad, &req, &open()),
        Err(Error::VerifyFailed)
    );
    // 删的时候点出图表
    let why = rejected(&source, &names(vec![delete("合计格", "")]));
    assert!(why.contains("图表"), "{why}");
}

#[test]
fn deleting_used_names_is_refused_unused_ones_go() {
    let source = objects_using_scores();
    let why = rejected(&source, &names(vec![delete("分数", "")]));
    assert!(
        why.starts_with("定义的名称「分数」被别处用到，删不了："),
        "{why}"
    );
    for place in [
        "表「汇总」B1 的公式",
        "表「名单」的条件格式或数据验证",
        "表「名单」的超链接",
        "定义的名称「税率」",
    ] {
        assert!(why.contains(place), "{place}：{why}");
    }
    // 税率 用到了分数，删税率可以；起点 局部的，要写 sheet
    let (out, result) = ok(
        &source,
        &names(vec![delete("税率", ""), delete("起点", "名单")]),
    );
    assert!(result.preview.contains(&"删除名称「税率」".to_string()));
    assert!(
        result
            .preview
            .contains(&"删除名称「起点」（只在「名单」）".to_string())
    );
    let left: Vec<String> = listed(&out).into_iter().map(|n| n.0).collect();
    assert!(!left.iter().any(|n| n == "税率" || n == "起点"));
    let why = rejected(&source, &names(vec![delete("起点", "")]));
    assert!(why.contains("只在「名单」的（写 sheet「名单」）"), "{why}");
    // 全删光：definedNames 只剩内置的
    let wb = part(&out, "xl/workbook.xml").unwrap();
    assert!(wb.contains("_xlnm.Print_Area"));
}

#[test]
fn built_in_names_cannot_be_touched() {
    let source = samples::objects_xlsx();
    for item in [
        delete("Print_Area", "名单"),
        delete("_xlnm.Print_Area", "名单"),
        rename("Print_Area", "名单", "打印"),
        add("Print_Titles", "名单", "=名单!$1:$1"),
        rename("分数", "", "Print_Area"),
    ] {
        let why = rejected(&source, &names(vec![item]));
        assert!(why.contains("内置名称"), "{why}");
    }
}

#[test]
fn names_follow_excel_rules_and_stay_unique_in_scope() {
    let source = samples::objects_xlsx();
    for (bad, why) in [
        ("A1", "像格子地址"),
        ("R1C1", "像格子地址"),
        ("c", "像格子地址"),
        ("税 率", "空格"),
        ("1年", "开头"),
        ("a-b", "不许的字符"),
    ] {
        let got = rejected(&source, &names(vec![add(bad, "", "=1")]));
        assert!(got.contains(why), "{bad}：{got}");
    }
    let long = "名".repeat(256);
    assert!(rejected(&source, &names(vec![add(&long, "", "=1")])).contains("255"));
    assert!(rejected(&source, &names(vec![rename("税率", "", "R2")])).contains("像格子地址"));
    // 改名撞上别的（不分大小写）、两项改成同一个名字、同一个名称写两次
    assert!(rejected(&source, &names(vec![rename("税率", "", "分数")])).contains("重名"));
    assert!(
        rejected(
            &source,
            &names(vec![add("Max", "", "=1"), rename("税率", "", "MAX")])
        )
        .contains("重名")
    );
    assert!(
        rejected(
            &source,
            &names(vec![delete("税率", ""), add("税率", "", "=1")])
        )
        .contains("写了两次")
    );
    // 局部名称在同一张表里不重名，别的表可以
    assert!(
        rejected(
            &source,
            &names(vec![
                add("终点", "名单", "=1"),
                rename("起点", "名单", "终点")
            ])
        )
        .contains("重名")
    );
    ok(&source, &names(vec![add("起点", "汇总", "=汇总!$A$1")]));
    // 指向写错
    for (refers, why) in [
        ("=SUM(1", "括号"),
        ("=没有!A1", "没有叫「没有」的表"),
        ("=", "空的"),
    ] {
        let got = rejected(&source, &names(vec![add("新", "", refers)]));
        assert!(got.contains(why), "{refers}：{got}");
    }
    // 没写要做什么、表名不对、delete 和别的写在一起
    let nothing = NameEdit {
        name: "税率".into(),
        ..NameEdit::default()
    };
    assert!(rejected(&source, &names(vec![nothing])).contains("没写要做什么"));
    assert!(
        rejected(&source, &names(vec![add("新", "不在", "=1")])).contains("没有叫「不在」的表")
    );
    let mut both = delete("税率", "");
    both.to = Some("费".into());
    assert!(rejected(&source, &names(vec![both])).contains("delete 不能"));
    // 改名前后一样
    assert!(rejected(&source, &names(vec![rename("税率", "", "税率")])).contains("前后一样"));
}

#[test]
fn names_with_sheet_changes_in_the_same_batch() {
    let source = samples::objects_xlsx();
    // 表改名、挪位置、新建表和名称同一批：名称里的表名写改之前的，局部名称的号跟着表走
    let req = SheetEdit {
        rename: vec![RenameSheet {
            sheet: "名单".into(),
            to: "名 单".into(),
        }],
        moves: vec![MoveSheet {
            sheet: "名单".into(),
            to: 3,
        }],
        add: vec![AddSheet {
            name: "新表".into(),
            after: None,
            rows: vec![vec!["=上限".into(), "=分数".into()]],
        }],
        names: vec![
            add("上限", "", "=名单!$C$2"),
            add("终点", "名单", "=名单!$E$9"),
            rename("分数", "", "成绩"),
        ],
        ..SheetEdit::default()
    };
    let (out, _) = ok(&source, &req);
    let wb = part(&out, "xl/workbook.xml").unwrap();
    assert!(
        wb.contains(r#"<definedName name="上限">'名 单'!$C$2</definedName>"#),
        "{wb}"
    );
    // 名单 挪到第 3 个：localSheetId 2（新表在最后，第 4 个）
    assert!(wb.contains(r#"<definedName name="终点" localSheetId="2">'名 单'!$E$9</definedName>"#));
    assert!(wb.contains(r#"<definedName name="起点" localSheetId="2">'名 单'!$A$1</definedName>"#));
    assert!(wb.contains(r#"<definedName name="成绩">'名 单'!$C$2:$C$9</definedName>"#));
    assert!(
        part(&out, "xl/worksheets/sheet2.xml")
            .unwrap()
            .contains("<f>AVERAGE(成绩)</f>")
    );
    // 新表的公式也写改之前的名称
    assert!(
        part(&out, "xl/worksheets/sheet4.xml")
            .unwrap()
            .contains("<f>成绩</f>")
    );
    let used = SheetEdit {
        add: vec![AddSheet {
            name: "新表".into(),
            after: None,
            rows: vec![vec!["=SUM(分数)".into()]],
        }],
        names: vec![delete("分数", "")],
        ..SheetEdit::default()
    };
    assert!(rejected(&source, &used).contains("要删的名称「分数」"));

    // 和删表、复制表同一批：拒绝
    let with_delete = SheetEdit {
        delete: vec!["扩展".into()],
        names: vec![add("上限", "", "=1")],
        ..SheetEdit::default()
    };
    assert!(rejected(&source, &with_delete).contains("分两批"));
    let with_copy = SheetEdit {
        copy: vec![CopySheet {
            sheet: "汇总".into(),
            name: "汇总2".into(),
            after: None,
        }],
        names: vec![add("上限", "", "=1")],
        ..SheetEdit::default()
    };
    assert!(rejected(&source, &with_copy).contains("分两批"));
}

#[test]
fn the_check_catches_wrong_names_lists() {
    let source = samples::objects_xlsx();
    let req = names(vec![add("终点", "名单", "=名单!$E$9"), delete("税率", "")]);
    let (out, _) = ok(&source, &req);
    // 局部的号写错、删掉的还在、指向不对
    for (from, to) in [
        (
            r#"name="终点" localSheetId="0""#,
            r#"name="终点" localSheetId="1""#,
        ),
        ("名单!$E$9</definedName>", "名单!$E$8</definedName>"),
    ] {
        let bad = patched(&out, "xl/workbook.xml", from, to);
        assert_eq!(
            verify::compare_sheets(&source, &bad, &req, &open()),
            Err(Error::VerifyFailed),
            "{to}"
        );
    }
    assert_eq!(
        verify::compare_sheets(&source, &source, &req, &open()),
        Err(Error::VerifyFailed)
    );
}

#[test]
fn short_names_next_to_a_colon_are_names_not_columns() {
    // `fee` 三个字母，像列 FEE；用在 `fee:B5` 里也是名称：改名跟着改、删除算用到。
    let budget = samples::budget_xlsx();
    let (with_name, _) = ok(&budget, &names(vec![add("fee", "", "'预算 表'!$B$3")]));
    let mut r = engine_excel::edit::edit(
        &with_name,
        &open(),
        &serde_json::from_value(serde_json::json!({
            "changes": [{"sheet": "预算 表", "cell": "G2", "value": "=SUM(fee:B5)"}]
        }))
        .unwrap(),
    )
    .unwrap();
    assert!(r.rejected.is_empty(), "{:?}", r.rejected);
    let source = r.bytes.take().unwrap();
    let req = names(vec![rename("fee", "", "cost")]);
    let (out, _) = ok(&source, &req);
    let sheet = part(&out, "xl/worksheets/sheet1.xml").unwrap();
    assert!(sheet.contains("SUM(cost:B5)"), "{sheet}");
    // 核对：名称没跟着改拦得住。
    let bad = patched(
        &out,
        "xl/worksheets/sheet1.xml",
        "SUM(cost:B5)",
        "SUM(fee:B5)",
    );
    assert_eq!(
        verify::compare_sheets(&source, &bad, &req, &open()),
        Err(Error::VerifyFailed)
    );
    let why = rejected(&source, &names(vec![delete("fee", "")]));
    assert!(why.contains("G2"), "{why}");
}

#[test]
fn renamed_and_deleted_names_follow_in_app_xml() {
    const APP: &str = "docProps/app.xml";
    // 加一个没人用的局部名称「闲置」（只在「汇总」），app.xml 的名称一类也列上
    let source = patched(
        &samples::sheets_xlsx(),
        "xl/workbook.xml",
        "</definedNames>",
        "<definedName name=\"闲置\" localSheetId=\"1\">汇总!$A$1</definedName></definedNames>",
    );
    let source = patched(
        &source,
        APP,
        "<vt:i4>2</vt:i4></vt:variant></vt:vector></HeadingPairs>",
        "<vt:i4>3</vt:i4></vt:variant></vt:vector></HeadingPairs>",
    );
    let source = patched(
        &source,
        APP,
        "<vt:lpstr>汇总!税率</vt:lpstr>",
        "<vt:lpstr>汇总!税率</vt:lpstr><vt:lpstr>汇总!闲置</vt:lpstr>",
    );
    let source = patched(
        &source,
        APP,
        "vector size=\"7\" baseType=\"lpstr\"",
        "vector size=\"8\" baseType=\"lpstr\"",
    );
    let (out, _) = ok(
        &source,
        &names(vec![rename("税率", "汇总", "费率"), delete("闲置", "汇总")]),
    );
    let app = part(&out, APP).unwrap();
    assert!(app.contains("<vt:lpstr>汇总!费率</vt:lpstr>"), "{app}");
    assert!(!app.contains("税率") && !app.contains("闲置"), "{app}");
    assert!(
        app.contains("<vt:lpstr>'预算 表'!Print_Area</vt:lpstr>"),
        "{app}"
    );
    assert!(
        app.contains("<vt:lpstr>命名范围</vt:lpstr></vt:variant><vt:variant><vt:i4>2</vt:i4>"),
        "{app}"
    );
    assert!(
        app.contains("vector size=\"7\" baseType=\"lpstr\""),
        "{app}"
    );
    // 同一批改表名：名称和表名前缀都换
    let (out, _) = ok(
        &source,
        &SheetEdit {
            rename: vec![RenameSheet {
                sheet: "汇总".into(),
                to: "总表".into(),
            }],
            names: vec![rename("税率", "汇总", "费率")],
            ..SheetEdit::default()
        },
    );
    let app = part(&out, APP).unwrap();
    assert!(app.contains("<vt:lpstr>总表!费率</vt:lpstr>"), "{app}");
    assert!(app.contains("<vt:lpstr>总表!闲置</vt:lpstr>"), "{app}");
}
