//! 修订：读出来的编号、种类、合并规则；`word_read` 的修订一节和段说明；`word_find` 的标注；
//! `word_revise` 的接受和拒绝（全部、按编号、按作者、按段、移动的两头、并段、表格行、格式、做不了的几种）；
//! 核对函数在改坏的文件上查得出。样本是 `samples::build_revisions()`（编号见它开头的说明）。

#![cfg(feature = "samples")]

mod common;

use std::sync::Once;

use engine_core::Cancel;
use engine_core::call::{LocalHost, Output, ToolError};
use engine_word::package::Package;
use engine_word::read::{Parts, Reading, View};
use engine_word::revise::{self, Action, ReviseOps, Revised};
use engine_word::revisions::RevKind;
use engine_word::{Document, ReadOptions, samples};
use serde_json::{Value, json};

const FILE: &str = "samples/out/revisions-test.docx";

fn bytes() -> Vec<u8> {
    samples::build_revisions().write().unwrap()
}

fn doc() -> Document {
    Document::open(&bytes()).unwrap()
}

fn all(doc: &Document) -> Reading {
    doc.read(&ReadOptions {
        from: 1,
        limit: usize::MAX,
        max_chars: usize::MAX,
        parts: Parts::ALL,
        view: View::Marked,
    })
    .unwrap()
}

fn plains(bytes: &[u8]) -> Vec<String> {
    let d = Document::open(bytes).unwrap();
    all(&d).paras.into_iter().map(|p| p.plain).collect()
}

fn run(ops: ReviseOps) -> Revised {
    revise::apply(&doc(), &ops).unwrap()
}

fn every(a: Action) -> ReviseOps {
    ReviseOps {
        all: Some(a),
        ..Default::default()
    }
}

fn numbers(out: &Revised) -> Vec<usize> {
    out.changed.iter().map(|c| c.revision).collect()
}

/// 说好不改的部件逐字节一样
fn same_parts_except(old: &[u8], new: &[u8], changed: &[&str]) {
    let (a, b) = (Package::read(old).unwrap(), Package::read(new).unwrap());
    assert_eq!(a.names(), b.names());
    for name in a.names() {
        if !changed.contains(&name) {
            assert_eq!(a.get(name), b.get(name), "{name} 不该变");
        }
    }
}

fn call(name: &str, args: Value) -> Result<Output, ToolError> {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        std::fs::create_dir_all("samples/out").unwrap();
        std::fs::write(FILE, bytes()).unwrap();
    });
    let host = LocalHost { yes: false };
    let cancel = Cancel::new();
    engine_word::tools::call(name, &args, &host.ctx(&cancel))
}

const ACCEPTED: &[&str] = &[
    "修订样本",
    "这一段新加的字。",
    "删掉几个字。",
    "价格下跌了。",
    "开头分成几块的插入结尾。",
    "留下的字。",
    "中间段。要挪走的句子。",
    "上一段的末尾下一段的开头。",
    "被分开的前半",
    "后半。",
    "加粗的字和没变的字。",
    "改了样式的段",
    "甲",
    "乙",
    "新行",
    "新",
    "带脚注的段",
    "批注的删除。",
    "页码：1，日期。",
    "结束。",
];

const REJECTED: &[&str] = &[
    "修订样本",
    "这一段字。",
    "删掉多余的几个字。",
    "价格上涨了。",
    "开头结尾。",
    "要挪走的句子。留下的字。",
    "中间段。",
    "上一段的末尾",
    "下一段的开头。",
    "被分开的前半后半。",
    "加粗的字和没变的字。",
    "改了样式的段",
    "甲",
    "乙",
    "旧行",
    "旧",
    "带脚注的段",
    "批注夹着批注的删除。",
    "页码1，日期2026。",
    "结束。",
];

// ---------- 读 ----------

#[test]
fn revisions_are_numbered_and_grouped() {
    let r = all(&doc());
    assert_eq!(r.counts.revisions, 17);
    let got: Vec<(usize, RevKind, &str, &str, &str)> = r
        .revisions
        .iter()
        .map(|x| {
            (
                x.index,
                x.kind,
                x.author.as_str(),
                x.label.as_str(),
                x.text.as_str(),
            )
        })
        .collect();
    use RevKind::*;
    assert_eq!(
        got,
        vec![
            (1, Insert, "林青", "第 2 段", "新加的"),
            (2, Delete, "周岚", "第 3 段", "多余的"),
            // 一删一插紧挨着：两条，删除在前
            (3, Delete, "林青", "第 4 段", "上涨"),
            (4, Insert, "林青", "第 4 段", "下跌"),
            // 三个 w:ins 紧挨着：一条
            (5, Insert, "周岚", "第 5 段", "分成几块的插入"),
            (6, MoveFrom, "林青", "第 6 段", "要挪走的句子。"),
            (7, MoveTo, "林青", "第 7 段", "要挪走的句子。"),
            (8, Paragraph, "周岚", "第 8 段", ""),
            (9, Paragraph, "林青", "第 10 段", ""),
            (10, Format, "周岚", "第 12 段", "加粗的字"),
            (11, Format, "林青", "第 13 段", "改了样式的段"),
            (
                12,
                Row,
                "周岚",
                "表格 1 第 2 行第 1 格（第 16 段）",
                "新行新"
            ),
            (
                13,
                Row,
                "林青",
                "表格 1 第 3 行第 1 格（第 18 段）",
                "旧行旧"
            ),
            (14, Delete, "林青", "第 21 段", "夹着批注"),
            (15, Insert, "周岚", "第 22 段", "："),
            (16, Delete, "林青", "第 22 段", "2026"),
            (17, Insert, "周岚", "脚注 1", "补充"),
        ]
    );
    let detail = |n: usize| r.revisions[n - 1].detail.as_str();
    assert_eq!(detail(6), "移到修订 7，第 7 段");
    assert_eq!(detail(7), "从修订 6，第 6 段移来");
    assert_eq!(detail(8), "和下一段并成一段");
    assert_eq!(detail(9), "从这里分成两段");
    assert_eq!(detail(10), "加粗");
    assert_eq!(detail(11), "样式 Normal → heading 2");
    assert_eq!(detail(12), "插入的行");
    assert_eq!(detail(13), "删除的行");
    assert_eq!(r.revisions[16].para, 1);
    // 段的字照旧是全部接受以后的样子（删掉的不算、插入的算）
    let plain: Vec<&str> = r.paras.iter().map(|p| p.plain.as_str()).collect();
    assert_eq!(plain[3], "价格下跌了。");
    assert_eq!(plain[17], "");
    // 段上记着碰到它的修订
    assert_eq!(r.paras[3].revisions, [3, 4]);
    assert_eq!(r.paras[15].revisions, [12]);
    assert_eq!(r.paras[21].has, ["修订 15–16"]);
    assert_eq!(r.paras[3].fixed, Some("修订"));
}

