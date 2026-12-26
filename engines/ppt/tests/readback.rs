#![cfg(feature = "samples")]
use engine_core::Cancel;
use engine_ppt::{Document, Open, readback, samples};
use serde_json::{Value, json};
use std::{
    fs,
    io::{Cursor, Read, Write},
    path::Path,
};

fn doc(bytes: Vec<u8>) -> Document {
    Document::open(bytes, &Open::default()).unwrap()
}
fn rewrite(bytes: &[u8], part: &str, change: impl FnOnce(String) -> String) -> Vec<u8> {
    rewrite_bytes(bytes, part, |v| {
        change(String::from_utf8(v).unwrap()).into_bytes()
    })
}
fn rewrite_bytes(bytes: &[u8], part: &str, change: impl FnOnce(Vec<u8>) -> Vec<u8>) -> Vec<u8> {
    let mut input = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut output = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let mut change = Some(change);
    for i in 0..input.len() {
        let mut entry = input.by_index(i).unwrap();
        let name = entry.name().unwrap().into_owned();
        if name == part {
            let mut xml = Vec::new();
            entry.read_to_end(&mut xml).unwrap();
            output
                .start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            output.write_all(&change.take().unwrap()(xml)).unwrap();
        } else {
            output.raw_copy_file(entry).unwrap();
        }
    }
    assert!(change.is_none());
    output.finish().unwrap().into_inner()
}
#[test]
fn sample_variants() {
    let all = samples::all();
    let docs = |name| doc(all.iter().find(|(k, _)| *k == name).unwrap().1.clone());
    let a = docs("report.pptx");
    let cancel = Cancel::new();
    for name in ["report.pptx", "resaved.pptx", "edited.pptx", "moved.pptx"] {
        let b = docs(name);
        let r = readback::run(&a, &b, &cancel).unwrap();
        let same = matches!(name, "report.pptx" | "resaved.pptx");
        assert_eq!(r.same_content, same, "{name}: {:?}", r.counts);
        assert_eq!(readback::same_content(&a, &b, &cancel).unwrap(), same);
    }
}
#[test]
fn some_mutations() {
    let bytes = samples::report();
    let original = doc(bytes.clone());
    let cancel = Cancel::new();
    for (part, from, to) in [
        ("ppt/slides/slide9.xml", "x=\"952500\"", "x=\"963000\""),
        ("ppt/slides/slide9.xml", "w=\"25400\"", "w=\"30000\""),
        (
            "ppt/slides/slide9.xml",
            "<a:avLst/>",
            "<a:avLst><a:gd name=\"adj\" fmla=\"val 12345\"/></a:avLst>",
        ),
        (
            "ppt/slides/slide9.xml",
            "</p:spPr>",
            "<a:effectLst><a:outerShdw blurRad=\"50000\" dist=\"10000\"><a:srgbClr val=\"111111\"/></a:outerShdw></a:effectLst></p:spPr>",
        ),
        (
            "ppt/slides/slide9.xml",
            "val=\"accent1\"",
            "val=\"accent2\"",
        ),
        ("ppt/slides/slide9.xml", "name=\"采样\"", "name=\"采样框\""),
        (
            "ppt/slides/slide9.xml",
            "name=\"采样\"",
            "name=\"采样\" descr=\"采样位置\"",
        ),
        (
            "ppt/slides/slide9.xml",
            "id=\"3\" idx=\"3\"",
            "id=\"3\" idx=\"2\"",
        ),
        (
            "ppt/slides/slide7.xml",
            "<a:blip r:embed=\"image\"/>",
            "<a:blip r:embed=\"image\"/><a:srcRect l=\"10000\"/>",
        ),
        (
            "ppt/slides/slide8.xml",
            "<a:tcPr/>",
            "<a:tcPr><a:lnT w=\"9525\"><a:solidFill><a:srgbClr val=\"FF0000\"/></a:solidFill></a:lnT></a:tcPr>",
        ),
        ("ppt/slides/slide8.xml", "w=\"3486150\"", "w=\"3600000\""),
        ("ppt/slides/slide8.xml", "h=\"1095375\"", "h=\"1200000\""),
        (
            "ppt/slides/slide9.xml",
            "</p:sld>",
            "<p:transition><p:fade/></p:transition></p:sld>",
        ),
        (
            "ppt/slides/slide9.xml",
            "</p:sld>",
            "<p:timing><p:tnLst><p:par><p:cTn id=\"1\" nodeType=\"tmRoot\"><p:childTnLst><p:animEffect transition=\"in\" filter=\"fade\"/></p:childTnLst></p:cTn></p:par></p:tnLst></p:timing></p:sld>",
        ),
        (
            "ppt/slides/slide9.xml",
            "</p:sld>",
            "<p:extLst><p:ext uri=\"test\"><z:extra xmlns:z=\"urn:sample\" value=\"1\"/></p:ext></p:extLst></p:sld>",
        ),
        (
            "ppt/slides/slide10.xml",
            "r:id=\"web\"",
            "r:id=\"web\" tooltip=\"链接说明\"",
        ),
        (
            "ppt/notesSlides/notesSlide1.xml",
            "介绍调查动机与采样地点。",
            "介绍调查时间。",
        ),
        (
            "ppt/comments/modernComment_3_0.xml",
            "标题很清楚",
            "标题更清楚",
        ),
        ("ppt/presentation.xml", "name=\"调查\"", "name=\"观测\""),
        ("ppt/charts/chart1.xml", "<c:v>38</c:v>", "<c:v>39</c:v>"),
        (
            "ppt/slideLayouts/slideLayout3.xml",
            "x=\"476250\"",
            "x=\"480000\"",
        ),
        ("ppt/slides/slide4.xml", "sz=\"2800\"", "sz=\"3000\""),
        ("ppt/slides/slide4.xml", "BD572F", "FF0000"),
        ("ppt/slides/slide8.xml", "2.6", "2.7"),
        ("ppt/theme/theme1.xml", "197E80", "AA3311"),
        ("ppt/slides/slide9.xml", "采样</a:t>", "采用</a:t>"),
    ] {
        let changed = doc(rewrite(&bytes, part, |s| {
            assert!(s.contains(from));
            s.replacen(from, to, 1)
        }));
        let result = readback::run(&original, &changed, &cancel).unwrap();
        assert_ne!(
            result.fingerprints.original, result.fingerprints.file,
            "{part} {from} → {to}"
        );
        assert!(result.counts.values().any(|&n| n > 0));
        assert!(!result.same_content);
    }
}
#[test]
fn cancellation() {
    let d = doc(samples::report());
    let c = Cancel::new();
    c.cancel();
    assert!(matches!(
        readback::fingerprint(&d, &c),
        Err(engine_ppt::Error::Cancelled)
    ));
    let c = Cancel::new();
    let long = doc(samples::long());
    let signal = c.clone();
    std::thread::scope(|scope| {
        scope.spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(2));
            signal.cancel();
        });
        let start = std::time::Instant::now();
        assert!(matches!(
            readback::fingerprint(&long, &c),
            Err(engine_ppt::Error::Cancelled)
        ));
        assert!(start.elapsed() < std::time::Duration::from_secs(2));
    });
}

