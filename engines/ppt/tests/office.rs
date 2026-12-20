#![cfg(feature = "samples")]

use engine_core::Cancel;
#[cfg(target_os = "macos")]
use engine_core::call::LocalHost;
#[cfg(target_os = "macos")]
use engine_ppt::tools;
use engine_ppt::{
    Document, Error, Format, Open,
    office::{self, Fake, Source},
    samples,
};
#[cfg(target_os = "macos")]
use serde_json::json;
#[cfg(target_os = "macos")]
use std::path::Path;
use std::{
    io::{Cursor, Read, Write},
    sync::atomic::Ordering,
};
use zip::{ZipArchive, ZipWriter, write::SimpleFileOptions};

fn rewrite(
    bytes: &[u8],
    edit: impl Fn(&str, Vec<u8>) -> Vec<u8>,
    extra: &[(&str, &[u8])],
) -> Vec<u8> {
    let mut zip = ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut out = ZipWriter::new(Cursor::new(Vec::new()));
    for i in 0..zip.len() {
        let mut file = zip.by_index(i).unwrap();
        let name = file.name().unwrap().to_string();
        let mut content = vec![];
        file.read_to_end(&mut content).unwrap();
        out.start_file(&name, SimpleFileOptions::default()).unwrap();
        out.write_all(&edit(&name, content)).unwrap();
    }
    for (name, bytes) in extra {
        out.start_file(*name, SimpleFileOptions::default()).unwrap();
        out.write_all(bytes).unwrap();
    }
    out.finish().unwrap().into_inner()
}
fn entry(bytes: &[u8], name: &str) -> String {
    let mut zip = ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut out = String::new();
    zip.by_name(name).unwrap().read_to_string(&mut out).unwrap();
    out
}
fn key(extra: &[(&str, &[u8])]) -> Vec<u8> {
    let mut out = ZipWriter::new(Cursor::new(Vec::new()));
    for (n, b) in
        std::iter::once(("Index/Document.iwa", b"x".as_slice())).chain(extra.iter().copied())
    {
        out.start_file(n, SimpleFileOptions::default()).unwrap();
        out.write_all(b).unwrap();
    }
    out.finish().unwrap().into_inner()
}

#[test]
fn safe_copy_removes_hidden_macros_and_remote_links() {
    let bytes = samples::report();
    let cancel = Cancel::new();
    assert!(
        Document::open(bytes.as_slice(), &Open::default())
            .unwrap()
            .deck()
            .pages
            .iter()
            .any(|p| p.hidden)
    );
    let copy = office::prepared(&bytes, &cancel).unwrap();
    assert!(
        Document::open(copy.as_slice(), &Open::default())
            .unwrap()
            .deck()
            .pages
            .iter()
            .all(|p| !p.hidden)
    );
    for main in [
        "application/vnd.ms-powerpoint.presentation.macroEnabled.main+xml",
        "application/vnd.openxmlformats-officedocument.presentationml.slideshow.main+xml",
        "application/vnd.openxmlformats-officedocument.presentationml.template.main+xml",
    ] {
        let changed = rewrite(
            &bytes,
            |name, b| {
                if name == "[Content_Types].xml" {
                    String::from_utf8(b).unwrap().replace("application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml", main)
                    .replace("</Types>", "<Override PartName=\"/ppt/vbaProject.bin\" ContentType=\"application/vnd.ms-office.vbaProject\"/></Types>").into_bytes()
                } else if name == "ppt/_rels/presentation.xml.rels" {
                    String::from_utf8(b).unwrap().replace("</Relationships>", "<Relationship Id=\"vba\" Type=\"http://schemas.microsoft.com/office/2006/relationships/vbaProject\" Target=\"vbaProject.bin\"/><Relationship Id=\"externalImage\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/image\" Target=\"https://example.test/a.png\" TargetMode=\"External\"/></Relationships>").into_bytes()
                } else if name.starts_with("ppt/slides/slide") && name.ends_with(".xml") {
                    let xml = String::from_utf8(b).unwrap();
                    if xml.contains("show=\"0\"") {
                        xml.into_bytes()
                    } else {
                        xml.replace("<p:sld ", "<p:sld show=\"0\" ").into_bytes()
                    }
                } else {
                    b
                }
            },
            &[("ppt/vbaProject.bin", b"macro")],
        );
        let copy = office::prepared(&changed, &cancel).unwrap();
        assert_eq!(
            Document::open(copy.as_slice(), &Open::default())
                .unwrap()
                .format(),
            Format::Pptx
        );
        assert!(
            Document::open(copy.as_slice(), &Open::default())
                .unwrap()
                .deck()
                .pages
                .iter()
                .all(|p| !p.hidden)
        );
        assert!(!entry(&copy, "[Content_Types].xml").contains("vbaProject"));
        let rel = entry(&copy, "ppt/_rels/presentation.xml.rels");
        assert!(!rel.contains("vbaProject"));
        assert!(rel.contains(engine_core::office::NOWHERE));
        assert!(
            ZipArchive::new(Cursor::new(copy))
                .unwrap()
                .by_name("ppt/vbaProject.bin")
                .is_err()
        );
    }
    for (name, content) in [
        ("bad.xml",b"<bad".as_slice()),
        ("_rels/bad.xml.rels",b"<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"><Relationship Id=\"rId1\" Type=\"image\" Target=\"missing.png\"/></Relationships>".as_slice()),
    ] {
        let bad = rewrite(&bytes,|_,b|b,&[(name,content)]);
        assert!(matches!(office::prepared(&bad,&cancel),Err(Error::Damaged(_))));
    }
}