#[test]
fn adjacency_rules() {
    // 段末插入接段落标记的插入再接下一段开头的插入：一条；中间隔了字就断开
    let body = concat!(
        r#"<w:p><w:pPr><w:rPr><w:ins w:id="1" w:author="甲" w:date="2026-12-01T00:00:00Z"/></w:rPr></w:pPr>"#,
        r#"<w:r><w:t>a</w:t></w:r><w:ins w:id="2" w:author="甲"><w:r><w:t>b</w:t></w:r></w:ins></w:p>"#,
        r#"<w:p><w:ins w:id="3" w:author="甲"><w:r><w:t>c</w:t></w:r></w:ins><w:r><w:t>d</w:t></w:r>"#,
        r#"<w:ins w:id="4" w:author="甲"><w:r><w:t>e</w:t></w:r></w:ins><w:ins w:id="5" w:author="乙"><w:r><w:t>f</w:t></w:r></w:ins></w:p>"#,
        r#"<w:p><w:r><w:t>end</w:t></w:r></w:p>"#,
    );
    let d = Document::open(&tiny(body)).unwrap();
    let r = all(&d);
    let got: Vec<(usize, &str, &str)> = r
        .revisions
        .iter()
        .map(|x| (x.index, x.author.as_str(), x.text.as_str()))
        .collect();
    assert_eq!(got, [(1, "甲", "bc"), (2, "甲", "e"), (3, "乙", "f")]);
    assert_eq!(r.revisions[0].detail, "含分段");
    assert_eq!(r.revisions[0].date.as_deref(), Some("2026-12-01T00:00:00Z"));
}

#[test]
fn word_read_lists_revisions() {
    let out = call("word_read", json!({ "file": FILE })).unwrap();
    for want in [
        "〔Word 文档 · 正文 23 段 · 脚注 1 条 · 批注 1 条 · 修订 17 条〕",
        "[4]（不能改：修订（修订 3、4，先用 word_revise 接受或拒绝））价格下跌了。",
        "[22]（修订 15–16；不能改：域（页码））页码：1，日期。",
        "\n修订：\n修订 1 · 林青 · 2026-12-01 · 插入 —— 第 2 段「新加的」（这一段【新加的】字。）\n",
        "修订 6 · 林青 · 2026-12-01 · 移动（移到修订 7，第 7 段） —— 第 6 段「要挪走的句子。」",
        "修订 11 · 林青 · 2026-12-01 · 格式（样式 Normal → heading 2） —— 第 13 段「改了样式的段」",
        "修订 17 · 周岚 · 2026-12-01 · 插入 —— 脚注 1「补充」",
    ] {
        assert!(out.text.contains(want), "{want}\n{}", out.text);
    }
    assert_eq!(out.data["revisions"].as_array().unwrap().len(), 17);
    assert_eq!(out.data["counts"]["revisions"], 17);
    // 只读到一部分：只列这些段里的（脚注跟着引用它的段）
    let part = call("word_read", json!({ "file": FILE, "from": 18, "limit": 3 })).unwrap();
    let listed: Vec<u64> = part.data["revisions"]
        .as_array()
        .unwrap()
        .iter()
        .map(|r| r["index"].as_u64().unwrap())
        .collect();
    assert_eq!(listed, [13, 17]);
    // 不读修订一节：末尾提一句
    let body = call(
        "word_read",
        json!({ "file": FILE, "parts": ["body"], "limit": 3 }),
    )
    .unwrap();
    assert!(
        body.text.contains("批注 1 条、修订 17 条没列出来"),
        "{}",
        body.text
    );
    assert!(body.data.get("revisions").is_none());
    // 结构摘要
    let o = call("word_outline", json!({ "file": FILE })).unwrap();
    assert_eq!(o.data["revisions"], 17);
    assert!(o.text.contains("有修订 17 条"), "{}", o.text);
}

#[test]
fn documents_without_revisions_read_as_before() {
    for (name, pkg) in samples::v05() {
        if name == "revisions" {
            continue;
        }
        let d = Document::open(&pkg.write().unwrap()).unwrap();
        let r = all(&d);
        assert_eq!(r.counts.revisions, 0, "{name}");
        assert!(
            r.revisions.is_empty() && !r.to_text().contains("修订"),
            "{name}"
        );
        let json = serde_json::to_value(&r).unwrap();
        assert!(json["counts"].get("revisions").is_none(), "{name}");
        assert!(json["paras"][0].get("revisions").is_none(), "{name}");
    }
}

#[test]
fn find_marks_inserted_text() {
    let out = call("word_find", json!({ "file": FILE, "query": "分成几块" })).unwrap();
    assert_eq!(
        out.data["hits"][0]["location"]["label"],
        "第 5 段（修订 5：周岚插入）"
    );
    assert!(out.text.contains("删掉的字找不到"), "{}", out.text);
    let moved = call("word_find", json!({ "file": FILE, "query": "要挪走" })).unwrap();
    assert_eq!(
        moved.data["hits"][0]["location"]["label"],
        "第 7 段（修订 7：林青移来）"
    );
    let gone = call("word_find", json!({ "file": FILE, "query": "多余的" })).unwrap();
    assert_eq!(gone.data["total"], 0);
    let plain = call("word_find", json!({ "file": FILE, "query": "留下的字" })).unwrap();
    assert_eq!(plain.data["hits"][0]["location"]["label"], "第 6 段");
}

// ---------- 接受、拒绝 ----------

