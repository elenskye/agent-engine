//! 工具包：清单过 engine-core 的自检，各平台可用的例子分别运行。

use std::sync::Once;

use engine_core::Cancel;
use engine_core::call::LocalHost;
use engine_core::overrides::Override;
use serde_json::json;

fn samples() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        engine_image::samples::write_all(std::path::Path::new("samples/out")).unwrap();
    });
}

#[test]
fn manifest_passes_the_self_check_and_every_example_runs() {
    samples();
    let toolkit = engine_image::tools::toolkit();
    let names: Vec<&str> = toolkit.manifest().iter().map(|t| t.name.as_str()).collect();
    assert_eq!(
        names,
        vec![
            "image_info",
            "image_prep",
            "image_crop",
            "image_render_svg",
            "image_ocr",
            "image_find"
        ]
    );
    let host = LocalHost { yes: false };
    let cancel = Cancel::new();
    let overrides = ["image_ocr", "image_find"]
        .map(|name| {
            (
                name.to_owned(),
                Override {
                    disabled: true,
                    ..Default::default()
                },
            )
        })
        .into();
    toolkit
        .with_overrides(&overrides)
        .unwrap()
        .check_examples(&host.ctx(&cancel))
        .unwrap();
}

#[cfg(target_os = "macos")]
#[test]
fn vision_manifest_examples_run() {
    samples();
    let overrides = ["image_info", "image_prep", "image_crop", "image_render_svg"]
        .map(|name| {
            (
                name.to_owned(),
                Override {
                    disabled: true,
                    ..Default::default()
                },
            )
        })
        .into();
    let host = LocalHost { yes: false };
    let cancel = Cancel::new();
    engine_image::tools::toolkit()
        .with_overrides(&overrides)
        .unwrap()
        .check_examples(&host.ctx(&cancel))
        .unwrap();
}

#[test]
fn vision_arguments_are_checked() {
    let host = LocalHost { yes: false };
    let cancel = Cancel::new();
    for (name, args) in [
        ("image_ocr", json!({"file":"x", "after":1})),
        ("image_ocr", json!({"file":"x", "after":"0"})),
        (
            "image_find",
            json!({"file":"x", "query":"x", "max_hits":-1}),
        ),
        ("image_find", json!({"file":"x", "query":" "})),
    ] {
        assert_eq!(
            engine_image::tools::call(name, &args, &host.ctx(&cancel))
                .unwrap_err()
                .kind,
            "bad_args"
        );
    }
}

#[cfg(not(target_os = "macos"))]
#[test]
fn vision_reports_unsupported() {
    let host = LocalHost { yes: false };
    let cancel = Cancel::new();
    for (name, args) in [
        ("image_ocr", json!({"file":"x"})),
        ("image_find", json!({"file":"x", "query":"x"})),
    ] {
        let err = engine_image::tools::call(name, &args, &host.ctx(&cancel)).unwrap_err();
        assert_eq!(err.kind, "unsupported");
        assert!(err.message.contains("macOS"));
    }
}

