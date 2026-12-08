//! `excel_edit` 的查找替换、填充、排序、备注、超链接（1.2.0 第 3 期）：都走公开入口（写入 + 独立核对），
//! 看值、公式、样式、部件和关系；再拿写坏的输出试核对拦不拦得住。
#![cfg(feature = "samples")]

use calamine::{Data, Reader, Xlsx};
use engine_excel::edit::{Edit, EditResult, NewSheet, create, edit};
use engine_excel::{Error, Open, samples, verify};
use serde_json::json;
use std::io::{Cursor, Read};

fn open() -> Open<'static> {
    Open::new("表.xlsx")
}

fn request(v: serde_json::Value) -> Edit {
    serde_json::from_value(v).unwrap()
}

fn run(source: &[u8], v: serde_json::Value) -> EditResult {
    edit(source, &open(), &request(v)).unwrap()
}

/// 必须过；交回 (新文件, 结果)。
fn edited(source: &[u8], v: serde_json::Value) -> (Vec<u8>, EditResult) {
    let mut result = run(source, v);
    assert!(result.rejected.is_empty(), "{:?}", result.rejected);
    (result.bytes.take().expect("有文件"), result)
}

fn rejected(source: &[u8], v: serde_json::Value) -> String {
    let result = run(source, v);
    assert!(result.bytes.is_none());
    result.rejected.join("\n")
}

fn part(bytes: &[u8], name: &str) -> Option<String> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut f = zip.by_name(name).ok()?;
    let mut s = String::new();
    f.read_to_string(&mut s).unwrap();
    Some(s)
}

/// 把一个部件里的一段字换掉（只换第一处）。
fn tampered(bytes: &[u8], name: &str, from: &str, to: &str) -> Vec<u8> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut parts: Vec<(String, Vec<u8>)> = vec![];
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).unwrap();
        let mut b = vec![];
        f.read_to_end(&mut b).unwrap();
        let n = f.name().unwrap().to_string();
        if n == name {
            let xml = String::from_utf8(b).unwrap();
            assert!(xml.contains(from), "{name} 里没有 {from}");
            b = xml.replacen(from, to, 1).into_bytes();
        }
        parts.push((n, b));
    }
    let refs: Vec<(&str, &[u8])> = parts
        .iter()
        .map(|(n, b)| (n.as_str(), b.as_slice()))
        .collect();
    samples::zipped(&refs)
}

fn caught(source: &[u8], bad: &[u8], v: serde_json::Value) {
    assert_eq!(
        verify::compare(source, bad, &request(v), &open()),
        Err(Error::VerifyFailed)
    );
}

/// 一格的值（行、列从 1 数）。
fn value(bytes: &[u8], sheet: &str, row: u32, col: u32) -> Data {
    let mut book: Xlsx<_> = Xlsx::new(Cursor::new(bytes.to_vec())).unwrap();
    let range = book.worksheet_range(sheet).unwrap();
    range
        .get_value((row - 1, col - 1))
        .cloned()
        .unwrap_or(Data::Empty)
}

fn formula(bytes: &[u8], sheet: &str, row: u32, col: u32) -> String {
    let mut book: Xlsx<_> = Xlsx::new(Cursor::new(bytes.to_vec())).unwrap();
    let range = book.worksheet_formula(sheet).unwrap();
    range
        .get_value((row - 1, col - 1))
        .cloned()
        .unwrap_or_default()
}

/// 一列从第 `from` 行起的字（数写成数字）。
fn column(bytes: &[u8], sheet: &str, col: u32, from: u32, to: u32) -> Vec<String> {
    (from..=to)
        .map(|r| match value(bytes, sheet, r, col) {
            Data::Empty => String::new(),
            d => d.to_string(),
        })
        .collect()
}

fn made(rows: &[&[&str]]) -> Vec<u8> {
    let sheet = NewSheet {
        name: "表".into(),
        rows: rows
            .iter()
            .map(|r| r.iter().map(|s| s.to_string()).collect())
            .collect(),
    };
    create(&[sheet], None).unwrap().bytes.unwrap()
}

const BUDGET: &str = "预算 表";
const SHEET1: &str = "xl/worksheets/sheet1.xml";

