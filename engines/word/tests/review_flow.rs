//! 批注、修订几样合起来：`word_edit` 写成修订 → `word_read` 列出来 → `word_revise` 接受、拒绝；写成修订的文档上
//! 加批注；带行内公式的段写成修订。各模块自己的测试在 `edit_track.rs`、`revisions.rs`、`comments.rs`、`edit_math.rs`。

#![cfg(feature = "samples")]

use engine_word::comments::{self, CommentOp, Stamp};
use engine_word::create;
use engine_word::edit::{self, Edit, Options, Track};
use engine_word::read::{Parts, Reading, View};
use engine_word::revise::{self, Action, ReviseOps};
use engine_word::revisions::RevKind;
use engine_word::{Document, ReadOptions, math, neutral, samples};

const DATE: &str = "2026-12-08T03:04:05Z";

fn track(author: &str) -> Options {
    Options {
        track: Some(Track {
            author: author.into(),
            date: DATE.into(),
        }),
    }
}

fn read(bytes: &[u8]) -> Reading {
    Document::open(bytes)
        .unwrap()
        .read(&ReadOptions {
            parts: Parts::ALL,
            view: View::Marked,
            ..ReadOptions::ALL
        })
        .unwrap()
}

/// 每段的字和格式标记（正文、脚注尾注、页眉页脚）
fn texts(r: &Reading) -> Vec<String> {
    r.paras
        .iter()
        .chain(&r.notes)
        .chain(&r.headers)
        .map(|p| format!("{}｜{}", p.label, p.text))
        .collect()
}