#[cfg(target_os = "macos")]
#[test]
fn vision_generated_images() {
    use serde_json::Value;

    samples();
    let host = LocalHost { yes: false };
    let cancel = Cancel::new();
    let ctx = host.ctx(&cancel);
    let call = |name: &str, file: &str, mut args: Value| {
        args["file"] = json!(format!("samples/out/{file}"));
        engine_image::tools::call(name, &args, &ctx).unwrap()
    };
    let ocr = |file| call("image_ocr", file, json!({}));
    let chat = ocr("ocr-chat.png");
    let messages = chat.data["lines"].as_array().unwrap();
    assert!(messages.len() >= 7, "{}", chat.text);
    let ids: Vec<_> = messages
        .iter()
        .filter_map(|l| {
            l["text"]
                .as_str()?
                .split_whitespace()
                .nth(1)?
                .trim_end_matches(':')
                .parse::<usize>()
                .ok()
        })
        .collect();
    assert!(
        ids.len() >= 7 && ids.windows(2).all(|a| a[0] < a[1]),
        "{}",
        chat.text
    );

    let dense = ocr("ocr-dense.png");
    let rows = dense.data["lines"].as_array().unwrap();
    assert_eq!(rows.len(), 30, "{}", dense.text);
    for (i, row) in rows.iter().enumerate() {
        assert_eq!(row["n"], i + 1);
    }
    // 每个编号都要有一行，允许个别字符认错。
    assert!(
        (1..=30)
            .filter(|n| dense.text.contains(&format!("Line {n:02}")))
            .count()
            >= 27
    );

    let long = ocr("ocr-long.png");
    let rows = long.data["lines"].as_array().unwrap();
    assert_eq!(rows.len(), 60, "{}", long.text);
    // 60 行一行不多一行不少；编号允许个别数字认错（034 认成 024）。
    let ids: std::collections::BTreeSet<_> = rows
        .iter()
        .filter_map(|row| row["text"].as_str()?.split_whitespace().nth(1))
        .collect();
    assert!(ids.len() >= 57, "{}", long.text);
    let mut collected = Vec::new();
    let mut args = json!({"max_chars":500});
    loop {
        let page = call("image_ocr", "ocr-long.png", args.clone());
        collected.extend(
            page.data["lines"]
                .as_array()
                .unwrap()
                .iter()
                .map(|l| l["n"].as_u64().unwrap()),
        );
        let Some(next) = page.next else { break };
        args["after"] = next["after"].clone();
    }
    assert_eq!(collected, (1..=60).collect::<Vec<_>>());

    let cols = ocr("ocr-columns.png");
    let text = cols.text.to_uppercase();
    assert!(text.matches("LEFT").count() >= 7 && text.matches("RIGHT").count() >= 7);
    assert!(
        text.rfind("LEFT").unwrap() < text.find("RIGHT").unwrap(),
        "{text}"
    );

    // 翻过来、倒着、斜着的同一张：先左栏后右栏，框落在原图上那个词的位置。
    for (name, turned, mirrored, at) in [
        ("mirrored", None, true, (1200 - 40, 70)),
        ("upside-down", Some(180), false, (1200 - 40, 520 - 70)),
        ("tilted", Some(30), false, (260, 100)),
    ] {
        let file = format!("ocr-columns-{name}.png");
        let cols = call("image_ocr", &file, json!({}));
        let text = cols.text.to_uppercase();
        assert!(
            text.matches("LEFT").count() >= 7 && text.matches("RIGHT").count() >= 7,
            "{name} {text}"
        );
        assert!(
            text.rfind("LEFT").unwrap() < text.find("RIGHT").unwrap(),
            "{name} {text}"
        );
        let found = call("image_find", &file, json!({"query":"LEFT 01"}));
        assert_eq!(found.data["total"], 1, "{name} {}", found.text);
        for data in [&cols.data, &found.data] {
            match (turned, data["turned"].as_i64()) {
                (None, given) => assert_eq!(given, None),
                (Some(180), given) => assert_eq!(given.map(i64::abs), Some(180)),
                (Some(turned), given) => assert!(given.unwrap().abs_diff(turned) <= 1),
            }
            assert_eq!(data["mirrored"] == json!(true), mirrored, "{name}");
        }
        let b = &found.data["hits"][0]["location"]["boxes"][0];
        let side = |start: &str, length: &str| {
            let start = b[start].as_i64().unwrap();
            start - 25..start + b[length].as_i64().unwrap() + 25
        };
        assert!(
            side("x", "w").contains(&at.0) && side("y", "h").contains(&at.1),
            "{name} {b}"
        );
    }

    for orientation in 1..=8 {
        let file = format!("ocr-oriented-{orientation}.jpg");
        let found = call("image_find", &file, json!({"query":"HELLO"}));
        assert_eq!(found.data["total"], 1, "方向 {orientation} {}", found.text);
        let b = &found.data["hits"][0]["location"]["boxes"][0];
        assert!(b["x"].as_u64().unwrap().abs_diff(60) < 20, "{b}");
        assert!(b["y"].as_u64().unwrap().abs_diff(65) < 25, "{b}");
    }

    let piece = call(
        "image_find",
        "ocr-text.png",
        json!({"query":"BOTTOM", "box":{"x":400,"y":250,"w":400,"h":150}}),
    );
    assert_eq!(piece.data["total"], 1, "{}", piece.text);
    let b = &piece.data["hits"][0]["location"]["boxes"][0];
    assert!(b["x"].as_u64().unwrap().abs_diff(420) < 20 && b["y"].as_u64().unwrap() >= 250);

    let empty = ocr("ocr-empty.png");
    assert_eq!(empty.data["no_text"], true);
    let found = call("image_find", "ocr-empty.png", json!({"query":"HELLO"}));
    assert_eq!(found.data["total"], 0);
    let found = call("image_find", "ocr-text.png", json!({"query":"WORLD GOOD"}));
    assert_eq!(found.data["total"], 1, "{}", found.text);
    assert_eq!(found.data["hits"][0]["location"]["lines"], json!([1, 2]));
}
