//! `word_compare`（`compare::run`）。每组都用 `word_revise` 全部接受、全部拒绝结果文件，读回每段的字：
//! 接受 = 新稿，拒绝 = 旧稿；`word_read` 读得出修订。另有改坏的文件，核对要查得出。

#![cfg(feature = "samples")]

use std::collections::BTreeSet;

use engine_word::Document;
use engine_word::compare::{self, Compared, Kind, Options};
use engine_word::package::Package;
use engine_word::read::ReadOptions;
use engine_word::revise::{self, Action, ReviseOps};
use engine_word::samples::{
    self, compare_doc as doc, compare_field as field, compare_para as para, compare_run as r,
    compare_table as table,
};

const DATE: &str = "2026-12-08T03:04:05Z";

fn opts() -> Options {
    Options {
        author: "对比".into(),
        date: DATE.into(),
        track_formats: false,
    }
}

fn bytes(p: &Package) -> Vec<u8> {
    p.write().unwrap()
}

fn plains(b: &[u8]) -> Vec<String> {
    Document::open(b)
        .unwrap()
        .read(&ReadOptions::ALL)
        .unwrap()
        .paras
        .iter()
        .filter(|p| !p.copy)
        .map(|p| p.plain.clone())
        .collect()
}

fn decide(b: &[u8], action: Action) -> Vec<u8> {
    let out = revise::apply(
        &Document::open(b).unwrap(),
        &ReviseOps {
            all: Some(action),
            ..ReviseOps::default()
        },
    )
    .unwrap();
    assert!(out.rejected.is_empty(), "{:#?}", out.rejected);
    assert_eq!(out.left, 0);
    out.bytes
}

fn run(old: &[u8], new: &[u8]) -> Compared {
    compare::run(
        &Document::open(old).unwrap(),
        &Document::open(new).unwrap(),
        &opts(),
    )
    .unwrap_or_else(|e| panic!("{e}：{:?}", e.detail()))
}

/// 对比、核对两种看法；交回结果
fn both(old: &[u8], new: &[u8]) -> Compared {
    let out = run(old, new);
    assert!(!out.bytes.is_empty(), "没交文件：{:#?}", out.items);
    let read = Document::open(&out.bytes)
        .unwrap()
        .read(&ReadOptions::ALL)
        .unwrap();
    assert!(read.counts.revisions > 0);
    assert_eq!(read.counts.revisions, out.revisions);
    assert_eq!(
        plains(&decide(&out.bytes, Action::Accept)),
        plains(new),
        "全部接受"
    );
    assert_eq!(
        plains(&decide(&out.bytes, Action::Reject)),
        plains(old),
        "全部拒绝"
    );
    out
}

fn body(paras: &[&str]) -> Vec<u8> {
    let b: String = paras.iter().map(|t| para("", &r(t))).collect();
    bytes(&doc(&b, &[]))
}

fn kinds(out: &Compared) -> Vec<Kind> {
    out.items.iter().map(|i| i.kind).collect()
}

#[test]
fn sample_pair() {
    let (old, new) = (
        bytes(&samples::build_compare_old()),
        bytes(&samples::build_compare_new()),
    );
    let out = both(&old, &new);
    let c = &out.counts;
    assert_eq!(
        (c.changed, c.added, c.deleted, c.format, c.unmarked),
        (4, 3, 1, 1, 1),
        "{:#?}",
        out.items
    );
    // 改字：中文、英文词，段内写成插入删除（不是整段换写）
    let first = &out.items[0];
    assert_eq!(first.kind, Kind::Changed);
    assert_eq!(first.para, Some(2));
    assert_eq!(first.before, "今天天气很好，我们去公园散步。");
    assert!(first.note.is_none());
    // 引文换了：整段换写
    let cite = out
        .items
        .iter()
        .find(|i| i.before.contains("张三"))
        .unwrap();
    assert!(cite.note.as_deref().unwrap().contains("引文"), "{cite:?}");
    // 脚注只列出
    assert!(
        out.items
            .iter()
            .any(|i| i.kind == Kind::Unmarked && i.label.contains("脚注"))
    );
    // 加粗：只记格式不同
    let f = out.items.iter().find(|i| i.kind == Kind::Format).unwrap();
    assert!(f.note.as_deref().unwrap().contains("加粗"));
    // 表格多的一行是插入行
    let xml = Document::open(&out.bytes)
        .unwrap()
        .package()
        .get_str("word/document.xml")
        .unwrap();
    assert!(xml.contains("<w:trPr><w:ins "), "{xml}");
    // 结构化数据
    let json = serde_json::to_value(&out).unwrap();
    assert_eq!(json["items"][0]["kind"], "changed");
    assert_eq!(json["items"][0]["container"]["in"], "body");
}

