#![cfg(feature = "samples")]

use engine_core::{
    Cancel,
    call::LocalHost,
    tool::{Detail, check_all, definition_estimate},
};
use engine_ppt::tools;
use serde_json::json;

#[test]
fn manifest_and_examples() {
    for (name, bytes) in engine_ppt::samples::all() {
        let dir = std::path::Path::new("samples/out");
        std::fs::create_dir_all(dir).unwrap();
        std::fs::write(dir.join(name), bytes).unwrap();
    }
    std::fs::write("samples/out/tidal.png", engine_ppt::samples::picture()).unwrap();
    assert!(engine_ppt::office::use_for_tools(Box::new(
        engine_ppt::office::Fake::default()
    )));
    let toolkit = tools::toolkit();
    check_all(
        toolkit.manifest(),
        &[
            "ppt_read",
            "ppt_find",
            "ppt_template_info",
            "ppt_create",
            "ppt_edit",
            "ppt_object",
            "ppt_chart",
            "ppt_pages",
            "ppt_readback",
        ],
    )
    .unwrap();
    for spec in toolkit.manifest_for(Detail::Brief) {
        let tokens = definition_estimate(&spec);
        assert!(tokens <= 1000, "{} {tokens}", spec.name);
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
            let mut changed = args.clone();
            changed["after"] = next["after"].clone();
            changed["file"] = json!("samples/out/report.pptx");
            changed["pages"] = json!("1");
            assert_eq!(
                toolkit
                    .call("ppt_read", &changed, &host.ctx(&cancel))
                    .unwrap_err()
                    .message,
                "续取位置已失效。"
            );
            args["after"] = next["after"].clone();
        } else {
            break;
        }
    }
    assert_eq!(stitched, complete);
}

#[test]
fn create_hands_back_a_file() {
    let dir = std::path::Path::new(env!("CARGO_TARGET_TMPDIR"));
    let (template, png, svg) = (
        dir.join("create.pptx"),
        dir.join("create.png"),
        dir.join("create.svg"),
    );
    std::fs::write(&template, engine_ppt::samples::report()).unwrap();
    let samples = engine_image::samples::generate();
    let photo = samples.iter().find(|(name, _)| name == "photo.png");
    std::fs::write(&png, &photo.unwrap().1).unwrap();
    std::fs::write(&svg, "<svg xmlns='http://www.w3.org/2000/svg'>").unwrap();
    let toolkit = tools::toolkit();
    let host = LocalHost { yes: false };
    let cancel = Cancel::new();
    let mut args = json!({
        "name": "夹/稿子",
        "template": template,
        "pages": [{
            "layout": "标题和内容",
            "fill": [{"slot": "标题", "text": "题"}],
            "objects": [{"name": "照片", "area": "内容", "picture": {"src": png, "alt": "现场"}}],
            "notes": "讲稿"
        }, {"layout": "仅标题"}]
    });
    let made = toolkit
        .call("ppt_create", &args, &host.ctx(&cancel))
        .unwrap();
    assert_eq!(made.attachments.len(), 1);
    assert_eq!(made.attachments[0].filename, "稿子.pptx");
    assert!(
        made.text
            .contains("- 第 1 页，标题和内容：标题（题）；照片（图片）；备注"),
        "{}",
        made.text
    );
    assert!(made.text.contains("- 第 2 页，仅标题：没放东西\n提醒："));
    assert_eq!(made.data["items"][1]["after"], "图片");
    assert_eq!(made.data["items"][1]["index"], 0);

    args["check_only"] = json!(true);
    let preview = toolkit
        .call("ppt_create", &args, &host.ctx(&cancel))
        .unwrap();
    assert!(preview.attachments.is_empty());
    assert_eq!(preview.data["check_only"], true);
    assert_eq!(preview.data["items"], made.data["items"]);

    for (src, says) in [(svg, "SVG"), (dir.join("没有.png"), "「没有.png」读不了")] {
        args["pages"][0]["objects"][0]["picture"]["src"] = json!(src);
        let e = toolkit
            .call("ppt_create", &args, &host.ctx(&cancel))
            .unwrap_err();
        assert_eq!(e.kind, "bad_image");
        assert!(e.message.contains(says), "{}", e.message);
        assert!(!e.hint.is_empty());
    }
    args["pages"][0]["layout"] = json!("没有");
    let e = toolkit
        .call("ppt_create", &args, &host.ctx(&cancel))
        .unwrap_err();
    assert!(
        e.kind == "no_layout" && e.message.contains("封面"),
        "{}",
        e.message
    );
}

/// 两件工具里「一个对象」的写法只有一份：改了一边忘了另一边，模型学到的就不一样。
#[test]
fn objects_are_written_the_same_way() {
    let load = |path: &str, at: &str| {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(path);
        let spec: serde_json::Value =
            serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        let mut object = spec["params"].pointer(at).unwrap().clone();
        object.as_object_mut().unwrap().remove("description");
        object
    };
    assert_eq!(
        load(
            "tools/ppt_create.json",
            "/properties/pages/items/properties/objects/items"
        ),
        load(
            "tools/ppt_object.json",
            "/properties/edits/items/properties/object"
        )
    );
}