#[test]
fn oversized_conversion_is_too_large() {
    let source = key(&[]);
    let fake = Fake {
        pptx: Some(vec![0; 4096]),
        ..Default::default()
    };
    let mut options = Open::default();
    options.limits.file = 2048;
    assert!(source.len() < 2048);
    assert!(matches!(
        office::open(Source::Bytes(&source), &options, &fake, &Cancel::new()),
        Err(Error::TooLarge)
    ));
}

#[test]
fn legacy_cache_fingerprint_and_locked() {
    let dir = std::env::temp_dir().join(format!("engine-ppt-test-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let fake = Fake {
        pptx: Some(samples::report()),
        cache: Some(dir.clone()),
        ..Default::default()
    };
    let cancel = Cancel::new();
    let options = Open::default();
    let source = key(&[]);
    let (doc, _) = office::open(Source::Bytes(&source), &options, &fake, &cancel).unwrap();
    assert_eq!(doc.format(), Format::Keynote);
    let (again, _) = office::open(Source::Bytes(&source), &options, &fake, &cancel).unwrap();
    assert_eq!(fake.calls.load(Ordering::SeqCst), 1);
    assert_eq!(doc.fingerprint_source(), again.fingerprint_source());
    let reading = doc
        .read(&engine_ppt::read::ReadOptions {
            max_chars: 500,
            ..Default::default()
        })
        .unwrap();
    let later = again
        .read(&engine_ppt::read::ReadOptions {
            max_chars: 500,
            after: reading.next,
            ..Default::default()
        })
        .unwrap();
    assert!(!later.text.is_empty());
    let changed = key(&[("extra", b"x")]);
    let (changed, _) = office::open(Source::Bytes(&changed), &options, &fake, &cancel).unwrap();
    assert_ne!(doc.fingerprint_source(), changed.fingerprint_source());
    assert_eq!(fake.calls.load(Ordering::SeqCst), 2);
    let pkg = dir.join("test.key");
    std::fs::create_dir_all(pkg.join("Index")).unwrap();
    std::fs::write(pkg.join("Index/Document.iwa"), b"x").unwrap();
    let (pkg_doc, _) = office::open(Source::Directory(&pkg), &options, &fake, &cancel).unwrap();
    assert_eq!(pkg_doc.format(), Format::Keynote);
    for ext in [".iwph", ".iwpv2"] {
        let locked = key(&[(ext, b"x")]);
        assert!(matches!(
            office::open(Source::Bytes(&locked), &options, &fake, &cancel),
            Err(Error::Locked)
        ));
    }
    std::fs::write(pkg.join(".iwph"), b"x").unwrap();
    assert!(matches!(
        office::open(Source::Directory(&pkg), &options, &fake, &cancel),
        Err(Error::Locked)
    ));
    let missing = Fake::default();
    assert!(matches!(
        office::open(Source::Bytes(&source), &options, &missing, &cancel),
        Err(Error::NoOffice(_))
    ));
    cancel.cancel();
    assert!(matches!(
        office::open(Source::Bytes(&source), &options, &fake, &cancel),
        Err(Error::Cancelled)
    ));
    std::fs::remove_dir_all(dir).unwrap();
}

#[test]
fn encrypted_ppt_is_rejected_before_export() {
    // CFB header, FAT, directory, mini FAT, root mini stream.
    let mut bytes = vec![0u8; 5 * 512];
    bytes[..8].copy_from_slice(&[0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1]);
    bytes[30..32].copy_from_slice(&9u16.to_le_bytes());
    let put = |b: &mut [u8], at: usize, n: u32| b[at..at + 4].copy_from_slice(&n.to_le_bytes());
    for (at, n) in [
        (44, 1),
        (48, 1),
        (60, 2),
        (64, 1),
        (68, 0xffff_fffe),
        (72, 0),
        (76, 0),
    ] {
        put(&mut bytes, at, n);
    }
    bytes[80..512].fill(0xff);
    bytes[512..1024].fill(0xff);
    for (i, n) in [0xffff_fffd, 0xffff_fffe, 0xffff_fffe, 0xffff_fffe]
        .into_iter()
        .enumerate()
    {
        put(&mut bytes, 512 + i * 4, n);
    }
    for (i, (name, ty, start, len)) in [
        ("Root Entry", 5, 3, 64),
        ("PowerPoint Document", 2, 0, 0),
        ("Current User", 2, 0, 16),
    ]
    .into_iter()
    .enumerate()
    {
        let entry = &mut bytes[1024 + i * 128..1024 + (i + 1) * 128];
        let utf16: Vec<_> = name
            .encode_utf16()
            .chain([0])
            .flat_map(u16::to_le_bytes)
            .collect();
        entry[..utf16.len()].copy_from_slice(&utf16);
        entry[64..66].copy_from_slice(&(utf16.len() as u16).to_le_bytes());
        entry[66] = ty;
        put(entry, 116, start);
        put(entry, 120, len);
    }
    bytes[1536..2048].fill(0xff);
    put(&mut bytes, 1536, 0xffff_fffe);
    let fake = Fake {
        pptx: Some(samples::report()),
        ..Default::default()
    };
    let cancel = Cancel::new();
    put(&mut bytes, 2048 + 12, 0xF3D1C4DF);
    assert!(matches!(
        office::open(Source::Bytes(&bytes), &Open::default(), &fake, &cancel),
        Err(Error::Locked)
    ));
    assert_eq!(fake.calls.load(Ordering::SeqCst), 0);
    put(&mut bytes, 2048 + 12, 0xE391C05F);
    let (doc, _) = office::open(Source::Bytes(&bytes), &Open::default(), &fake, &cancel).unwrap();
    assert_eq!(doc.format(), Format::Ppt);
    assert_eq!(fake.calls.load(Ordering::SeqCst), 1);
}

#[cfg(target_os = "macos")]
#[test]
fn pages_limits_overview_and_hidden() {
    assert!(office::use_for_tools(Box::new(Fake {
        pptx: Some(samples::report()),
        ..Default::default()
    })));
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR"));
    let path = dir.join("pages-report.pptx");
    std::fs::write(&path, samples::report()).unwrap();
    let host = LocalHost { yes: false };
    let cancel = Cancel::new();
    let ctx = host.ctx(&cancel);
    let call = |args| tools::call("ppt_pages", &args, &ctx);
    let out =
        call(json!({"file":path,"show":["images","overview","check"],"limit":2,"max_side":512}))
            .unwrap();
    assert_eq!(out.attachments.len(), 3);
    assert_eq!(out.data["next_pages"], "3-");
    assert_eq!(out.data["images"][2]["pages"].as_array().unwrap().len(), 12);
    assert!(
        out.data["images"][2]["hidden"]
            .as_array()
            .unwrap()
            .iter()
            .any(|v| v == 9)
    );
    assert_eq!(
        out.data["images"][2]["width"]
            .as_u64()
            .unwrap()
            .max(out.data["images"][2]["height"].as_u64().unwrap()),
        512
    );
    let check = call(json!({"file":path,"show":["check"]})).unwrap();
    assert_eq!(check.data["via"], "none");
    assert!(check.attachments.is_empty());
    assert_eq!(check.data["checks"], out.data["checks"]);
    assert_eq!(
        call(json!({"file":path,"show":[]})).unwrap_err().kind,
        "bad_args"
    );
    assert_eq!(
        call(json!({"file":path,"pages":"99"})).unwrap_err().kind,
        "bad_page"
    );
    let long = dir.join("pages-long.pptx");
    let plan = serde_json::from_value(json!({"name":"long","pages":vec![json!({"layout":"仅标题","fill":[{"slot":"标题","text":"总览"}]}); 65]})).unwrap();
    let made = engine_ppt::edit::create(
        engine_ppt::template::builtin(),
        &plan,
        &|_| Err("无图片".into()),
        Default::default(),
        &cancel,
    )
    .unwrap();
    std::fs::write(&long, made.bytes).unwrap();
    let out = call(json!({"file":long,"show":["overview"],"max_side":256})).unwrap();
    assert_eq!(out.attachments.len(), 5);
    assert_eq!(out.data["next_overview"], "61-");
    let continued =
        call(json!({"file":long,"show":["overview"],"pages":"61-","max_side":256})).unwrap();
    assert!(out.attachments.iter().all(|a| {
        continued
            .attachments
            .iter()
            .all(|b| a.filename != b.filename)
    }));

    let path = dir.join("bundle.key");
    std::fs::create_dir_all(path.join("Index")).unwrap();
    std::fs::write(path.join("Index/Document.iwa"), b"x").unwrap();
    let read = tools::call("ppt_read", &json!({"file":path,"pages":"3"}), &ctx).unwrap();
    assert_eq!(read.data["via"], "keynote");
    let find = tools::call("ppt_find", &json!({"file":path,"query":"沉积物缺氧"}), &ctx).unwrap();
    assert_eq!(find.data["via"], "keynote");
    assert!(find.text.contains("只读"));
    let out = call(json!({"file":path,"show":["images","check"],"limit":1})).unwrap();
    assert_eq!(out.data["via"], "keynote");
    assert!(out.text.contains("体检按 Keynote 转出的 .pptx"));
    let template = tools::call("ppt_template_info", &json!({"file":path}), &ctx).unwrap_err();
    assert_eq!(template.kind, "unsupported");
}

#[cfg(target_os = "macos")]
#[test]
#[ignore = "真机 PowerPoint / Keynote，串行运行"]
fn real_office_files() {
    use engine_core::{office::App, process};
    let state = |app: App| {
        let docs = if app == App::PowerPoint {
            "presentations"
        } else {
            "documents"
        };
        let id = app.bundle_id();
        let script = format!(
            "if application id \"{id}\" is running then\n tell application id \"{id}\" to return count of {docs}\nelse\nreturn \"off\"\nend if"
        );
        let mut cmd = std::process::Command::new("/usr/bin/osascript");
        cmd.arg("-e").arg(script);
        let r = process::run(
            &mut cmd,
            &process::Run {
                limit: Some(std::time::Duration::from_secs(15)),
                ..Default::default()
            },
        )
        .unwrap();
        assert!(r.status.success());
        r.stdout
    };
    let before = [state(App::PowerPoint), state(App::Keynote)];
    let mut paths = vec![];
    let root = Path::new("../../local");
    for (dir, ext) in [
        ("ppt/samples/poi", "ppt"),
        ("ppt/samples/key", "key"),
        ("ppt/masters", "pptx"),
    ] {
        let Ok(files) = std::fs::read_dir(root.join(dir)) else {
            eprintln!("跳过：{dir} 不在");
            continue;
        };
        paths.extend(
            files
                .flatten()
                .map(|f| f.path())
                .filter(|p| p.extension().is_some_and(|e| e == ext)),
        );
    }
    paths.extend([root.join("tmp/p6/pkg.key"), root.join("tmp/p6/skipped.key")]);
    let hidden = Path::new(env!("CARGO_TARGET_TMPDIR")).join("hidden.pptx");
    std::fs::write(&hidden, samples::report()).unwrap();
    paths.push(hidden);
    paths.sort();
    let cancel = Cancel::new();
    let host = LocalHost { yes: false };
    let mut errors = vec![];
    for path in paths {
        let name = path.file_name().unwrap().to_string_lossy();
        if !path.exists() || name == "WithLinks.ppt" {
            eprintln!("跳过 {name}（缺样本或已知修复框）");
            continue;
        }
        let out = tools::call(
            "ppt_pages",
            &json!({"file":path,"show":["images","check","overview"],"limit":1,"max_side":512}),
            &host.ctx(&cancel),
        );
        match out {
            Err(e) if name.contains("Password_Protected") && e.kind == "locked" => {
                eprintln!("{name}：locked")
            }
            Ok(out) if !name.contains("Password_Protected") => {
                eprintln!("{name}：{}", out.data["pages_total"]);
                if name == "skipped.key" {
                    assert_eq!(out.data["pages_total"], 4);
                    assert!(
                        out.data["images"][1]["hidden"]
                            .as_array()
                            .unwrap()
                            .contains(&json!(3))
                    );
                }
            }
            other => errors.push(format!("{name}：{other:?}")),
        }
    }
    assert_eq!([state(App::PowerPoint), state(App::Keynote)], before);
    assert!(errors.is_empty(), "{errors:#?}");
}

#[cfg(target_os = "macos")]
#[test]
#[ignore = "真机 PowerPoint，串行运行；约半分钟"]
fn real_cancel_leaves_nothing_behind() {
    use engine_ppt::office::{Borrow, Local};
    use std::time::{Duration, Instant};
    let plan = serde_json::from_value(json!({"name":"long","pages":vec![json!({"layout":"仅标题","fill":[{"slot":"标题","text":"取消"}]}); 200]})).unwrap();
    let bytes = engine_ppt::edit::create(
        engine_ppt::template::builtin(),
        &plan,
        &|_| Err("无图片".into()),
        Default::default(),
        &Cancel::new(),
    )
    .unwrap()
    .bytes;
    for wait in [0, 400, 1500, 3000] {
        let cancel = Cancel::new();
        let stop = cancel.clone();
        let timer = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(wait));
            stop.cancel();
        });
        let start = Instant::now();
        let out = Local.export(
            engine_core::office::App::PowerPoint,
            Source::Bytes(&bytes),
            "pptx",
            "pdf",
            &cancel,
        );
        timer.join().unwrap();
        eprintln!(
            "{wait} 毫秒取消：{} 秒后交回 {:?}",
            start.elapsed().as_secs_f32(),
            out.as_ref().map(Vec::len)
        );
        assert!(matches!(out, Err(Error::Cancelled)) || out.is_ok());
    }
    // 取消以后还能接着用
    let again = Local.export(
        engine_core::office::App::PowerPoint,
        Source::Bytes(&samples::report()),
        "pptx",
        "pdf",
        &Cancel::new(),
    );
    assert!(again.unwrap().starts_with(b"%PDF"));
}
