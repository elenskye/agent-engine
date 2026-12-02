//! v0.3 Phase 3：三处生成换成中性文档（设计稿 §3）。同样的内容走旧代码（`tests/fixtures/baseline/v0.3/gen/`，
//! Phase 1 存的对照）和引擎（转换函数在 `tests/convert/`），比纯文字和结构；不一样的地方逐条写在
//! `tests/fixtures/baseline/v0.3/DIFF.md`。

mod convert;

use convert::pairs;
use engine_word::read::{Container, ListKind, ReadOptions};
use engine_word::{Document, Reading};
use regex::Regex;

// ---------- 比对 ----------

fn all(bytes: &[u8]) -> (Document, Reading) {
    let doc = Document::open(bytes).unwrap();
    let r = doc.read(&ReadOptions::ALL).unwrap();
    (doc, r)
}

/// 纯文字比对前抹掉的差别（`DIFF.md` 第 1–3 条）：空段（旧代码每张表格后面都垫一个空段）、
/// Pomelo 把链接写成「字（网址）」、见字如面把列表的记号写成字
fn normalize(name: &str, text: &str, old: bool) -> String {
    let mut lines: Vec<String> = text
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(str::to_string)
        .collect();
    if old && name.starts_with("pomelo-reply") {
        let url = Regex::new(r"（(https?|mailto)[^（）]*）").unwrap();
        for l in &mut lines {
            *l = url.replace_all(l, "").into_owned();
        }
    }
    if old && name.starts_with("pomelo-article") {
        let mark = Regex::new(r"^(\d+\.|•|◦|▪)\t").unwrap();
        for l in &mut lines {
            *l = mark.replace(l, "").into_owned();
            if let Some(rest) = l.strip_prefix("☑\t").or_else(|| l.strip_prefix("☐\t")) {
                *l = format!("{} {rest}", &l[..3]);
            }
        }
    }
    lines.join("\n")
}

/// 结构：标题（级别和字）、列表段（种类和字）、表格（行数、列数）、外部链接、文档内跳转、图
#[derive(Debug, PartialEq)]
struct Shape {
    headings: Vec<(u8, String)>,
    lists: Vec<(ListKind, String)>,
    tables: Vec<(usize, usize)>,
    links: usize,
    anchors: usize,
    figures: usize,
}

fn shape(bytes: &[u8]) -> Shape {
    let (doc, r) = all(bytes);
    let o = doc.outline().unwrap();
    let xml = doc.package().get_str("word/document.xml").unwrap();
    let tree = roxmltree::Document::parse(&xml).unwrap();
    let w = engine_word::NS_W;
    let hl: Vec<_> = tree
        .descendants()
        .filter(|n| n.has_tag_name((w, "hyperlink")))
        .collect();
    Shape {
        headings: r
            .paras
            .iter()
            .filter(|p| p.heading > 0 && p.container == Container::Body)
            .map(|p| (p.heading, p.plain.clone()))
            .collect(),
        lists: r
            .paras
            .iter()
            .filter_map(|p| p.list.map(|k| (k, p.plain.clone())))
            .collect(),
        tables: o.table_list.iter().map(|t| (t.rows, t.cols)).collect(),
        links: hl
            .iter()
            .filter(|h| h.attribute((engine_word::NS_R, "id")).is_some())
            .count(),
        anchors: hl
            .iter()
            .filter(|h| h.attribute((w, "anchor")).is_some())
            .count(),
        figures: o.figures,
    }
}

#[test]
fn same_text_as_the_old_code() {
    let list = pairs();
    assert_eq!(list.len(), 12);
    for p in list {
        let (od, _) = all(&p.old);
        let (nd, _) = all(&p.new.bytes);
        let (old, new) = (od.text().unwrap(), nd.text().unwrap());
        assert_eq!(
            normalize(&p.name, &new, false),
            normalize(&p.name, &old, true),
            "{}：纯文字（旧的在右）\n--- 引擎\n{new}\n--- 旧代码\n{old}",
            p.name
        );
    }
}

#[test]
fn same_structure_as_the_old_code() {
    for p in pairs() {
        let (old, new) = (shape(&p.old), shape(&p.new.bytes));
        assert_eq!(new.headings, old.headings, "{}：标题", p.name);
        assert_eq!(new.tables, old.tables, "{}：表格", p.name);
        assert_eq!(new.figures, old.figures, "{}：图", p.name);
        assert_eq!(new.anchors, old.anchors, "{}：文档内跳转", p.name);
        assert_eq!(
            p.new.tables,
            old.tables.len(),
            "{}：Created 的表格数",
            p.name
        );
        if p.name.starts_with("pomelo-article") {
            // 旧代码把列表的记号写成字，引擎写成真的列表（DIFF.md 第 3 条）：任务项不编号，「1.」那项是编号列表
            assert!(old.lists.is_empty(), "{}", p.name);
            assert_eq!(
                new.lists,
                [(ListKind::Number, "第二层".to_string())],
                "{}",
                p.name
            );
        } else {
            assert_eq!(new.lists, old.lists, "{}：列表", p.name);
        }
        if p.name == "pomelo-reply-rich" {
            // Pomelo 把链接写成「字（网址）」，引擎写成真的链接（DIFF.md 第 2 条）
            assert_eq!((old.links, new.links), (0, 1));
        } else {
            assert_eq!(new.links, old.links, "{}：外部链接", p.name);
        }
    }
}