fn revise_all(bytes: &[u8], action: Action) -> Vec<u8> {
    let out = revise::apply(
        &Document::open(bytes).unwrap(),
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

fn edits() -> Vec<Edit> {
    vec![
        Edit::body(
            2,
            "政治效能感",
            "政治效能感是公民参与政治的关键前提（Campbell 等，1954）。后来的研究更进一步区分了内在效能感与外在效能感（Niemi 等，1991）。",
        ),
        Edit::body(
            3,
            "国内研究",
            "国内研究（张三，2020）多以*问卷*为主，缺少追踪数据。",
        ),
        Edit::body(
            4,
            "详见",
            "详见国家统计局门户的数据。\n\n新加的第一段。\n\n新加的第二段。",
        ),
        Edit::body(7, "本文的研究问题", "# 本文的三个研究问题"),
        Edit::body(14, "甲市", "甲市（省会）"),
    ]
}

#[test]
fn tracked_edits_are_listed_then_accepted_or_rejected() {
    let original = samples::build_polish().write().unwrap();
    let doc = Document::open(&original).unwrap();
    let direct = edit::apply(&doc, &edits()).unwrap();
    let tracked = edit::apply_with(&doc, &edits(), &track("润色")).unwrap();
    assert!(tracked.rejected.is_empty(), "{:#?}", tracked.rejected);

    // 读：修订一节列得出来，都是这次的作者，改到的段都标着修订
    let r = read(&tracked.bytes);
    assert!(!r.revisions.is_empty());
    assert_eq!(r.counts.revisions, r.revisions.len());
    assert!(r.revisions.iter().all(|v| v.author == "润色"));
    assert!(
        r.revisions
            .iter()
            .any(|v| v.kind == RevKind::Insert && v.text.contains("门户"))
    );
    assert!(
        r.revisions
            .iter()
            .any(|v| v.kind == RevKind::Delete && v.text.contains("网站"))
    );
    assert!(r.revisions.iter().any(|v| v.kind == RevKind::Format));
    // 加的两段和分出它们的段落标记是一条「插入（含分段）」
    assert!(
        r.revisions
            .iter()
            .any(|v| v.kind == RevKind::Insert && v.line().contains("含分段"))
    );
    // 新加的两段已经在文档里了（等接受），后面的段落编号跟着往后
    assert_eq!(r.total, 25);
    for start in [
        "政治效能感",
        "国内研究",
        "详见",
        "新加的第一段",
        "本文的三个",
        "甲市",
    ] {
        let p = r.paras.iter().find(|p| p.plain.starts_with(start)).unwrap();
        assert_eq!(p.fixed, Some("修订"), "{start}");
        assert!(!p.revisions.is_empty(), "{start}");
    }
    // 编号从 1 连着编，每条都指得到段
    for (k, v) in r.revisions.iter().enumerate() {
        assert_eq!(v.index, k + 1);
    }

    // 全部接受 = 直接改的结果；全部拒绝 = 原文（字、格式标记、段数）
    let accepted = revise_all(&tracked.bytes, Action::Accept);
    assert_eq!(texts(&read(&accepted)), texts(&read(&direct.bytes)));
    let rejected = revise_all(&tracked.bytes, Action::Reject);
    assert_eq!(texts(&read(&rejected)), texts(&read(&original)));
    assert!(read(&accepted).revisions.is_empty());
    assert!(read(&rejected).revisions.is_empty());

    // 接受以后那几段又能改了
    let again = edit::apply(
        &Document::open(&accepted).unwrap(),
        &[Edit::body(4, "详见", "详见国家统计局。")],
    )
    .unwrap();
    assert_eq!(again.changed.len(), 1, "{:#?}", again.rejected);
}

#[test]
fn accepting_one_paragraph_leaves_the_others() {
    let original = samples::build_polish().write().unwrap();
    let doc = Document::open(&original).unwrap();
    let tracked = edit::apply_with(&doc, &edits(), &track("润色")).unwrap();
    let before = read(&tracked.bytes);
    // 只接受表格格子里的那一条
    let mine: Vec<usize> = before
        .revisions
        .iter()
        .filter(|v| v.label.contains("表格 1"))
        .map(|v| v.index)
        .collect();
    assert!(!mine.is_empty());
    let out = revise::apply(
        &Document::open(&tracked.bytes).unwrap(),
        &ReviseOps {
            accept: mine.clone(),
            ..ReviseOps::default()
        },
    )
    .unwrap();
    assert!(out.rejected.is_empty(), "{:#?}", out.rejected);
    assert_eq!(out.left, before.revisions.len() - mine.len());
    let after = read(&out.bytes);
    let cell = after
        .paras
        .iter()
        .find(|p| p.plain == "甲市（省会）")
        .unwrap();
    assert_eq!(cell.fixed, None);
    // 别的段照旧带着修订，全部拒绝以后回到「只改了第 14 段」
    let rest = revise_all(&out.bytes, Action::Reject);
    let only = edit::apply(&doc, &[Edit::body(14, "甲市", "甲市（省会）")]).unwrap();
    assert_eq!(texts(&read(&rest)), texts(&read(&only.bytes)));
}

#[test]
fn comments_go_on_tracked_documents_and_survive_accepting() {
    let original = samples::build_polish().write().unwrap();
    let doc = Document::open(&original).unwrap();
    let tracked = edit::apply_with(
        &doc,
        &[Edit::body(4, "详见", "详见国家统计局门户的数据。")],
        &track("润色"),
    )
    .unwrap();
    let stamp = Stamp {
        author: "审稿".into(),
        date: DATE.into(),
    };
    let out = comments::apply(
        &Document::open(&tracked.bytes).unwrap(),
        &[
            // 没碰修订的段：能批
            CommentOp::add(5, "数据来源", Some("数据来源"), "来源要写全。"),
            // 批插入修订中的字
            CommentOp::add(4, "详见", Some("门户"), "这个词对吗？"),
        ],
        &stamp,
    )
    .unwrap();
    assert_eq!(out.changed.len(), 2, "{:#?}", out.rejected);
    assert!(out.rejected.is_empty());
    let with = read(&out.bytes);
    let n = with.comments.iter().filter(|c| c.para == 1).count();
    assert_eq!(n, 3);
    assert_eq!(with.counts.revisions, read(&tracked.bytes).counts.revisions);

    // 接受修订以后批注还在，字是改好的
    let accepted = revise_all(&out.bytes, Action::Accept);
    let after = read(&accepted);
    assert_eq!(after.comments.iter().filter(|c| c.para == 1).count(), 3);
    assert!(after.comments.iter().any(|c| {
        c.about
            .as_deref()
            .is_some_and(|text| text.contains("「门户」"))
    }));
    let rejected = revise_all(&out.bytes, Action::Reject);
    assert_eq!(
        read(&rejected)
            .comments
            .iter()
            .filter(|c| c.para == 1)
            .count(),
        3
    );
    assert_eq!(after.paras[3].plain, "详见国家统计局门户的数据。");
}

#[test]
fn a_paragraph_with_a_formula_is_tracked_and_the_formula_stays() {
    let (d, warnings) = neutral::from_markdown_noted(
        "设 $x^{2}$ 为平方项，其和为 $x^{2}+y$。\n\n$$E=mc^{2} \\tag{1.1}$$\n\n最后一段。",
        &[],
    );
    assert!(warnings.is_empty(), "{warnings:?}");
    let made = create::docx(&d, &create::Options::default()).unwrap().bytes;
    let doc = Document::open(&made).unwrap();
    let formulas = |b: &[u8]| -> Vec<(String, Option<String>)> {
        math::list(&Document::open(b).unwrap())
            .unwrap()
            .into_iter()
            .map(|f| (f.latex, f.number))
            .collect()
    };
    let before = formulas(&made);
    assert_eq!(before.len(), 3);
    assert_eq!(before[2].1.as_deref(), Some("(1.1)"));

    let e = [Edit::body(
        1,
        "设",
        "记 $x^{2}$ 为二次项，它们的和是 $x^{2}+y$。",
    )];
    let tracked = edit::apply_with(&doc, &e, &track("润色")).unwrap();
    assert!(tracked.rejected.is_empty(), "{:#?}", tracked.rejected);
    assert_eq!(formulas(&tracked.bytes), before);
    let direct = edit::apply(&doc, &e).unwrap();
    let accepted = revise_all(&tracked.bytes, Action::Accept);
    assert_eq!(texts(&read(&accepted)), texts(&read(&direct.bytes)));
    assert_eq!(formulas(&accepted), before);
    let rejected = revise_all(&tracked.bytes, Action::Reject);
    assert_eq!(texts(&read(&rejected)), texts(&read(&made)));
    assert_eq!(formulas(&rejected), before);
    // 带编号的独立公式段照旧改不了字
    let no = edit::apply(&doc, &[Edit::body(2, "", "改这一段")]).unwrap();
    assert!(no.changed.is_empty());
}
