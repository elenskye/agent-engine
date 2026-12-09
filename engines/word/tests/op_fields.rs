//! 写工具 ops 每项的字段（1.2.0 第 15 期）：这种 op 用不上的字段、写错名字的、旧名字，都报 bad_args 并说对的写法；
//! 清单填进每一项的默认值不算多写。字段在打开文件之前查，这里的文件不用存在。

use engine_core::Cancel;
use engine_core::call::{LocalHost, Output, ToolError};
use serde_json::{Value, json};

fn call(name: &str, args: Value) -> Result<Output, ToolError> {
    let host = LocalHost { yes: false };
    let cancel = Cancel::new();
    engine_word::tools::call(name, &args, &host.ctx(&cancel))
}

/// 报 bad_args，说明里含这几样
fn refused(name: &str, ops: Value, has: &[&str]) {
    let e = call(name, json!({ "file": "没有这个文件.docx", "ops": ops })).unwrap_err();
    assert_eq!(e.kind, "bad_args", "{name}：{}", e.message);
    for h in has {
        assert!(
            e.message.contains(h),
            "{name}：「{}」里没有「{h}」",
            e.message
        );
    }
}

#[test]
fn fields_an_op_does_not_use_are_refused_with_the_right_way() {
    refused(
        "word_image",
        json!([{ "op": "replace", "image": 1, "src": "a.png", "caption": "系统结构" }]),
        &["replace", "不收 caption", "word_ref", "add_caption"],
    );
    refused(
        "word_comment",
        json!([{ "op": "add", "para": 1, "starts_with": "", "text": "x", "author": "导师" }]),
        &["不收 author", "顶层"],
    );
    refused(
        "word_table",
        json!([{ "op": "create", "para": 1, "starts_with": "", "head": ["a"], "style": "网格" }]),
        &["create", "不收 style", "look"],
    );
    refused(
        "word_table",
        json!([{ "op": "set_cells", "table": 1, "cells": [], "caption": "表题" }]),
        &["不收 caption", "create", "add_caption"],
    );
    refused(
        "word_note",
        json!([{ "op": "add", "kind": "endnote", "para": 1, "starts_with": "", "text": "x" }]),
        &["不收 kind", "in"],
    );
    refused(
        "word_math_edit",
        json!([{ "op": "replace", "math": 1, "was": "x", "latex": "y", "number": "（1）" }]),
        &["replace", "不收 number"],
    );
    refused(
        "word_ref",
        json!([{ "op": "delete_link", "link": 1, "url": "https://example.com/" }]),
        &["delete_link", "不收 url", "add_link、edit_link 才用"],
    );
    refused(
        "word_ref",
        json!([{ "op": "add_link", "para": 1, "starts_with": "", "quote": "x", "url": "https://example.com/", "zzz": 1 }]),
        &["不认识字段 zzz"],
    );
}

#[test]
fn old_names_point_to_the_new_ones() {
    // 旧的 op 名由清单的枚举挡下，建议里指到是哪一项的 op
    let e = call(
        "word_ref",
        json!({ "file": "没有这个文件.docx", "ops": [{ "op": "caption", "table": 1 }] }),
    )
    .unwrap_err();
    assert_eq!(e.kind, "bad_args");
    assert!(e.hint.contains("ops[0].op"), "{}", e.hint);
    refused(
        "word_ref",
        json!([{ "op": "add_caption", "table": 1, "style": "题注" }]),
        &["style 改名叫 caption_style"],
    );
    refused(
        "word_ref",
        json!([{ "op": "add_bookmark", "para": 1, "starts_with": "", "name": "甲" }]),
        &["书签名改叫 bookmark"],
    );
    refused(
        "word_ref",
        json!([{ "op": "add_link", "para": 1, "starts_with": "", "text": "网址", "url": "https://example.com/" }]),
        &["改叫 quote"],
    );
    refused(
        "word_ref",
        json!([{ "op": "delete_caption", "para": 3, "was": "表 1" }]),
        &["改叫 starts_with"],
    );
    refused(
        "word_image",
        json!([{ "op": "delete", "index": 2 }]),
        &["index 改名叫 image"],
    );
    refused(
        "word_math_edit",
        json!([{ "op": "delete", "index": 2, "was": "x" }]),
        &["index 改名叫 math"],
    );
    refused(
        "word_table",
        json!([{ "op": "insert_rows", "table": 1, "after": 2, "rows": [["a"]] }]),
        &["after_row"],
    );
    refused(
        "word_table",
        json!([{ "op": "insert_columns", "table": 1, "after": 2 }]),
        &["after_col"],
    );
    let e = call(
        "word_revise",
        json!({ "file": "没有这个文件.docx", "all": "accept", "author": "导师" }),
    )
    .unwrap_err();
    assert_eq!(e.kind, "bad_args");
    assert!(e.message.contains("only_author"), "{}", e.message);
}

#[test]
fn defaults_filled_by_the_toolkit_are_not_extra() {
    // 工具包把 fit、with_caption、look、occurrence 这类默认值填进每一项；字段查过、到打开文件才出错
    for (name, ops) in [
        ("word_image", json!([{ "op": "delete", "image": 1 }])),
        (
            "word_table",
            json!([{ "op": "delete", "table": 1, "was": "表" }]),
        ),
        ("word_note", json!([{ "op": "delete", "note": 1 }])),
        ("word_ref", json!([{ "op": "delete_link", "link": 1 }])),
        ("word_comment", json!([{ "op": "delete", "comment": 1 }])),
        (
            "word_math_edit",
            json!([{ "op": "delete", "math": 1, "was": "x" }]),
        ),
    ] {
        let e = call(name, json!({ "file": "没有这个文件.docx", "ops": ops })).unwrap_err();
        assert_ne!(e.kind, "bad_args", "{name}：{}", e.message);
    }
}