// ---------- 查找替换 ----------

#[test]
fn replace_values_numbers_and_formulas() {
    let budget = samples::budget_xlsx();
    let (out, r) = edited(
        &budget,
        json!({"replace": [{"sheet": BUDGET, "find": "网费", "with": "宽带"}]}),
    );
    assert_eq!(value(&out, BUDGET, 5, 1), Data::String("宽带".into()));
    assert!(
        r.preview.iter().any(|p| p.contains("一共替换 1 格")),
        "{:?}",
        r.preview
    );

    // 数字格：还像数的是数，不像的写成文字并提醒；不写表名是每张表（「引用」的 C1 是 7，不含 80）。
    let req = json!({"replace": [
        {"range": "B3:B3", "find": "3000", "with": "3500"},
        {"range": "B5", "find": "80", "with": "八十"}
    ]});
    let (out, r) = edited(&budget, req.clone());
    assert_eq!(value(&out, BUDGET, 3, 2), Data::Float(3500.0));
    caught(
        &budget,
        &tampered(&out, SHEET1, "<v>3500</v>", "<v>3600</v>"),
        req,
    );
    assert_eq!(value(&out, BUDGET, 5, 2), Data::String("八十".into()));
    assert!(
        r.warnings.iter().any(|w| w.contains("不像数")),
        "{:?}",
        r.warnings
    );

    // 公式：只换公式，换完没有结果，值不动。
    let (out, _) = edited(
        &budget,
        json!({"replace": [{"sheet": BUDGET, "find": "B3:B5", "with": "B3:B4", "within": "formulas"}]}),
    );
    assert_eq!(formula(&out, BUDGET, 6, 2), "SUM(B3:B4)");
    // 大小写：默认不分；match_case 时分。
    let (out, _) = edited(
        &budget,
        json!({"replace": [{"sheet": BUDGET, "range": "D3:D5", "find": "b", "with": "C", "within": "formulas"}]}),
    );
    assert_eq!(formula(&out, BUDGET, 4, 4), "C4*2");
    let r = run(
        &budget,
        json!({"replace": [{"sheet": BUDGET, "find": "b", "with": "C", "within": "formulas", "match_case": true}]}),
    );
    assert!(
        r.warnings.iter().any(|w| w.contains("没找到")),
        "{:?}",
        r.warnings
    );
    // 换坏的公式整批拒绝。
    assert!(!rejected(
        &budget,
        json!({"replace": [{"sheet": BUDGET, "find": "SUM(", "with": "SUM((", "within": "formulas"}]})
    )
    .is_empty());
}

#[test]
fn replace_in_csv_keeps_everything_else() {
    let csv = "名字,城市\n张三,北京\n李四,北京市\n".as_bytes();
    let open = Open::new("人.csv");
    let r = edit(
        csv,
        &open,
        &request(json!({"replace": [{"find": "北京", "with": "上海", "whole_cell": true}]})),
    )
    .unwrap();
    assert!(r.rejected.is_empty(), "{:?}", r.rejected);
    assert_eq!(
        String::from_utf8(r.bytes.unwrap()).unwrap(),
        "名字,城市\n张三,上海\n李四,北京市\n"
    );
    assert!(r.preview.iter().any(|p| p.contains("一共替换 1 格")));
    let r = edit(
        csv,
        &open,
        &request(json!({"replace": [{"find": "a", "with": "b", "within": "formulas"}]})),
    )
    .unwrap();
    assert!(r.bytes.is_none() && r.rejected[0].contains("没有公式"));
    let r = edit(csv, &open, &request(json!({"fill": [{"range": "A2:A3"}]}))).unwrap();
    assert!(r.bytes.is_none() && r.rejected[0].contains("只能改值"));
}

// ---------- 填充 ----------