#[test]
fn accept_all_and_reject_all_match_hand_written() {
    let old = bytes();
    let a = run(every(Action::Accept));
    assert_eq!(plains(&a.bytes), ACCEPTED);
    assert_eq!((a.changed.len(), a.left, a.rejected.len()), (17, 0, 0));
    assert_eq!(a.parts, ["word/document.xml", "word/footnotes.xml"]);
    same_parts_except(&old, &a.bytes, &["word/document.xml", "word/footnotes.xml"]);
    assert_eq!(
        a.shifts.iter().map(|s| (s.after, s.by)).collect::<Vec<_>>(),
        [(8, -1), (17, -1), (18, -1)]
    );
    assert!(a.warnings[0].contains("批注 id 0"), "{:?}", a.warnings);
    let r = run(every(Action::Reject));
    assert_eq!(plains(&r.bytes), REJECTED);
    assert_eq!(r.left, 0);
    same_parts_except(&old, &r.bytes, &["word/document.xml", "word/footnotes.xml"]);
    // 拒绝删除：域代码回来了，批注起止还在
    let xml = Package::read(&r.bytes)
        .unwrap()
        .get_str("word/document.xml")
        .unwrap();
    assert!(xml.contains("<w:instrText xml:space=\"preserve\"> DATE </w:instrText>"));
    assert!(!xml.contains("delText") && !xml.contains("<w:ins ") && !xml.contains("<w:del "));
    // 接受删除：批注的起止、引用留在原处
    let xml = Package::read(&a.bytes)
        .unwrap()
        .get_str("word/document.xml")
        .unwrap();
    assert!(xml.contains(r#"<w:commentRangeStart w:id="0"/><w:commentRangeEnd w:id="0"/>"#));
}

#[test]
fn properties_accept_all_reads_like_before_and_reject_all_matches_the_view() {
    for (name, pkg) in [
        ("sample", samples::build()),
        ("revisions", samples::build_revisions()),
    ] {
        let old = Document::open(&pkg.write().unwrap()).unwrap();
        let before = all(&old);
        // 全部接受以后的段：原来的段，段落标记删掉的并进下一段，删掉的行没了
        let mut want: Vec<String> = Vec::new();
        let mut carry = String::new();
        for p in &before.paras {
            let kinds: Vec<&engine_word::revisions::Revision> = p
                .revisions
                .iter()
                .map(|n| &before.revisions[n - 1])
                .collect();
            if kinds
                .iter()
                .any(|r| r.kind == RevKind::Row && r.detail == "删除的行")
            {
                continue;
            }
            let text = format!("{carry}{}", p.plain);
            if kinds
                .iter()
                .any(|r| r.kind == RevKind::Paragraph && r.detail == "和下一段并成一段")
            {
                carry = text;
                continue;
            }
            carry.clear();
            want.push(text);
        }
        let a = revise::apply(&old, &every(Action::Accept)).unwrap();
        let new = Document::open(&a.bytes).unwrap();
        let after = all(&new);
        assert_eq!(after.counts.revisions, 0, "{name}");
        assert_eq!(
            after.paras.iter().map(|p| &p.plain).collect::<Vec<_>>(),
            want.iter().collect::<Vec<_>>(),
            "{name}"
        );
        let r = revise::apply(&old, &every(Action::Reject)).unwrap();
        let new = Document::open(&r.bytes).unwrap();
        assert_eq!(
            all(&new)
                .paras
                .iter()
                .map(|p| p.plain.clone())
                .collect::<Vec<_>>(),
            revise::body_view(&old, false).unwrap(),
            "{name}"
        );
    }
}

#[test]
fn by_number_author_and_paragraphs() {
    let old = bytes();
    let out = run(ReviseOps {
        reject: vec![3, 4],
        ..Default::default()
    });
    assert_eq!(numbers(&out), [3, 4]);
    assert_eq!(out.left, 15);
    assert_eq!(plains(&out.bytes)[3], "价格上涨了。");
    same_parts_except(&old, &out.bytes, &["word/document.xml"]);
    // 别的修订原样留着
    let left = all(&Document::open(&out.bytes).unwrap());
    assert_eq!(left.revisions[0].text, "新加的");

    let by = run(ReviseOps {
        all: Some(Action::Accept),
        author: Some("周岚".into()),
        ..Default::default()
    });
    assert_eq!(numbers(&by), [2, 5, 8, 10, 12, 15, 17]);
    assert!(by.changed.iter().all(|c| c.author == "周岚"));
    assert_eq!(by.left, 10);

    let paras = run(ReviseOps {
        all: Some(Action::Reject),
        paras: Some(vec![(2, 4)]),
        ..Default::default()
    });
    assert_eq!(numbers(&paras), [1, 2, 3, 4]);
    // 脚注里的按引用它的段算
    let note = run(ReviseOps {
        all: Some(Action::Reject),
        paras: Some(vec![(20, 20)]),
        ..Default::default()
    });
    assert_eq!(numbers(&note), [17]);
    same_parts_except(&old, &note.bytes, &["word/footnotes.xml"]);
    // 点名的照点名，其余照 all
    let mixed = run(ReviseOps {
        accept: vec![2],
        all: Some(Action::Reject),
        paras: Some(vec![(2, 3)]),
        ..Default::default()
    });
    assert_eq!(
        mixed
            .changed
            .iter()
            .map(|c| (c.revision, c.action))
            .collect::<Vec<_>>(),
        [(1, Action::Reject), (2, Action::Accept)]
    );
}

#[test]
fn moves_go_in_pairs() {
    let out = run(ReviseOps {
        accept: vec![6],
        ..Default::default()
    });
    assert_eq!(numbers(&out), [6, 7]);
    assert_eq!(out.changed[1].with, Some(6));
    let p = plains(&out.bytes);
    assert_eq!(
        (p[5].as_str(), p[6].as_str()),
        ("留下的字。", "中间段。要挪走的句子。")
    );
    let xml = Package::read(&out.bytes)
        .unwrap()
        .get_str("word/document.xml")
        .unwrap();
    assert!(!xml.contains("moveFromRange") && !xml.contains("moveToRange"));
    // 一头接受一头拒绝：不做
    let e = revise::apply(
        &doc(),
        &ReviseOps {
            accept: vec![6],
            reject: vec![7],
            ..Default::default()
        },
    )
    .unwrap_err();
    assert_eq!(e.kind(), "bad_range");
    assert!(e.to_string().contains("一次移动的两头"), "{e}");
}

#[test]
fn merged_paragraph_takes_the_later_properties() {
    let out = run(ReviseOps {
        accept: vec![8],
        ..Default::default()
    });
    let xml = Package::read(&out.bytes)
        .unwrap()
        .get_str("word/document.xml")
        .unwrap();
    assert!(xml.contains(r#"<w:p><w:pPr><w:jc w:val="center"/></w:pPr><w:r><w:t xml:space="preserve">上一段的末尾</w:t></w:r><w:r><w:t xml:space="preserve">下一段的开头。</w:t></w:r></w:p>"#), "{xml}");
    assert!(!xml.contains("firstLine"));
    assert_eq!(out.shifts.len(), 1);
    assert_eq!((out.shifts[0].after, out.shifts[0].by), (8, -1));
    // 拒绝插入的段落标记也是并段
    let out = run(ReviseOps {
        reject: vec![9],
        ..Default::default()
    });
    assert_eq!(plains(&out.bytes)[9], "被分开的前半后半。");
}

#[test]
fn table_rows() {
    let out = run(ReviseOps {
        reject: vec![12],
        accept: vec![13],
        ..Default::default()
    });
    let d = Document::open(&out.bytes).unwrap();
    let r = all(&d);
    assert_eq!(r.tables[0].rows, 1);
    assert_eq!(r.total, 19);
    // 两行都删了：表格只剩第一行
    let keep = run(ReviseOps {
        accept: vec![12],
        reject: vec![13],
        ..Default::default()
    });
    let p = plains(&keep.bytes);
    assert_eq!(&p[13..19], ["甲", "乙", "新行", "新", "旧行", "旧"]);
}

#[test]
fn rejecting_format_restores_the_old_properties() {
    let out = run(ReviseOps {
        reject: vec![10, 11],
        ..Default::default()
    });
    let xml = Package::read(&out.bytes)
        .unwrap()
        .get_str("word/document.xml")
        .unwrap();
    assert!(
        xml.contains("<w:r><w:rPr></w:rPr><w:t>加粗的字</w:t></w:r>"),
        "{xml}"
    );
    let r = all(&Document::open(&out.bytes).unwrap());
    assert_eq!(r.paras[12].style, "Normal");
    let ok = run(ReviseOps {
        accept: vec![10, 11],
        ..Default::default()
    });
    let r = all(&Document::open(&ok.bytes).unwrap());
    assert_eq!(
        (r.paras[11].text.as_str(), r.paras[12].style.as_str()),
        ("**加粗的字**和没变的字。", "heading 2")
    );
}

/// 一份小文档：给正文
fn tiny(body: &str) -> Vec<u8> {
    common::docx_of(&format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:v="urn:schemas-microsoft-com:vml"><w:body>{body}<w:sectPr/></w:body></w:document>"#
    ))
}

#[test]
fn what_cannot_be_done_says_why() {
    let who = r#"w:author="甲" w:date="2026-12-01T00:00:00Z""#;
    let body = [
        // 1 文本框里的插入
        format!(r#"<w:p><w:r><w:t>框：</w:t></w:r><w:r><w:pict><v:shape><v:textbox><w:txbxContent><w:p><w:ins w:id="1" {who}><w:r><w:t>框里</w:t></w:r></w:ins></w:p></w:txbxContent></v:textbox></v:shape></w:pict></w:r></w:p>"#),
        // 2 编号的改动（拒绝不准）
        format!(r#"<w:p><w:pPr><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/><w:numberingChange w:id="2" {who} w:original="%1."/></w:numPr></w:pPr><w:r><w:t>编号段</w:t></w:r></w:p>"#),
        // 3 段落标记删了，可后面是表格
        format!(r#"<w:p><w:pPr><w:rPr><w:del w:id="3" {who}/></w:rPr></w:pPr><w:r><w:t>表前</w:t></w:r></w:p>"#),
        // 4 格子的插入
        format!(r#"<w:tbl><w:tblGrid><w:gridCol w:w="100"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:cellIns w:id="4" {who}/></w:tcPr><w:p><w:r><w:t>格</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#),
        // 5 删掉的部分只有半个域
        format!(r#"<w:p><w:del w:id="5" {who}><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:delInstrText> PAGE </w:delInstrText></w:r></w:del><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>1</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p>"#),
        // 6 能做的
        format!(r#"<w:p><w:ins w:id="6" {who}><w:r><w:t>好的</w:t></w:r></w:ins></w:p>"#),
    ]
    .concat();
    let old = tiny(&body);
    let d = Document::open(&old).unwrap();
    assert_eq!(all(&d).counts.revisions, 6);
    let out = revise::apply(&d, &every(Action::Accept)).unwrap();
    assert_eq!(numbers(&out), [2, 6]);
    let why: Vec<(usize, &str)> = out
        .rejected
        .iter()
        .map(|r| (r.revision, r.why.as_str()))
        .collect();
    assert_eq!(why.len(), 4);
    assert!(why[0].1.contains("文本框"), "{why:?}");
    assert!(why[1].1.contains("后面是表格"), "{why:?}");
    assert!(why[2].1.contains("格子"), "{why:?}");
    assert!(why[3].1.contains("半个域"), "{why:?}");
    assert!(out.rejected.iter().all(|r| r.kind == "not_editable"));
    assert_eq!(out.left, 4);
    // 编号改动：接受能做，拒绝不做
    let e = revise::apply(
        &d,
        &ReviseOps {
            reject: vec![2],
            ..Default::default()
        },
    )
    .unwrap_err();
    assert_eq!(e.kind(), "not_editable");
    assert!(e.to_string().contains("编号"), "{e}");
}

#[test]
fn argument_errors() {
    for (ops, want) in [
        (ReviseOps::default(), "至少给一样"),
        (
            ReviseOps {
                accept: vec![1],
                reject: vec![1],
                ..Default::default()
            },
            "又要接受又要拒绝",
        ),
        (
            ReviseOps {
                accept: vec![1],
                author: Some("甲".into()),
                ..Default::default()
            },
            "要和 all 一起用",
        ),
    ] {
        let e = revise::check(&ops).unwrap_err();
        assert!(e.contains(want), "{e}");
    }
    for args in [
        json!({ "file": FILE }),
        json!({ "file": FILE, "accept": [1], "reject": [1] }),
        json!({ "file": FILE, "all": "maybe" }),
        json!({ "file": FILE, "accept": "1" }),
    ] {
        assert_eq!(call("word_revise", args).unwrap_err().kind, "bad_args");
    }
    // 没有这一条
    let e = call("word_revise", json!({ "file": FILE, "accept": [99] })).unwrap_err();
    assert_eq!(e.kind, "bad_range");
    let e = call(
        "word_revise",
        json!({ "file": FILE, "all": "accept", "only_author": "没有这人" }),
    )
    .unwrap_err();
    assert_eq!(e.kind, "bad_range");
    assert!(
        e.message.contains("林青、周岚") || e.message.contains("周岚、林青"),
        "{}",
        e.message
    );
    // 没有修订
    let none = Document::open(&tiny(r#"<w:p><w:r><w:t>x</w:t></w:r></w:p>"#)).unwrap();
    let e = revise::apply(&none, &every(Action::Accept)).unwrap_err();
    assert_eq!(e.kind(), "no_revisions");
}

#[test]
fn the_tool_reports() {
    let out = call(
        "word_revise",
        json!({ "file": FILE, "accept": [6], "reject": [3, 4], "name": "新" }),
    )
    .unwrap();
    for want in [
        "改好了「新.docx」：接受了 2 条、拒绝了 2 条。",
        "- 修订 3（删除，第 4 段，林青）：拒绝",
        "- 修订 7（移动，第 7 段，林青）：接受（和修订 6 是一次移动，一起接受）",
        "新文件里还剩 13 条修订",
    ] {
        assert!(out.text.contains(want), "{want}\n{}", out.text);
    }
    assert_eq!(out.data["left"], 13);
    assert_eq!(out.data["changed"][0]["action"], "reject");
    assert_eq!(out.attachments.len(), 1);
}

// ---------- 核对查得出改坏的 ----------

fn tamper(bytes: &[u8], part: &str, from: &str, to: &str) -> Vec<u8> {
    let mut pkg = Package::read(bytes).unwrap();
    let xml = pkg.get_str(part).unwrap();
    assert!(xml.contains(from), "{from}");
    pkg.set(part, xml.replacen(from, to, 1).into_bytes());
    pkg.write().unwrap()
}

#[test]
fn the_check_catches_broken_files() {
    let old = doc();
    let good = run(every(Action::Accept)).bytes;
    let done: Vec<(usize, Action)> = (1..=17).map(|n| (n, Action::Accept)).collect();
    assert_eq!(revise::verify_revised(&old, &good, &done), Ok(()));
    // 字不对
    let bad = tamper(&good, "word/document.xml", "新加的", "新加了");
    assert!(
        revise::verify_revised(&old, &bad, &done)
            .unwrap_err()
            .contains("看法")
    );
    // 说全部接受了，可原样没动
    assert!(revise::verify_revised(&old, &bytes(), &done).is_err());
    // 没动的段 XML 变了（字一样）
    let bad = tamper(
        &good,
        "word/document.xml",
        "<w:p><w:r><w:t xml:space=\"preserve\">结束。",
        "<w:p w:rsidR=\"00000001\"><w:r><w:t xml:space=\"preserve\">结束。",
    );
    assert!(
        revise::verify_revised(&old, &bad, &done)
            .unwrap_err()
            .contains("XML 变了")
    );
    // 别的部件变了
    let bad = tamper(&good, "word/styles.xml", "Normal", "Normal2");
    assert!(
        revise::verify_revised(&old, &bad, &done)
            .unwrap_err()
            .contains("不该变")
    );
    // 书签、批注起止丢了
    let bad = tamper(
        &good,
        "word/document.xml",
        r#"<w:commentRangeStart w:id="0"/>"#,
        "",
    );
    assert!(revise::verify_revised(&old, &bad, &done).is_err());
    // 只拒绝了一条，却把别的也接受了
    let one = run(ReviseOps {
        reject: vec![3],
        ..Default::default()
    })
    .bytes;
    assert_eq!(
        revise::verify_revised(&old, &one, &[(3, Action::Reject)]),
        Ok(())
    );
    assert!(revise::verify_revised(&old, &good, &[(3, Action::Reject)]).is_err());
}

/// 核对的另一条路（不经 `revisions::scan` 的分组）：同一段里没动的修订元素换了身份（`w:id`、作者、日期），
/// 字和个数都对，也查得出
#[test]
fn the_check_knows_each_remaining_revision_element() {
    let old = doc();
    let one = run(ReviseOps {
        reject: vec![3],
        ..Default::default()
    });
    assert_eq!(one.left, 16);
    let done = [(3, Action::Reject)];
    let good = one.bytes;
    // 修订 4（插入「下跌」）和修订 3 在同一段，这一段整段重写过
    let four = r#"<w:ins w:id="4" w:author="林青" w:date="2026-12-01T09:00:00Z">"#;
    for to in [
        r#"<w:ins w:id="99" w:author="林青" w:date="2026-12-01T09:00:00Z">"#,
        r#"<w:ins w:id="4" w:author="周岚" w:date="2026-12-01T09:00:00Z">"#,
        r#"<w:ins w:id="4" w:author="林青" w:date="2026-12-09T09:00:00Z">"#,
    ] {
        let bad = tamper(&good, "word/document.xml", four, to);
        let e = revise::verify_revised(&old, &bad, &done).unwrap_err();
        assert!(e.contains("修订元素"), "{to}：{e}");
    }
    // 做了的修订 3 的外层还留着（字照样是拒绝以后的样子）
    let bad = tamper(
        &good,
        "word/document.xml",
        four,
        &format!(r#"<w:del w:id="3" w:author="林青" w:date="2026-12-01T09:00:00Z"/>{four}"#),
    );
    assert!(revise::verify_revised(&old, &bad, &done).is_err());
}

// ---------- 审核 B 修的几处 ----------

const JIA: &str = r#"w:author="甲" w:date="2026-12-01T00:00:00Z""#;
const YI: &str = r#"w:author="乙" w:date="2026-12-02T00:00:00Z""#;

fn xml_of(bytes: &[u8]) -> String {
    Package::read(bytes)
        .unwrap()
        .get_str("word/document.xml")
        .unwrap()
}

fn ops(accept: &[usize], reject: &[usize]) -> ReviseOps {
    ReviseOps {
        accept: accept.to_vec(),
        reject: reject.to_vec(),
        ..Default::default()
    }
}

#[test]
fn merging_keeps_other_mark_revisions_or_refuses() {
    // 第 1 段的段落属性里：段落标记删除（甲）、段落标记的格式（乙）、段落格式（乙）
    let body = format!(
        r#"<w:p><w:pPr><w:jc w:val="right"/><w:rPr><w:del w:id="3" {JIA}/><w:rPrChange w:id="4" {YI}><w:rPr><w:b/></w:rPr></w:rPrChange></w:rPr><w:pPrChange w:id="5" {YI}><w:pPr><w:jc w:val="left"/></w:pPr></w:pPrChange></w:pPr><w:r><w:t>第一段</w:t></w:r></w:p><w:p><w:r><w:t>第二段</w:t></w:r></w:p><w:p><w:ins w:id="6" {JIA}><w:r><w:t>好的</w:t></w:r></w:ins></w:p>"#
    );
    let d = Document::open(&tiny(&body)).unwrap();
    let r = all(&d);
    assert_eq!(r.counts.revisions, 4);
    let mark = r
        .revisions
        .iter()
        .find(|x| x.kind == RevKind::Paragraph)
        .unwrap()
        .index;
    let ins = r
        .revisions
        .iter()
        .find(|x| x.kind == RevKind::Insert)
        .unwrap()
        .index;
    let others: Vec<usize> = (1..=4).filter(|n| *n != mark && *n != ins).collect();
    // 只接受并段：拒绝，写清还有哪几条
    let out = revise::apply(&d, &ops(&[mark, ins], &[])).unwrap();
    assert_eq!(numbers(&out), [ins]);
    assert_eq!(out.rejected[0].revision, mark);
    let why = &out.rejected[0].why;
    assert!(why.contains("段落标记上还有修订"), "{why}");
    for n in &others {
        assert!(why.contains(&n.to_string()), "{why}");
    }
    assert_eq!(out.left, 3);
    // 一起决定：照做
    let out = revise::apply(&d, &every(Action::Accept)).unwrap();
    assert_eq!(out.changed.len(), 4);
    assert_eq!(out.left, 0);
    assert_eq!(plains(&out.bytes)[0], "第一段第二段");
}

#[test]
fn the_check_counts_revisions() {
    // 一段里有插入（修订 1）和字的格式（修订 2）：只接受 1，却把 2 也去掉了
    let body = format!(
        r#"<w:p><w:ins w:id="1" {JIA}><w:r><w:t>插入</w:t></w:r></w:ins><w:r><w:rPr><w:b/><w:rPrChange w:id="2" {YI}><w:rPr/></w:rPrChange></w:rPr><w:t>加粗</w:t></w:r></w:p>"#
    );
    let old = Document::open(&tiny(&body)).unwrap();
    let good = revise::apply(&old, &ops(&[1], &[])).unwrap().bytes;
    assert_eq!(
        revise::verify_revised(&old, &good, &[(1, Action::Accept)]),
        Ok(())
    );
    let bad = tamper(
        &good,
        "word/document.xml",
        &format!(r#"<w:rPrChange w:id="2" {YI}><w:rPr/></w:rPrChange>"#),
        "",
    );
    let e = revise::verify_revised(&old, &bad, &[(1, Action::Accept)]).unwrap_err();
    assert!(e.contains("修订元素"), "{e}");
}

#[test]
fn the_check_catches_deleted_text_left_outside_deletions() {
    let old = doc();
    let done: Vec<(usize, Action)> = (1..=17).map(|n| (n, Action::Reject)).collect();
    let good = run(every(Action::Reject)).bytes;
    assert_eq!(revise::verify_revised(&old, &good, &done), Ok(()));
    // 拒绝删除时 delText 没换回 t
    let bad = tamper(
        &good,
        "word/document.xml",
        r#"<w:t xml:space="preserve">多余的</w:t>"#,
        r#"<w:delText xml:space="preserve">多余的</w:delText>"#,
    );
    assert!(revise::verify_revised(&old, &bad, &done).is_err());
    // 域代码没换回 instrText
    let bad = tamper(
        &good,
        "word/document.xml",
        r#"<w:instrText xml:space="preserve"> DATE </w:instrText>"#,
        r#"<w:delInstrText xml:space="preserve"> DATE </w:delInstrText>"#,
    );
    let e = revise::verify_revised(&old, &bad, &done).unwrap_err();
    assert!(e.contains("删掉的字"), "{e}");
}

#[test]
fn the_check_looks_at_rejected_properties() {
    let old = doc();
    let good = run(ops(&[], &[11])).bytes;
    assert_eq!(
        revise::verify_revised(&old, &good, &[(11, Action::Reject)]),
        Ok(())
    );
    // 拒绝样式的改动，却把新样式留着
    let xml = xml_of(&good);
    let at = xml.find("改了样式的段").unwrap();
    let start = xml[..at].rfind("<w:pPr").unwrap();
    let end = start + xml[start..].find("</w:pPr>").unwrap() + 8;
    assert!(end < at, "{}", &xml[start..at]);
    let bad = tamper(
        &good,
        "word/document.xml",
        &xml[start..end],
        r#"<w:pPr><w:pStyle w:val="Heading2"/></w:pPr>"#,
    );
    let e = revise::verify_revised(&old, &bad, &[(11, Action::Reject)]).unwrap_err();
    assert!(e.contains("属性"), "{e}");
}

#[test]
fn listing_revisions_without_the_body_lists_them_all() {
    for parts in [json!(["revisions"]), json!(["notes", "revisions"])] {
        let out = call("word_read", json!({ "file": FILE, "parts": parts })).unwrap();
        let list = out.data["revisions"].as_array().unwrap();
        assert_eq!(list.len(), 17, "{}", out.text);
        assert_eq!(list[0]["label"], "第 2 段");
        assert!(out.text.contains("修订 3 · 林青"), "{}", out.text);
    }
}

#[test]
fn dropping_a_table_next_to_a_merge_is_refused_with_a_reason() {
    let body = format!(
        r#"<w:p><w:pPr><w:rPr><w:del w:id="8" {JIA}/></w:rPr></w:pPr><w:r><w:t>接表格</w:t></w:r></w:p><w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/></w:tblPr><w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid><w:tr><w:trPr><w:ins w:id="10" {JIA}/></w:trPr><w:tc><w:tcPr><w:tcW w:w="2000" w:type="dxa"/></w:tcPr><w:p><w:r><w:t>唯一的行</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p><w:r><w:t>表后</w:t></w:r></w:p><w:p><w:ins w:id="11" {YI}><w:r><w:t>好的</w:t></w:r></w:ins></w:p>"#
    );
    let d = Document::open(&tiny(&body)).unwrap();
    let r = all(&d);
    let kinds: Vec<RevKind> = r.revisions.iter().map(|x| x.kind).collect();
    assert_eq!(kinds, [RevKind::Paragraph, RevKind::Row, RevKind::Insert]);
    // 行里的段不能直接改（L5）
    assert_eq!(r.paras[1].fixed, Some("修订"));
    let out = revise::apply(&d, &ops(&[3], &[2])).unwrap();
    assert_eq!(numbers(&out), [3]);
    assert_eq!(out.rejected[0].revision, 2);
    assert!(out.rejected[0].why.contains("修订 1"), "{:?}", out.rejected);
    // 一起处理（拒绝段落标记的删除）：表格删了
    let out = revise::apply(&d, &ops(&[], &[1, 2])).unwrap();
    assert_eq!(numbers(&out), [1, 2]);
    assert_eq!(plains(&out.bytes), ["接表格", "表后", "好的"]);
}

#[test]
fn nested_revisions_leave_no_empty_wrapper_and_go_together() {
    let body = format!(
        r#"<w:p><w:r><w:t>前</w:t></w:r><w:ins w:id="1" {JIA}><w:del w:id="2" {YI}><w:r><w:delText>嵌套</w:delText></w:r></w:del></w:ins><w:r><w:t>后</w:t></w:r></w:p>"#
    );
    let d = Document::open(&tiny(&body)).unwrap();
    assert_eq!(all(&d).counts.revisions, 2);
    // 只接受里面的删除：外面空了的插入整个去掉，不算还剩
    let out = revise::apply(&d, &ops(&[2], &[])).unwrap();
    assert_eq!(out.left, 0);
    let xml = xml_of(&out.bytes);
    assert!(!xml.contains("<w:ins"), "{xml}");
    // 只拒绝外面的插入：里面的删除会跟着没了，拒绝
    let e = revise::apply(&d, &ops(&[], &[1])).unwrap_err();
    assert_eq!(e.kind(), "not_editable");
    assert!(e.to_string().contains("修订 2"), "{e}");
    let out = revise::apply(&d, &ops(&[2], &[1])).unwrap();
    assert_eq!(plains(&out.bytes), ["前后"]);
}

/// 并进来的最后一段是空的、写成一对标签（`<w:p></w:p>`，对比抄空段就这样写）：交回的 XML 还是好的
#[test]
fn merging_into_an_empty_paragraph_written_as_a_pair() {
    for empty in ["<w:p></w:p>", "<w:p/>", "<w:p />"] {
        let body = format!(
            r#"<w:p><w:pPr><w:rPr><w:del w:id="1" {JIA}/></w:rPr></w:pPr><w:r><w:t>前</w:t></w:r></w:p>{empty}"#
        );
        let d = Document::open(&tiny(&body)).unwrap();
        let out = revise::apply(&d, &every(Action::Accept)).unwrap();
        assert_eq!(plains(&out.bytes), ["前"], "{empty}");
    }
}

/// 整段插入里带着文本框：拒绝以后文本框跟着没了，核对也这么看
#[test]
fn rejecting_an_inserted_text_box_takes_its_paragraphs_away() {
    let body = format!(
        concat!(
            r#"<w:p><w:r><w:t>前</w:t></w:r></w:p><w:p><w:pPr><w:rPr><w:ins w:id="1" {j}/></w:rPr></w:pPr>"#,
            r#"<w:ins w:id="2" {j}><w:r><w:pict><v:shape><v:textbox><w:txbxContent><w:p><w:r><w:t>框</w:t></w:r></w:p>"#,
            r#"</w:txbxContent></v:textbox></v:shape></w:pict></w:r></w:ins></w:p><w:p><w:r><w:t>后</w:t></w:r></w:p>"#,
        ),
        j = JIA
    );
    let d = Document::open(&tiny(&body)).unwrap();
    let out = revise::apply(&d, &every(Action::Reject)).unwrap();
    assert_eq!(plains(&out.bytes), ["前", "后"]);
    let out = revise::apply(&d, &every(Action::Accept)).unwrap();
    assert_eq!(plains(&out.bytes), ["前", "", "框", "后"]);
}

#[test]
fn deletion_comes_before_the_insertion_that_carries_a_mark() {
    let body = format!(
        r#"<w:p><w:pPr><w:rPr><w:ins w:id="3" {JIA}/></w:rPr></w:pPr><w:r><w:t>有三个</w:t></w:r><w:del w:id="1" {JIA}><w:r><w:delText>。</w:delText></w:r></w:del><w:ins w:id="2" {JIA}><w:r><w:t>：</w:t></w:r></w:ins></w:p><w:p><w:ins w:id="4" {JIA}><w:r><w:t>新加的一段。</w:t></w:r></w:ins></w:p><w:p><w:r><w:t>结束</w:t></w:r></w:p>"#
    );
    let r = all(&Document::open(&tiny(&body)).unwrap());
    let got: Vec<(usize, RevKind, &str)> = r
        .revisions
        .iter()
        .map(|x| (x.index, x.kind, x.text.as_str()))
        .collect();
    assert_eq!(
        got,
        [
            (1, RevKind::Delete, "。"),
            (2, RevKind::Insert, "：新加的一段。")
        ]
    );
}

#[test]
fn revision_tags_with_odd_whitespace_are_found() {
    for gap in ["\n ", "\t", "\r\n\t"] {
        let body = format!(
            r#"<w:p><w:r><w:t>前</w:t></w:r><w:ins{gap}w:id="1" {JIA}><w:r><w:t>插</w:t></w:r></w:ins></w:p><w:p><w:r><w:t>结束</w:t></w:r></w:p>"#
        );
        let d = Document::open(&tiny(&body)).unwrap();
        assert_eq!(all(&d).counts.revisions, 1, "{gap:?}");
        let out = revise::apply(&d, &every(Action::Accept)).unwrap();
        assert_eq!(out.left, 0);
    }
}

#[test]
fn other_ranges_inside_removed_text_stay() {
    // 删掉的字里夹着另一次移动的开头、customXml 的范围标记
    let body = format!(
        r#"<w:p><w:r><w:t>前</w:t></w:r><w:del w:id="1" {YI}><w:r><w:delText>删</w:delText></w:r><w:moveFromRangeStart w:id="20" {JIA} w:name="mv"/><w:customXmlInsRangeStart w:id="30" {JIA}/><w:customXmlInsRangeEnd w:id="30"/></w:del><w:moveFrom w:id="21" {JIA}><w:r><w:t>挪走</w:t></w:r></w:moveFrom><w:moveFromRangeEnd w:id="20"/></w:p><w:p><w:moveToRangeStart w:id="22" {JIA} w:name="mv"/><w:moveTo w:id="23" {JIA}><w:r><w:t>挪走</w:t></w:r></w:moveTo><w:moveToRangeEnd w:id="22"/></w:p>"#
    );
    let d = Document::open(&tiny(&body)).unwrap();
    let r = all(&d);
    let del = r
        .revisions
        .iter()
        .find(|x| x.kind == RevKind::Delete)
        .unwrap()
        .index;
    let out = revise::apply(&d, &ops(&[del], &[])).unwrap();
    let xml = xml_of(&out.bytes);
    assert!(xml.contains(r#"<w:moveFromRangeStart w:id="20""#), "{xml}");
    assert!(xml.contains("customXmlInsRangeStart"), "{xml}");
    // 移动照样能做，范围标记一起去掉
    let left = Document::open(&out.bytes).unwrap();
    let out = revise::apply(&left, &every(Action::Accept)).unwrap();
    assert!(!xml_of(&out.bytes).contains("moveFromRange"));
}

#[test]
fn revisions_in_comments_are_mentioned() {
    let mut pkg = samples::build_revisions();
    let c = pkg.get_str("word/comments.xml").unwrap();
    let at = c.find("这几个字要删吗？").unwrap();
    let start = c[..at].rfind("<w:r>").unwrap();
    let end = at + c[at..].find("</w:r>").unwrap() + 6;
    let new = format!(
        r#"{}<w:ins w:id="900" {JIA}>{}</w:ins>{}"#,
        &c[..start],
        &c[start..end],
        &c[end..]
    );
    pkg.set("word/comments.xml", new.into_bytes());
    let file = "samples/out/revisions-comments-test.docx";
    std::fs::create_dir_all("samples/out").unwrap();
    std::fs::write(file, pkg.write().unwrap()).unwrap();
    let out = call("word_revise", json!({ "file": file, "all": "accept" })).unwrap();
    assert_eq!(out.data["left"], 0);
    assert_eq!(out.data["in_comments"], 1);
    assert!(out.text.contains("批注里还有 1 处修订"), "{}", out.text);
    assert!(!out.text.contains("新文件里没有修订了"), "{}", out.text);
}

#[test]
fn row_text_counts_a_text_box_once() {
    // 文本框在文件里存两份（`mc:Choice` 和给旧版本的 `mc:Fallback`），行的字只算一份
    let mc = r#"xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006""#;
    let inner = "<w:txbxContent><w:p><w:r><w:t>框里</w:t></w:r></w:p></w:txbxContent>";
    let body = format!(
        r#"<w:tbl><w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid><w:tr><w:trPr><w:ins w:id="1" {JIA}/></w:trPr><w:tc><w:p><w:r><w:t>行里</w:t></w:r><w:r><mc:AlternateContent {mc}><mc:Choice Requires="wps"><w:drawing>{inner}</w:drawing></mc:Choice><mc:Fallback><w:pict><v:shape><v:textbox>{inner}</v:textbox></v:shape></w:pict></mc:Fallback></mc:AlternateContent></w:r></w:p></w:tc></w:tr></w:tbl><w:p><w:r><w:t>表后</w:t></w:r></w:p>"#
    );
    let r = all(&Document::open(&tiny(&body)).unwrap());
    let row = r.revisions.iter().find(|x| x.kind == RevKind::Row).unwrap();
    assert_eq!(row.text, "行里框里");
}

#[test]
fn row_and_paragraph_format_text_is_the_accepted_text() {
    let body = format!(
        r#"<w:tbl><w:tblGrid><w:gridCol w:w="2000"/></w:tblGrid><w:tr><w:trPr><w:ins w:id="1" {JIA}/></w:trPr><w:tc><w:p><w:del w:id="2" {JIA}><w:r><w:delText>唯一</w:delText></w:r></w:del><w:ins w:id="3" {JIA}><w:r><w:t>改过</w:t></w:r></w:ins><w:r><w:t>的行</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p><w:pPr><w:pStyle w:val="Heading1"/><w:pPrChange w:id="4" {YI}><w:pPr/></w:pPrChange></w:pPr><w:del w:id="5" {JIA}><w:r><w:delText>旧标题</w:delText></w:r></w:del><w:r><w:t>详见</w:t></w:r></w:p>"#
    );
    let r = all(&Document::open(&tiny(&body)).unwrap());
    let row = r.revisions.iter().find(|x| x.kind == RevKind::Row).unwrap();
    assert_eq!(row.text, "改过的行");
    let fmt = r
        .revisions
        .iter()
        .find(|x| x.kind == RevKind::Format)
        .unwrap();
    assert_eq!(fmt.text, "详见");
}

#[test]
fn revision_list_locates_spaces_and_punctuation_in_context() {
    let bytes = common::docx_of(
        r#"<w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body>
        <w:p><w:r><w:t>设计</w:t></w:r><w:ins w:id="1" w:author="A"><w:r><w:t xml:space="preserve"> </w:t></w:r></w:ins><w:r><w:t>方案</w:t></w:r></w:p>
        <w:p><w:r><w:t>甲方</w:t></w:r><w:del w:id="2" w:author="A"><w:r><w:delText>，</w:delText></w:r></w:del><w:r><w:t>乙方</w:t></w:r></w:p>
        </w:body></w:document>"#,
    );
    let out = common::call_docx(
        "word_read",
        serde_json::json!({"file": "revisions.docx"}),
        &bytes,
    )
    .unwrap();
    assert!(out.text.contains("「␣」（设计【␣】方案）"));
    assert!(out.text.contains("「，」（甲方【，】乙方）"));
    assert_eq!(out.data["revisions"][0]["text"], " ");
    assert_eq!(out.data["revisions"][1]["text"], "，");
}
