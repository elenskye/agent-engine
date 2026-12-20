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
    let mut input = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut output = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let mut change = Some(change);
    for i in 0..input.len() {
        let mut entry = input.by_index(i).unwrap();
        let name = entry.name().unwrap().into_owned();
        if name == part {
            let mut xml = String::new();
            entry.read_to_string(&mut xml).unwrap();
            output
                .start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            output
                .write_all(change.take().unwrap()(xml).as_bytes())
                .unwrap();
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
                    "move-linked" | "group-move" | "row-height" => {
                        assert_eq!(r.counts["geometry"], 1)
                    }
                    _ => {}
                }
                let expected = match name.as_str() {
                    "text-both" | "cut-swap-rename" | "cut-paste" | "delete-shape" | "two-base"
                    | "front-page" => 2,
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
    let edited = edit("潮汐决定暴露时间", "先说潮汐决定暴露时间");
    let r = readback::run(&doc(bytes.clone()), &doc(edited), &c).unwrap();
    assert_eq!(r.counts["text"], 1, "{:?}", r.counts);
    assert_eq!(r.counts.values().sum::<usize>(), 1, "{:?}", r.counts);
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
