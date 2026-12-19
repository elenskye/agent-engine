#![cfg(feature = "samples")]

use engine_core::{Cancel, call::LocalHost, tool::check_all};
use engine_ppt::tools;
use serde_json::json;

#[test]
fn manifest_and_examples() {
    for (name, bytes) in engine_ppt::samples::all() {
        let dir = std::path::Path::new("samples/out");
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join(name), bytes).unwrap();
    }
    let toolkit = tools::toolkit();
    check_all(toolkit.manifest(), &["ppt_read", "ppt_find"]).unwrap();
    for spec in toolkit.manifest() {
        assert!(engine_core::tool::definition_estimate(spec) <= 1000);
    }
    let host = LocalHost { yes: false };
    let cancel = Cancel::new();
    toolkit.check_examples(&host.ctx(&cancel)).unwrap();
    let read = toolkit
        .call(
            "ppt_read",
            &json!({"file":"samples/out/report.pptx","pages":"7","images":true}),
            &host.ctx(&cancel),
        )
        .unwrap();
    assert!(!read.attachments.is_empty());
    assert_eq!(read.data["pages"][0]["page"], 7);
    assert!(read.text.contains("<file-text>"));

    // 模型实际看到的正文和 Rust 的游标推进完全一致，重复提示不算正文。
    let body = |text: &str| {
        let mut content = text
            .split_once("<file-text>\n")
            .unwrap()
            .1
            .split_once("\n</file-text>")
            .unwrap()
            .0;
        assert!(
            !text
                .split_once("<file-text>\n")
                .unwrap()
                .0
                .contains("续读第")
        );
        while content.starts_with("（续读第") || content.starts_with("（续表，") {
            content = content.split_once('\n').unwrap().1;
        }
        content.to_owned()
    };
    let mut args = json!({"file":"samples/out/long.pptx","pages":"30","max_chars":100000});
    let complete = body(
        &toolkit
            .call("ppt_read", &args, &host.ctx(&cancel))
            .unwrap()
            .text,
    );
    args["max_chars"] = json!(500);
    let mut stitched = String::new();
    loop {
        let result = toolkit.call("ppt_read", &args, &host.ctx(&cancel)).unwrap();
        stitched.push_str(&body(&result.text));
        if let Some(next) = result.next {
            args["after"] = next["after"].clone();
        } else {
            break;
        }
    }
    assert_eq!(stitched, complete);
}