#[test]
fn fill_down_moves_relative_references_and_copies_styles() {
    let budget = samples::budget_xlsx();
    let (out, _) = edited(
        &budget,
        json!({"fill": [
            {"sheet": BUDGET, "range": "D3:D6"},
            {"sheet": BUDGET, "range": "E3:E5"}
        ]}),
    );
    assert_eq!(formula(&out, BUDGET, 6, 4), "B6*2");
    assert_eq!(formula(&out, BUDGET, 4, 4), "B4*2");
    // 公式不带上次的结果；常数照抄，样式照抄（E3 是百分比 s="3"）。
    assert_eq!(value(&out, BUDGET, 6, 4), Data::Empty);
    assert_eq!(value(&out, BUDGET, 5, 5), Data::Float(0.125));
    let xml = part(&out, SHEET1).unwrap();
    assert!(
        xml.contains(r#"<c r="E4" s="3">"#) && xml.contains(r#"<c r="E5" s="3">"#),
        "{xml}"
    );

    // 写坏的样式、公式拦得住。
    let req = json!({"fill": [{"sheet": BUDGET, "range": "E3:E5"}]});
    let (good, _) = edited(&budget, req.clone());
    caught(
        &budget,
        &tampered(&good, SHEET1, r#"<c r="E5" s="3">"#, r#"<c r="E5">"#),
        req,
    );
    let req = json!({"fill": [{"sheet": BUDGET, "range": "D3:D6"}]});
    let (good, _) = edited(&budget, req.clone());
    caught(&budget, &tampered(&good, SHEET1, "B6*2", "B5*2"), req);
}

#[test]
fn fill_right_keeps_absolute_references() {
    let book = made(&[&["1", "2", "3"], &["=$A$1+A1", "", ""]]);
    let (out, _) = edited(
        &book,
        json!({"fill": [{"range": "A2:C2", "direction": "right"}]}),
    );
    assert_eq!(formula(&out, "表", 2, 2), "$A$1+B1");
    assert_eq!(formula(&out, "表", 2, 3), "$A$1+C1");
    // 挪出表外的引用写成 #REF!。
    let book = made(&[&["=XFD1", "x"]]);
    let (out, _) = edited(
        &book,
        json!({"fill": [{"range": "A1:B1", "direction": "right"}]}),
    );
    assert_eq!(formula(&out, "表", 1, 2), "#REF!");
    // 只有一行没有要填的。
    assert!(rejected(&book, json!({"fill": [{"range": "A1:B1"}]})).contains("没有要填的"));
}

// ---------- 排序 ----------

#[test]
fn sort_mixed_types_chinese_and_blanks_like_excel() {
    let book = made(&[
        &["名称", "值"],
        &["一", "10"],
        &["二", "b"],
        &["三", "TRUE"],
        &["四", ""],
        &["五", "A"],
        &["六", "2"],
        &["七", "波"],
        &["八", "阿"],
    ]);
    let (out, _) = edited(
        &book,
        json!({"sort": [{"range": "A1:B9", "by": [{"column": "值"}]}]}),
    );
    assert_eq!(
        column(&out, "表", 2, 2, 9),
        ["2", "10", "A", "b", "阿", "波", "true", ""]
    );
    assert_eq!(
        column(&out, "表", 1, 2, 9),
        ["六", "一", "五", "二", "八", "七", "三", "四"]
    );
    // 从大到小：空格子还在最后；只写到列的范围也认。
    let (out, _) = edited(
        &book,
        json!({"sort": [{"range": "A1:B", "by": [{"column": "B", "descending": true}]}]}),
    );
    assert_eq!(
        column(&out, "表", 2, 2, 9),
        ["true", "波", "阿", "b", "A", "10", "2", ""]
    );
    // 没有表头：第一行也排，只排范围里的列；汉字按拼音（GBK）。
    let (out, _) = edited(
        &book,
        json!({"sort": [{"range": "A2:A9", "header": false, "by": [{"column": "A"}]}]}),
    );
    assert_eq!(value(&out, "表", 1, 1), Data::String("名称".into()));
    assert_eq!(
        column(&out, "表", 1, 2, 9),
        ["八", "二", "六", "七", "三", "四", "五", "一"]
    );
    assert_eq!(value(&out, "表", 2, 2), Data::Float(10.0));
}

#[test]
fn sort_moves_formulas_with_their_rows() {
    let budget = samples::budget_xlsx();
    let req = json!({"sort": [{"sheet": BUDGET, "range": "A2:E5", "by": [{"column": "金额"}]}]});
    let (out, _) = edited(&budget, req.clone());
    assert_eq!(column(&out, BUDGET, 1, 3, 5), ["网费", "水电", "房租"]);
    assert_eq!(formula(&out, BUDGET, 3, 4), "B3*2");
    assert_eq!(value(&out, BUDGET, 3, 4), Data::Float(160.0));
    assert_eq!(formula(&out, BUDGET, 6, 2), "SUM(B3:B5)");
    // 「房租」挪到第 5 行，百分比样式跟着走。
    assert!(part(&out, SHEET1).unwrap().contains(r#"<c r="E5" s="3">"#));
    caught(
        &budget,
        &tampered(&out, SHEET1, r#"<c r="E5" s="3">"#, r#"<c r="E5">"#),
        req.clone(),
    );
    // 公式没存结果的排不了；筛掉的行先取消筛选；排序和增删行不同批。
    let fresh = made(&[&["k"], &["=1+1"], &["3"]]);
    assert!(
        rejected(
            &fresh,
            json!({"sort": [{"range": "A1:A3", "by": [{"column": "k"}]}]})
        )
        .contains("没存结果")
    );
    let objects = samples::objects_xlsx();
    assert!(
        rejected(
            &objects,
            json!({"sort": [{"sheet": "名单", "range": "A1:D9", "by": [{"column": "分数"}]}]})
        )
        .contains("先取消筛选")
    );
    assert!(
        rejected(
            &budget,
            json!({"sort": [{"sheet": BUDGET, "range": "A2:E5", "by": [{"column": "金额"}]}],
               "add_rows": [{"sheet": BUDGET, "after": 6, "rows": [["x"]]}]})
        )
        .contains("分两批")
    );
}

/// 真实文件全量核对找出的（1.2.0 第 6 期）：跨几张表的引用（`一:三!C5`）排序、填充时原样留着（写入器的改写遇到它
/// 就放弃），核对按 Excel 挪了相对引用，核对不过。现在和别的引用一样挪。
#[test]
fn sort_and_fill_move_references_across_sheet_spans() {
    let sheets: Vec<NewSheet> = ["表", "一", "二", "三"]
        .iter()
        .map(|n| NewSheet {
            name: n.to_string(),
            rows: if *n == "表" {
                vec![
                    vec!["k".into(), "f".into()],
                    vec!["1".into(), "=SUM(一:三!C5)".into()],
                    vec!["2".into(), "=SUM(一:三!C9)".into()],
                ]
            } else {
                vec![vec!["1".into()]]
            },
        })
        .collect();
    let made = create(&sheets, None).unwrap().bytes.unwrap();
    // 排序要公式存着结果
    let source = tampered(
        &tampered(
            &made,
            SHEET1,
            "<f>SUM(一:三!C5)</f>",
            "<f>SUM(一:三!C5)</f><v>0</v>",
        ),
        SHEET1,
        "<f>SUM(一:三!C9)</f>",
        "<f>SUM(一:三!C9)</f><v>0</v>",
    );
    let (out, _) = edited(
        &source,
        json!({"sort": [{"sheet": "表", "range": "A1:B3", "by": [{"column": "k", "descending": true}]}]}),
    );
    assert_eq!(formula(&out, "表", 2, 2), "SUM(一:三!C8)");
    assert_eq!(formula(&out, "表", 3, 2), "SUM(一:三!C6)");
    let (out, _) = edited(
        &source,
        json!({"fill": [{"sheet": "表", "range": "B2:B4"}]}),
    );
    assert_eq!(formula(&out, "表", 4, 2), "SUM(一:三!C7)");
}

#[test]
fn sorting_the_whole_sheet_shrinks_to_what_has_cells() {
    let book = made(&[&["名称", "值"], &["一", "3"], &["二", "1"], &["三", "2"]]);
    let req = json!({"sort": [{"range": "A1:XFD1048576", "by": [{"column": "值"}]}]});
    let (out, _) = edited(&book, req.clone());
    assert_eq!(column(&out, "表", 1, 2, 4), ["二", "三", "一"]);
    // 核对也收到同一块：换掉一格就拦下。
    let xml = part(&out, SHEET1).unwrap();
    assert!(xml.contains("<t>二</t>"), "{xml}");
    caught(
        &book,
        &tampered(&out, SHEET1, "<t>二</t>", "<t>一</t>"),
        req,
    );
    // 角上有一格：要排的真有上百亿格，拒绝。
    let (far, _) = edited(
        &book,
        json!({"changes": [{"cell": "XFD1048576", "value": "x"}]}),
    );
    assert!(
        rejected(
            &far,
            json!({"sort": [{"range": "A1:XFD1048576", "by": [{"column": "值"}]}]})
        )
        .contains("排不了")
    );
}

#[test]
fn one_batch_moves_at_most_a_million_cells() {
    let book = made(&[&["a"]]);
    let fills: Vec<_> = (0..11u8)
        .map(|i| json!({"range": format!("{0}1:{0}100000", (b'A' + i) as char)}))
        .collect();
    let why = rejected(&book, json!({"fill": fills}));
    assert!(why.contains("一共要动超过 1000000 格"), "{why}");
}

// ---------- 备注 ----------

#[test]
fn a_note_on_a_sheet_without_notes_builds_every_part() {
    let budget = samples::budget_xlsx();
    let req =
        json!({"notes": [{"sheet": BUDGET, "cell": "B6", "text": "合计看这里", "author": "编者"}]});
    let (out, _) = edited(&budget, req.clone());
    let comments = part(&out, "xl/comments1.xml").unwrap();
    assert!(comments.contains("<author>编者</author>") && comments.contains("合计看这里"));
    let vml = part(&out, "xl/drawings/vmlDrawing1.vml").unwrap();
    assert!(vml.contains("<x:Row>5</x:Row>") && vml.contains("<x:Column>1</x:Column>"));
    assert!(vml.contains("2, 15, 4, 10, 4, 15, 8, 4"), "{vml}");
    let rels = part(&out, "xl/worksheets/_rels/sheet1.xml.rels").unwrap();
    assert!(rels.contains("/comments\"") && rels.contains("/vmlDrawing\""));
    let types = part(&out, "[Content_Types].xml").unwrap();
    assert!(types.contains("/xl/comments1.xml") && types.contains("Extension=\"vml\""));
    let sheet = part(&out, SHEET1).unwrap();
    assert!(sheet.contains("xmlns:r=\""), "根元素上声明关系的前缀");
    let (margins, legacy) = (
        sheet.find("<pageMargins").unwrap(),
        sheet.find("legacyDrawing").unwrap(),
    );
    assert!(margins < legacy, "legacyDrawing 在 pageMargins 后面");

    // 写坏的字、框、位置都拦得住。
    caught(
        &budget,
        &tampered(&out, "xl/comments1.xml", "合计看这里", "合计"),
        req.clone(),
    );
    caught(
        &budget,
        &tampered(
            &out,
            "xl/drawings/vmlDrawing1.vml",
            "<x:Row>5</x:Row>",
            "<x:Row>4</x:Row>",
        ),
        req.clone(),
    );
    caught(
        &budget,
        &tampered(
            &out,
            "[Content_Types].xml",
            "spreadsheetml.comments+xml",
            "spreadsheetml.x+xml",
        ),
        req,
    );
}

#[test]
fn notes_on_two_sheets_without_notes_get_their_own_parts() {
    let budget = samples::budget_xlsx();
    let (out, _) = edited(
        &budget,
        json!({"notes": [
            {"sheet": BUDGET, "cell": "B6", "text": "一"},
            {"sheet": "引用", "cell": "A1", "text": "二"}
        ]}),
    );
    let one = part(&out, "xl/comments1.xml").unwrap();
    let two = part(&out, "xl/comments2.xml").unwrap();
    assert!(one.contains(">一<") && two.contains(">二<"), "{one}\n{two}");
    let (v1, v2) = (
        part(&out, "xl/drawings/vmlDrawing1.vml").unwrap(),
        part(&out, "xl/drawings/vmlDrawing2.vml").unwrap(),
    );
    let idmap = |v: &str| {
        v.split("data=\"")
            .nth(1)
            .unwrap()
            .split('"')
            .next()
            .unwrap()
            .to_string()
    };
    assert_ne!(idmap(&v1), idmap(&v2));
    let rels2 = part(&out, "xl/worksheets/_rels/sheet2.xml.rels").unwrap();
    assert!(
        rels2.contains("comments2.xml") && rels2.contains("vmlDrawing2.vml"),
        "{rels2}"
    );
}

#[test]
fn a_full_drawing_block_gets_another_idmap_number() {
    // 一批写 1023 条备注（一张表一次做完）：正好占满 idmap 1 的块（1025 到 2047）。
    let book = made(&[&["a"]]);
    let many: Vec<_> = (1..=1023)
        .map(|r| json!({"cell": format!("C{r}"), "text": format!("第{r}条")}))
        .collect();
    let (full, _) = edited(&book, json!({"notes": many}));
    let vml = part(&full, "xl/drawings/vmlDrawing1.vml").unwrap();
    assert!(
        vml.contains("data=\"1\"") && vml.contains("_x0000_s2047\""),
        "{}",
        &vml[..300]
    );
    assert_eq!(vml.matches("<v:shape ").count(), 1023);
    // 再加一条：块满了，加一个包里没用过的号。
    let req = json!({"notes": [{"cell": "D1", "text": "满了"}]});
    let (out, _) = edited(&full, req.clone());
    let vml = part(&out, "xl/drawings/vmlDrawing1.vml").unwrap();
    assert!(vml.contains("data=\"1,2\""), "{}", &vml[..300]);
    assert!(vml.contains("_x0000_s2049\""));
    // 核对：编号落在块外、和别的形状重号都拦得住。
    caught(
        &full,
        &tampered(
            &out,
            "xl/drawings/vmlDrawing1.vml",
            "_x0000_s2049\"",
            "_x0000_s2048\"",
        ),
        req.clone(),
    );
    caught(
        &full,
        &tampered(
            &out,
            "xl/drawings/vmlDrawing1.vml",
            "_x0000_s2049\"",
            "_x0000_s1025\"",
        ),
        req,
    );
}

#[test]
fn notes_written_then_moved_by_added_rows() {
    let budget = samples::budget_xlsx();
    let (out, _) = edited(
        &budget,
        json!({"notes": [{"sheet": BUDGET, "cell": "B6", "text": "合计"}],
               "add_rows": [{"sheet": BUDGET, "after": 3, "rows": [["新"]]}]}),
    );
    let comments = part(&out, "xl/comments1.xml").unwrap();
    assert!(comments.contains(r#"ref="B7""#), "{comments}");
    let vml = part(&out, "xl/drawings/vmlDrawing1.vml").unwrap();
    assert!(vml.contains("<x:Row>6</x:Row>"), "{vml}");
}

#[test]
fn notes_edit_delete_and_threads() {
    let objects = samples::objects_xlsx();
    let req = json!({"notes": [
        {"sheet": "名单", "cell": "C2", "text": "新加的", "author": "编者"},
        {"sheet": "名单", "cell": "A2", "text": "组长（改）"},
        {"sheet": "名单", "cell": "B5", "text": ""}
    ]});
    let (out, _) = edited(&objects, req.clone());
    let comments = part(&out, "xl/comments1.xml").unwrap();
    assert!(comments.contains("组长（改）") && comments.contains("新加的"));
    assert!(!comments.contains(r#"ref="B5""#));
    caught(
        &objects,
        &tampered(&out, "xl/comments1.xml", "组长（改）", "组长"),
        req,
    );
    // 新式批注：改内容拒绝，删掉连同对话。
    assert!(
        rejected(
            &objects,
            json!({"notes": [{"sheet": "扩展", "cell": "A1", "text": "改"}]})
        )
        .contains("新式批注")
    );
    let (out, _) = edited(
        &objects,
        json!({"notes": [{"sheet": "扩展", "cell": "A1", "text": ""}]}),
    );
    let names: Vec<String> = zip::ZipArchive::new(Cursor::new(out.as_slice()))
        .unwrap()
        .file_names()
        .map(|n| n.unwrap().into_owned())
        .collect();
    assert!(
        !names.iter().any(|n| n.contains("threadedComment")),
        "{names:?}"
    );
}

// ---------- 超链接 ----------

#[test]
fn links_add_replace_and_delete_with_their_rels() {
    let budget = samples::budget_xlsx();
    let req = json!({"links": [
        {"sheet": BUDGET, "cell": "A3", "url": "https://example.invalid/rent", "tip": "看合同"},
        {"sheet": BUDGET, "cell": "A6", "to": "引用!a1", "text": "合计（看引用）"}
    ]});
    let (out, _) = edited(&budget, req.clone());
    let sheet = part(&out, SHEET1).unwrap();
    assert!(sheet.contains(r#"location="引用!A1""#) && sheet.contains(r#"tooltip="看合同""#));
    assert_eq!(
        value(&out, BUDGET, 6, 1),
        Data::String("合计（看引用）".into())
    );
    let rels = part(&out, "xl/worksheets/_rels/sheet1.xml.rels").unwrap();
    assert!(
        rels.contains(r#"Target="https://example.invalid/rent" TargetMode="External""#),
        "{rels}"
    );
    caught(
        &budget,
        &tampered(
            &out,
            "xl/worksheets/_rels/sheet1.xml.rels",
            "example.invalid/rent",
            "example.invalid/x",
        ),
        req.clone(),
    );
    caught(&budget, &tampered(&out, SHEET1, "看合同", "看"), req);

    // 删掉外部的那个：关系也去掉；换掉位置的照原地换。
    let objects = samples::objects_xlsx();
    let (out, _) = edited(
        &objects,
        json!({"links": [
            {"sheet": "名单", "cell": "E2", "url": ""},
            {"sheet": "名单", "cell": "E3", "to": "名单!A1"}
        ]}),
    );
    let rels = part(&out, "xl/worksheets/_rels/sheet1.xml.rels").unwrap();
    assert!(!rels.contains("/hyperlink\""), "{rels}");
    let sheet = part(&out, SHEET1).unwrap();
    assert!(!sheet.contains(r#"ref="E2""#) && sheet.contains(r#"location="名单!A1""#));
    // 只认 http、https、mailto。
    assert!(
        rejected(
            &budget,
            json!({"links": [{"sheet": BUDGET, "cell": "A3", "url": "file:///etc/passwd"}]})
        )
        .contains("http://")
    );
}

// ---------- 一批里的先后 ----------

#[test]
fn link_urls_are_percent_encoded() {
    let budget = samples::budget_xlsx();
    let req = json!({"links": [{"sheet": BUDGET, "cell": "A3", "url": "https://example.invalid/房租 合同?a=[1]&b=%20"}]});
    let (out, _) = edited(&budget, req.clone());
    let rels = part(&out, "xl/worksheets/_rels/sheet1.xml.rels").unwrap();
    assert!(
        rels.contains(r#"Target="https://example.invalid/%E6%88%BF%E7%A7%9F%20%E5%90%88%E5%90%8C?a=%5B1%5D&amp;b=%20""#),
        "{rels}"
    );
    // 原样写的（没编码的空格）核对拦得住。
    caught(
        &budget,
        &tampered(
            &out,
            "xl/worksheets/_rels/sheet1.xml.rels",
            "%20%E5",
            " %E5",
        ),
        req,
    );
}

#[test]
fn two_items_on_one_cell_are_rejected() {
    let budget = samples::budget_xlsx();
    let why = rejected(
        &budget,
        json!({"changes": [{"sheet": BUDGET, "cell": "A5", "value": "x"}],
               "replace": [{"sheet": BUDGET, "find": "网费", "with": "宽带"}]}),
    );
    assert!(why.contains("同一格"), "{why}");
    let why = rejected(
        &budget,
        json!({"fill": [{"sheet": BUDGET, "range": "E3:E5"}],
               "sort": [{"sheet": BUDGET, "range": "A2:E5", "by": [{"column": "金额"}]}]}),
    );
    assert!(why.contains("同一格"), "{why}");
    // 不相交的几项一起过。
    edited(
        &budget,
        json!({"changes": [{"sheet": BUDGET, "cell": "C6", "value": "备"}],
               "replace": [{"sheet": BUDGET, "range": "A5", "find": "网费", "with": "宽带"}],
               "notes": [{"sheet": BUDGET, "cell": "B6", "text": "合计"}],
               "links": [{"sheet": BUDGET, "cell": "A3", "url": "mailto:a@example.invalid"}]}),
    );
}
