//! 写入口的取消：取消了报 `Cancelled`、不交文件；同样的参数不取消时照常交文件（说明报的是取消，不是参数不对）。

#![cfg(feature = "samples")]

use std::collections::BTreeMap;

use engine_core::Cancel;
use engine_word::clean;
use engine_word::comments::{self, CommentOp, Stamp};
use engine_word::create;
use engine_word::edit::{self, Edit, Options as EditOptions};
use engine_word::fields;
use engine_word::format;
use engine_word::images::{self, ImageOp, OpKind};
use engine_word::math::edit::{self as math_edit, MathOp};
use engine_word::neutral;
use engine_word::package::Package;
use engine_word::plan::Plan;
use engine_word::revise::{self, Action, ReviseOps};
use engine_word::spec::{Spec, TextStyle};
use engine_word::style::{self, StyleSet};
use engine_word::{Document, Error, ReadOptions, samples};

fn open(pkg: Package) -> Document {
    Document::open(&pkg.write().unwrap()).unwrap()
}

fn cancelled() -> Cancel {
    let c = Cancel::new();
    c.cancel();
    c
}

/// 正文第 `para` 段开头几个字
fn start(doc: &Document, para: usize) -> String {
    doc.read(&ReadOptions::ALL).unwrap().paras[para - 1]
        .plain
        .trim()
        .chars()
        .take(4)
        .collect()
}

fn is_cancelled<T: std::fmt::Debug>(r: engine_word::Result<T>) {
    match r {
        Err(Error::Cancelled) => {}
        other => panic!("应当报取消：{other:?}"),
    }
}

#[test]
fn edit_stops_when_cancelled() {
    let doc = open(samples::build());
    let edits = [Edit::body(1, start(&doc, 1), "改过的第一段")];
    let o = EditOptions::default();
    let ok = edit::apply_cancellable(&doc, &edits, &o, &Cancel::new()).unwrap();
    assert!(!ok.bytes.is_empty());
    is_cancelled(edit::apply_cancellable(&doc, &edits, &o, &cancelled()));
}

#[test]
fn revise_stops_when_cancelled() {
    let doc = open(samples::build_revisions());
    let ops = ReviseOps {
        all: Some(Action::Accept),
        ..ReviseOps::default()
    };
    let ok = revise::apply_cancellable(&doc, &ops, &Cancel::new()).unwrap();
    assert!(!ok.bytes.is_empty());
    is_cancelled(revise::apply_cancellable(&doc, &ops, &cancelled()));
}

#[test]
fn clean_stops_when_cancelled() {
    let doc = open(samples::build_dirty());
    let o = clean::Options::default();
    let ok = clean::run_cancellable(&doc, &o, &Cancel::new()).unwrap();
    assert!(!ok.bytes.is_empty());
    is_cancelled(clean::run_cancellable(&doc, &o, &cancelled()));
}

#[test]
fn comment_stops_when_cancelled() {
    let doc = open(samples::build());
    let ops = [CommentOp::add(1, &start(&doc, 1), None, "意见。")];
    let stamp = Stamp {
        author: "某人".into(),
        date: "2026-12-08T03:04:05Z".into(),
    };
    let ok = comments::apply_cancellable(&doc, &ops, &stamp, &Cancel::new()).unwrap();
    assert!(!ok.bytes.is_empty());
    is_cancelled(comments::apply_cancellable(
        &doc,
        &ops,
        &stamp,
        &cancelled(),
    ));
}

#[test]
fn image_stops_when_cancelled() {
    let doc = open(samples::build_image_doc());
    let media: BTreeMap<String, Vec<u8>> = samples::sample_images()
        .into_iter()
        .map(|(n, b)| (n.to_string(), b))
        .collect();
    let ops = [ImageOp {
        op: Some(OpKind::Replace),
        index: Some(1),
        src: Some("wide.png".into()),
        ..ImageOp::default()
    }];
    let ok = images::apply_cancellable(&doc, &ops, &media, &Cancel::new()).unwrap();
    assert!(!ok.bytes.is_empty());
    is_cancelled(images::apply_cancellable(&doc, &ops, &media, &cancelled()));
}

#[test]
fn math_edit_stops_when_cancelled() {
    let doc = open(samples::build_math());
    let ops = [MathOp::display(3, &start(&doc, 3), "x=1", None)];
    let ok = math_edit::apply_cancellable(&doc, &ops, &Cancel::new()).unwrap();
    assert!(!ok.bytes.is_empty());
    is_cancelled(math_edit::apply_cancellable(&doc, &ops, &cancelled()));
}

#[test]
fn style_stops_when_cancelled() {
    let doc = open(samples::build());
    let styles = [StyleSet {
        style: "正文".into(),
        set: serde_json::from_str::<TextStyle>(r#"{ "size_pt": 12 }"#).unwrap(),
    }];
    let ok = style::apply_cancellable(&doc, &styles, None, &Cancel::new()).unwrap();
    assert!(!ok.bytes.is_empty());
    is_cancelled(style::apply_cancellable(&doc, &styles, None, &cancelled()));
}

#[test]
fn create_stops_when_cancelled() {
    let doc = neutral::from_markdown("# 标题\n\n第一段。\n\n第二段。", &[]);
    let o = create::Options::default();
    let ok = create::docx_cancellable(&doc, &o, &Cancel::new()).unwrap();
    assert!(!ok.bytes.is_empty());
    is_cancelled(create::docx_cancellable(&doc, &o, &cancelled()));
}

#[test]
fn format_stops_when_cancelled() {
    let doc = open(samples::build_thesis_like());
    let spec = Spec::from_json(include_str!("../samples/spec/thesis-sample.json")).unwrap();
    let plan = Plan::default();
    let ok = format::run_cancellable(&doc, &spec, &plan, &Cancel::new()).unwrap();
    assert!(ok.bytes.is_some());
    is_cancelled(format::run_cancellable(&doc, &spec, &plan, &cancelled()));
}

#[test]
fn field_refresh_stops_when_cancelled() {
    let doc = open(samples::build_fields());
    let ok = fields::refresh_cancellable(&doc, &Cancel::new()).unwrap();
    assert!(!ok.bytes.is_empty());
    is_cancelled(fields::refresh_cancellable(&doc, &cancelled()));
}
