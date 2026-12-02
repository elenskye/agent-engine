//! 润色样本（`samples::build_polish`，v0.3 Phase 1）：每个部件是合法的 XML、读进来直接写回逐字节一样；
//! 「读」认出各种域、控件和容器。v0.3 Phase 5 起带引文、交叉引用、题注编号这类段内的域的段能改，
//! 域和引文控件里的字列在 `locked` 里不能动；参考文献表、目录、页码照旧整段不能改。

#![cfg(feature = "samples")]

use engine_core::find::Query;
use engine_word::package::Package;
use engine_word::read::{Container, HeaderKind, Parts, ReadOptions};
use engine_word::{Cancel, Document, Scope, samples};

fn bytes() -> Vec<u8> {
    samples::build_polish().write().unwrap()
}

#[test]
fn every_part_parses_and_round_trips() {
    let pkg = samples::build_polish();
    for e in &pkg.entries {
        let text = String::from_utf8(e.data.clone()).unwrap();
        roxmltree::Document::parse(&text).unwrap_or_else(|err| panic!("{}：{err}", e.name));
    }
    let b = bytes();
    assert_eq!(Package::read(&b).unwrap().write().unwrap(), b);
    let doc = Document::open(&b).unwrap();
    assert!(doc.outline().is_ok() && doc.snapshot().is_ok());
}

#[test]
fn reading_sees_citations_fields_and_containers() {
    let doc = Document::open(&bytes()).unwrap();
    let r = doc
        .read(&ReadOptions {
            parts: Parts::ALL,
            ..ReadOptions::ALL
        })
        .unwrap();
    assert_eq!(r.total, 23);
    let fixed = |starts: &str| {
        r.paras
            .iter()
            .find(|p| p.plain.starts_with(starts))
            .unwrap_or_else(|| panic!("没有「{starts}」"))
            .fixed
    };
    let locked = |starts: &str| {
        r.paras
            .iter()
            .find(|p| p.plain.starts_with(starts))
            .unwrap()
            .locked
            .iter()
            .map(|l| format!("{}：{}", l.kind, l.text))
            .collect::<Vec<_>>()
    };
    for s in [
        "政治效能感是",
        "国内研究",
        "详见",
        "数据来源",
        "如表",
        "本文的研究问题",
        "表 1",
    ] {
        assert_eq!(fixed(s), None, "{s}");
    }
    assert_eq!(
        locked("政治效能感是"),
        ["引文：（Campbell 等，1954）", "引文：（Niemi 等，1991）"]
    );
    assert_eq!(locked("国内研究"), ["引文：（张三，2020）"]);
    assert!(locked("详见").is_empty());
    assert_eq!(locked("数据来源").len(), 1);
    assert!(locked("数据来源")[0].starts_with("超链接："));
    assert!(locked("如表")[0].starts_with("交叉引用："));
    assert!(locked("表 1")[0].starts_with("题注编号："));
    let text = r.to_text();
    assert!(
        text.contains(
            "（脚注 1；引文不能改：（Campbell 等，1954）、（Niemi 等，1991））政治效能感是"
        ),
        "{text}"
    );
    assert_eq!(fixed("问卷编号"), None);
    for entry in ["[1] Campbell", "[2] Niemi", "[3] 张三"] {
        assert_eq!(fixed(entry), Some("域（参考文献表）"), "{entry}");
    }
    assert_eq!(fixed("（本章完）"), None);
    // 引文显示的字算进段落，域代码不算
    let first = &r.paras[1];
    assert_eq!(
        first.plain,
        "政治效能感是公民参与的重要前提（Campbell 等，1954）。后续研究进一步区分了内在效能感与外在效能感（Niemi 等，1991）。"
    );
    assert_eq!(r.paras[17].plain, "问卷编号\tQ-2024-07\n回收率 92%。");
    // 脚注两段（第一段带引文）、尾注一段；页眉三种、页脚两种；批注一条
    let notes: Vec<(&str, Option<&str>)> = r
        .notes
        .iter()
        .map(|p| (p.label.as_str(), p.fixed))
        .collect();
    assert_eq!(
        notes,
        [
            ("脚注 1 第 1 段", None),
            ("脚注 1 第 2 段", None),
            ("尾注 1", None)
        ]
    );
    let kinds: Vec<(bool, HeaderKind)> = r
        .headers
        .iter()
        .map(|p| match p.container {
            Container::Header { kind, .. } => (false, kind),
            Container::Footer { kind, .. } => (true, kind),
            _ => panic!("页眉页脚里出现了别的"),
        })
        .collect();
    assert_eq!(
        kinds,
        [
            (false, HeaderKind::Even),
            (false, HeaderKind::Default),
            (true, HeaderKind::Default),
            (false, HeaderKind::First),
            (true, HeaderKind::First)
        ]
    );
    assert_eq!(r.comments.len(), 1);
    assert_eq!(
        r.comments[0].about.as_deref(),
        Some("合成导师，批在第 7 段「本文的研究问题有三个。」")
    );
}

#[test]
fn find_reaches_footnotes_and_headers() {
    let doc = Document::open(&bytes()).unwrap();
    let found = |q: &str| {
        doc.find(&Query::new(q), &Scope::default(), &Cancel::new())
            .unwrap()
            .hits
            .into_iter()
            .map(|h| h.location.label)
            .collect::<Vec<_>>()
    };
    assert_eq!(found("Campbell 等"), ["第 2 段", "脚注 1 第 1 段"]);
    assert_eq!(found("硕士学位论文"), ["第 1 节偶数页页眉"]);
    assert_eq!(found("ZOTERO_ITEM"), Vec::<String>::new());
}
