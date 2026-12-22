//! `word_compare`（`compare::run`）。每组都用 `word_revise` 全部接受、全部拒绝结果文件，读回每段的字：
//! 接受 = 新稿，拒绝 = 旧稿；`word_read` 读得出修订。另有改坏的文件，核对要查得出。

#![cfg(feature = "samples")]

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
    // 旧稿多的行：不插回，只列出
    let old = t(&[&["名称"], &["甲"], &["乙"]]);
    let new = t(&[&["名称"], &["乙"]]);
    let out = run(&old, &new);
    assert_eq!(kinds(&out), [Kind::Unmarked]);
    assert!(out.items[0].note.as_deref().unwrap().contains("第 2 行"));
    assert!(out.bytes.is_empty());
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