// 真实文件只在本机核对，输出保存在忽略目录。
#[test]
#[ignore]
fn real_files() {
    let root = Path::new("../../local/ppt/readback");
    if !root.exists() {
        return;
    }
    let cancel = Cancel::new();
    let mut summary = Vec::new();
    let mut errors = 0;
    let mut files: Vec<_> = fs::read_dir(root.join("orig"))
        .unwrap()
        .map(|e| e.unwrap().file_name())
        .collect();
    files.sort();
    for name in files {
        for (a, b) in [("orig", "re1"), ("re1", "re2")] {
            let a_doc = doc(fs::read(root.join(a).join(&name)).unwrap());
            let b_doc = doc(fs::read(root.join(b).join(&name)).unwrap());
            match readback::run(&a_doc, &b_doc, &cancel) {
                Ok(r) => {
                    println!(
                        "{} {a}→{b} same={} {:?} incomplete={}",
                        name.to_string_lossy(),
                        r.same_content,
                        r.counts.iter().filter(|(_, v)| **v > 0).collect::<Vec<_>>(),
                        r.incomplete.len()
                    );
                    assert_eq!(
                        readback::same_content(&a_doc, &b_doc, &cancel).unwrap(),
                        r.same_content
                    );
                    if !r.same_content {
                        errors += 1;
                        summary.push(
                            json!({"file":name.to_string_lossy(),"from":a,"to":b,"result":r}),
                        );
                    }
                }
                Err(e) => {
                    errors += 1;
                    println!("{} {a}→{b}: {e}", name.to_string_lossy());
                }
            }
        }
    }
    fs::create_dir_all("../../local/tmp/p7").unwrap();
    fs::write(
        "../../local/tmp/p7/resaves-out.json",
        serde_json::to_vec_pretty(&summary).unwrap(),
    )
    .unwrap();
    let entries: Value =
        serde_json::from_slice(&fs::read(root.join("edit/edits.json")).unwrap()).unwrap();
    let mut output = Vec::new();
    let mut text_output = String::new();
    let host = engine_core::call::LocalHost { yes: false };
    let toolkit = engine_ppt::tools::toolkit();
    for (name, info) in entries.as_object().unwrap() {
        let base = info["base"].as_str().unwrap();
        let base_path = if base.starts_with("edit/") {
            root.join(format!("{base}.pptx"))
        } else {
            root.join("re1").join(format!("{base}.pptx"))
        };
        let new_path = root.join("edit").join(format!("{name}.pptx"));
        let old = doc(fs::read(&base_path).unwrap());
        let new = doc(fs::read(&new_path).unwrap());
        let tool = toolkit
            .call(
                "ppt_readback",
                &json!({"original":base_path,"file":new_path}),
                &host.ctx(&cancel),
            )
            .unwrap();
        let chars = tool.text.chars().count();
        if !matches!(name.as_str(), "del-page" | "dup-page" | "front-page") && chars > 1500 {
            errors += 1;
            println!("TEXT {name}: {chars} 字，超过 1500");
        }
        text_output.push_str(&format!("## {name}（{chars} 字）\n{}\n\n", tool.text));
        // 旧版将这些完整前后值随每条差异返回。用当前规范树重算旧结果的值部分，
        // 与现在整个 data 的紧凑 JSON 字节数比较（不计旧版共同的元数据）。
        if matches!(
            name.as_str(),
            "row" | "chart" | "master-size" | "front-page"
        ) {
            let a = json!(readback::snapshot(&old, &cancel).unwrap());
            let b = json!(readback::snapshot(&new, &cancel).unwrap());
            let former = match name.as_str() {
                "row" | "chart" => {
                    let (page, kind) = if name == "row" {
                        (8, "table")
                    } else {
                        (4, "chart")
                    };
                    let fields = |tree: &Value| {
                        let n = tree["pages"][page]["children"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .find(|n| n["fields"]["kind"] == kind)
                            .unwrap();
                        if kind == "table" {
                            json!({"rows":n["fields"]["rows"],"borders":n["fields"]["table_borders"],"extra":n["fields"]["extra"]})
                        } else {
                            json!({"chart":n["fields"]["chart"],"extra":n["fields"]["chart_extra"]})
                        }
                    };
                    json!([fields(&a), fields(&b)])
                }
                "master-size" => json!([
                    a["masters"][0]["fields"]["styles"],
                    b["masters"][0]["fields"]["styles"]
                ]),
                "front-page" => {
                    let layout = b["masters"][0]["children"]
                        .as_array()
                        .unwrap()
                        .last()
                        .unwrap();
                    json!([b["pages"][0], layout])
                }
                _ => unreachable!(),
            };
            let earlier = serde_json::to_vec(&former).unwrap().len();
            let current = serde_json::to_vec(&tool.data).unwrap().len();
            println!(
                "SIZE {name}: {earlier} → {current} bytes ({:.2}%)",
                current as f64 / earlier as f64 * 100.
            );
            if current * 10 >= earlier {
                errors += 1;
            }
        }
        match readback::run(&old, &new, &cancel) {
            Ok(r) => {
                assert_ne!(r.fingerprints.original, r.fingerprints.file, "{name}");
                assert!(!r.same_content, "{name}");
                assert!(!r.uncovered, "{name}: {:?}", r.sections.get("uncovered"));
                match name.as_str() {
                    "cut-swap" | "cut-swap-rename" => {
                        assert!(
                            r.sections["objects"]
                                .iter()
                                .any(|c| c.prop == "deleted" && c.old_id.as_deref() == Some("57"))
                        );
                        if name == "cut-swap-rename" {
                            assert!(
                                r.sections["objects"]
                                    .iter()
                                    .any(|c| c.prop == "name" && c.old_id.as_deref() == Some("58"))
                            );
                        }
                    }
                    "cut-paste" => {
                        assert!(r.sections["objects"].iter().any(|c| c.prop == "connection"
                            && c.id.as_deref() == Some("10")
                            && (c.after.is_null()
                                || c.after["1"].is_null()
                                || c.after[0].is_null())))
                    }
                    "size-two-titles" => {
                        assert_eq!(r.sections["repeated"][0].details["applicable"], 8)
                    }
                    "size-all-titles" => {
                        assert_eq!(r.sections["uniform"][0].details["applicable"], 8)
                    }
                    "color-titles" => assert_eq!(r.sections["uniform"][0].details["applicable"], 6),
                    "color-some" => assert_eq!(r.sections["repeated"][0].details["applicable"], 6),
                    "text-height" => assert_ne!(
                        r.sections["text"][0].before["height"],
                        r.sections["text"][0].after["height"]
                    ),
                    "master-move" | "master-size" | "master-line" | "theme-color" => {
                        assert_eq!(r.counts["masters"], 1)
                    }
                    "layout" => {
                        assert_eq!(r.counts["pages"], 1);
                        assert_eq!(r.sections["pages"][0].prop, "layout");
                        assert_eq!(r.counts["objects"], 0);
                    }
                    "dup-page" | "front-page" => assert_eq!(r.counts["pages"], 1),
                    "order" => {
                        let change = &r.sections["objects"][0];
                        assert_eq!(change.prop, "order");
                        assert_eq!(change.details["direction"], "上移");
                        assert_eq!(change.after["below"]["name"], "采样");
                        assert!(change.after["below"]["id"].is_string());
                        assert_ne!(change.before, change.after);
                    }
                    "row" => {
                        assert!(r.sections["objects"].iter().any(|c| c.prop == "row_added"));
                        assert!(
                            r.sections["objects"]
                                .iter()
                                .any(|c| c.prop == "table_borders")
                        );
                    }
                    "move-linked" | "group-move" | "row-height" => {
                        assert_eq!(r.counts["geometry"], 1)
                    }
                    _ => {}
                }
                let expected = match name.as_str() {
                    "text-both" | "cut-swap-rename" | "cut-paste" | "delete-shape" | "two-base"
                    | "front-page" | "row" => 2,
                    "color-titles" => 7,
                    "color-some" | "size-two-titles" => 3,
                    "size-all-titles" => 9,
                    "two-edits" => 5,
                    _ => 1,
                };
                if r.counts.values().sum::<usize>() != expected {
                    errors += 1;
                    println!("EDIT {name}: expected {expected} changes");
                }
                println!(
                    "EDIT {name}: {:?} incomplete={}",
                    r.counts.iter().filter(|(_, v)| **v > 0).collect::<Vec<_>>(),
                    r.incomplete.len()
                );
                output.push(json!({"name":name,"expected":info,"result":r}));
            }
            Err(e) => {
                errors += 1;
                println!("EDIT {name}: {e}");
            }
        }
    }
    fs::write(
        "../../local/tmp/p7/edits-out.txt",
        serde_json::to_vec_pretty(&output).unwrap(),
    )
    .unwrap();
    fs::write("../../local/tmp/p7/edits-text.txt", text_output).unwrap();
    assert_eq!(errors, 0, "另存比较有差异");
}

#[test]
fn fixed_powerpoint_samples() {
    let root = Path::new("samples/fixed");
    let a = doc(fs::read(root.join("report.pptx")).unwrap());
    let c = Cancel::new();
    for (name, section, count) in [
        ("report-resaved.pptx", "text", 0),
        ("report-color.pptx", "format", 2),
        ("report-move.pptx", "geometry", 1),
        ("report-layout.pptx", "pages", 1),
        ("report-theme.pptx", "masters", 1),
        ("report-comment.pptx", "comments", 1),
    ] {
        let b = doc(fs::read(root.join(name)).unwrap());
        let r = readback::run(&a, &b, &c).unwrap();
        assert_eq!(r.same_content, count == 0, "{name}");
        assert_eq!(r.counts[section], count, "{name}: {:?}", r.counts);
        assert!(!r.uncovered, "{name}: {:?}", r.sections.get("uncovered"));
        if name == "report-layout.pptx" {
            assert_eq!(r.sections["pages"][0].prop, "layout");
            assert_eq!(r.counts["objects"], 0);
        }
    }
}

#[test]
fn pagination_and_stale_cursor() {
    use engine_core::call::LocalHost;
    let c = Cancel::new();
    let host = LocalHost { yes: false };
    let tool = engine_ppt::tools::toolkit();
    let dir = std::env::temp_dir().join(format!("engine-ppt-readback-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let original = dir.join("original.pptx");
    let file = dir.join("file.pptx");
    let report = samples::report();
    for count in [21, 301] {
        let paragraphs = |prefix| {
            (0..count)
                .map(|i| {
                    format!("<a:p><a:r><a:rPr lang=\"zh-CN\"/><a:t>{prefix}{i}</a:t></a:r></a:p>")
                })
                .collect::<String>()
        };
        let create = |prefix| {
            rewrite(&report, "ppt/slides/slide4.xml", |xml| {
                let start = xml.find("<a:p>").unwrap();
                let end = start + xml[start..].find("</a:p>").unwrap() + 6;
                format!("{}{}{}", &xml[..start], paragraphs(prefix), &xml[end..])
            })
        };
        let old = create("甲");
        let new = create("乙");
        fs::write(&original, &old).unwrap();
        fs::write(&file, &new).unwrap();
        let expected = readback::run(&doc(old), &doc(new), &c).unwrap();
        assert_eq!(expected.counts["text"], count);
        let mut args = json!({"original":original,"file":file,"limit":20});
        let first = tool.call("ppt_readback", &args, &host.ctx(&c)).unwrap();
        assert_eq!(first.data["counts"]["text"], count);
        let cursor = first.data["next"]["text"].clone();
        assert!(cursor.is_string());
        assert_eq!(first.next.as_ref().unwrap()["after"], cursor);
        let mut seen = first.data["sections"]["text"].as_array().unwrap().clone();
        let mut next = cursor.clone();
        while next.is_string() {
            args["after"] = next;
            let r = tool.call("ppt_readback", &args, &host.ctx(&c)).unwrap();
            seen.extend(
                r.data["sections"]["text"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .cloned(),
            );
            next = r.data["next"]["text"].clone();
        }
        assert_eq!(json!(seen), json!(expected.sections["text"]));
        fs::write(&file, &report).unwrap();
        args["after"] = cursor;
        let error = tool.call("ppt_readback", &args, &host.ctx(&c)).unwrap_err();
        assert_eq!(error.kind, "stale_cursor");
    }
    let a = "甲".repeat(30000);
    let b = "乙".repeat(30000);
    let notes = |s: &str| {
        rewrite(&report, "ppt/notesSlides/notesSlide1.xml", |xml| {
            xml.replace("介绍调查动机与采样地点。", s)
        })
    };
    fs::write(&original, notes(&a)).unwrap();
    fs::write(&file, notes(&b)).unwrap();
    let r = tool
        .call(
            "ppt_readback",
            &json!({"original":original,"file":file}),
            &host.ctx(&c),
        )
        .unwrap();
    assert_eq!(r.data["counts"]["notes"], 1);
    assert!(r.text.contains(&a) && r.text.contains(&b));
    assert!(r.data["next"]["notes"].is_null());
    let a = format!("甲{}甲", "中".repeat(30000));
    let b = format!("乙{}乙", "中".repeat(30000));
    let r = readback::run(&doc(notes(&a)), &doc(notes(&b)), &c).unwrap();
    assert_eq!(r.counts["notes"], 2);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn edits_roundtrip() {
    let c = Cancel::new();
    let bytes = samples::report();
    let spec=serde_json::from_value(json!({"edits":[{"action":"set_text","page":4,"id":"2","expect":"潮滩过程","text":"潮滩步骤"},{"action":"set_notes","page":1,"expect":"介绍调查动机与采样地点。","text":"介绍调查动机与采样时间。"}]})).unwrap();
    let edit = engine_ppt::edit::edit(&bytes, &spec, engine_ppt::Limits::default(), &c).unwrap();
    let r = readback::run(&doc(bytes), &doc(edit.bytes), &c).unwrap();
    assert_eq!(r.counts["text"], 1);
    assert_eq!(r.counts["notes"], 1);
    assert_eq!(r.counts.values().sum::<usize>(), 2, "{:?}", r.counts);
}

#[test]
#[ignore]
fn edited_versions() {
    let root = Path::new("../../local/ppt/readback/edit");
    if !root.exists() {
        return;
    }
    let c = Cancel::new();
    for name in ["two-edits", "comment-new"] {
        let bytes = fs::read(root.join(format!("{name}.pptx"))).unwrap();
        let a = doc(bytes.clone());
        let page = &a.deck().pages[0];
        let title = page
            .walk()
            .find(|e| e.text.as_ref().is_some_and(|t| !t.plain().is_empty()))
            .unwrap();
        let text = title.text.as_ref().unwrap().plain();
        let page_notes = a.deck().pages.iter().find(|p| p.notes.is_some()).unwrap();
        let notes = page_notes.notes.as_ref().unwrap().text.plain();
        let spec=serde_json::from_value(json!({"edits":[{"action":"set_text","page":page.number,"id":title.id.to_string(),"expect":text,"text":format!("{text}。")},{"action":"set_notes","page":page_notes.number,"expect":notes,"text":format!("{notes}。") }]})).unwrap();
        let edited =
            engine_ppt::edit::edit(&bytes, &spec, engine_ppt::Limits::default(), &c).unwrap();
        let result = readback::run(&a, &doc(edited.bytes), &c).unwrap();
        println!(
            "v1→v2 {name}: {:?}",
            result
                .counts
                .iter()
                .filter(|(_, v)| **v > 0)
                .collect::<Vec<_>>()
        );
        assert_eq!(result.counts["text"], 1);
        assert_eq!(result.counts["notes"], 1);
        assert_eq!(result.counts.values().sum::<usize>(), 2);
    }
}

#[test]
#[ignore]
fn largest_resave() {
    let root = Path::new("../../local/ppt/readback");
    if !root.exists() {
        return;
    }
    let name = fs::read_dir(root.join("orig"))
        .unwrap()
        .map(|e| e.unwrap())
        .max_by_key(|e| e.metadata().unwrap().len())
        .unwrap()
        .file_name();
    for (from, to) in [("orig", "re1"), ("re1", "re2")] {
        let timer = std::time::Instant::now();
        let old = doc(fs::read(root.join(from).join(&name)).unwrap());
        let new = doc(fs::read(root.join(to).join(&name)).unwrap());
        let result = readback::run(&old, &new, &Cancel::new()).unwrap();
        let elapsed = timer.elapsed();
        println!(
            "largest {} {from}→{to}: {elapsed:?}",
            name.to_string_lossy()
        );
        assert!(result.same_content);
        assert!(elapsed < std::time::Duration::from_secs(1));
    }
}

#[test]
fn compact_cell_change() {
    let bytes = samples::report();
    let edited = rewrite(&bytes, "ppt/slides/slide8.xml", |s| {
        s.replacen("2.6", "2.7", 1)
    });
    let result = readback::run(&doc(bytes), &doc(edited), &Cancel::new()).unwrap();
    let change = &result.sections["objects"][0];
    assert_eq!(change.before, json!("2.6"));
    assert_eq!(change.after, json!("2.7"));
    assert!(change.prop.contains("B3") || change.label.contains("B3"));
}
#[test]
fn theme_background_attribution() {
    let bytes = samples::report();
    let c = Cancel::new();
    for rgb in ["F5FAF7", "15383A"] {
        let edited = rewrite(&bytes, "ppt/theme/theme1.xml", |s| {
            s.replacen(rgb, "AA7788", 1)
        });
        let r = readback::run(&doc(bytes.clone()), &doc(edited), &c).unwrap();
        assert_eq!(r.counts["masters"], 1, "{:?}", r.counts);
        assert_eq!(r.counts["format"], 0);
        assert_eq!(r.counts["pages"], 0);
    }
    let edited = rewrite(&bytes, "ppt/theme/theme1.xml", |s| {
        s.replacen("197E80", "AA7788", 1)
    });
    let edited = rewrite(&edited, "ppt/slideLayouts/slideLayout3.xml", |s| {
        s.replacen("<p:cSld name=\"标题和内容\">","<p:cSld name=\"测试版式\"><p:bg><p:bgPr><a:solidFill><a:srgbClr val=\"FF0000\"/></a:solidFill></p:bgPr></p:bg>",1)
    });
    let r = readback::run(&doc(bytes), &doc(edited), &c).unwrap();
    assert!(
        r.sections["masters"]
            .iter()
            .any(|v| v.prop == "name" && v.after == "测试版式")
    );
    assert!(r.sections["masters"].iter().any(|v| v.prop == "background"));
}
#[test]
fn comment_first_removed() {
    let bytes = samples::report();
    let edited = rewrite(&bytes, "ppt/comments/modernComment_3_0.xml", |s| {
        let from = s.find("<p188:cm ").unwrap();
        let to = from + s[from..].find("</p188:cm>").unwrap() + "</p188:cm>".len();
        format!("{}{}", &s[..from], &s[to..])
    });
    let r = readback::run(&doc(bytes), &doc(edited), &Cancel::new()).unwrap();
    assert_eq!(r.counts["comments"], 1);
    assert_eq!(r.sections["comments"][0].prop, "deleted");
}
#[test]
fn inserted_row_and_other_cell() {
    let bytes = samples::report();
    let edited = rewrite(&bytes, "ppt/slides/slide8.xml", |s| {
        let start = s.find("<a:tr ").unwrap();
        let end = start + s[start..].find("</a:tr>").unwrap() + 7;
        let row = s[start..end].replace("采样位置", "新行");
        format!("{}{}{}", &s[..end], row, &s[end..]).replacen("2.6", "2.7", 1)
    });
    let r = readback::run(&doc(bytes), &doc(edited), &Cancel::new()).unwrap();
    assert_eq!(r.counts["objects"], 2, "{:?}", r.counts);
    assert!(r.sections["objects"].iter().any(|c| c.after == "2.7"));
}
#[test]
fn remaining_attributes() {
    let bytes = samples::report();
    let a = doc(bytes.clone());
    let c = Cancel::new();
    for (part, from, to) in [
        (
            "ppt/slides/slide9.xml",
            "name=\"采样\"",
            "name=\"采样\" title=\"标题属性\"",
        ),
        (
            "ppt/slides/slide9.xml",
            "<p:ph type=\"title\"/>",
            "<p:ph type=\"title\" orient=\"vert\"/>",
        ),
        (
            "ppt/slides/slide9.xml",
            "<p:ph type=\"title\"/>",
            "<p:ph type=\"title\" sz=\"half\"/>",
        ),
        (
            "ppt/slides/slide9.xml",
            "<p:ph type=\"title\"/>",
            "<p:ph type=\"title\" hasCustomPrompt=\"1\"/>",
        ),
        (
            "ppt/slides/slide9.xml",
            "<a:rPr lang=\"zh-CN\"/>",
            "<a:rPr lang=\"zh-CN\"><a:noFill/></a:rPr>",
        ),
    ] {
        let b = doc(rewrite(&bytes, part, |s| s.replacen(from, to, 1)));
        assert_ne!(
            readback::fingerprint(&a, &c).unwrap(),
            readback::fingerprint(&b, &c).unwrap(),
            "{to}"
        );
    }
}

#[test]
fn smartart_drawing_changes() {
    let bytes = samples::alternate();
    let edited = rewrite(&bytes, "ppt/diagrams/drawing1.xml", |s| {
        s.replacen("<a:off x=\"0\" y=\"0\"/>", "<a:off x=\"1000\" y=\"0\"/>", 1)
    });
    let r = readback::run(&doc(bytes), &doc(edited), &Cancel::new()).unwrap();
    assert_eq!(r.counts["uncovered"], 1);
    assert!(!r.same_content);
}

#[test]
fn text_and_character_range() {
    let bytes = samples::report();
    let edited = rewrite(&bytes, "ppt/slides/slide4.xml", |s| {
        s.replacen("<a:rPr lang=\"zh-CN\"/><a:t>潮滩过程</a:t>","<a:rPr lang=\"zh-CN\" b=\"1\"/><a:t>潮滩</a:t></a:r><a:r><a:rPr lang=\"zh-CN\"/><a:t>过程新</a:t>",1)
    });
    let r = readback::run(&doc(bytes), &doc(edited), &Cancel::new()).unwrap();
    assert_eq!(r.counts["text"], 1);
    assert!(r.sections["format"].iter().any(|c| c.prop == "bold"
        && c.before == false
        && c.after == true
        && c.details["quote"] == "潮滩"));
}

#[test]
fn repeated_underline() {
    let bytes = samples::report();
    let mark = |s: String| {
        s.replacen(
            "<a:rPr lang=\"zh-CN\"/>",
            "<a:rPr lang=\"zh-CN\" u=\"sng\"/>",
            1,
        )
    };
    let edited = rewrite(&bytes, "ppt/slides/slide5.xml", mark);
    let edited = rewrite(&edited, "ppt/slides/slide6.xml", mark);
    let r = readback::run(&doc(bytes), &doc(edited), &Cancel::new()).unwrap();
    assert!(
        r.sections
            .get("repeated")
            .is_some_and(|c| c.iter().any(|c| c.prop == "underline"))
    );
}

#[test]
fn covered_attribute_mutations() {
    let bytes = samples::report();
    let a = doc(bytes.clone());
    let cancel = Cancel::new();
    let slide = "ppt/slides/slide9.xml";
    let table = "ppt/slides/slide8.xml";
    let mut cases = Vec::new();
    for (attr, val) in [
        ("algn", "ctr"),
        ("marL", "127000"),
        ("indent", "12700"),
        ("rtl", "1"),
    ] {
        cases.push((
            slide,
            "<a:pPr lvl=\"0\"/>".to_owned(),
            format!("<a:pPr lvl=\"0\" {attr}=\"{val}\"/>"),
        ));
    }
    cases.push((
        slide,
        "<a:pPr lvl=\"0\"/>".into(),
        "<a:pPr lvl=\"1\"/>".into(),
    ));
    for (attr, val) in [
        ("sz", "2900"),
        ("b", "1"),
        ("i", "1"),
        ("u", "sng"),
        ("strike", "sngStrike"),
        ("baseline", "30000"),
        ("cap", "all"),
        ("spc", "200"),
    ] {
        cases.push((
            slide,
            "<a:rPr lang=\"zh-CN\"/>".into(),
            format!("<a:rPr lang=\"zh-CN\" {attr}=\"{val}\"/>"),
        ));
    }
    for (attr, val) in [
        ("lIns", "400000"),
        ("tIns", "400000"),
        ("rIns", "400000"),
        ("bIns", "400000"),
        ("anchor", "b"),
        ("vert", "vert"),
        ("wrap", "none"),
        ("numCol", "2"),
    ] {
        cases.push((
            slide,
            "<a:bodyPr/>".into(),
            format!("<a:bodyPr {attr}=\"{val}\"/>"),
        ));
    }
    for (attr, val) in [("rot", "60000"), ("flipH", "1"), ("flipV", "1")] {
        cases.push((
            slide,
            "<a:xfrm>".into(),
            format!("<a:xfrm {attr}=\"{val}\">"),
        ));
    }
    for (attr, val) in [
        ("marL", "400000"),
        ("marT", "400000"),
        ("marR", "400000"),
        ("marB", "400000"),
        ("anchor", "b"),
    ] {
        cases.push((
            table,
            "<a:tcPr/>".into(),
            format!("<a:tcPr {attr}=\"{val}\"/>"),
        ));
    }
    for (part, from, to) in [
        (slide, "x=\"952500\"", "x=\"960000\""),
        (slide, "y=\"2000250\"", "y=\"2010000\""),
        (slide, "cx=\"2571750\"", "cx=\"2600000\""),
        (slide, "cy=\"1143000\"", "cy=\"1200000\""),
        (
            slide,
            "<p:ph type=\"title\"/>",
            "<p:ph type=\"body\" idx=\"7\"/>",
        ),
        (
            slide,
            "<p:ph type=\"title\"/>",
            "<p:ph type=\"title\" idx=\"7\"/>",
        ),
        (slide, "name=\"采样\"", "name=\"采样\" hidden=\"1\""),
        (slide, "name=\"采样\"", "name=\"采样\" descr=\"测试\""),
        (slide, "name=\"采样\"", "name=\"测试\""),
        (slide, "prst=\"rect\"", "prst=\"ellipse\""),
        (slide, "id=\"3\" idx=\"3\"", "id=\"4\" idx=\"3\""),
        (slide, "id=\"3\" idx=\"3\"", "id=\"3\" idx=\"2\""),
        (table, "gridSpan=\"2\"", "gridSpan=\"3\""),
        (table, "hMerge=\"1\"", "hMerge=\"0\""),
        (
            "ppt/slides/slide7.xml",
            "<a:blip r:embed=\"image\"/>",
            "<a:blip r:embed=\"image\"/><a:srcRect l=\"10000\"/>",
        ),
        (
            slide,
            "<p:cSld name=\"\">",
            "<p:cSld name=\"\"><p:bg><p:bgPr><a:solidFill><a:srgbClr val=\"FF0000\"/></a:solidFill></p:bgPr></p:bg>",
        ),
        (
            slide,
            "<a:pPr lvl=\"0\"/>",
            "<a:pPr lvl=\"0\"><a:lnSpc><a:spcPct val=\"150000\"/></a:lnSpc></a:pPr>",
        ),
        (
            slide,
            "<a:pPr lvl=\"0\"/>",
            "<a:pPr lvl=\"0\"><a:spcBef><a:spcPts val=\"500\"/></a:spcBef></a:pPr>",
        ),
        (
            slide,
            "<a:pPr lvl=\"0\"/>",
            "<a:pPr lvl=\"0\"><a:spcAft><a:spcPts val=\"500\"/></a:spcAft></a:pPr>",
        ),
        (
            slide,
            "<a:pPr lvl=\"0\"/>",
            "<a:pPr lvl=\"0\"><a:buAutoNum type=\"arabicPeriod\" startAt=\"3\"/></a:pPr>",
        ),
        (
            slide,
            "<a:pPr lvl=\"0\"/>",
            "<a:pPr lvl=\"0\"><a:buChar char=\"◆\"/></a:pPr>",
        ),
        (
            slide,
            "<a:rPr lang=\"zh-CN\"/>",
            "<a:rPr lang=\"zh-CN\"><a:latin typeface=\"Courier New\"/></a:rPr>",
        ),
        (
            slide,
            "<a:rPr lang=\"zh-CN\"/>",
            "<a:rPr lang=\"zh-CN\"><a:ea typeface=\"STSong\"/></a:rPr>",
        ),
    ] {
        cases.push((part, from.into(), to.into()));
    }
    assert!(cases.len() >= 40);
    for (part, from, to) in cases {
        let b = doc(rewrite(&bytes, part, |s| {
            assert!(s.contains(&from), "{part} {from}");
            s.replacen(&from, &to, 1)
        }));
        assert_ne!(
            readback::fingerprint(&a, &cancel).unwrap(),
            readback::fingerprint(&b, &cancel).unwrap(),
            "{part}: {to}"
        );
    }
}

#[test]
fn extracted_powerpoint_samples() {
    let root = Path::new("samples/fixed");
    let total = fs::read_dir(root)
        .unwrap()
        .filter_map(|e| e.ok())
        .filter(|e| e.path().extension().is_some_and(|s| s == "pptx"))
        .map(|e| e.metadata().unwrap().len())
        .sum::<u64>();
    assert!(total <= 600 * 1024);
    for name in ["cell.pptx", "cut-paste.pptx"] {
        let bytes = fs::read(root.join(name)).unwrap();
        let problems = engine_ppt::verify::package(&bytes).unwrap();
        assert!(problems.is_empty(), "{name}: {problems:?}");
        let d = doc(bytes);
        assert_eq!(d.deck().pages.len(), 1);
        let page = &d.deck().pages[0];
        if name == "cell.pptx" {
            assert!(page.walk().any(|e| match &e.kind {
                engine_ppt::model::Kind::Table(t) => t.rows[1].cells[1].text.plain() == "6",
                _ => false,
            }));
        } else {
            assert!(page.walk().any(|e| e.id.to_string() == "16"));
            assert!(page.walk().any(|e| e.id.to_string() == "10"
                && matches!(
                    &e.kind,
                    engine_ppt::model::Kind::Connector { start: None, .. }
                )));
        }
    }
}
#[test]
fn deleted_column_and_other_cell() {
    let bytes = samples::report();
    let edited = rewrite(&bytes, "ppt/slides/slide8.xml", |xml| {
        let tree = roxmltree::Document::parse(&xml).unwrap();
        let mut ranges = Vec::new();
        for n in tree
            .descendants()
            .filter(|n| n.has_tag_name("tr") || n.has_tag_name("tblGrid"))
        {
            let target = if n.has_tag_name("tr") {
                "tc"
            } else {
                "gridCol"
            };
            ranges.push(
                n.children()
                    .filter(|c| c.has_tag_name(target))
                    .nth(2)
                    .unwrap()
                    .range(),
            );
        }
        ranges.sort_by_key(|r| std::cmp::Reverse(r.start));
        let mut xml = xml;
        for range in ranges {
            xml.replace_range(range, "");
        }
        xml.replacen("2.6", "2.7", 1)
    });
    let r = readback::run(&doc(bytes), &doc(edited), &Cancel::new()).unwrap();
    assert!(
        r.sections["objects"]
            .iter()
            .any(|c| c.prop == "column_deleted")
    );
    assert!(r.sections["objects"].iter().any(|c| c.after == "2.7"));
}
#[test]
fn row_insert_and_existing_border() {
    let bytes = samples::report();
    let border = "<a:tcPr><a:lnT w=\"9525\"><a:solidFill><a:srgbClr val=\"FF0000\"/></a:solidFill></a:lnT></a:tcPr>";
    let old = rewrite(&bytes, "ppt/slides/slide8.xml", |s| {
        let pos = s.find("2.6</a:t>").unwrap();
        let at = pos + s[pos..].find("<a:tcPr/>").unwrap();
        format!("{}{}{}", &s[..at], border, &s[at + "<a:tcPr/>".len()..])
    });
    let edited = rewrite(&old, "ppt/slides/slide8.xml", |s| {
        let start = s.find("<a:tr ").unwrap();
        let end = start + s[start..].find("</a:tr>").unwrap() + 7;
        format!(
            "{}{}{}",
            &s[..end],
            s[start..end].replace("采样位置", "新行"),
            &s[end..]
        )
        .replace("FF0000", "0000FF")
    });
    let r = readback::run(&doc(old), &doc(edited), &Cancel::new()).unwrap();
    assert!(r.sections["objects"].iter().any(|c| c.prop == "row_added"));
    assert!(
        r.sections["objects"]
            .iter()
            .any(|c| c.prop == "table_borders")
    );
}

#[test]
fn element_moves_between_existing_groups() {
    let bytes = samples::groups();
    let edited = rewrite(&bytes, "ppt/slides/slide2.xml", |s| {
        let xml = roxmltree::Document::parse(&s).unwrap();
        let shape = xml
            .descendants()
            .find(|n| {
                n.has_tag_name("sp")
                    && n.descendants()
                        .any(|d| d.has_tag_name("cNvPr") && d.attribute("id") == Some("4"))
            })
            .unwrap();
        let target = xml
            .descendants()
            .find(|n| {
                n.has_tag_name("grpSp")
                    && n.children()
                        .find(|c| c.has_tag_name("nvGrpSpPr"))
                        .and_then(|c| c.children().find(|c| c.has_tag_name("cNvPr")))
                        .and_then(|c| c.attribute("id"))
                        == Some("7")
            })
            .unwrap();
        let range = shape.range();
        let end = target.range().end - "</p:grpSp>".len();
        let mut out = s.clone();
        out.insert_str(end, &s[range.clone()]);
        out.replace_range(range, "");
        out
    });
    let r = readback::run(&doc(bytes), &doc(edited), &Cancel::new()).unwrap();
    assert!(r.sections["objects"].iter().any(|c| c.prop == "group"
        && c.old_id.as_deref() == Some("6/4")
        && c.id.as_deref() == Some("6/7/4")));
}

#[test]
fn incomplete_without_changes_message() {
    use engine_core::call::LocalHost;
    let bytes = samples::report();
    let a = rewrite(&bytes, "ppt/comments/modernComment_3_0.xml", |s| {
        s.replacen(
            "authorId=\"{10101010-1010-4010-8010-101010101010}\"",
            "authorId=\"{00000000-0000-0000-0000-000000000001}\"",
            1,
        )
    });
    let b = rewrite(&a, "ppt/slides/slide1.xml", |s| format!("{s}\n"));
    let dir = std::env::temp_dir().join(format!("engine-ppt-incomplete-{}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let old = dir.join("a.pptx");
    let new = dir.join("b.pptx");
    fs::write(&old, a).unwrap();
    fs::write(&new, b).unwrap();
    let c = Cancel::new();
    let host = LocalHost { yes: false };
    let r = engine_ppt::tools::toolkit()
        .call(
            "ppt_readback",
            &json!({"original":old,"file":new}),
            &host.ctx(&c),
        )
        .unwrap();
    assert!(r.text.contains("没看出改动，但有地方没读全"), "{}", r.text);
    fs::remove_dir_all(dir).unwrap();
}

#[test]
fn unknown_attribute_inside_covered_fill() {
    let bytes = samples::report();
    let edited = rewrite(&bytes, "ppt/slides/slide9.xml", |s| {
        s.replacen(
            "<a:schemeClr val=\"accent1\"/>",
            "<a:schemeClr val=\"accent1\" xmlns:q=\"urn:test\" q:marker=\"1\"/>",
            1,
        )
    });
    let c = Cancel::new();
    assert_ne!(
        readback::fingerprint(&doc(bytes), &c).unwrap(),
        readback::fingerprint(&doc(edited), &c).unwrap()
    );
}

#[test]
fn full_frame_character_format_is_one_change() {
    let bytes = samples::report();
    let edited = rewrite(&bytes, "ppt/slides/slide3.xml", |s| {
        s.replace(
            "<a:rPr lang=\"zh-CN\"/><a:t>潮汐决定暴露时间",
            "<a:rPr lang=\"zh-CN\" u=\"sng\"/><a:t>潮汐决定暴露时间",
        )
        .replace(
            "<a:rPr lang=\"zh-CN\"/><a:t>水动力改变颗粒分布",
            "<a:rPr lang=\"zh-CN\" u=\"sng\"/><a:t>水动力改变颗粒分布",
        )
    });
    let r = readback::run(&doc(bytes), &doc(edited), &Cancel::new()).unwrap();
    assert_eq!(r.counts["format"], 1, "{:?}", r.sections);
    assert_eq!(r.sections["format"][0].prop, "underline");
    assert_eq!(r.sections["format"][0].details["scope"], "frame");
}

#[test]
fn added_picture_summary_has_dimensions() {
    let bytes = samples::report();
    let without = rewrite(&bytes, "ppt/slides/slide7.xml", |s| {
        let xml = roxmltree::Document::parse(&s).unwrap();
        let range = xml
            .descendants()
            .find(|n| n.has_tag_name("pic"))
            .unwrap()
            .range();
        let mut s = s.clone();
        s.replace_range(range, "");
        s
    });
    let r = readback::run(&doc(without), &doc(bytes), &Cancel::new()).unwrap();
    let picture = r.sections["objects"]
        .iter()
        .find(|c| c.prop == "added")
        .unwrap();
    assert_eq!(picture.after["kind"], "picture");
    assert!(picture.after["image_size"]["width"].as_u64().unwrap_or(0) > 0);
    assert!(picture.after["image_size"]["height"].as_u64().unwrap_or(0) > 0);
}

#[test]
fn table_row_identity_beats_identical_inserted_text() {
    let bytes = fs::read("samples/fixed/cell.pptx").unwrap();
    let edited = rewrite(&bytes, "ppt/slides/slide9.xml", |s| {
        let xml = roxmltree::Document::parse(&s).unwrap();
        let row = xml.descendants().find(|n| n.has_tag_name("tr")).unwrap();
        let first = row
            .descendants()
            .find(|n| n.has_tag_name("t"))
            .unwrap()
            .text()
            .unwrap();
        let range = row.range();
        let original = &s[range.clone()];
        let insert = original.replace("val=\"10000\"", "val=\"99999\"");
        let changed = original.replacen(first, "改过的表头", 1);
        format!(
            "{}{}{}{}",
            &s[..range.start],
            insert,
            changed,
            &s[range.end..]
        )
    });
    let r = readback::run(&doc(bytes), &doc(edited), &Cancel::new()).unwrap();
    assert!(
        r.sections["objects"]
            .iter()
            .any(|c| c.prop == "row_added" && c.label.contains("第 1 行"))
    );
    assert!(
        r.sections["objects"]
            .iter()
            .any(|c| c.after == "改过的表头" && c.prop.contains("A2"))
    );
}

#[test]
fn bold_moves_inside_one_cell_while_another_changes() {
    let bytes = samples::report();
    let run = "<a:r><a:rPr lang=\"zh-CN\"/><a:t>有机碳</a:t></a:r>";
    let split = |first: &str, second: &str, bold_first: bool| {
        let one = |text: &str, bold: bool| {
            format!(
                "<a:r><a:rPr lang=\"zh-CN\"{}/><a:t>{text}</a:t></a:r>",
                if bold { " b=\"1\"" } else { " b=\"0\"" }
            )
        };
        one(first, bold_first) + &one(second, !bold_first)
    };
    let part = "ppt/slides/slide8.xml";
    let a = rewrite(&bytes, part, |s| {
        s.replacen(run, &split("有机", "碳", true), 1)
    });
    let b = rewrite(&bytes, part, |s| {
        s.replacen(run, &split("有", "机碳", true), 1)
            .replacen("2.6", "2.7", 1)
    });
    let r = readback::run(&doc(a), &doc(b), &Cancel::new()).unwrap();
    assert_eq!(r.counts["objects"], 1, "{:?}", r.counts);
    let change = &r.sections["format"][0];
    assert!(change.label.contains("格 B2"), "{}", change.label);
    assert_eq!(change.prop, "bold");
    assert_eq!(change.details["quote"], "机");
}

#[test]
fn table_style_change_is_not_repeated_per_cell() {
    let bytes = samples::report();
    let edited = rewrite(&bytes, "ppt/tableStyles.xml", |s| {
        s.replacen(
            "/>",
            "><a:tblStyle styleId=\"{5C22544A-7EE6-4342-B048-85BDC9FD1C3A}\" styleName=\"x\"><a:wholeTbl><a:tcTxStyle/><a:tcStyle><a:tcBdr/><a:fill><a:solidFill><a:srgbClr val=\"AA3311\"/></a:solidFill></a:fill></a:tcStyle></a:wholeTbl></a:tblStyle></a:tblStyleLst>",
            1,
        )
    });
    let r = readback::run(&doc(bytes), &doc(edited), &Cancel::new()).unwrap();
    assert!(!r.same_content);
    assert_eq!(r.counts["masters"], 1, "{:?}", r.counts);
    assert_eq!(r.counts.values().sum::<usize>(), 1, "{:?}", r.counts);
}

#[test]
fn comment_anchor_follows_edited_text() {
    let c = Cancel::new();
    let bytes = samples::report();
    let edit = |expect: &str, text: &str| {
        let spec = serde_json::from_value(json!({"edits":[
            {"action":"set_text","page":3,"id":"3","para":1,"expect":expect,"text":text}]}))
        .unwrap();
        engine_ppt::edit::edit(&bytes, &spec, engine_ppt::Limits::default(), &c)
            .unwrap()
            .bytes
    };
    // 选中的是「潮汐」：前面加字、改的正是这两个字，都只报改字。
    for text in ["先说潮汐决定暴露时间", "潮水决定暴露时间", "潮差决定时间"]
    {
        let edited = edit("潮汐决定暴露时间", text);
        let r = readback::run(&doc(bytes.clone()), &doc(edited), &c).unwrap();
        assert!(r.counts["text"] >= 1, "{text} {:?}", r.counts);
        assert_eq!(
            r.counts.values().sum::<usize>(),
            r.counts["text"],
            "{text} {:?}",
            r.counts
        );
    }
}

#[test]
fn group_removed_whole_is_one_change() {
    let bytes = samples::groups();
    let part = "ppt/slides/slide2.xml";
    let group = |s: &str| {
        let xml = roxmltree::Document::parse(s).unwrap();
        xml.descendants()
            .find(|n| {
                n.has_tag_name("grpSp") && n.parent().is_some_and(|p| p.has_tag_name("spTree"))
            })
            .unwrap()
            .range()
    };
    let removed = rewrite(&bytes, part, |s| {
        let range = group(&s);
        format!("{}{}", &s[..range.start], &s[range.end..])
    });
    let r = readback::run(&doc(bytes), &doc(removed), &Cancel::new()).unwrap();
    assert_eq!(r.counts["objects"], 1, "{:?}", r.counts);
    assert_eq!(r.sections["objects"][0].prop, "deleted");
    assert!(r.sections["objects"][0].before["children"].is_array());
}

#[test]
fn deleted_page_does_not_report_its_section() {
    let c = Cancel::new();
    let bytes = samples::report();
    let a = doc(bytes.clone());
    assert!(!a.deck().sections.is_empty());
    let spec =
        serde_json::from_value(json!({"edits":[{"action":"delete_page","page":7}]})).unwrap();
    let edited = engine_ppt::edit::edit(&bytes, &spec, engine_ppt::Limits::default(), &c).unwrap();
    let r = readback::run(&a, &doc(edited.bytes), &c).unwrap();
    assert_eq!(r.counts["pages"], 1, "{:?}", r.sections.get("pages"));
    assert_eq!(r.counts.values().sum::<usize>(), 1, "{:?}", r.counts);
}

#[test]
fn round3_picture_geometry() {
    let bytes = samples::report();
    let b = rewrite(&bytes, "ppt/slides/slide7.xml", |s| {
        s.replacen("prst=\"rect\"", "prst=\"ellipse\"", 1)
    });
    assert!(!readback::same_content(&doc(bytes), &doc(b), &Cancel::new()).unwrap());
}

#[test]
fn round3_highlight_paragraph() {
    let bytes = samples::report();
    let make = |second: bool| {
        rewrite(&bytes, "ppt/slides/slide3.xml", |s| {
            let run = |mark| {
                format!(
                    "<a:r><a:rPr>{}</a:rPr><a:t>甲</a:t></a:r>",
                    if mark {
                        "<a:highlight><a:srgbClr val=\"FFFF00\"/></a:highlight>"
                    } else {
                        ""
                    }
                )
            };
            let start = s.find("潮汐决定暴露时间").unwrap();
            let start = s[..start].rfind("<a:p>").unwrap();
            let end = s.find("水动力改变颗粒分布").unwrap();
            let end = end + s[end..].find("</a:p>").unwrap() + 6;
            format!(
                "{}<a:p>{}</a:p><a:p>{}</a:p>{}",
                &s[..start],
                run(!second),
                run(second),
                &s[end..]
            )
        })
    };
    assert_ne!(
        readback::fingerprint(&doc(make(false)), &Cancel::new()).unwrap(),
        readback::fingerprint(&doc(make(true)), &Cancel::new()).unwrap()
    );
}

#[test]
fn round3_math_color() {
    let bytes = samples::alternate();
    let b = rewrite(&bytes, "ppt/slides/slide2.xml", |s| {
        s.replace(
            "<m:r><m:t>",
            "<m:r><a:rPr><a:solidFill><a:srgbClr val=\"FF0000\"/></a:solidFill></a:rPr><m:t>",
        )
    });
    assert!(!readback::same_content(&doc(bytes), &doc(b), &Cancel::new()).unwrap());
}

#[test]
fn round3_explicit_no_border() {
    let bytes = samples::report();
    let a = rewrite(&bytes, "ppt/tableStyles.xml", |s| {
        s.replacen("/>", "><a:tblStyle styleId=\"{5C22544A-7EE6-4342-B048-85BDC9FD1C3A}\" styleName=\"x\"><a:firstRow><a:tcStyle><a:tcBdr><a:top><a:ln w=\"9525\"><a:solidFill><a:srgbClr val=\"000000\"/></a:solidFill></a:ln></a:top></a:tcBdr></a:tcStyle></a:firstRow></a:tblStyle></a:tblStyleLst>",1)
    });
    let b = rewrite(&a, "ppt/slides/slide8.xml", |s| {
        s.replacen(
            "<a:tcPr/>",
            "<a:tcPr><a:lnT><a:noFill/></a:lnT></a:tcPr>",
            1,
        )
    });
    assert!(!readback::same_content(&doc(a), &doc(b), &Cancel::new()).unwrap());
}

#[test]
fn round3_notes_without_body() {
    let a = rewrite(&samples::report(), "ppt/notesSlides/notesSlide1.xml", |s| {
        s.replace("type=\"body\"", "type=\"obj\"")
    });
    let b = rewrite(&a, "ppt/notesSlides/notesSlide1.xml", |s| {
        s.replace("介绍调查动机与采样地点。", "另一段说明")
    });
    assert!(!readback::same_content(&doc(a), &doc(b), &Cancel::new()).unwrap());
}

#[test]
fn round3_animation_refs() {
    let a = rewrite(&samples::report(), "ppt/slides/slide9.xml", |s| {
        s.replace("</p:sld>", "<p:timing><p:tnLst><p:par><p:cTn id=\"1\"><p:childTnLst><p:set><p:cBhvr><p:cTn id=\"2\"/><p:tgtEl><p:spTgt spid=\"3\"/></p:tgtEl></p:cBhvr></p:set></p:childTnLst></p:cTn></p:par></p:tnLst><p:bldLst><p:bldP spid=\"3\"/></p:bldLst></p:timing></p:sld>")
    });
    let b = rewrite(&a, "ppt/slides/slide9.xml", |s| {
        s.replace("id=\"3\" name=\"采样\"", "id=\"30\" name=\"采样\"")
            .replace("id=\"3\" idx=", "id=\"30\" idx=")
            .replace("spid=\"3\"", "spid=\"30\"")
    });
    assert!(readback::same_content(&doc(a.clone()), &doc(b.clone()), &Cancel::new()).unwrap());
    let c = rewrite(&b, "ppt/slides/slide9.xml", |s| {
        s.replace("spid=\"30\"", "spid=\"4\"")
    });
    assert!(!readback::same_content(&doc(a), &doc(c), &Cancel::new()).unwrap());
}

#[test]
fn round3_chart_string_cache() {
    let a = rewrite(&samples::report(), "ppt/charts/chart1.xml", |s| {
        s.replace("高潮位</c:v>", "01</c:v>").replace("</c:ser>", "<c:dLbls><c:dLbl><c:idx val=\"0\"/><c:tx><c:strRef><c:strCache><c:pt idx=\"0\"><c:v>01</c:v></c:pt></c:strCache></c:strRef></c:tx></c:dLbl></c:dLbls></c:ser>")
    });
    let b = rewrite(&a, "ppt/charts/chart1.xml", |s| {
        s.replace(
            "<c:v>01</c:v></c:pt></c:strCache></c:strRef></c:tx>",
            "<c:v>1</c:v></c:pt></c:strCache></c:strRef></c:tx>",
        )
    });
    assert_ne!(
        readback::fingerprint(&doc(a), &Cancel::new()).unwrap(),
        readback::fingerprint(&doc(b), &Cancel::new()).unwrap()
    );
}

#[test]
fn round3_chart_number_and_boolean() {
    let a = rewrite(&samples::report(), "ppt/charts/chart1.xml", |s| {
        s.replace("<c:barChart>", "<c:barChart><c:varyColors val=\"1\"/>")
    });
    let b = rewrite(&a, "ppt/charts/chart1.xml", |s| {
        s.replace("<c:v>38</c:v>", "<c:v>38.0</c:v>")
            .replace("varyColors val=\"1\"", "varyColors val=\"true\"")
    });
    assert!(readback::same_content(&doc(a), &doc(b), &Cancel::new()).unwrap());
}

#[test]
fn round3_theme_alpha() {
    let a = samples::report();
    let b = rewrite(&a, "ppt/theme/theme1.xml", |s| {
        s.replace(
            "<a:srgbClr val=\"197E80\"/>",
            "<a:srgbClr val=\"AA3311\"><a:alpha val=\"50000\"/></a:srgbClr>",
        )
    });
    let r = readback::run(&doc(a), &doc(b), &Cancel::new()).unwrap();
    assert!(
        format!("{:?}", r.sections["masters"]).contains("alpha"),
        "{:?}",
        r.sections
    );
}

fn swap_shapes(s: String, one: &str, two: &str) -> String {
    let tree = roxmltree::Document::parse(&s).unwrap();
    let find = |id| {
        tree.descendants()
            .find(|n| {
                n.has_tag_name("sp")
                    && n.children()
                        .find(|c| c.has_tag_name("nvSpPr"))
                        .and_then(|c| c.children().find(|c| c.has_tag_name("cNvPr")))
                        .and_then(|c| c.attribute("id"))
                        == Some(id)
            })
            .unwrap()
            .range()
    };
    let (a, b) = (find(one), find(two));
    format!(
        "{}{}{}{}{}",
        &s[..a.start],
        &s[b.clone()],
        &s[a.end..b.start],
        &s[a.clone()],
        &s[b.end..]
    )
}

#[test]
fn round3_connection_remap_before_equality() {
    let a = samples::report();
    let b = rewrite(&a, "ppt/slides/slide9.xml", |s| {
        swap_shapes(s, "3", "4")
            .replacen("id=\"3\" idx=\"3\"", "id=\"4\" idx=\"3\"", 1)
            .replacen("id=\"4\" idx=\"1\"", "id=\"3\" idx=\"1\"", 1)
    });
    let r = readback::run(&doc(a), &doc(b), &Cancel::new()).unwrap();
    assert!(r.sections["objects"].iter().any(|c| c.prop == "order"));
    assert!(
        r.sections["objects"].iter().any(|c| c.prop == "connection"),
        "{:?}",
        r.sections
    );
}

#[test]
fn round3_master_order_alongside_text() {
    let a = samples::report();
    let b = rewrite(&a, "ppt/slideMasters/slideMaster1.xml", |s| {
        swap_shapes(s, "2", "3")
    });
    let b = rewrite(&b, "ppt/slides/slide4.xml", |s| {
        s.replace("潮滩过程", "潮滩变化")
    });
    let r = readback::run(&doc(a), &doc(b), &Cancel::new()).unwrap();
    assert!(
        r.sections
            .get("masters")
            .is_some_and(|cs| cs.iter().any(|c| c.prop == "order")),
        "{:?}",
        r.sections
    );
    assert_eq!(r.counts["text"], 1);
}

#[test]
fn round3_inherited_size_with_local_text() {
    let a = samples::report();
    let b = rewrite(&a, "ppt/slideMasters/slideMaster1.xml", |s| {
        s.replace("sz=\"3600\"", "sz=\"2600\"")
    });
    let b = rewrite(&b, "ppt/slides/slide5.xml", |s| {
        s.replace("潮位与含水率", "潮位与含水量")
    });
    let b = rewrite(&b, "ppt/slides/slide6.xml", |s| {
        s.replace("颗粒组成", "颗粒构成")
    });
    let r = readback::run(&doc(a), &doc(b), &Cancel::new()).unwrap();
    assert!(
        !["format", "uniform", "repeated"].iter().any(|section| r
            .sections
            .get(*section)
            .is_some_and(|cs| cs.iter().any(|c| c.prop == "size"))),
        "{:?}",
        r.sections
    );
}

#[test]
fn round3_theme_font_with_local_color() {
    let mut a = samples::report();
    for part in ["ppt/slides/slide5.xml", "ppt/slides/slide6.xml"] {
        a = rewrite(&a, part, |s| {
            s.replacen("</p:spPr>","</p:spPr><p:style><a:fontRef idx=\"minor\"><a:schemeClr val=\"accent1\"/></a:fontRef></p:style>",1).replacen("<p:spPr/>","<p:spPr/><p:style><a:fontRef idx=\"minor\"><a:schemeClr val=\"accent1\"/></a:fontRef></p:style>",1)
        });
    }
    let mut b = rewrite(&a, "ppt/theme/theme1.xml", |s| {
        s.replace("typeface=\"Arial\"", "typeface=\"Courier New\"")
    });
    for part in ["ppt/slides/slide5.xml", "ppt/slides/slide6.xml"] {
        b = rewrite(&b, part, |s| {
            s.replace("val=\"accent1\"", "val=\"accent2\"")
        });
    }
    let r = readback::run(&doc(a), &doc(b), &Cancel::new()).unwrap();
    assert!(
        !["format", "uniform", "repeated"].iter().any(|section| r
            .sections
            .get(*section)
            .is_some_and(|cs| cs.iter().any(|c| c.prop == "latin"))),
        "{:?}",
        r.sections
    );
}

#[test]
fn round3_content_over_page_id() {
    let a = samples::report();
    let a = rewrite(&a, "ppt/slides/slide5.xml", |s| {
        s.replace("潮位与含水率", "年度收入")
    });
    let a = rewrite(&a, "ppt/slides/slide6.xml", |s| {
        s.replace("颗粒组成", "年度支出")
    });
    let b = rewrite(&a, "ppt/presentation.xml", |s| {
        s.replace("r:id=\"s5\"", "r:id=\"temp\"")
            .replace("r:id=\"s6\"", "r:id=\"s5\"")
            .replace("r:id=\"temp\"", "r:id=\"s6\"")
    });
    let b = rewrite(&b, "ppt/slides/slide5.xml", |s| {
        s.replacen(
            "<a:rPr lang=\"zh-CN\"/>",
            "<a:rPr lang=\"zh-CN\" sz=\"2500\"/>",
            1,
        )
    });
    let b = rewrite(&b, "ppt/slides/slide6.xml", |s| {
        s.replacen(
            "<a:rPr lang=\"zh-CN\"/>",
            "<a:rPr lang=\"zh-CN\" sz=\"2500\"/>",
            1,
        )
    });
    let r = readback::run(&doc(a), &doc(b), &Cancel::new()).unwrap();
    assert_eq!(r.counts["text"], 0, "{:?}", r.sections);
    assert!(r.sections["pages"].iter().any(|c| c.prop == "order"));
}

#[test]
fn round3_extra_format_no_common_chars() {
    let a = rewrite(&samples::report(), "ppt/slides/slide4.xml", |s| {
        s.replacen("<a:rPr lang=\"zh-CN\"/><a:t>潮滩过程</a:t>", "<a:rPr><a:highlight><a:srgbClr val=\"FFFF00\"/></a:highlight></a:rPr><a:t>甲</a:t></a:r><a:r><a:t>乙</a:t>",1)
    });
    let b = rewrite(&a, "ppt/slides/slide4.xml", |s| {
        s.replace("<a:rPr><a:highlight><a:srgbClr val=\"FFFF00\"/></a:highlight></a:rPr><a:t>甲</a:t></a:r><a:r><a:t>乙</a:t>", "<a:t>丙</a:t></a:r><a:r><a:rPr><a:highlight><a:srgbClr val=\"FFFF00\"/></a:highlight></a:rPr><a:t>丁</a:t>")
    });
    let r = readback::run(&doc(a), &doc(b), &Cancel::new()).unwrap();
    assert_eq!(r.counts["text"], 1);
    assert!(
        r.sections
            .get("objects")
            .is_some_and(|cs| cs.iter().any(|c| c.prop == "extra")),
        "{:?}",
        r.sections
    );
}

#[test]
fn round3_reordered_chart_series() {
    let a = rewrite(&samples::report(), "ppt/charts/chart1.xml", |s| {
        s.replace("<c:order val=\"0\"/>", "<c:order val=\"2\"/>")
            .replace("<c:order val=\"1\"/>", "<c:order val=\"0\"/>")
            .replace("<c:order val=\"2\"/>", "<c:order val=\"1\"/>")
    });
    let b = rewrite(&a, "ppt/charts/chart1.xml", |s| {
        s.replace("<c:v>38</c:v>", "<c:v>39</c:v>")
    });
    let r = readback::run(&doc(a), &doc(b), &Cancel::new()).unwrap();
    let chart = r.sections["objects"]
        .iter()
        .find(|c| c.prop == "chart")
        .unwrap();
    assert_eq!(chart.before, json!("38"), "{chart:?}");
    assert_eq!(chart.after, json!("39"));
}

#[test]
#[ignore]
fn round3_media_poster() {
    let a = fs::read("../../local/ppt/readback/orig/EmbeddedVideo.pptx").unwrap();
    let cover = doc(samples::report()).media("ppt/media/tidal.png").unwrap();
    let b = rewrite_bytes(&a, "ppt/media/image1.png", |_| cover);
    let cancel = Cancel::new();
    assert_ne!(
        readback::fingerprint(&doc(a), &cancel).unwrap(),
        readback::fingerprint(&doc(b), &cancel).unwrap()
    );
}

#[test]
fn round3_nonempty_end_size_row_height() {
    let a = rewrite(&samples::report(), "ppt/slides/slide8.xml", |s| {
        let tree = roxmltree::Document::parse(&s).unwrap();
        let mut ranges = Vec::new();
        for (i, row) in tree
            .descendants()
            .filter(|n| n.has_tag_name("tr"))
            .take(2)
            .enumerate()
        {
            let raw = &s[row.range()];
            let changed = raw
                .replacen(
                    &format!("h=\"{}\"", row.attribute("h").unwrap()),
                    &format!("h=\"{}\"", if i == 0 { 381000 } else { 508000 }),
                    1,
                )
                .replace("</a:p>", "<a:endParaRPr sz=\"6000\"/></a:p>")
                .replace(
                    "<a:rPr lang=\"zh-CN\"/>",
                    "<a:rPr lang=\"zh-CN\" sz=\"1200\"/>",
                )
                .replace("<a:tcPr/>", "<a:tcPr marT=\"0\" marB=\"0\"/>");
            ranges.push((row.range(), changed));
        }
        let mut s = s;
        for (range, changed) in ranges.into_iter().rev() {
            s.replace_range(range, &changed);
        }
        s
    });
    let b = rewrite(&a, "ppt/slides/slide8.xml", |s| {
        s.replace("h=\"381000\"", "h=\"temp\"")
            .replace("h=\"508000\"", "h=\"381000\"")
            .replace("h=\"temp\"", "h=\"508000\"")
    });
    assert_ne!(
        readback::fingerprint(&doc(a), &Cancel::new()).unwrap(),
        readback::fingerprint(&doc(b), &Cancel::new()).unwrap()
    );
}

#[test]
fn round3_utf16_chart_workbook_mismatch() {
    let utf16 = |s: String| {
        [0xff, 0xfe]
            .into_iter()
            .chain(
                s.replace("UTF-8", "UTF-16")
                    .encode_utf16()
                    .flat_map(u16::to_le_bytes),
            )
            .collect()
    };
    let a = rewrite_bytes(&samples::report(), "ppt/charts/chart1.xml", |v| {
        utf16(String::from_utf8(v).unwrap())
    });
    let b = rewrite_bytes(&a, "ppt/embeddings/book1.xlsx", |v| {
        rewrite(&v, "xl/worksheets/sheet1.xml", |s| {
            s.replace("<v>38</v>", "<v>39</v>")
        })
    });
    let r = readback::run(&doc(a), &doc(b), &Cancel::new()).unwrap();
    assert!(r.uncovered && !r.same_content, "{:?}", r.sections);
}

#[test]
fn round3_comment_moves_while_text_changes() {
    let a = samples::report();
    let c = Cancel::new();
    let spec = serde_json::from_value(json!({"edits":[{"action":"set_text","page":3,"id":"3","para":1,"expect":"潮汐决定暴露时间","text":"潮汐决定暴露时间长"}]})).unwrap();
    let b = engine_ppt::edit::edit(&a, &spec, engine_ppt::Limits::default(), &c)
        .unwrap()
        .bytes;
    let b = rewrite(&b, "ppt/comments/modernComment_3_0.xml", |s| {
        s.replace("cp=\"0\" len=\"2\"", "cp=\"1\" len=\"2\"")
    });
    let r = readback::run(&doc(a), &doc(b), &c).unwrap();
    assert_eq!(r.counts["text"], 1);
    assert!(
        r.sections
            .get("comments")
            .is_some_and(|cs| cs.iter().any(|c| c.prop == "comment_anchor")),
        "{:?}",
        r.sections
    );
}

#[test]
fn round3_show_added_page() {
    let a = samples::report();
    let c = Cancel::new();
    let spec = serde_json::from_value(json!({"edits":[{"action":"copy_page","page":12}]})).unwrap();
    let b = engine_ppt::edit::edit(&a, &spec, engine_ppt::Limits::default(), &c)
        .unwrap()
        .bytes;
    let b = rewrite(&b, "ppt/presentation.xml", |s| {
        let xml = roxmltree::Document::parse(&s).unwrap();
        let id = xml
            .descendants()
            .filter(|n| n.has_tag_name("sldId"))
            .filter_map(|n| {
                n.attributes()
                    .find(|a| a.name() == "id" && a.namespace().is_some())
            })
            .next_back()
            .unwrap()
            .value();
        s.replacen(
            "</p:sldLst>",
            &format!("<p:sld r:id=\"{id}\"/></p:sldLst>"),
            1,
        )
    });
    let r = readback::run(&doc(a), &doc(b), &c).unwrap();
    assert!(
        r.sections["pages"].iter().any(|c| c.prop == "shows"
            || c.prop == "added" && format!("{:?}", c.after).contains("简要汇报")),
        "{:?}",
        r.sections
    );
}

#[test]
fn round3_insert_preserves_one_border_and_changes_other() {
    let a = rewrite(&samples::report(), "ppt/slides/slide8.xml", |s| {
        let xml = roxmltree::Document::parse(&s).unwrap();
        let row = xml
            .descendants()
            .filter(|n| n.has_tag_name("tr"))
            .nth(2)
            .unwrap()
            .range();
        let mut out = s.clone();
        out.replace_range(row.clone(), &s[row].replacen("<a:tcPr/>","<a:tcPr><a:lnT w=\"9525\"><a:solidFill><a:srgbClr val=\"000000\"/></a:solidFill></a:lnT></a:tcPr>",1));
        out
    });
    let b = rewrite(&a, "ppt/slides/slide8.xml", |s| {
        let xml = roxmltree::Document::parse(&s).unwrap();
        let row = xml
            .descendants()
            .filter(|n| n.has_tag_name("tr"))
            .nth(2)
            .unwrap()
            .range();
        let inserted = s[row.clone()]
            .replace("高潮位", "新行")
            .replace("2.6", "9.9")
            .replace("1.2", "8.8")
            .replace("000000", "FF0000");
        format!("{}{}{}", &s[..row.start], inserted, &s[row.start..])
    });
    let r = readback::run(&doc(a), &doc(b), &Cancel::new()).unwrap();
    assert!(r.sections["objects"].iter().any(|c| c.prop == "row_added"));
    assert!(
        r.sections["objects"]
            .iter()
            .any(|c| c.prop == "table_borders"),
        "{:?}",
        r.sections
    );
}

fn report_with_layout_chart() -> Vec<u8> {
    let a = samples::report();
    let mut zip = zip::ZipArchive::new(Cursor::new(&a)).unwrap();
    let mut slide = String::new();
    zip.by_name("ppt/slides/slide5.xml")
        .unwrap()
        .read_to_string(&mut slide)
        .unwrap();
    let tree = roxmltree::Document::parse(&slide).unwrap();
    let frame = &slide[tree
        .descendants()
        .find(|n| n.has_tag_name("graphicFrame"))
        .unwrap()
        .range()];
    let a = rewrite(&a, "ppt/slideLayouts/slideLayout5.xml", |s| {
        s.replace("</p:spTree>", &format!("{frame}</p:spTree>"))
    });
    rewrite(&a, "ppt/slideLayouts/_rels/slideLayout5.xml.rels", |s| {
        s.replace("</Relationships>","<Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/chart\" Target=\"../charts/chart1.xml\"/></Relationships>")
    })
}

#[test]
fn round3_layout_chart_with_master_edit() {
    let a = report_with_layout_chart();
    // 改的是版式独立部件，母版也有独立改动。
    let b = rewrite(&a, "ppt/slideMasters/slideMaster1.xml", |s| {
        s.replace("name=\"标题\"", "name=\"母版标题\"")
    });
    let b = rewrite(&b, "ppt/charts/chart1.xml", |s| {
        s.replace("<c:v>38</c:v>", "<c:v>39</c:v>")
    });
    let r = readback::run(&doc(a), &doc(b), &Cancel::new()).unwrap();
    assert!(
        r.sections["masters"]
            .iter()
            .any(|c| c.details["layer"] == "M1/L5" && c.prop == "chart"),
        "{:?}",
        r.sections
    );
}

#[test]
fn round3_paired_mutations() {
    let base = rewrite(&report_with_layout_chart(), "ppt/slides/slide9.xml", |s| {
        s.replace("</p:sld>", "<p:timing><p:tnLst><p:par><p:cTn id=\"1\"><p:childTnLst><p:set><p:cBhvr><p:cTn id=\"2\"/><p:tgtEl><p:spTgt spid=\"3\"/></p:tgtEl></p:cBhvr></p:set></p:childTnLst></p:cTn></p:par></p:tnLst></p:timing></p:sld>")
    });
    struct Mutation {
        part: &'static str,
        edit: fn(String) -> String,
        section: &'static str,
        page: Option<usize>,
        id: Option<&'static str>,
        prop: &'static str,
        layer: Option<&'static str>,
    }
    let cases = [
        Mutation {
            part: "ppt/slides/slide4.xml",
            edit: |s| s.replace("潮滩过程", "潮滩变化"),
            section: "text",
            page: Some(4),
            id: Some("2"),
            prop: "text",
            layer: None,
        },
        Mutation {
            part: "ppt/comments/modernComment_3_0.xml",
            edit: |s| s.replace("标题很清楚", "标题更清楚"),
            section: "comments",
            page: Some(3),
            id: None,
            prop: "comment_text",
            layer: None,
        },
        Mutation {
            part: "ppt/slides/slide9.xml",
            edit: |s| swap_shapes(s, "3", "4"),
            section: "objects",
            page: Some(9),
            id: None,
            prop: "order",
            layer: None,
        },
        Mutation {
            part: "ppt/slides/slide9.xml",
            edit: |s| s.replace("id=\"3\" idx=\"3\"", "id=\"4\" idx=\"3\""),
            section: "objects",
            page: Some(9),
            id: Some("5"),
            prop: "connection",
            layer: None,
        },
        Mutation {
            part: "ppt/slideMasters/slideMaster1.xml",
            edit: |s| s.replace("name=\"标题\"", "name=\"母版标题\""),
            section: "masters",
            page: None,
            id: Some("2"),
            prop: "name",
            layer: Some("M1"),
        },
        Mutation {
            part: "ppt/charts/chart1.xml",
            edit: |s| s.replace("<c:v>38</c:v>", "<c:v>39</c:v>"),
            section: "masters",
            page: None,
            id: Some("3"),
            prop: "chart",
            layer: Some("M1/L5"),
        },
        Mutation {
            part: "ppt/theme/theme1.xml",
            edit: |s| s.replace("197E80", "AA3311"),
            section: "masters",
            page: None,
            id: Some("M1"),
            prop: "theme",
            layer: Some("M1"),
        },
        Mutation {
            part: "ppt/slides/slide8.xml",
            edit: |s| s.replace("2.6</a:t>", "2.7</a:t>"),
            section: "objects",
            page: Some(8),
            id: Some("3"),
            prop: "格 B3 文字",
            layer: None,
        },
        Mutation {
            part: "ppt/slides/slide8.xml",
            edit: |s| {
                let xml = roxmltree::Document::parse(&s).unwrap();
                let row = xml
                    .descendants()
                    .rfind(|n| n.has_tag_name("tr"))
                    .unwrap()
                    .range();
                let inserted = s[row.clone()]
                    .replace("低潮位", "新行")
                    .replace("4.2", "9.9")
                    .replace("2.1", "8.8");
                format!("{}{}{}", &s[..row.end], inserted, &s[row.end..])
            },
            section: "objects",
            page: Some(8),
            id: Some("3"),
            prop: "row_added",
            layer: None,
        },
        Mutation {
            part: "ppt/slides/slide9.xml",
            edit: |s| s.replace("spid=\"3\"", "spid=\"4\""),
            section: "pages",
            page: Some(9),
            id: None,
            prop: "extra",
            layer: None,
        },
        Mutation {
            part: "ppt/slides/slide7.xml",
            edit: |s| {
                s.replace(
                    "<a:blip r:embed=\"image\"/>",
                    "<a:blip r:embed=\"image\"/><a:srcRect l=\"10000\"/>",
                )
            },
            section: "objects",
            page: Some(7),
            id: Some("3"),
            prop: "crop",
            layer: None,
        },
        Mutation {
            part: "ppt/presentation.xml",
            edit: |s| s.replace("<p:sld r:id=\"s8\"/>", "<p:sld r:id=\"s7\"/>"),
            section: "pages",
            page: None,
            id: None,
            prop: "shows",
            layer: None,
        },
    ];
    let original = doc(base.clone());
    let cancel = Cancel::new();
    for i in 0..cases.len() {
        for j in i + 1..cases.len() {
            let mut changed = base.clone();
            for case in [&cases[i], &cases[j]] {
                changed = rewrite(&changed, case.part, |s| {
                    let updated = (case.edit)(s.clone());
                    assert_ne!(s, updated, "{}", case.prop);
                    updated
                });
            }
            let r = readback::run(&original, &doc(changed), &cancel).unwrap();
            for case in [&cases[i], &cases[j]] {
                assert!(
                    r.sections
                        .get(case.section)
                        .is_some_and(|cs| cs.iter().any(|c| c.page == case.page
                            && case.id.is_none_or(|id| c.id.as_deref() == Some(id))
                            && c.prop == case.prop
                            && case.layer.is_none_or(|l| c.details["layer"] == l))),
                    "组合 {}、{} 缺 {}：{:?}",
                    cases[i].prop,
                    cases[j].prop,
                    case.prop,
                    r.sections
                );
            }
        }
    }
}

const CHART: &str = "ppt/charts/chart1.xml";
const TABLE: &str = "ppt/slides/slide8.xml";
const NOTES: &str = "ppt/notesSlides/notesSlide1.xml";
const CHART_EX: &str = "ppt/charts/chartEx1.xml";

#[test]
fn f1_empty_run_height() {
    let a = rewrite(&samples::report(), TABLE, |s| {
        let start = s.find("<a:tr ").unwrap();
        let end = start + s[start..].find('>').unwrap() + 1;
        format!("{}<a:tr h=\"762000\">{}", &s[..start], &s[end..])
    });
    let b = rewrite(&a, TABLE, |s| {
        s.replace("</a:p>", r#"<a:r><a:rPr sz="9000"/><a:t/></a:r></a:p>"#)
    });
    let c = rewrite(&b, TABLE, |s| s.replace("h=\"762000\"", "h=\"889000\""));
    let cancel = Cancel::new();
    let b = doc(b);
    assert_ne!(
        readback::fingerprint(&b, &cancel).unwrap(),
        readback::fingerprint(&doc(c), &cancel).unwrap()
    );
    assert!(readback::same_content(&doc(a), &b, &cancel).unwrap());
}

#[test]
fn f1_notes_background() {
    let a = rewrite(&samples::report(), NOTES, |s| {
        s.replace("<p:spTree>",r#"<p:bg><p:bgPr><a:solidFill><a:srgbClr val="FFFFFF"/></a:solidFill></p:bgPr></p:bg><p:spTree>"#)
    });
    let b = rewrite(&a, NOTES, |s| s.replace("FFFFFF", "FFFF00"));
    let r = readback::run(&doc(a), &doc(b), &Cancel::new()).unwrap();
    assert_eq!(r.counts["notes"], 1);
}

#[test]
fn f1_notes_chart() {
    let a = rewrite(&samples::report(), "ppt/slides/slide5.xml", |mut s| {
        s.replace_range(
            s.find("<p:graphicFrame>").unwrap()..s.find("</p:graphicFrame>").unwrap() + 17,
            "",
        );
        s
    });
    let a = rewrite(&a, NOTES, |s| {
        s.replace("type=\"body\"","type=\"obj\"").replace("</p:spTree>",r#"<p:graphicFrame><a:graphic><a:graphicData><c:chart xmlns:c="http://schemas.openxmlformats.org/drawingml/2006/chart" r:id="chart"/></a:graphicData></a:graphic></p:graphicFrame></p:spTree>"#)
    });
    let a = rewrite(&a, "ppt/notesSlides/_rels/notesSlide1.xml.rels", |s| {
        s.replace("</Relationships>",r#"<Relationship Id="chart" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/chart" Target="../charts/chart1.xml"/></Relationships>"#)
    });
    let b = rewrite(&a, CHART, |s| s.replace(">38<", ">39<"));
    let r = readback::run(&doc(a), &doc(b), &Cancel::new()).unwrap();
    assert!(!r.same_content && r.counts["notes"] > 0);
}

#[test]
fn f1_reply_author() {
    let make = |id: &str| {
        rewrite(
            &samples::report(),
            "ppt/comments/modernComment_3_0.xml",
            |s| {
                let (head, tail) = s.split_once("<p188:reply ").unwrap();
                format!(
                    "{head}<p188:reply {}",
                    tail.replace("10101010-1010-4010-8010-101010101010", id)
                )
            },
        )
    };
    let r = readback::run(&doc(make("A")), &doc(make("B")), &Cancel::new()).unwrap();
    assert!(
        !r.same_content
            && r.incomplete
                .iter()
                .any(|w| w.contains("第 3 页") && w.contains("回复"))
    );
}

#[test]
fn f1_picture_fallback() {
    for (blip, target) in [
        (
            r#"><a:extLst><a:ext uri="svg"><asvg:svgBlip xmlns:asvg="http://schemas.microsoft.com/office/drawing/2016/SVG/main" r:embed="other"/></a:ext></a:extLst></a:blip>"#,
            r#"Target="../theme/theme1.xml""#,
        ),
        (
            r#" r:link="other"/>"#,
            r#"TargetMode="External" Target="https://example.org/pic.png""#,
        ),
    ] {
        let a = rewrite(&samples::report(), "ppt/slides/slide7.xml", |s| {
            s.replace(
                r#"<a:blip r:embed="image"/>"#,
                &format!(r#"<a:blip r:embed="image"{blip}"#),
            )
        });
        let a = rewrite(&a, "ppt/slides/_rels/slide7.xml.rels", |s| {
            s.replace("</Relationships>",&format!(r#"<Relationship Id="other" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/image" {target}/></Relationships>"#))
        });
        let b = rewrite_bytes(&a, "ppt/media/tidal.png", |mut v| {
            v.push(1);
            v
        });
        assert_ne!(
            readback::fingerprint(&doc(a), &Cancel::new()).unwrap(),
            readback::fingerprint(&doc(b), &Cancel::new()).unwrap()
        );
    }
}

#[test]
fn f1_math_language() {
    let a = samples::alternate();
    let b = rewrite(&a, "ppt/slides/slide2.xml", |s| {
        s.replace("<m:r><m:t>", r#"<m:r><a:rPr lang="en-US" dirty="1"/><m:t>"#)
    });
    assert!(readback::same_content(&doc(a), &doc(b), &Cancel::new()).unwrap());
}

#[test]
fn f1_unchecked_references() {
    for (tag, holder) in [
        ("multiLvlStrRef", "cat"),
        ("numRef", "errBars"),
        ("numRef", "bubbleSize"),
        ("strRef", "ext"),
    ] {
        let a = rewrite(&samples::report(), CHART, |s| {
            let source = format!("<c:{tag}><c:f>Sheet1!$D$1</c:f></c:{tag}>");
            if holder == "cat" {
                let (head, tail) = s.split_once("<c:cat>").unwrap();
                format!(
                    "{head}<c:cat>{source}</c:cat>{}",
                    tail.split_once("</c:cat>").unwrap().1
                )
            } else {
                let data = if holder == "errBars" {
                    format!("<c:plus>{source}</c:plus>")
                } else {
                    source
                };
                s.replacen(
                    "</c:ser>",
                    &format!("<c:{holder}>{data}</c:{holder}></c:ser>"),
                    1,
                )
            }
        });
        let b = rewrite_bytes(&a, "ppt/embeddings/book1.xlsx", |v| {
            rewrite(&v, "xl/worksheets/sheet1.xml", |s| {
                s.replacen("</row>", r#"<c r="D1"><v>39</v></c></row>"#, 1)
            })
        });
        let r = readback::run(&doc(a), &doc(b), &Cancel::new()).unwrap();
        assert!(!r.same_content && r.uncovered, "{holder}");
    }
}

#[test]
fn f1_numeric_categories() {
    let a = rewrite(&samples::report(), CHART, |s| {
        let mut out = s.clone();
        for (i, n) in roxmltree::Document::parse(&s)
            .unwrap()
            .descendants()
            .filter(|n| n.has_tag_name("cat"))
            .collect::<Vec<_>>()
            .iter()
            .enumerate()
            .rev()
        {
            out.replace_range(n.range(),&format!(r#"<c:cat><c:numLit><c:ptCount val="1"/><c:pt idx="0"><c:v>{}</c:v></c:pt></c:numLit></c:cat>"#,if i==0{"1"}else{"1.0"}));
        }
        out
    });
    let b = rewrite(&a, CHART, |s| s.replace(">1.0<", ">1<"));
    assert!(readback::same_content(&doc(a), &doc(b), &Cancel::new()).unwrap());
}

#[test]
fn f1_chart_booleans() {
    let a = rewrite(&samples::report(), CHART, |s| {
        s.replace(
            "<c:chart>",
            r#"<c:chart><c:view3D><c:rAngAx val="1"/></c:view3D>"#,
        )
    });
    let b = rewrite(&a, CHART, |s| {
        s.replace("c:auto val=\"1\"", "c:auto val=\"true\"")
            .replace("rAngAx val=\"1\"", "rAngAx val=\"true\"")
    });
    assert!(readback::same_content(&doc(a), &doc(b), &Cancel::new()).unwrap());
}

#[test]
fn f1_extended_title() {
    let rich = "<a:p><a:r><a:t>North</a:t></a:r><a:br/><a:r><a:t>America</a:t></a:r></a:p>";
    let a = rewrite(&samples::alternate(), CHART_EX, |s| {
        s.replace("<cx:chart>",&format!(r#"<cx:chart><cx:title><cx:tx><cx:rich>{rich}</cx:rich></cx:tx><cx:spPr><a:solidFill><a:srgbClr val="FF0000"/></a:solidFill></cx:spPr></cx:title>"#))
    });
    let b = rewrite(&a, CHART_EX, |s| s.replace("FF0000", "0000FF"));
    let c = rewrite(&a, CHART_EX, |s| {
        s.replace(
            &format!("<cx:rich>{rich}</cx:rich>"),
            "<cx:txData><cx:v>North\nAmerica</cx:v></cx:txData>",
        )
        .replace(
            "</cx:spPr>",
            &format!("</cx:spPr><cx:txPr>{rich}</cx:txPr>"),
        )
    });
    let plain = rewrite(&c, CHART_EX, |s| {
        s.replace(&format!("<cx:txPr>{rich}</cx:txPr>"), "")
    });
    let cancel = Cancel::new();
    let a = doc(a);
    assert!(!readback::same_content(&a, &doc(b), &cancel).unwrap());
    assert!(readback::same_content(&a, &doc(c), &cancel).unwrap());
    assert!(readback::same_content(&a, &doc(plain), &cancel).unwrap());
}

#[test]
fn f1_title_breaks() {
    use engine_core::find::{Match, Query};
    for sep in ["<a:br/>", "</a:p><a:p>"] {
        let d = doc(rewrite(&samples::report(), CHART, |s| {
            s.replace(r#"<c:autoTitleDeleted val="1"/>"#,&format!("<c:title><c:tx><c:rich><a:p><a:r><a:t>No</a:t></a:r><a:r><a:t>rth</a:t></a:r>{sep}<a:r><a:t>America</a:t></a:r></a:p></c:rich></c:tx></c:title>"))
        }));
        let found = d
            .find(&Query::new("North America"), &Default::default())
            .unwrap();
        assert_eq!(found.hits.first().map(|h| &h.how), Some(&Match::Phrase));
        let snap = json!(readback::snapshot(&d, &Cancel::new()).unwrap());
        assert_eq!(
            snap["pages"][4]["children"][1]["fields"]["chart"]["title"],
            "North\nAmerica"
        );
    }
}

#[test]
fn f1_border_gaps() {
    // 行列两个方向都测，黑、蓝两道旧边合到一道红边，反向则为连续插入。
    for vertical in [false, true] {
        let make = |colors: &[(&str, &str)]| {
            rewrite(&samples::report(), TABLE, |s| {
                let mut rows = String::new();
                let (side, cross) = if vertical { ("L", "T") } else { ("T", "L") };
                for &(text, color) in colors {
                    let line = if color.is_empty() {
                        String::new()
                    } else {
                        format!(
                            r#"<a:ln{side}><a:solidFill><a:srgbClr val="{color}"/></a:solidFill></a:ln{side}>"#
                        )
                    };
                    let other = if text == "X" {
                        format!(
                            r#"<a:ln{cross}><a:solidFill><a:srgbClr val="00FF00"/></a:solidFill></a:ln{cross}>"#
                        )
                    } else {
                        String::new()
                    };
                    let cell = format!(
                        r#"<a:tc><a:txBody><a:bodyPr/><a:p><a:r><a:t>{text}</a:t></a:r></a:p></a:txBody><a:tcPr>{line}{other}</a:tcPr></a:tc>"#
                    );
                    if vertical {
                        rows += &cell;
                    } else {
                        rows += &format!(r#"<a:tr h="800000">{cell}</a:tr>"#);
                    }
                }
                if vertical {
                    rows = format!(r#"<a:tr h="800000">{rows}</a:tr>"#);
                }
                let grid =
                    r#"<a:gridCol w="800000"/>"#.repeat(if vertical { colors.len() } else { 1 });
                format!(
                    "{}<a:tblGrid>{grid}</a:tblGrid>{rows}{}",
                    &s[..s.find("<a:tblGrid>").unwrap()],
                    &s[s.find("</a:tbl>").unwrap()..]
                )
            })
        };
        let a = doc(make(&[("A", ""), ("B", "FF0000")]));
        for extra in [
            vec![("A", ""), ("X", "000000"), ("B", "0000FF")],
            vec![("A", ""), ("X", "FF0000"), ("Y", "0000FF"), ("B", "FF0000")],
        ] {
            let b = doc(make(&extra));
            for (from, to) in [(&a, &b), (&b, &a)] {
                let r = readback::run(from, to, &Cancel::new()).unwrap();
                let edges = r.sections["objects"]
                    .iter()
                    .filter(|c| c.prop == "table_borders")
                    .map(|c| format!("{c:?}"))
                    .collect::<String>();
                for (_, color) in extra.iter().skip(1).chain([&("", "00FF00")]) {
                    assert!(edges.contains(color), "{color} {edges}");
                }
            }
        }
    }
}

#[test]
fn f1_highlight_endpoints() {
    let make = |prefix: &str, mark: &str, suffix: &str| {
        rewrite(&samples::report(), "ppt/slides/slide4.xml", |s| {
            s.replacen(r#"<a:rPr lang="zh-CN"/><a:t>潮滩过程</a:t>"#,&format!(r#"<a:t>{prefix}</a:t></a:r><a:r><a:rPr><a:highlight><a:srgbClr val="FFFF00"/></a:highlight></a:rPr><a:t>{mark}</a:t></a:r><a:r><a:t>{suffix}</a:t>"#),1)
        })
    };
    let a = doc(make("", "甲乙", ""));
    for (prefix, mark, suffix, changed) in [
        ("", "甲", "丙", true),
        ("丙", "乙", "", true),
        ("丙", "甲乙", "", false),
    ] {
        let r = readback::run(&a, &doc(make(prefix, mark, suffix)), &Cancel::new()).unwrap();
        assert_eq!(r.counts["text"], 1);
        assert_eq!(
            r.sections
                .get("objects")
                .is_some_and(|v| v.iter().any(|c| c.prop == "extra")),
            changed
        );
    }
}

#[test]
fn f1_link_remap() {
    let mut a = rewrite(&samples::report(), TABLE, |s| {
        s.replace(
            r#"<a:rPr lang="zh-CN"/><a:t>采样位置"#,
            r#"<a:rPr><a:hlinkClick r:id="go"/></a:rPr><a:t>采样位置"#,
        )
    });
    a = rewrite(&a, "ppt/slides/slide4.xml", |s| {
        s.replacen(
            r#"<a:rPr lang="zh-CN"/>"#,
            r#"<a:rPr><a:hlinkClick r:id="go"/></a:rPr>"#,
            1,
        )
    });
    for i in [4, 8] {
        a = rewrite(&a, &format!("ppt/slides/_rels/slide{i}.xml.rels"), |s| {
            s.replace("</Relationships>",r#"<Relationship Id="go" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/slide" Target="slide2.xml"/></Relationships>"#)
        });
    }
    let b = rewrite(&a, "ppt/presentation.xml", |mut s| {
        let i = s.find("r:id=\"s2\"").unwrap();
        let j = s.find("r:id=\"s3\"").unwrap();
        let start = s[..i].rfind("<p:sldId ").unwrap();
        let mid = s[..j].rfind("<p:sldId ").unwrap();
        let end = j + s[j..].find("/>").unwrap() + 2;
        s.replace_range(start..end, &format!("{}{}", &s[mid..end], &s[start..mid]));
        s
    });
    let b = rewrite(&b, TABLE, |s| s.replace("2.6", "2.7"));
    let mut b = rewrite(&b, "ppt/slideMasters/slideMaster1.xml", |s| {
        s.replace("sz=\"3600\"", "sz=\"3200\"")
    });
    for i in [4, 8] {
        b = rewrite(&b, &format!("ppt/slides/_rels/slide{i}.xml.rels"), |s| {
            s.replace("slide2.xml", "slide3.xml")
        });
    }
    let r = readback::run(&doc(a), &doc(b), &Cancel::new()).unwrap();
    for page in [8, 4] {
        assert!(
            r.sections.get("format").is_some_and(|v| v
                .iter()
                .any(|c| c.page == Some(page) && c.prop == "link" && c.before != c.after)),
            "{page} {:?}",
            r.counts
        );
    }
}

#[test]
fn f1_missing_layout() {
    let mut a = samples::masters();
    for i in [1, 2] {
        a = rewrite(&a, &format!("ppt/slides/_rels/slide{i}.xml.rels"), |s| {
            s.replace("/slideLayout\"", "/unknown\"")
        });
        a = rewrite(&a, &format!("ppt/slides/slide{i}.xml"), |s| {
            s.replacen("<a:rPr ", "<a:rPr sz=\"3000\" ", 1)
        });
    }
    let mut b = a.clone();
    for i in [1, 2] {
        b = rewrite(&b, &format!("ppt/slides/slide{i}.xml"), |s| {
            s.replace("3000\" ", "2600\" ")
        });
    }
    let cancel = Cancel::new();
    let a = doc(a);
    let r = readback::run(&a, &doc(b.clone()), &cancel).unwrap();
    assert!(!r.incomplete.is_empty() && r.counts["uniform"] == 0 && r.counts["format"] >= 2);
    let b = rewrite(&b, "ppt/slideMasters/slideMaster1.xml", |s| {
        s.replace("sz=\"3600\"", "sz=\"3200\"")
    });
    assert!(readback::run(&a, &doc(b), &cancel).unwrap().counts["masters"] > 0);
}

#[test]
fn f1_ragged_limit() {
    let bytes = rewrite(&samples::report(), TABLE, |s| {
        let cell = "<a:tc><a:txBody><a:p/></a:txBody></a:tc>";
        format!(
            r#"{}<a:tr h="1">{}</a:tr>{}{}"#,
            &s[..s.find("<a:tr ").unwrap()],
            cell.repeat(1024),
            format!(r#"<a:tr h="1">{cell}</a:tr>"#).repeat(512),
            &s[s.find("</a:tbl>").unwrap()..]
        )
    });
    assert!(matches!(
        readback::snapshot(&doc(bytes), &Cancel::new()),
        Err(engine_ppt::Error::TooLarge)
    ));
}

#[test]
fn f1_declaration_location() {
    let mut a = samples::report();
    for i in [5, 6] {
        a = rewrite(&a, &format!("ppt/slides/slide{i}.xml"), |s| {
            s.replacen(
                r#"<a:pPr lvl="0"/>"#,
                r#"<a:pPr lvl="0"><a:defRPr sz="2600"/></a:pPr>"#,
                1,
            )
            .replacen("<a:rPr ", "<a:rPr sz=\"3000\" ", 1)
            .replacen(
                "</a:p>",
                r#"</a:p><a:p><a:pPr><a:defRPr sz="3000"/></a:pPr></a:p>"#,
                1,
            )
        });
    }
    let mut b = a.clone();
    for i in [5, 6] {
        b = rewrite(&b, &format!("ppt/slides/slide{i}.xml"), |s| {
            s.replace("<a:rPr sz=\"3000\" ", "<a:rPr ")
        });
    }
    let r = readback::run(&doc(a), &doc(b), &Cancel::new()).unwrap();
    assert!(
        r.sections.get("uniform").is_some_and(|cs| cs
            .iter()
            .any(|c| c.prop == "size" && c.before == 3000 && c.after == 2600)),
        "{:?}",
        r.sections
    );
}

#[test]
fn f1_chart_style_relation() {
    for kind in ["chartStyle", "chartColorStyle"] {
        let a = rewrite(
            &samples::report(),
            "ppt/charts/_rels/chart1.xml.rels",
            |s| {
                s.replace("</Relationships>",&format!(r#"<Relationship Id="style" Type="http://schemas.microsoft.com/office/2011/relationships/{kind}" Target="../tableStyles.xml"/></Relationships>"#))
            },
        );
        let b = rewrite(&a, CHART, |s| s.replace(">38<", ">39<"));
        let r = readback::run(&doc(a), &doc(b), &Cancel::new()).unwrap();
        let c = r.sections["objects"]
            .iter()
            .find(|c| c.prop == "chart")
            .unwrap();
        assert_eq!(c.before, json!("38"));
        assert_eq!(c.after, json!("39"));
    }
}

#[test]
fn f1_xml_child_order() {
    let a = rewrite(&samples::report(), "ppt/slides/slide9.xml", |s| {
        s.replace("</p:sld>",r#"<p:timing><p:tnLst><p:seq><p:cTn id="1"><p:childTnLst><p:set value='1'/><p:animEffect filter='fade'/></p:childTnLst></p:cTn></p:seq></p:tnLst></p:timing></p:sld>"#)
    });
    for id in ["1", "2"] {
        let b = rewrite(&a, "ppt/slides/slide9.xml", |s| {
            s.replace(
                "<p:set value='1'/><p:animEffect filter='fade'/>",
                "<p:animEffect filter='fade'/><p:set value='1'/>",
            )
            .replace("p:cTn id=\"1\"", &format!("p:cTn id=\"{id}\""))
        });
        let r = readback::run(&doc(a.clone()), &doc(b), &Cancel::new()).unwrap();
        let c = &r.sections["pages"][0];
        assert!(
            c.before != c.after
                && c.before.to_string().contains("p:set")
                && c.after.to_string().contains("p:animEffect"),
            "{c:?}"
        );
    }
}

#[test]
fn f1_mixed_category_types() {
    let bytes = rewrite(&samples::report(), CHART, |s| {
        let mut out = s.clone();
        for (i, n) in roxmltree::Document::parse(&s)
            .unwrap()
            .descendants()
            .filter(|n| n.has_tag_name("cat"))
            .collect::<Vec<_>>()
            .iter()
            .enumerate()
            .rev()
        {
            let kind = if i == 0 { "strLit" } else { "numLit" };
            out.replace_range(n.range(),&format!(r#"<c:cat><c:{kind}><c:ptCount val="1"/><c:pt idx="0"><c:v>01</c:v></c:pt></c:{kind}></c:cat>"#));
        }
        out
    });
    let resaved = rewrite(&bytes, CHART, |s| {
        s.replace(">01</c:v></c:pt></c:numLit>", ">1</c:v></c:pt></c:numLit>")
    });
    let cancel = Cancel::new();
    let original = doc(bytes);
    assert!(readback::same_content(&original, &doc(resaved.clone()), &cancel).unwrap());
    let changed = rewrite(&resaved, CHART, |s| s.replace(">01<", ">1<"));
    assert!(!readback::same_content(&original, &doc(changed), &cancel).unwrap());
}

#[test]
fn f1_multi_paragraph_inheritance() {
    let a = samples::report();
    let b = rewrite(&a, "ppt/slideMasters/slideMaster1.xml", |s| {
        let (head, body) = s.split_once("<p:bodyStyle>").unwrap();
        format!(
            "{head}<p:bodyStyle>{}",
            body.replacen("<a:lvl1pPr ", r#"<a:lvl1pPr algn="ctr" "#, 1)
                .replacen("<a:defRPr ", r#"<a:defRPr b="1" "#, 1)
        )
    });
    let b = rewrite(&b, "ppt/slides/slide3.xml", |s| {
        s.replace("潮汐决定暴露时间", "潮汐决定暴露时长")
    });
    let r = readback::run(&doc(a), &doc(b), &Cancel::new()).unwrap();
    assert!(r.counts["masters"] > 0 && r.counts["text"] > 0);
    assert!(
        !r.sections.get("format").is_some_and(|v| v
            .iter()
            .any(|c| c.page == Some(3) && c.id.as_deref() == Some("3"))),
        "{:?}",
        r.sections.get("format")
    );
}

#[test]
fn hidden_background_graphics_readback() {
    let bytes = samples::report();
    let original = doc(bytes.clone());
    let cancel = Cancel::new();
    for (part, root, section) in [
        ("ppt/slides/slide4.xml", "<p:sld ", "pages"),
        (
            "ppt/slideLayouts/slideLayout3.xml",
            "<p:sldLayout ",
            "masters",
        ),
    ] {
        let mutate = |value| {
            doc(rewrite(&bytes, part, |s| {
                s.replacen(root, &format!("{root}showMasterSp=\"{value}\" "), 1)
            }))
        };
        let hidden = mutate("0");
        let options = engine_ppt::read::ReadOptions {
            scope: engine_ppt::read::Scope {
                pages: Some("4".into()),
                ..Default::default()
            },
            ..Default::default()
        };
        let before = original.read(&options).unwrap();
        let after = hidden.read(&options).unwrap();
        assert_eq!(before.text, after.text);
        assert_eq!(
            serde_json::to_value(before.pages).unwrap(),
            serde_json::to_value(after.pages).unwrap()
        );
        let result = readback::run(&original, &hidden, &cancel).unwrap();
        assert!(!result.same_content);
        assert_eq!(result.sections[section].len(), 1, "{:?}", result.counts);
        assert_eq!(result.sections[section][0].prop, "show_master_shapes");
        assert!(result.sections.get("uncovered").is_none_or(Vec::is_empty));
        assert!(readback::same_content(&original, &mutate("1"), &cancel).unwrap());
        assert!(readback::same_content(&hidden, &mutate("false"), &cancel).unwrap());
        assert!(
            readback::fingerprint(&hidden, &cancel)
                .unwrap()
                .starts_with("ppt2:")
        );
    }
}