#[test]
fn words_and_chars() {
    let old = body(&["中文改几个字的一段。", "We like apples and pears."]);
    let new = body(&["中文换几个词的一段！", "We love apples, pears and plums."]);
    let out = both(&old, &new);
    assert_eq!(kinds(&out), [Kind::Changed, Kind::Changed]);
    assert!(out.items.iter().all(|i| i.note.is_none()));
    // 英文按词：like → love 是删一个词插一个词
    let xml = Document::open(&out.bytes)
        .unwrap()
        .package()
        .get_str("word/document.xml")
        .unwrap();
    assert!(
        xml.contains(r#"<w:delText xml:space="preserve">like</w:delText>"#),
        "{xml}"
    );
    assert!(
        xml.contains(r#"<w:t xml:space="preserve">love</w:t>"#),
        "{xml}"
    );
}

#[test]
fn whole_paragraphs_added_and_deleted() {
    let old = body(&["第一段。", "要删的一段，和别的不像。", "第三段。"]);
    let new = body(&["第一段。", "第三段。", "最后加了完全不同的话"]);
    let out = both(&old, &new);
    assert_eq!(kinds(&out), [Kind::Deleted, Kind::Added]);
    let del = &out.items[0];
    assert_eq!((del.para, del.old_para), (Some(2), Some(2)));
    // 末尾加的段后面没有段落：前一段的段落标记标插入
    assert!(out.items[1].note.as_deref().unwrap().contains("前一段"));
    // 删末尾的段
    let old = body(&["第一段。", "第二段。", "末尾这段会被删掉，内容很长很长。"]);
    let new = body(&["第一段。", "第二段。"]);
    let out = both(&old, &new);
    assert_eq!(kinds(&out), [Kind::Deleted]);
    // 开头加两段
    let old = body(&["原来的第一段。"]);
    let new = body(&["加的甲。", "加的乙。", "原来的第一段。"]);
    assert_eq!(kinds(&both(&old, &new)), [Kind::Added, Kind::Added]);
}

#[test]
fn merged_and_split_paragraphs() {
    let old = body(&["前一半的字在这里，", "后一半的字在那里。", "尾。"]);
    let new = body(&["前一半的字在这里，后一半的字在那里。", "尾。"]);
    both(&old, &new);
    both(&new, &old);
}

#[test]
fn tables() {
    let t = |rows: &[&[&str]]| {
        bytes(&doc(
            &format!("{}{}", table(rows), para("", &r("表后。"))),
            &[],
        ))
    };
    // 格子改字、加行
    let old = t(&[&["名称", "数"], &["甲", "一百"]]);
    let new = t(&[&["名称", "数"], &["甲", "两百"], &["乙", "三百"]]);
    let out = both(&old, &new);
    assert_eq!(kinds(&out), [Kind::Changed, Kind::Added, Kind::Added]);
    assert!(matches!(
        out.items[0].container,
        Some(engine_word::read::Container::Table {
            table: 1,
            row: 2,
            col: 2
        })
    ));
    // 格子里的字整个换了（不像）：配成一对
    let old = t(&[&["是"]]);
    let new = t(&[&["否"]]);
    assert_eq!(kinds(&both(&old, &new)), [Kind::Changed]);
    // 旧稿多的行：写成删除行
    let old = t(&[&["名称"], &["甲"], &["乙"]]);
    let new = t(&[&["名称"], &["乙"]]);
    let out = run(&old, &new);
    assert_eq!(kinds(&out), [Kind::Deleted]);
    assert!(out.items[0].note.as_deref().unwrap().contains("第 2 行"));
    both(&old, &new);
    // 整张新表
    let old = body(&["一段。", "尾。"]);
    let new = bytes(&doc(
        &format!(
            "{}{}{}",
            para("", &r("一段。")),
            table(&[&["新", "表"]]),
            para("", &r("尾。"))
        ),
        &[],
    ));
    let out = both(&old, &new);
    assert_eq!(kinds(&out), [Kind::Added, Kind::Added]);
    // 新表后面加的空段：前后都不是能并的段落，全部拒绝以后剩一个空段（清单里写明）
    let old = body(&["只有一段。"]);
    let new = bytes(&doc(
        &format!("{}{}<w:p/>", para("", &r("只有一段。")), table(&[&["新"]])),
        &[],
    ));
    let out = run(&old, &new);
    assert!(
        out.items
            .last()
            .unwrap()
            .note
            .as_deref()
            .unwrap()
            .contains("空段")
    );
    assert_eq!(plains(&decide(&out.bytes, Action::Accept)), plains(&new));
    assert_eq!(
        plains(&decide(&out.bytes, Action::Reject)),
        ["只有一段。", ""]
    );
}

#[test]
fn paragraphs_next_to_tables() {
    let tb = table(&[&["格"]]);
    // 表格前删一段、加一段
    let old = bytes(&doc(
        &format!(
            "{}{}{tb}{}",
            para("", &r("开头。")),
            para("", &r("表格前要删的说明文字。")),
            para("", &r("尾。"))
        ),
        &[],
    ));
    let new = bytes(&doc(
        &format!("{}{tb}{}", para("", &r("开头。")), para("", &r("尾。"))),
        &[],
    ));
    let out = both(&old, &new);
    assert_eq!(kinds(&out), [Kind::Deleted]);
    both(&new, &old);
}

#[test]
fn fields_and_formulas() {
    let cite = |who: &str| field(r#"ADDIN ZOTERO_ITEM CSL_CITATION {}"#, who);
    // 改的字不挨着域：段内改
    let old = bytes(&doc(
        &para(
            "",
            &format!(
                "{}{}{}",
                r("前面的话"),
                cite("（甲，2020）"),
                r("后面的字。")
            ),
        ),
        &[],
    ));
    let new = bytes(&doc(
        &para(
            "",
            &format!(
                "{}{}{}",
                r("前面的话"),
                cite("（甲，2020）"),
                r("后面改了的字。")
            ),
        ),
        &[],
    ));
    let out = both(&old, &new);
    assert!(out.items[0].note.is_none(), "{:?}", out.items[0]);
    // 域本身变了：整段换写
    let new = bytes(&doc(
        &para(
            "",
            &format!(
                "{}{}{}",
                r("前面的话"),
                cite("（乙，2021）"),
                r("后面的字。")
            ),
        ),
        &[],
    ));
    let out = both(&old, &new);
    assert!(
        out.items[0]
            .note
            .as_deref()
            .unwrap()
            .starts_with("整段换写")
    );
    // 带公式的段改字：差别碰到公式时整段换写
    let math = r#"<m:oMath><m:r><m:t>x</m:t></m:r></m:oMath>"#;
    let old = bytes(&doc(
        &para("", &format!("{}{math}{}", r("设"), r("为正数。"))),
        &[],
    ));
    let new = bytes(&doc(
        &para("", &format!("{}{}", r("设"), r("为正数。"))),
        &[],
    ));
    let out = both(&old, &new);
    assert!(
        out.items[0].note.as_deref().unwrap().contains("公式"),
        "{:?}",
        out.items[0]
    );
    // 公式没动、别处改字：段内改
    let new = bytes(&doc(
        &para("", &format!("{}{math}{}", r("设"), r("为负数。"))),
        &[],
    ));
    let out = both(&old, &new);
    assert!(out.items[0].note.is_none(), "{:?}", out.items[0]);
}

/// 域的头（开头、域代码、分隔）和尾，中间的字自己放，能跨段
fn field_head(instr: &str) -> String {
    let whole = field(instr, "\u{1}");
    whole[..whole.find("<w:r><w:t").unwrap()].to_string()
}

const FIELD_END: &str = r#"<w:r><w:fldChar w:fldCharType="end"/></w:r>"#;

fn document_xml(b: &[u8]) -> String {
    Document::open(b)
        .unwrap()
        .package()
        .get_str("word/document.xml")
        .unwrap()
}

/// 域跨好几段（目录、参考文献表）：开头、结尾落在不同的改动里也能全部接受、全部拒绝，域一直是整的
#[test]
fn fields_across_paragraphs_survive_reject() {
    let head = field_head("ADDIN TEST");
    let file = |b: String| bytes(&doc(&b, &[]));
    let p = |x: &str| para("", x);
    let old = file(
        p(&r("正文开头"))
            + &p(&(head.clone() + &r("参考条目甲的内容很长很长")))
            + &p(&(r("参考条目乙的内容很长很长") + FIELD_END))
            + &p(&r("正文结尾")),
    );
    let cases = [
        // 结尾挪到新加的一段里
        p(&(head.clone() + &r("参考条目甲的内容很长很长")))
            + &p(&r("参考条目乙的内容很长很长"))
            + &p(FIELD_END),
        // 开头那段换了、尾上加一段
        p(&(head.clone() + &r("完全另写的一条文献在这里")))
            + &p(&r("参考条目乙的内容很长很长"))
            + &p(&(r("新加的条目丙") + FIELD_END)),
        // 开头和字、结尾和字在同一个 run 里
        p(&(head
            .replace("</w:r><w:r>", "")
            .replace("</w:r>", "<w:t>换掉的头一条字数也不少</w:t></w:r>")))
            + &p(&r("参考条目乙的内容很长很长"))
            + &p(
                r#"<w:r><w:rPr><w:b/></w:rPr><w:t>新的一条</w:t><w:fldChar w:fldCharType="end"/></w:r>"#,
            ),
    ];
    for (k, body) in cases.into_iter().enumerate() {
        let new = file(p(&r("正文开头")) + &body + &p(&r("正文结尾")));
        let out = both(&old, &new);
        for action in [Action::Accept, Action::Reject] {
            let xml = document_xml(&decide(&out.bytes, action));
            let of = |t: &str| xml.find(&format!(r#"w:fldCharType="{t}""#));
            let (b, s, e) = (of("begin"), of("separate"), of("end"));
            assert!(b.is_some() && b < s && s < e, "第 {k} 组 {action:?}：{xml}");
        }
        assert!(
            out.warnings
                .iter()
                .any(|w| w.contains("域") && w.contains("全部拒绝")),
            "第 {k} 组：{:?}",
            out.warnings
        );
        // 域里第一段换掉的旧字留在域里面，更新域时不会剩在外面
        if k == 1 {
            let xml = document_xml(&decide(&out.bytes, Action::Reject));
            assert!(
                xml.find("separate").unwrap() < xml.find("参考条目甲").unwrap(),
                "{xml}"
            );
        }
    }
    // 整个域都在加的几段里：照旧整块标插入，拒绝后一点不剩，不用提醒
    let plain = file(p(&r("正文开头")) + &p(&r("正文结尾")));
    let out = both(&plain, &old);
    assert!(!document_xml(&decide(&out.bytes, Action::Reject)).contains("fldChar"));
    assert!(out.warnings.is_empty(), "{:?}", out.warnings);
}

/// 整张新加的表格有上下合并的格子：全部拒绝时整张去掉；只加了合并块里的一行的照旧做不了，写进提醒
#[test]
fn added_tables_with_merged_cells_are_rejected_whole() {
    let merged = |t: String, from: usize| {
        let mut k = 0;
        t.split("</w:tcPr>")
            .map(|x| x.to_string())
            .reduce(|a, b| {
                k += 1;
                // 每行两格：第一列从第 from 行起合并
                let m = match (k % 2 == 1, k / 2) {
                    (true, row) if row == from => r#"<w:vMerge w:val="restart"/>"#,
                    (true, row) if row > from => "<w:vMerge/>",
                    _ => "",
                };
                format!("{a}{m}</w:tcPr>{b}")
            })
            .unwrap()
    };
    let (p1, p2) = (para("", &r("表前面的话。")), para("", &r("表后面的话。")));
    let rows: &[&[&str]] = &[&["甲", "一"], &["", "二"], &["", "三"]];
    let old = bytes(&doc(&format!("{p1}{p2}"), &[]));
    let new = bytes(&doc(&format!("{p1}{}{p2}", merged(table(rows), 0)), &[]));
    let out = both(&old, &new);
    assert!(out.warnings.is_empty(), "{:?}", out.warnings);

    let old = bytes(&doc(
        &format!("{p1}{}{p2}", merged(table(&rows[..2]), 0)),
        &[],
    ));
    let out = run(&old, &new);
    assert!(
        out.warnings
            .iter()
            .any(|w| w.contains("全部拒绝") && w.contains("上下合并")),
        "{:?}",
        out.warnings
    );
}

#[test]
fn same_text_gives_no_file() {
    let a = bytes(&samples::build_compare_old());
    let out = run(&a, &a);
    assert!(out.same && out.bytes.is_empty() && out.items.is_empty());
    assert_eq!(out.revisions, 0);
}

#[test]
fn revisions_in_the_drafts() {
    let rev = bytes(&samples::build_revisions());
    let plain = body(&["随便一段。"]);
    // 新稿有修订：拒绝
    let e = compare::run(
        &Document::open(&plain).unwrap(),
        &Document::open(&rev).unwrap(),
        &opts(),
    )
    .unwrap_err();
    assert_eq!(e.kind(), "not_editable");
    assert!(e.to_string().contains("word_revise"));
    // 旧稿有修订：按全部接受以后的比
    let accepted = decide(&rev, Action::Accept);
    let new = {
        let d = Document::open(&accepted).unwrap();
        let reading = d.read(&ReadOptions::ALL).unwrap();
        let p = reading
            .paras
            .iter()
            .find(|p| p.plain.contains("结束"))
            .unwrap();
        engine_word::edit::apply(&d, &[engine_word::Edit::for_para(p, "结束了。")])
            .unwrap()
            .bytes
    };
    let out = compare::run(
        &Document::open(&rev).unwrap(),
        &Document::open(&new).unwrap(),
        &opts(),
    )
    .unwrap();
    assert!(out.warnings[0].contains("全部接受"), "{:?}", out.warnings);
    assert_eq!(plains(&decide(&out.bytes, Action::Accept)), plains(&new));
    assert_eq!(
        plains(&decide(&out.bytes, Action::Reject)),
        plains(&accepted)
    );
}

#[test]
fn bad_author() {
    let a = body(&["一"]);
    let e = compare::run(
        &Document::open(&a).unwrap(),
        &Document::open(&a).unwrap(),
        &Options {
            author: String::new(),
            date: DATE.into(),
            track_formats: false,
        },
    )
    .unwrap_err();
    assert_eq!(e.kind(), "bad_args");
}

/// 改坏的文件核对查得出
#[test]
fn tampered_files_are_caught() {
    let (old, new) = (
        bytes(&samples::build_compare_old()),
        bytes(&samples::build_compare_new()),
    );
    let out = run(&old, &new);
    let new_doc = Document::open(&new).unwrap();
    compare::verify(&new_doc, &out, &out.bytes).unwrap();
    let xml = Document::open(&out.bytes)
        .unwrap()
        .package()
        .get_str("word/document.xml")
        .unwrap();
    let with = |x: String| {
        let mut p = Document::open(&out.bytes).unwrap().package().clone();
        p.set("word/document.xml", x.into_bytes());
        p.write().unwrap()
    };
    // 插入的字改了
    let bad = xml.replacen(
        r#"<w:t xml:space="preserve">不错</w:t>"#,
        r#"<w:t xml:space="preserve">不对</w:t>"#,
        1,
    );
    assert_ne!(bad, xml);
    let e = compare::verify(&new_doc, &out, &with(bad)).unwrap_err();
    assert!(e.contains("全部接受"), "{e}");
    // 漏标一段删除：删掉的段的段落标记不标
    let start = xml.find("这一段会被删掉").unwrap();
    let p0 = xml[..start].rfind("<w:p>").unwrap();
    let seg = &xml[p0..start];
    let rpr0 = seg.find("<w:rPr><w:del ").unwrap();
    let rpr1 = seg[rpr0..].find("</w:rPr>").unwrap() + rpr0 + "</w:rPr>".len();
    let bad = format!("{}{}{}", &xml[..p0 + rpr0], &xml[p0 + rpr1..], "");
    let e = compare::verify(&new_doc, &out, &with(bad)).unwrap_err();
    assert!(!e.is_empty());
    // 整个删除修订拿掉
    let d0 = xml.find("<w:del ").unwrap();
    let d1 = xml[d0..].find("</w:del>").unwrap() + d0 + "</w:del>".len();
    let bad = format!("{}{}", &xml[..d0], &xml[d1..]);
    let e = compare::verify(&new_doc, &out, &with(bad)).unwrap_err();
    assert!(e.contains("全部拒绝") || e.contains("修订元素"), "{e}");
    // 别的部件变了
    let mut p = Document::open(&out.bytes).unwrap().package().clone();
    let styles = p.get_str("word/styles.xml").unwrap();
    p.set(
        "word/styles.xml",
        styles.replacen("<w:style ", "<w:style  ", 1).into_bytes(),
    );
    let e = compare::verify(&new_doc, &out, &p.write().unwrap()).unwrap_err();
    assert!(e.contains("不该变"), "{e}");
}

#[test]
fn inserted_paragraphs_with_section_breaks_are_accounted_for_when_rejected() {
    let tail = para("", &r("existing paragraph"));
    let before = doc(&tail, &[]);
    let after = doc(
        &format!(
            "{}{}{tail}",
            para("<w:sectPr/>", &r("inserted section")),
            para("", &r("inserted paragraph")),
        ),
        &[],
    );
    let old = Document::open(&bytes(&before)).unwrap();
    let new = Document::open(&bytes(&after)).unwrap();
    let out = compare::run(&old, &new, &opts()).unwrap();
    assert!(!out.bytes.is_empty());
    compare::verify(&new, &out, &out.bytes).unwrap();
    assert!(out.items.iter().any(|item| {
        item.note
            .as_deref()
            .is_some_and(|note| note.contains("分节符") && note.contains("空段"))
    }));
}

/// 公式里的换行（Word 写成 `m:r` 里的 `w:br`）不算段的字：旧稿、新稿有这种公式都比得了
#[test]
fn breaks_inside_formulas_do_not_fail_the_check() {
    let math = concat!(
        r#"<m:oMath xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math">"#,
        r#"<m:r><w:br/><m:t>x=1</m:t></m:r></m:oMath>"#,
    );
    let with = bytes(&doc(
        &format!(
            "{}{}{}",
            para("", &r("共同的开头一段")),
            para("", &format!("{math}{}", r("（3.1）"))),
            para("", &r("共同的结尾一段"))
        ),
        &[],
    ));
    let without = body(&["共同的开头一段", "完全无关的句子", "共同的结尾一段"]);
    both(&with, &without);
    both(&without, &with);
}

/// 前一段带文本框、段落标记借来标删除（后面是表格）：并了以后这一段还排在自己的文本框前面，
/// 抄来的空段也接受得了
#[test]
fn a_host_of_a_text_box_can_lend_its_mark() {
    let boxed = concat!(
        r#"<w:r><w:pict><v:shape xmlns:v="urn:schemas-microsoft-com:vml"><v:textbox><w:txbxContent>"#,
        r#"<w:p><w:r><w:t>框里的字</w:t></w:r></w:p></w:txbxContent></v:textbox></v:shape></w:pict></w:r>"#,
    );
    let host = para("", &format!("{}{boxed}", r("带文本框的一段")));
    let t = table(&[&["甲", "乙"]]);
    let end = para("", &r("结尾"));
    let new = bytes(&doc(&format!("{host}{t}{end}"), &[]));
    for gone in [r("旧稿才有的一段"), String::new()] {
        let old = bytes(&doc(&format!("{host}{}{t}{end}", para("", &gone)), &[]));
        let out = run(&old, &new);
        let kinds = kinds(&out);
        assert_eq!(kinds, [Kind::Deleted], "{:#?}", out.items);
        assert_eq!(plains(&decide(&out.bytes, Action::Accept)), plains(&new));
        assert_eq!(plains(&decide(&out.bytes, Action::Reject)), plains(&old));
    }
}

/// 正文每段的字，跨段的域的结果用方括号标出来：`开始|[甲|乙]|结束`
fn bracketed(b: &[u8]) -> Vec<String> {
    let xml = document_xml(b);
    let mut out = vec![String::new()];
    let mut rest = xml.as_str();
    while let Some(i) = rest.find('<') {
        let e = rest[i..].find('>').unwrap() + i;
        let tag = &rest[i..=e];
        rest = &rest[e + 1..];
        let last = out.last_mut().unwrap();
        if tag.contains(r#"fldCharType="separate""#) {
            last.push('[');
        } else if tag.contains(r#"fldCharType="end""#) {
            last.push(']');
        } else if tag == "</w:p>" {
            out.push(String::new());
        } else if tag.starts_with("<w:t>") || tag.starts_with("<w:t ") {
            last.push_str(&rest[..rest.find('<').unwrap()]);
        }
    }
    out.pop();
    out
}

/// 每个有字的段：字、在不在域里（只要一部分在里面的写成 None）
fn inside(b: &[u8]) -> Vec<(String, Option<bool>)> {
    let mut depth = 0;
    let mut out = Vec::new();
    for p in bracketed(b) {
        let mut text = String::new();
        let mut seen = BTreeSet::new();
        for c in p.chars() {
            match c {
                '[' => depth += 1,
                ']' => depth -= 1,
                c => {
                    text.push(c);
                    seen.insert(depth > 0);
                }
            }
        }
        if !text.is_empty() {
            let one = (seen.len() == 1).then(|| seen.contains(&true));
            out.push((text, one));
        }
    }
    out
}

/// 域的开头、结尾放在哪：（开头单独一段，结尾：0 在最后一条里、1 单独一段、2 在后面那段的开头）
type Shape = (bool, usize);

const SHAPES: [Shape; 5] = [(false, 0), (false, 1), (false, 2), (true, 0), (true, 1)];

fn listing(instr: &str, items: &[&str], (own_head, end): Shape) -> String {
    let mut lines: Vec<String> = items.iter().map(|t| r(t)).collect();
    let head = field_head(instr);
    if own_head {
        lines.insert(0, head);
    } else {
        lines[0].insert_str(0, &head);
    }
    match end {
        0 => lines.last_mut().unwrap().push_str(FIELD_END),
        1 => lines.push(FIELD_END.into()),
        _ => {}
    }
    lines.iter().map(|l| para("", l)).collect()
}

fn with_listing(items: &[&str], shape: Shape) -> Vec<u8> {
    let last = if shape.1 == 2 { FIELD_END } else { "" };
    bytes(&doc(
        &format!(
            "{}{}{}",
            para("", &r("正文开头")),
            listing(r#"TOC \o "1-3""#, items, shape),
            para("", &format!("{last}{}", r("正文结尾")))
        ),
        &[],
    ))
}

/// 目录删、加、换首项末项中间项：全部拒绝以后每段在不在域里和旧稿一样，全部接受以后和新稿一样
#[test]
fn listing_items_stay_inside_their_field() {
    // 互相不像的短条目、互相像的长条目（像的会配成「改了的段」）
    let names: [&[&str]; 2] = [
        &["甲", "乙", "丙", "丁"],
        &[
            "第一章 采样方法 1",
            "第二章 采样结果 3",
            "第三章 后续工作 5",
            "第四章 后续计划 8",
        ],
    ];
    let lists: [&[usize]; 10] = [
        &[0, 1, 2],
        &[1, 2],
        &[0, 1],
        &[0, 2],
        &[1],
        &[0, 1, 2, 3],
        &[1, 2, 3],
        &[3],
        &[3, 0, 1],
        &[0, 3, 2],
    ];
    let mut bad = Vec::new();
    for (n, names) in names.iter().enumerate() {
        let pick = |l: &[usize]| l.iter().map(|k| names[*k]).collect::<Vec<_>>();
        for k in 0..100 {
            let (a, b) = (lists[k / 10], lists[k % 10]);
            // 抽着比（5000 组全跑要好几分钟）
            for (i, j) in (0..25).map(|k| (k / 5, k % 5)) {
                if a == b && i == j || (k * 7 + i * 5 + j + n) % step(31) != 0 {
                    continue;
                }
                let old = with_listing(&pick(a), SHAPES[i]);
                let new = with_listing(&pick(b), SHAPES[j]);
                let out = run(&old, &new);
                if out.bytes.is_empty() {
                    assert_eq!(plains(&old), plains(&new));
                    continue;
                }
                let no = decide(&out.bytes, Action::Reject);
                let yes = decide(&out.bytes, Action::Accept);
                assert_eq!(plains(&no), plains(&old));
                assert_eq!(plains(&yes), plains(&new));
                if inside(&no) != inside(&old)
                    || bracketed(&yes) != bracketed(&new)
                    || i == j && bracketed(&no) != bracketed(&old)
                    || out.warnings.iter().any(|w| w.contains("旧稿第"))
                {
                    bad.push(format!(
                        "{}→{}：拒绝 {}，接受 {}，{:?}",
                        bracketed(&old).join("|"),
                        bracketed(&new).join("|"),
                        bracketed(&no).join("|"),
                        bracketed(&yes).join("|"),
                        out.warnings
                    ));
                }
            }
        }
    }
    assert!(
        bad.is_empty(),
        "{} 组：\n{}",
        bad.len(),
        bad[..bad.len().min(12)].join("\n")
    );
}

/// 目录在正文末尾、格子里，前后紧挨着另一个目录，条目里套着页码域：一样
#[test]
fn listings_at_edges_and_side_by_side() {
    let toc = |items: &[&str]| listing(r#"TOC \o "1-3""#, items, (false, 0));
    let figs = |items: &[&str]| listing(r#"TOC \h \z \c "图""#, items, (false, 0));
    let nested = |items: &[&str]| -> String {
        let lines: Vec<String> = items
            .iter()
            .map(|t| format!("{}{}", r(t), field("PAGEREF _Toc1", "7")))
            .collect();
        let k = lines.len() - 1;
        lines
            .iter()
            .enumerate()
            .map(|(i, l)| {
                let head = if i == 0 {
                    field_head("TOC")
                } else {
                    String::new()
                };
                para(
                    "",
                    &format!("{head}{l}{}", if i == k { FIELD_END } else { "" }),
                )
            })
            .collect()
    };
    // 条目包在超链接里，最后一条带分节符
    let linked = |items: &[&str]| -> String {
        let k = items.len() - 1;
        items
            .iter()
            .enumerate()
            .map(|(i, t)| {
                let head = if i == 0 {
                    field_head("TOC")
                } else {
                    String::new()
                };
                let link = format!(r#"<w:hyperlink w:anchor="_Toc{i}">{}</w:hyperlink>"#, r(t));
                if i == k {
                    para("<w:sectPr/>", &format!("{head}{link}{FIELD_END}"))
                } else {
                    para("", &format!("{head}{link}"))
                }
            })
            .collect::<String>()
            + &para("", &r("尾"))
    };
    let cell = |x: String| {
        table(&[&["\u{1}", "右"]]).replace(&para("", &r("\u{1}")), &x) + &para("", &r("尾"))
    };
    let start = para("", &r("开始"));
    let sets: [(&[&str], &[&str]); 6] = [
        (&["甲", "乙", "丙"], &["甲", "乙"]),
        (&["甲", "乙", "丙"], &["乙", "丙"]),
        (&["甲", "乙"], &["甲", "乙", "丙"]),
        (&["乙", "丙"], &["甲", "乙", "丙"]),
        (&["甲", "乙"], &["乙", "丙"]),
        (&["甲", "乙", "丙"], &["乙"]),
    ];
    for (a, b) in sets {
        let mut cases = vec![
            (toc(a), toc(b)),
            (nested(a), nested(b)),
            (linked(a), linked(b)),
            (cell(toc(a)), cell(toc(b))),
            (toc(a) + &figs(b), toc(b) + &figs(a)),
            (figs(a), toc(&["子", "丑"]) + &figs(b)),
        ];
        for (x, y) in &mut cases {
            let old = bytes(&doc(&format!("{start}{x}"), &[]));
            let new = bytes(&doc(&format!("{start}{y}"), &[]));
            let out = both(&old, &new);
            let no = decide(&out.bytes, Action::Reject);
            assert_eq!(
                document_xml(&no).matches("<w:sectPr").count(),
                document_xml(&old).matches("<w:sectPr").count()
            );
            assert_eq!(
                inside(&no),
                inside(&old),
                "{:?}→{:?}",
                bracketed(&old),
                bracketed(&new)
            );
            assert_eq!(
                bracketed(&decide(&out.bytes, Action::Accept)),
                bracketed(&new)
            );
            assert!(
                !out.warnings.iter().any(|w| w.contains("旧稿第")),
                "{:?}",
                out.warnings
            );
        }
    }
}

/// 域本身加了、没了，拒绝以后回不到原样：写进提醒，核对也查得出没说的
#[test]
fn field_ranges_that_cannot_come_back_are_reported() {
    let old = with_listing(&["甲", "乙", "丙"], (false, 0));
    let new = body(&["正文开头", "甲", "乙", "丁", "正文结尾"]);
    for (a, b, what) in [(&old, &new, "域外"), (&new, &old, "域里")] {
        let out = both(a, b);
        assert!(
            out.warnings
                .iter()
                .any(|w| w.contains("全部拒绝") && w.contains("旧稿第") && w.contains(what)),
            "{:?}",
            out.warnings
        );
    }
    // 结果里域的结尾被挪了：核对不过
    let new = with_listing(&["甲", "乙"], (false, 0));
    let out = run(&old, &new);
    let xml = document_xml(&out.bytes);
    assert_eq!(xml.matches(FIELD_END).count(), 1);
    let moved = xml.replace(FIELD_END, "").replacen(
        &r("正文结尾"),
        &format!("{}{FIELD_END}", r("正文结尾")),
        1,
    );
    let mut p = Document::open(&out.bytes).unwrap().package().clone();
    p.set("word/document.xml", moved.into_bytes());
    let new = Document::open(&new).unwrap();
    compare::verify(&new, &out, &out.bytes).unwrap();
    let e = compare::verify(&new, &out, &p.write().unwrap()).unwrap_err();
    assert!(e.contains("域"), "{e}");
}

/// 抽着比：每几组跑一组；`COMPARE_STEP=1` 全跑
fn step(usual: usize) -> usize {
    std::env::var("COMPARE_STEP")
        .ok()
        .and_then(|x| x.parse().ok())
        .unwrap_or(usual)
}

/// 挨着的、套着的域换了各自盖住的字：不在哪个域外也核对不过
#[test]
fn trading_items_between_fields_fails_the_check() {
    for (old, new, find, put) in [
        ("[甲|乙][丙|丁]", "[甲|乙][丙|戊]", "乙", "甲"),
        ("{[甲|乙|丙]|丁}", "{[甲|乙|丙]|戊}", "丙", "乙"),
    ] {
        let out = run(&drawn(old, false), &drawn(new, false));
        let new = Document::open(&drawn(new, false)).unwrap();
        compare::verify(&new, &out, &out.bytes).unwrap();
        // 第一个结尾挪到前一条后面
        let xml = document_xml(&out.bytes);
        let bad =
            xml.replacen(FIELD_END, "", 1)
                .replacen(&r(put), &format!("{}{FIELD_END}", r(put)), 1);
        assert_eq!(bad.matches(FIELD_END).count(), 2, "{find}");
        let mut p = Document::open(&out.bytes).unwrap().package().clone();
        p.set("word/document.xml", bad.into_bytes());
        let e = compare::verify(&new, &out, &p.write().unwrap()).unwrap_err();
        assert!(e.contains("域"), "{e}");
    }
}

/// 照样子造正文：`|` 换段，`[…]` 目录域，`{…}` 外面套的域；`one_run`：一段里域的结构和字都在同一个 run 里
fn drawn(shape: &str, one_run: bool) -> Vec<u8> {
    let (toc, outer) = (field_head(r#"TOC \o "1-3""#), field_head("IF 1 = 1"));
    let mut out = String::from("<w:p>");
    for c in shape.chars() {
        match c {
            '|' => out.push_str("</w:p><w:p>"),
            '[' => out.push_str(&toc),
            '{' => out.push_str(&outer),
            ']' | '}' => out.push_str(FIELD_END),
            c => out.push_str(&r(&c.to_string())),
        }
    }
    if one_run {
        out = out.replace("</w:r><w:r>", "");
    }
    bytes(&doc(&(out + "</w:p>"), &[]))
}

/// 每个跨段的域、目录盖住的字：（第几段，第几个字），空段算段落标记；前面是「是不是目录」
fn covers(b: &[u8]) -> Vec<(bool, BTreeSet<(usize, usize)>)> {
    let xml = document_xml(b);
    let toc: Vec<bool> = xml
        .split("<w:instrText")
        .skip(1)
        .map(|x| x.split("</w:instrText>").next().unwrap().contains("TOC"))
        .collect();
    let mut done = Vec::new();
    type Open = (usize, usize, BTreeSet<(usize, usize)>);
    let mut open: Vec<Open> = Vec::new();
    let mut n = 0;
    for (p, line) in bracketed(b).iter().enumerate() {
        let mut k = 0;
        for c in line.chars() {
            match c {
                '[' => {
                    open.push((n, p, BTreeSet::new()));
                    n += 1;
                }
                ']' => {
                    let (k, from, set) = open.pop().unwrap();
                    if from < p || toc[k] {
                        done.push((k, (toc[k], set)));
                    }
                }
                _ => {
                    open.iter_mut().for_each(|f| {
                        f.2.insert((p, k));
                    });
                    k += 1;
                }
            }
        }
        if k == 0 {
            open.iter_mut().for_each(|f| {
                f.2.insert((p, 0));
            });
        }
    }
    done.sort_by_key(|f| f.0);
    done.into_iter().map(|f| f.1).collect()
}

/// 对比一组：字都对，接受以后每个域原样；拒绝以后每个域和旧稿一样时不提醒，不一样时提醒的方向对。
/// 交回拒绝以后有没有回到旧稿
fn restores(old: &str, new: &str) -> bool {
    let what = format!("{old} → {new}");
    let (a, b) = (
        drawn(old, old.len() % 2 == 1),
        drawn(new, new.len().is_multiple_of(3)),
    );
    let out = compare::run(
        &Document::open(&a).unwrap(),
        &Document::open(&b).unwrap(),
        &opts(),
    )
    .unwrap_or_else(|e| panic!("{what}：{e:?}"));
    if out.bytes.is_empty() {
        return true;
    }
    let no = decide(&out.bytes, Action::Reject);
    let yes = decide(&out.bytes, Action::Accept);
    assert_eq!(plains(&no), plains(&a), "{what}");
    assert_eq!(plains(&yes), plains(&b), "{what}");
    assert_eq!(covers(&yes), covers(&b), "{what}");
    let (want, got) = (covers(&a), covers(&no));
    let union = |f: &[(bool, BTreeSet<(usize, usize)>)]| -> BTreeSet<(usize, usize)> {
        f.iter().flat_map(|x| x.1.iter().copied()).collect()
    };
    let (uw, ug) = (union(&want), union(&got));
    let said = |x: &str| {
        out.warnings
            .iter()
            .any(|w| w.contains("旧稿第") && w.contains(x))
    };
    let show = || {
        format!(
            "{what}：拒绝 {}，{:#?}",
            bracketed(&no).join("|"),
            out.warnings
        )
    };
    assert_eq!(said("会落在域外"), !uw.is_subset(&ug), "{}", show());
    assert_eq!(said("会落在目录"), !ug.is_subset(&uw), "{}", show());
    assert_eq!(said("旧稿第"), want != got, "{}", show());
    want == got
}

const PICKS: [&str; 7] = ["甲", "甲|乙", "甲|乙|丙", "乙|丙", "丙|甲", "乙", "甲|丙"];

/// 域的首尾和正文同在一段：域内外的字各在各的一边
#[test]
fn text_beside_a_field_stays_outside() {
    assert!(restores("[甲|乙]丁", "[甲|乙|丙]丁"));
    assert!(restores("[甲|乙|丙]丁", "[甲|乙]丁"));
    let same = ["前|[A]丁|后", "前|录[A]|后", "录[A]丁", "前|录[A]丁|后"];
    let (mut k, mut ok, mut all) = (0, 0, 0);
    for (a, b) in PICKS.iter().flat_map(|a| PICKS.iter().map(move |b| (a, b))) {
        for x in same {
            for y in same.iter().map(|y| y.to_string()).chain([
                x.replace('丁', "戊"),
                x.replace('录', "子丑"),
                x.replace('丁', "丁|戊"),
                x.replace('录', "子|录"),
                x.replace(']', "]|"),
            ]) {
                k += 1;
                if k % step(23) != 0 {
                    continue;
                }
                let done = restores(&x.replace('A', a), &y.replace('A', b));
                // 切点的写法一样的都要回得去
                let mid = |s: &str| (s.contains("录["), s.contains("]丁") || s.contains("]戊"));
                let swap = y.replace("丑[", "录[");
                assert!(done || mid(x) != mid(&swap), "{x} {a} → {y} {b}");
                ok += done as usize;
                all += 1;
            }
        }
    }
    println!("同段有正文：{all} 组，回到旧稿 {ok} 组");
}

/// 域套着域：里外两层各自不变
#[test]
fn nested_fields_keep_their_own_ranges() {
    assert!(restores("{[甲|乙|丙]}", "{[甲|乙]}"));
    // 外层没了、里面的变成跨段的：回不去，照实提醒
    assert!(!restores("前|{子|[甲]}后", "前|子|[甲|乙]后"));
    let same = [
        "前|{[A]}|后",
        "前|{子|[A]|丑}|后",
        "前|{[A]|丑}|后",
        "前|{子[A]丑}|后",
        "前|{[A]丑}后",
        "前|{子|[A]}后",
    ];
    let (mut k, mut ok, mut all) = (0, 0, 0);
    for (a, b) in PICKS.iter().flat_map(|a| PICKS.iter().map(move |b| (a, b))) {
        for x in same {
            for y in same.iter().map(|y| y.to_string()).chain([
                x.replace('丑', "寅"),
                x.replace(['{', '}'], ""),
                x.replace(['[', ']'], ""),
            ]) {
                k += 1;
                if k % step(23) != 0 {
                    continue;
                }
                let done = restores(&x.replace('A', a), &y.replace('A', b));
                // 只有一条时，外层的域开头、结尾在同一段里，不算跨段的
                let alike = x == y.replace('寅', "丑") && a.contains('|') && b.contains('|');
                assert!(done || !alike, "{x} {a} → {y} {b}");
                ok += done as usize;
                all += 1;
            }
        }
    }
    println!("嵌套：{all} 组，回到旧稿 {ok} 组");
}

/// 两个域挨着、共用一段：条目不换到另一个域里
#[test]
fn neighbouring_fields_do_not_trade_items() {
    let same = [
        "前|[A][B]|后",
        "前|[A]|[B]|后",
        "前|[A|][B]|后",
        "前|[A]中[B]|后",
        "[A][B]后",
    ];
    let (mut k, mut ok, mut all) = (0, 0, 0);
    for (a, b) in PICKS.iter().flat_map(|a| PICKS.iter().map(move |b| (a, b))) {
        for (c, d) in [
            ("子|丑", "子|丑"),
            ("子|丑", "丑"),
            ("丑", "子|丑"),
            ("子", "甲|乙"),
        ] {
            for (x, y) in same.iter().flat_map(|x| same.iter().map(move |y| (x, y))) {
                k += 1;
                if k % step(47) != 0 {
                    continue;
                }
                let fill = |s: &str, p: &str, q: &str| s.replace('A', p).replace('B', q);
                let done = restores(&fill(x, a, c), &fill(y, b, d));
                assert!(done || x != y, "{x} {a} {c} → {y} {b} {d}");
                ok += done as usize;
                all += 1;
            }
        }
    }
    println!("相邻：{all} 组，回到旧稿 {ok} 组");
}

#[test]
fn deleted_rows_and_direct_format() {
    for rows in [&["三", "四"], &["一", "二"], &["一", "四"], &["新", "稿"]] {
        let make = |rs: &[&str]| {
            bytes(&doc(
                &(table(&rs.iter().map(std::slice::from_ref).collect::<Vec<_>>()) + "<w:p/>"),
                &[],
            ))
        };
        both(&make(&["一", "二", "三", "四"]), &make(rows));
    }
    let old = bytes(&doc(
        &para(
            "<w:jc w:val=\"left\"/>",
            "<w:r><w:rPr><w:b/><w:sz w:val=\"28\"/><w:color w:val=\"FF0000\"/></w:rPr><w:t>甲</w:t></w:r><w:r><w:t>乙丙</w:t></w:r>",
        ),
        &[],
    ));
    for s in ["甲乙丙", "甲乙丁"] {
        let new = body(&[s]);
        let out = compare::run(
            &Document::open(&old).unwrap(),
            &Document::open(&new).unwrap(),
            &Options {
                track_formats: true,
                ..opts()
            },
        )
        .unwrap();
        assert_eq!(out.same, s == "甲乙丙");
        assert_eq!(out.format_revisions, 2);
        let mut bad = Document::open(&out.bytes).unwrap().package().clone();
        bad.set(
            "word/document.xml",
            document_xml(&out.bytes)
                .replace("FF0000", "00FFFF")
                .into_bytes(),
        );
        assert!(compare::verify(&Document::open(&new).unwrap(), &out, &bytes(&bad)).is_err());
        let rejected = document_xml(&decide(&out.bytes, Action::Reject));
        assert!(rejected.contains("FF0000") && rejected.contains("left"));
        assert!(!document_xml(&decide(&out.bytes, Action::Accept)).contains("FF0000"));
    }
}

#[test]
fn grid_exceptions_and_row_check() {
    let t = table(&[&["甲"], &[""], &["乙"]]);
    let new = bytes(&doc(&table(&[&["甲"], &["乙"]]), &[]));
    for attr in [r#"<w:gridSpan w:val="2"/>"#, "<w:vMerge/>"] {
        let old = bytes(&doc(
            &t.replacen("</w:tcPr>", &format!("{attr}</w:tcPr>"), 2)
                .replacen(attr, "", 1),
            &[],
        ));
        let out = run(&old, &new);
        assert_eq!(kinds(&out), [Kind::Unmarked]);
        assert!(!out.same);
    }
    let old = bytes(&doc(&t, &[]));
    let out = both(&old, &new);
    let mut bad = Document::open(&out.bytes).unwrap().package().clone();
    let mut xml = document_xml(&out.bytes);
    let pos = xml.find("<w:trPr>").unwrap();
    let start = xml[..pos].rfind("<w:tr>").unwrap();
    let end = pos + xml[pos..].find("</w:tr>").unwrap() + 7;
    xml.replace_range(start..end, "");
    bad.set("word/document.xml", xml.into_bytes());
    assert!(compare::verify(&Document::open(&new).unwrap(), &out, &bytes(&bad)).is_err());
}

#[test]
fn style_in_a_cell_and_missing_references() {
    let new = table(&[&["甲乙"]]) + "<w:p/>";
    let old = new.replace(
        "<w:p><w:r>",
        r#"<w:p><w:pPr><w:pStyle w:val="Absent"/><w:numPr><w:numId w:val="101"/></w:numPr></w:pPr><w:r><w:rPr><w:rStyle w:val="Gone"/><w:i/></w:rPr>"#,
    );
    let open = |s: &str| Document::open(&bytes(&doc(s, &[]))).unwrap();
    let result = compare::run(
        &open(&old),
        &open(&new),
        &Options {
            track_formats: true,
            ..opts()
        },
    )
    .unwrap();
    assert_eq!(result.format_revisions, 2);
    for k in ["pStyle", "rStyle", "numPr"] {
        assert!(result.warnings.iter().any(|w| w.contains(k)));
    }
    let xml = document_xml(&decide(&result.bytes, Action::Reject));
    assert!(
        xml.contains("<w:i/>")
            && !xml.contains("Absent")
            && !xml.contains("Gone")
            && !xml.contains("numId")
    );
}

#[test]
fn old_paragraph_style_and_run_split() {
    let new = body(&["甲乙丙"]);
    let xml = document_xml(&bytes(&samples::build_compare_old()));
    let parsed = roxmltree::Document::parse(&xml).unwrap();
    let id = parsed
        .descendants()
        .find(|n| n.tag_name().name() == "pStyle")
        .unwrap()
        .attributes()
        .find(|a| a.name() == "val")
        .unwrap()
        .value();
    let old = bytes(&doc(
        &para(
            &format!(r#"<w:pStyle w:val="{id}"/>"#),
            &format!(
                "{}<w:r><w:rPr><w:b/></w:rPr><w:t>乙</w:t></w:r>{}",
                r("甲"),
                r("丙")
            ),
        ),
        &[],
    ));
    let n = Document::open(&new).unwrap();
    let result = compare::run(
        &Document::open(&old).unwrap(),
        &n,
        &Options {
            track_formats: true,
            ..opts()
        },
    )
    .unwrap();
    assert_eq!(result.format_revisions, 2);
    assert_eq!(result.items[0].kind, Kind::Format);
    assert!(
        result.items[0]
            .note
            .as_ref()
            .unwrap()
            .contains("已写成修订")
    );
    let xml = document_xml(&result.bytes);
    assert!(xml.contains("rPrChange") && xml.contains("pPrChange"));
    let mut bad = Document::open(&result.bytes).unwrap().package().clone();
    bad.set(
        "word/document.xml",
        xml.replace(&format!(r#"<w:pStyle w:val="{id}"/>"#), "<w:keepNext/>")
            .into_bytes(),
    );
    assert!(compare::verify(&n, &result, &bytes(&bad)).is_err());
    let restored = document_xml(&decide(&result.bytes, Action::Reject));
    assert!(restored.contains("pStyle"));
    let tree = roxmltree::Document::parse(&restored).unwrap();
    let bold: String = tree
        .descendants()
        .filter(|x| {
            x.tag_name().name() == "r" && x.descendants().any(|v| v.tag_name().name() == "b")
        })
        .flat_map(|n| n.descendants().filter(|t| t.tag_name().name() == "t"))
        .filter_map(|t| t.text())
        .collect();
    assert_eq!(bold, "乙");
}

#[test]
fn borrowed_mark() {
    let old = bytes(&doc(&para(r#"<w:jc w:val="center"/>"#, &r("A")), &[]));
    let new = bytes(&doc(
        &(para(r#"<w:jc w:val="center"/>"#, &r("A")) + &para(r#"<w:jc w:val="right"/>"#, &r("B"))),
        &[],
    ));
    let n = Document::open(&new).unwrap();
    let out = compare::run(
        &Document::open(&old).unwrap(),
        &n,
        &Options {
            track_formats: true,
            ..opts()
        },
    )
    .unwrap();
    let mut bad = n.package().clone();
    bad.set(
        "word/document.xml",
        {
            let mut xml = document_xml(&out.bytes);
            let pos = xml.rfind("center").unwrap();
            xml.replace_range(pos..pos + 6, "left");
            xml
        }
        .into_bytes(),
    );
    assert!(compare::verify(&n, &out, &bytes(&bad)).is_err());
    assert!(document_xml(&decide(&out.bytes, Action::Reject)).contains("center"));
    let changed = bytes(&doc(&para(r#"<w:jc w:val="both"/>"#, &r("A")), &[]));
    let out = compare::run(
        &Document::open(&changed).unwrap(),
        &n,
        &Options {
            track_formats: true,
            ..opts()
        },
    )
    .unwrap();
    assert!(document_xml(&decide(&out.bytes, Action::Reject)).contains("both"));
}
#[test]
fn row_boundary() {
    let make = |t: String| bytes(&doc(&(t + &table(&[&["C"]])), &[]));
    let old = make(table(&[&["A"], &["B"]]));
    let new = make(table(&[&["A"]]));
    let out = run(&old, &new);
    let n = Document::open(&new).unwrap();
    let mut bad = n.package().clone();
    let mut xml = document_xml(&out.bytes);
    bad.set(
        "word/document.xml",
        xml.replacen("</w:tcPr>", r#"<w:gridSpan w:val="2"/></w:tcPr>"#, 1)
            .into_bytes(),
    );
    assert!(compare::verify(&n, &out, &bytes(&bad)).is_err());
    let pos = xml.find("<w:trPr>").unwrap();
    let start = xml[..pos].rfind("<w:tr>").unwrap();
    let end = pos + xml[pos..].find("</w:tr>").unwrap() + 7;
    let row = xml[start..end].to_owned();
    xml.replace_range(start..end, "");
    xml.insert_str(xml.rfind("<w:tr>").unwrap(), &row);
    bad.set("word/document.xml", xml.into_bytes());
    assert!(compare::verify(&n, &out, &bytes(&bad)).is_err());
}

/// 两稿都有的行只是合并不同：照新稿、提醒，不算核对不过。
#[test]
fn merged_columns_follow_the_new_draft() {
    let old = table(&[&["甲", "乙"], &["丙", "丁"]]);
    let new = old.replacen("</w:tcPr>", r#"<w:gridSpan w:val="3"/></w:tcPr>"#, 1);
    assert_ne!(old, new);
    for (a, b) in [(&old, &new), (&new, &old)] {
        let make = |t: &str, tail: &str| bytes(&doc(&(t.to_owned() + &para("", &r(tail))), &[]));
        let (a, b) = (make(a, "旧尾"), make(b, "新尾"));
        let out = run(&a, &b);
        assert!(out.warnings.iter().any(|w| w.contains("合并的列数")));
        let n = Document::open(&b).unwrap();
        compare::verify(&n, &out, &out.bytes).unwrap();
        // 字还是逐格对的
        let mut bad = n.package().clone();
        bad.set(
            "word/document.xml",
            document_xml(&out.bytes)
                .replacen("丙", "两", 1)
                .into_bytes(),
        );
        assert!(compare::verify(&n, &out, &bytes(&bad)).is_err());
    }
}

#[test]
fn nested_formats() {
    let make = |s: &str| {
        Document::open(&bytes(&doc(
            &para(
                "",
                &format!(r#"<w:fldSimple w:instr=" PAGE ">{s}</w:fldSimple>"#),
            ),
            &[],
        )))
        .unwrap()
    };
    let old = make("<w:r><w:rPr><w:b/></w:rPr><w:t>甲</w:t></w:r><w:r><w:t>乙</w:t></w:r>");
    for raw in [
        r("甲乙"),
        r("甲乙").replace("<w:r>", r#"<w:r xmlns:local="urn:example">"#),
    ] {
        let out = compare::run(
            &old,
            &make(&raw),
            &Options {
                track_formats: true,
                ..opts()
            },
        )
        .unwrap();
        assert!(document_xml(&decide(&out.bytes, Action::Reject)).contains("<w:b"));
    }
}

#[test]
fn equation_note() {
    let make = |x: &str| {
        Document::open(&bytes(&doc(&para(&format!(r#"<w:jc w:val="{x}"/>"#),&format!(r#"{}<m:oMath xmlns:m="http://schemas.openxmlformats.org/officeDocument/2006/math"><m:r><m:t>{x}</m:t></m:r></m:oMath>"#,r("前"))),&[]))).unwrap()
    };
    let out = compare::run(
        &make("left"),
        &make("right"),
        &Options {
            track_formats: true,
            ..opts()
        },
    )
    .unwrap();
    assert!(out.items[0].note.as_ref().unwrap().contains("公式"));
}
