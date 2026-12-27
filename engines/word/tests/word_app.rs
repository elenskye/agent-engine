//! 「Word 认不认」（本机、默认不跑）：生成的文件放进一个固定的文件夹，借本机装的 Word
//! 逐个打开、导出成 PDF、不存就关。Word 要「修复」的文件会弹对话框，导不出来，算不过。
//!
//!   cargo test --features samples --test word_app -- --ignored --nocapture
//!
//! 文件夹默认仓库根的 `local/word/word-check/`（`ENGINE_WORD_CHECK_DIR` 可另指）。Word 有沙盒：每个新路径第一次打开都弹
//! 「Grant File Access」，只能站主一份一份点。所以文件名固定（`SLOTS`，已经授权过的五个路径），要核对更多的文件时
//! 轮流放进这五个路径（`word_opens_the_converted_files`），导出的 PDF 另存一份到 `local/tmp/word/word-check/`。

#![cfg(all(feature = "samples", target_os = "macos"))]

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use engine_word::Document;
use engine_word::create::{self, Options};
use engine_word::edit::{self, Edit, In};
use engine_word::read::{HeaderKind, Parts, ReadOptions, View};
use engine_word::samples;

mod common;
mod convert;
mod format_cases;
mod math_cases;

/// 站主在 Word 里授权过的文件名（同一个路径以后不用再点）
const SLOTS: [&str; 5] = [
    "created-plain",
    "created-look",
    "created-template",
    "created-template-polish",
    "polish",
];

fn dir() -> PathBuf {
    std::env::var_os("ENGINE_WORD_CHECK_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            Path::new(env!("CARGO_MANIFEST_DIR")).join("../../local/word/word-check")
        })
}

/// 借 Word 打开、导出 PDF、关掉；`limit` 秒内没做完算不过
fn through_word(docx: &Path, pdf: &Path, limit: u64) -> Result<(), String> {
    through_word_with(docx, pdf, limit, "")
}

/// 同上，打开以后先跑 `extra`（如更新目录）
fn through_word_with(docx: &Path, pdf: &Path, limit: u64, extra: &str) -> Result<(), String> {
    let _ = std::fs::remove_file(pdf);
    // 有额外的步骤（更新目录）时先关掉提示：文件开着「打开时更新域」，Word 打开时会问，挡住脚本
    let (quiet, loud) = if extra.is_empty() {
        ("", "")
    } else {
        (
            "  set display alerts to alerts none\n",
            "  set display alerts to alerts all\n",
        )
    };
    let script = format!(
        r#"set out to (POSIX file "{}") as text
with timeout of 600 seconds
tell application "Microsoft Word"
{quiet}  open file name "{}"
{extra}
  save as active document file name out file format format PDF
  close active document saving no
{loud}end tell
end timeout"#,
        pdf.display(),
        docx.display()
    );
    let mut child = Command::new("/usr/bin/osascript")
        .arg("-e")
        .arg(&script)
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| e.to_string())?;
    // 出错、超时以后关掉还开着的文档：下一份文件可能用同一个路径，Word 会因为同名文档开着而卡住
    let close_all = || {
        let _ = Command::new("/usr/bin/osascript")
            .arg("-e")
            .arg(
                r#"tell application "Microsoft Word"
  set display alerts to alerts none
  repeat while (count of documents) > 0
    close document 1 saving no
  end repeat
  set display alerts to alerts all
end tell"#,
            )
            .output();
    };
    let start = Instant::now();
    loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            if !status.success() {
                let mut err = String::new();
                if let Some(mut e) = child.stderr.take() {
                    use std::io::Read;
                    let _ = e.read_to_string(&mut err);
                }
                close_all();
                return Err(format!("osascript 退出 {status}：{}", err.trim()));
            }
            break;
        }
        if start.elapsed() > Duration::from_secs(limit) {
            let _ = child.kill();
            close_all();
            return Err(format!(
                "Word {limit} 秒内没做完：看 Word 是不是在等「Grant File Access」，或者弹了要修复的对话框"
            ));
        }
        std::thread::sleep(Duration::from_millis(200));
    }
    match std::fs::metadata(pdf) {
        Ok(m) if m.len() > 1000 => Ok(()),
        _ => Err("没导出 PDF".into()),
    }
}

#[test]
#[ignore = "要本机装的 Word；第一次要站主在 Word 里授权这个文件夹"]
fn word_opens_what_we_make() {
    let dir = dir();
    std::fs::create_dir_all(&dir).unwrap();
    let doc = samples::neutral_doc();
    let media = samples::neutral_media();
    let make = |look: Option<engine_word::neutral::Look>, template: Option<Vec<u8>>| {
        let mut d = doc.clone();
        if let Some(l) = look {
            d.look = l;
        }
        create::docx(
            &d,
            &Options {
                media: media.clone(),
                template,
                ..Options::default()
            },
        )
        .unwrap()
        .bytes
    };
    let files: Vec<(&str, Vec<u8>)> = vec![
        ("created-plain", make(None, None)),
        ("created-look", make(Some(samples::neutral_look()), None)),
        (
            "created-template",
            make(None, Some(samples::build().write().unwrap())),
        ),
        (
            "created-template-polish",
            make(None, Some(samples::build_polish().write().unwrap())),
        ),
        ("polish", samples::build_polish().write().unwrap()),
    ];
    let mut failed = 0;
    for (name, bytes) in &files {
        let docx = dir.join(format!("{name}.docx"));
        let pdf = dir.join(format!("{name}.pdf"));
        std::fs::write(&docx, bytes).unwrap();
        match through_word(&docx, &pdf, 90) {
            Ok(()) => println!("✓ {name}：{}", pdf.display()),
            Err(e) => {
                failed += 1;
                println!("✗ {name}：{e}");
            }
        }
    }
    println!("共 {} 份，不过 {failed} 份", files.len());
    assert_eq!(failed, 0);
}

/// 一批文件轮流放进授权过的路径，借 Word 打开、导出 PDF；PDF 另存到 `keep` 下，名字用文件自己的
fn through_slots(files: &[(String, Vec<u8>)], keep: &Path) -> usize {
    through_slots_with(files, keep, "")
}

fn through_slots_with(files: &[(String, Vec<u8>)], keep: &Path, extra: &str) -> usize {
    let dir = dir();
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::create_dir_all(keep).unwrap();
    let mut failed = 0;
    for (k, (name, bytes)) in files.iter().enumerate() {
        let slot = SLOTS[k % SLOTS.len()];
        let docx = dir.join(format!("{slot}.docx"));
        let pdf = dir.join(format!("{slot}.pdf"));
        std::fs::write(&docx, bytes).unwrap();
        match through_word_with(&docx, &pdf, 300, extra) {
            Ok(()) => {
                let kept = keep.join(format!("{name}.pdf"));
                std::fs::copy(&pdf, &kept).unwrap();
                println!("✓ {name}：{}", kept.display());
            }
            Err(e) => {
                failed += 1;
                println!("✗ {name}：{e}");
            }
        }
    }
    println!("共 {} 份，不过 {failed} 份", files.len());
    failed
}

#[test]
#[ignore = "要本机装的 Word；用已经授权过的五个路径"]
fn word_opens_the_converted_files() {
    // 三处旧生成的输入换成中性文档、由引擎写出的 12 份
    let files: Vec<(String, Vec<u8>)> = convert::pairs()
        .into_iter()
        .map(|p| (p.name, p.new.bytes))
        .collect();
    let keep = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../local/tmp/word/word-check");
    assert_eq!(through_slots(&files, &keep), 0);
}

/// 改过的文件：润色样本（引文前后、脚注、尾注、页眉、加段、删段、改成标题）；有 `ENGINE_WORD_REAL` 时再加两份
/// 真实论文副本，每份随便挑二十段在中间加两个字
fn edited_files() -> Vec<(String, Vec<u8>)> {
    let polish = samples::build_polish().write().unwrap();
    let doc = Document::open(&polish).unwrap();
    let edits = vec![
        Edit::body(
            2,
            "政治效能感",
            "政治效能感是公民参与政治的重要前提（Campbell 等，1954）。后来的研究进一步区分了内在效能感与外在效能感（Niemi 等，1991）。",
        ),
        Edit::body(
            3,
            "国内研究",
            "国内已有研究（张三，2020）大多以问卷为主，**缺少追踪数据**。",
        ),
        Edit::body(7, "本文", "## 本文的研究问题有三个。\n\n这一段是新加的。"),
        Edit::body(23, "（本章完）", ""),
        Edit {
            place: In::Footnote,
            note: Some(1),
            ..Edit::body(2, "这一", "这一脚注的第二段，含英文。")
        },
        Edit {
            place: In::Header,
            section: Some(1),
            kind: Some(HeaderKind::Even),
            ..Edit::body(1, "示例", "示例大学硕士论文")
        },
    ];
    let out = edit::apply(&doc, &edits).unwrap();
    assert!(out.rejected.is_empty(), "{:?}", out.rejected);
    let mut files = vec![("edited-polish".to_string(), out.bytes)];
    // 文本框里的字（连兼容副本）和锚着它的段：直接改、写成修订
    let doc = Document::open(&samples::build_places(false).write().unwrap()).unwrap();
    let edits = [
        Edit::body(8, "带文本框", "带着文本框的段。"),
        Edit::body(9, "框里", "框里**改过**的第一段"),
        Edit::body(10, "丙", "丙丙"),
        Edit::body(18, "另一个框", "另外一个框"),
    ];
    for (name, track) in [
        ("edited-boxes", None),
        ("edited-boxes-tracked", Some(edit::Track::now("Agent"))),
    ] {
        let out = edit::apply_with(&doc, &edits, &edit::Options { track }).unwrap();
        assert!(out.rejected.is_empty(), "{:?}", out.rejected);
        files.push((name.to_string(), out.bytes));
    }
    if let Some(dir) = std::env::var_os("ENGINE_WORD_REAL") {
        let dir = PathBuf::from(dir);
        for name in [
            "real-thesis/src/毕业论文_终稿.docx",
            "real-thesis/out/毕业论文_终稿-pith-apa.docx",
        ] {
            let Ok(bytes) = std::fs::read(dir.join(name)) else {
                continue;
            };
            let doc = Document::open(&bytes).unwrap();
            let r = doc
                .read(&ReadOptions {
                    parts: Parts::ALL,
                    view: View::Marked,
                    ..ReadOptions::ALL
                })
                .unwrap();
            let edits: Vec<Edit> = r
                .paras
                .iter()
                .filter(|p| p.fixed.is_none() && !p.copy && p.text.chars().count() > 20)
                .step_by(7)
                .take(20)
                .map(|p| {
                    let cs: Vec<char> = p.text.chars().collect();
                    let k = cs.len() / 2;
                    let new: String = cs[..k]
                        .iter()
                        .chain(['改', '过'].iter())
                        .chain(&cs[k..])
                        .collect();
                    Edit::for_para(p, new)
                })
                .collect();
            let out = edit::apply(&doc, &edits).unwrap();
            println!(
                "{name}：改了 {} 段，没改 {} 处",
                out.changed.len(),
                out.rejected.len()
            );
            let stem = Path::new(name)
                .file_stem()
                .unwrap()
                .to_string_lossy()
                .to_string();
            files.push((format!("edited-{stem}"), out.bytes));
        }
        // 引文旁加了字的那份（`tests/edit_citations.rs` 的 `zotero_check_copy` 写的）
        let z = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../local/word/zotero-check/毕业论文_终稿-引文旁加了（改）.docx");
        if let Ok(bytes) = std::fs::read(&z) {
            files.push(("edited-zotero-check".into(), bytes));
        }
    }
    files
}

#[test]
#[ignore = "要本机装的 Word；用已经授权过的五个路径"]
fn word_opens_edited_files() {
    let files = edited_files();
    let keep = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../local/tmp/word/word-check");
    assert_eq!(through_slots(&files, &keep), 0);
}

/// 「读」读出来的正文（模型看到的写法）拼成 Markdown：段与段之间空一行，表格写成 GFM 表格（第一行作表头，
/// 一格里几段用 `<br>` 连），兼容副本、脚注页眉不要
fn markdown_of(r: &engine_word::Reading) -> String {
    use engine_word::read::Container;
    let mut md = String::new();
    let mut table: Option<(usize, Vec<Vec<String>>)> = None;
    let flush = |md: &mut String, t: &mut Option<(usize, Vec<Vec<String>>)>| {
        if let Some((_, rows)) = t.take() {
            let cols = rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
            for (i, row) in rows.iter().enumerate() {
                let cells: Vec<String> = (0..cols)
                    .map(|c| row.get(c).cloned().unwrap_or_default())
                    .collect();
                md.push_str(&format!("| {} |\n", cells.join(" | ")));
                if i == 0 {
                    md.push_str(&format!("|{}\n", " --- |".repeat(cols)));
                }
            }
            md.push('\n');
        }
    };
    for p in r.paras.iter().filter(|p| !p.copy) {
        match p.container {
            Container::Table { table: t, row, col } => {
                if table.as_ref().is_some_and(|(id, _)| *id != t) {
                    flush(&mut md, &mut table);
                }
                let rows = &mut table.get_or_insert_with(|| (t, Vec::new())).1;
                while rows.len() <= row {
                    rows.push(Vec::new());
                }
                while rows[row].len() <= col {
                    rows[row].push(String::new());
                }
                let cell = &mut rows[row][col];
                let text = p.text.replace('|', "\\|").replace('\n', "<br>");
                if !text.trim().is_empty() {
                    if !cell.is_empty() {
                        cell.push_str("<br>");
                    }
                    cell.push_str(text.trim());
                }
            }
            Container::Body => {
                flush(&mut md, &mut table);
                if !p.text.trim().is_empty() {
                    md.push_str(&p.text);
                    md.push_str("\n\n");
                }
            }
            _ => {}
        }
    }
    flush(&mut md, &mut table);
    md
}

/// 真实副本：几份论文和学校规范读出来的正文（Markdown）交给 `word_create` 生成新的 .docx，
/// 引擎读回来标题一个不少、表格个数一样，Word 打得开、导得出 PDF
///
///   ENGINE_WORD_REAL=local cargo test --features samples --test word_app word_creates_from_real -- --ignored --nocapture
#[test]
#[ignore = "要本机装的 Word 和真实副本：ENGINE_WORD_REAL=<目录>；用已经授权过的五个路径"]
fn word_creates_from_real_files() {
    use engine_core::Cancel;
    use engine_core::call::AttachmentContent;
    use engine_core::call::LocalHost;
    use engine_word::read::Container;

    let dir = PathBuf::from(std::env::var_os("ENGINE_WORD_REAL").expect("设 ENGINE_WORD_REAL"));
    let picks = [
        "real-thesis/src/毕业论文_终稿.docx",
        "real-thesis/src/毕业论文_完整稿_1.0.docx",
        "real-thesis/req/Requirement_1.docx",
        "real-thesis/req/Requirement_2.docx",
    ];
    let heads = |r: &engine_word::Reading| -> Vec<String> {
        r.paras
            .iter()
            .filter(|p| !p.copy && p.container == Container::Body && p.text.starts_with('#'))
            .map(|p| p.plain.trim().to_string())
            .collect()
    };
    let tables = |r: &engine_word::Reading| -> usize {
        let mut ids: Vec<usize> = r
            .paras
            .iter()
            .filter_map(|p| match p.container {
                Container::Table { table, .. } => Some(table),
                _ => None,
            })
            .collect();
        ids.dedup();
        ids.len()
    };
    let read = |bytes: &[u8]| {
        Document::open(bytes)
            .unwrap()
            .read(&ReadOptions {
                parts: Parts::ALL,
                view: View::Marked,
                ..ReadOptions::ALL
            })
            .unwrap()
    };
    let mut files = Vec::new();
    for rel in picks {
        let src = read(&std::fs::read(dir.join(rel)).unwrap());
        let md = markdown_of(&src);
        let stem = Path::new(rel)
            .file_stem()
            .unwrap()
            .to_string_lossy()
            .to_string();
        let host = LocalHost { yes: false };
        let cancel = Cancel::new();
        let out = engine_word::tools::call(
            "word_create",
            &serde_json::json!({ "markdown": md, "name": stem }),
            &host.ctx(&cancel),
        )
        .unwrap_or_else(|e| panic!("{rel}：{e:?}"));
        let bytes = match &out.attachments[0].content {
            AttachmentContent::Bytes(b) => b.clone(),
            _ => panic!("附件应是字节"),
        };
        let made = read(&bytes);
        assert_eq!(heads(&made), heads(&src), "{rel}：标题");
        assert_eq!(tables(&made), tables(&src), "{rel}：表格个数");
        println!(
            "{rel}：Markdown {} 字，标题 {} 个、表格 {} 个，新文件 {} 段",
            md.chars().count(),
            heads(&src).len(),
            tables(&src),
            made.paras.len()
        );
        files.push((format!("created-from-{stem}"), bytes));
    }
    let keep = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../local/tmp/word/word-check");
    assert_eq!(through_slots(&files, &keep), 0);
}

/// 排好的文件：样本里带结构类要求的三份；有 `ENGINE_WORD_REAL` 时再加真实论文按十个用例排好的，
/// Word 打得开、导得出 PDF（PDF 在 `local/tmp/word/word-check/`）
///
///   ENGINE_WORD_REAL=local cargo test --features samples --test word_app word_opens_formatted -- --ignored --nocapture
#[test]
#[ignore = "要本机装的 Word；用已经授权过的五个路径"]
fn word_opens_formatted_files() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let doc = |name: &str| {
        match name {
            "sample" => samples::build(),
            "real-like" => samples::build_real_like(),
            "thesis-like" => samples::build_thesis_like(),
            _ => panic!("没有样本 {name}"),
        }
        .write()
        .unwrap()
    };
    let mut files: Vec<(String, Vec<u8>)> =
        format_cases::outputs(&root.join("tests/fixtures/baseline/v0.4/cases.json"), &doc)
            .into_iter()
            .filter(|(n, _)| n.contains("structure"))
            .collect();
    if let Some(real) = std::env::var_os("ENGINE_WORD_REAL").map(PathBuf::from) {
        files.extend(format_cases::outputs(
            &real.join("real-thesis/format-cases.json"),
            &|d: &str| panic!("真实副本的用例不该用样本 {d}"),
        ));
    }
    let keep = root.join("../../local/tmp/word/word-check");
    assert_eq!(through_slots(&files, &keep), 0);
}

/// `word_style` 改好的文件：样本按 `format_cases::style_runs` 改三份；`tests/real.rs` 的
/// `real_tools` 跑过的话再加 `local/tmp/word/word-style/` 里真实论文改好的六份。Word 打得开、导得出 PDF
/// （PDF 在 `local/tmp/word/word-check/style/`）
///
///   cargo test --features samples --test word_app word_opens_styled -- --ignored --nocapture
#[test]
#[ignore = "要本机装的 Word；用已经授权过的五个路径"]
fn word_opens_styled_files() {
    use engine_word::style::{self, PageSet, StyleSet};
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let thesis = Document::open(&samples::build_thesis_like().write().unwrap()).unwrap();
    let mut files: Vec<(String, Vec<u8>)> = format_cases::style_runs()
        .into_iter()
        .map(|(name, args)| {
            let styles: Vec<StyleSet> =
                serde_json::from_value(args["styles"].clone()).unwrap_or_default();
            let page: Option<PageSet> = serde_json::from_value(args["page"].clone()).ok();
            let out = style::apply(&thesis, &styles, page.as_ref()).unwrap();
            (format!("thesis-like-{name}"), out.bytes)
        })
        .collect();
    let real = root.join("../../local/tmp/word/word-style");
    if let Ok(list) = std::fs::read_dir(&real) {
        let mut paths: Vec<PathBuf> = list
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "docx"))
            .collect();
        paths.sort();
        for p in paths {
            let name = p.file_stem().unwrap().to_string_lossy().to_string();
            files.push((name, std::fs::read(&p).unwrap()));
        }
    }
    let keep = root.join("../../local/tmp/word/word-check/style");
    assert_eq!(through_slots(&files, &keep), 0);
}

/// 排版新补的几样：合成样本三份（新生成目录 + 编号公式、更新已有目录、四线表 + 表注 + 分隔线），
/// 加 `tests/real.rs` 的 `real_extras` 存在 `local/tmp/word/extras/` 的真实论文、公开样本。
/// Word 打开（不弹「更新域」：`display alerts` 关掉）、更新每个目录、导出 PDF 到
/// `local/tmp/word/word-check/extras/`；目录的字、页码和标题对不对用 `local/word/checks/toc_pages.py` 看 PDF。
///
///   cargo test --features samples --test word_app word_updates_tocs -- --ignored --nocapture
#[test]
#[ignore = "要本机装的 Word；用已经授权过的五个路径"]
fn word_updates_tocs() {
    use engine_word::plan::Plan;
    use engine_word::spec::Spec;
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    let run = |doc: engine_word::package::Package, spec: &str, plan: &str| {
        let d = Document::open(&doc.write().unwrap()).unwrap();
        let out = engine_word::format::run(
            &d,
            &Spec::from_json(spec).unwrap(),
            &Plan::from_json(plan).unwrap(),
        )
        .unwrap();
        assert!(out.problems.is_empty(), "{:?}", out.problems);
        out.bytes.unwrap()
    };
    let o = engine_word::outline::read(&samples::build_extras()).unwrap();
    let at = |t: &str| o.paragraphs.iter().find(|p| p.text == t).unwrap().index;
    let mut files: Vec<(String, Vec<u8>)> = vec![
        (
            "sample-extras".into(),
            run(
                samples::build_extras(),
                r#"{ "name": "x", "headings": [ { "level": 1, "page_break_before": true } ], "structure": { "toc": {}, "equation_numbers": true } }"#,
                &format!(
                    r#"{{ "layout": {{ "toc_at": {{ "paragraph": {}, "text": "1 引言" }} }} }}"#,
                    at("1 引言")
                ),
            ),
        ),
        (
            "sample-toc-update".into(),
            run(
                samples::build(),
                r#"{ "name": "x", "structure": { "toc": {} } }"#,
                "{}",
            ),
        ),
        (
            "sample-four-line".into(),
            run(
                samples::build_extras(),
                r#"{ "name": "x", "table_note": { "size_pt": 9, "align": "left", "first_line_indent_chars": 0 }, "structure": { "three_line_tables": true, "four_line_tables": true, "footnote_separator": { "length_ratio": 0.25, "width_pt": 0.75 } } }"#,
                "{}",
            ),
        ),
    ];
    if let Ok(list) = std::fs::read_dir(root.join("../../local/tmp/word/extras")) {
        let mut paths: Vec<PathBuf> = list
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "docx"))
            .collect();
        paths.sort();
        for p in paths {
            let name = p.file_stem().unwrap().to_string_lossy().to_string();
            files.push((name, std::fs::read(&p).unwrap()));
        }
    }
    let update = r#"  repeat with i from 1 to (count of tables of contents of active document)
    update (table of contents i of active document)
  end repeat"#;
    let keep = root.join("../../local/tmp/word/word-check/extras");
    assert_eq!(through_slots_with(&files, &keep, update), 0);
}

/// 写进去的公式：`word_math_edit` 改过的、`word_create` 从 Markdown 生成的、
/// LaTeX 用例表里每一条都写成独立公式的一份。
fn formula_files() -> Vec<(String, Vec<u8>)> {
    use engine_word::math::edit::{self as medit, MathOp};
    use engine_word::neutral::{self, Block, Doc, Inline};

    let open = |pkg: &engine_word::package::Package| Document::open(&pkg.write().unwrap()).unwrap();
    let start = |doc: &Document, para: usize| -> String {
        let r = doc.read(&ReadOptions::ALL).unwrap();
        r.paras[para - 1].plain.trim().chars().take(6).collect()
    };
    let mut files = Vec::new();

    // 1. 往带编号公式的样本里再加一条（auto）、改一个编号
    let doc = open(&samples::build_extras());
    let list = engine_word::math::list(&doc).unwrap();
    let first = &list[0];
    let out = medit::apply(
        &doc,
        &[
            MathOp::display(
                13,
                &start(&doc, 13),
                r"\sum_{i=1}^{n} i=\frac{n(n+1)}{2}",
                Some("auto"),
            ),
            MathOp::renumber(first.index, &first.latex, "（1.0）"),
        ],
    )
    .unwrap();
    assert!(out.rejected.is_empty(), "{:#?}", out.rejected);
    files.push(("math-numbered".into(), out.bytes));

    // 2. 公式样本：段后加独立公式、段里加行内公式、换一个、删一个
    let doc = open(&samples::build_math());
    let list = engine_word::math::list(&doc).unwrap();
    let (swap, cut) = (&list[7], &list[0]);
    let out = medit::apply(
        &doc,
        &[
            MathOp::display(
                3,
                &start(&doc, 3),
                r"f(x)=\frac{1}{\sigma\sqrt{2\pi}}e^{-\frac{(x-\mu)^{2}}{2\sigma^{2}}}",
                None,
            ),
            MathOp::inline(9, &start(&doc, 9), r"\alpha+\beta", None),
            MathOp::replace(swap.index, &swap.latex, r"\frac{c}{d+1}"),
            MathOp::delete(cut.index, &cut.latex),
        ],
    )
    .unwrap();
    assert!(out.rejected.is_empty(), "{:#?}", out.rejected);
    files.push(("math-edited".into(), out.bytes));

    // 3. Markdown 生成：行内、独立、带 \tag，标题、列表、表格里的；不带模板和带模板各一份
    let md = "# 公式 $E=mc^2$ 的标题\n\n\
        正态分布的密度是 $f(x)=\\frac{1}{\\sigma\\sqrt{2\\pi}}e^{-\\frac{(x-\\mu)^2}{2\\sigma^2}}$，价格是 $5 到 $10。\n\n\
        **粗体里的 $a+b$** 和 $\\sin x$、$\\cos\\frac{\\pi}{2}$。\n\n\
        $$\\int_0^1 x^2\\,dx=\\frac{1}{3} \\tag{3.1}$$\n\n\
        $$A=\\begin{pmatrix} a & b \\\\ c & d \\end{pmatrix}$$\n\n\
        - 第一项 $\\alpha_i$\n- 第二项 $\\sqrt[3]{x}$\n\n\
        | 名字 | 式子 |\n| --- | --- |\n| 和 | $\\sum_{i=1}^n i$ |\n| 极限 | $\\lim_{x\\to 0}\\frac{\\sin x}{x}$ |\n";
    let (neutral_doc, notes) = neutral::from_markdown_noted(md, &[]);
    assert!(notes.is_empty(), "{notes:?}");
    let made = create::docx(&neutral_doc, &Options::default()).unwrap();
    assert!(made.formulas >= 8, "{}", made.formulas);
    files.push(("math-created".into(), made.bytes));
    let made = create::docx(
        &neutral_doc,
        &Options {
            template: Some(samples::build_polish().write().unwrap()),
            ..Options::default()
        },
    )
    .unwrap();
    files.push(("math-created-template".into(), made.bytes));

    // 4. 用例表里的每一条：一段名字，一个独立公式（每三条带一个编号）
    let mut blocks = Vec::new();
    for (k, (name, latex, _)) in math_cases::CASES.iter().enumerate() {
        blocks.push(Block::Para {
            inlines: vec![Inline::text(format!("{}　{name}", k + 1))],
            align: None,
            bookmark: None,
        });
        blocks.push(Block::Math {
            latex: (*latex).into(),
            // 自己带编号的（`\tag`、行末读成编号的）不再另给
            number: (k % 3 == 0 && engine_word::math::compile_numbered(latex, "（1）").is_ok())
                .then(|| format!("（{}）", k / 3 + 1)),
        });
    }
    let all = Doc {
        title: "LaTeX 用例".into(),
        blocks,
        ..Doc::default()
    };
    let made = create::docx(&all, &Options::default()).unwrap();
    assert_eq!(made.formulas, math_cases::CASES.len());
    files.push(("math-cases".into(), made.bytes));
    files
}

/// 经 core 的槽位（`engine_core::office`，不用授权）交给 Word 打开、导出 PDF。一次一份，Word 停在对话框上就报出来。
fn through_office_slot(bytes: &[u8]) -> Result<Vec<u8>, String> {
    use engine_core::{Cancel, office};
    const SCRIPT: &str = r#"on run argv
set docName to item 1 of argv
set outPath to item 2 of argv
with timeout of 240 seconds
tell application "Microsoft Word"
  repeat 200 times
    if (exists document docName) then exit repeat
    delay 0.2
  end repeat
  if not (exists document docName) then return "missing"
  save as document docName file name outPath file format format PDF
  return "ok"
end tell
end timeout
end run"#;
    let cancel = Cancel::new();
    let mut slot = office::Slot::take(office::App::Word, &cancel).map_err(|e| e.to_string())?;
    let path = slot.put("docx", bytes).map_err(|e| e.to_string())?;
    slot.open(&path).map_err(|e| e.to_string())?;
    let name = office::Slot::name(&path);
    let pdf = slot.reserve("pdf");
    // 另存成 PDF 以后文档的名字可能变成 PDF 的：出错时也按它关
    slot.renamed(&pdf);
    let said = slot
        .script(
            SCRIPT,
            &[name.as_str(), &pdf.to_string_lossy()],
            Duration::from_secs(300),
        )
        .map_err(|e| e.to_string())?;
    if said != "ok" {
        return Err(format!("Word 里没有这份文档（{said}）"));
    }
    match slot.read(&pdf) {
        Ok(b) if b.len() > 1000 => Ok(b),
        _ => Err("没导出 PDF".into()),
    }
}

/// 手动看：导出的 PDF 在 `local/tmp/word/word-check/math/`，公式是公式（不是一串字、不是空框），编号靠右。
///   cargo test --features samples --test word_app word_opens_written_formulas -- --ignored --nocapture
#[test]
#[ignore = "要本机装的 Word；走 core 的槽位，不用授权"]
fn word_opens_written_formulas() {
    let keep = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../local/tmp/word/word-check/math");
    std::fs::create_dir_all(&keep).unwrap();
    let files = formula_files();
    let mut failed = 0;
    for (name, bytes) in &files {
        std::fs::write(keep.join(format!("{name}.docx")), bytes).unwrap();
        match through_office_slot(bytes) {
            Ok(pdf) => {
                let kept = keep.join(format!("{name}.pdf"));
                std::fs::write(&kept, pdf).unwrap();
                println!("✓ {name}：{}", kept.display());
            }
            Err(e) => {
                failed += 1;
                println!("✗ {name}：{e}");
            }
        }
    }
    println!("共 {} 份，不过 {failed} 份", files.len());
    assert_eq!(failed, 0);
}

/// 不开 Word：上面那几份文件引擎自己造得出来、读得回去（平时的检查里跑）。
#[test]
fn the_formula_files_for_word_build() {
    let files = formula_files();
    assert_eq!(files.len(), 5);
    for (name, bytes) in &files {
        let doc = Document::open(bytes).unwrap();
        let list = engine_word::math::list(&doc).unwrap();
        assert!(!list.is_empty(), "{name}");
        // 引擎写的公式读回都没有读不准的（样本里原有的嵌入对象不算）
        assert!(
            list.iter().filter(|f| f.unsure.is_empty()).count() >= list.len() - 1,
            "{name}"
        );
    }
}

/// 改过批注的三份文件（新式线程样本上加两条、回复、标解决、删；老式样本上回复和标解决；
/// word_create 生成的、本来没有批注部件的文档上加批注再回复）
fn commented_files() -> Vec<(String, Vec<u8>)> {
    use engine_word::comments::{self, CommentOp, Stamp};
    let stamp = Stamp {
        author: "验收".into(),
        date: "2026-12-08T03:04:05Z".into(),
    };
    let open = |pkg: &engine_word::package::Package| Document::open(&pkg.write().unwrap()).unwrap();
    let mut files = Vec::new();

    let doc = open(&samples::build_comments());
    let out = comments::apply(
        &doc,
        &[
            CommentOp::add(5, "第二段", Some("结束"), "这里要改。"),
            CommentOp::add(2, "这项", None, "整段的意见。\n第二段意见。"),
            CommentOp::reply(1, "改好了。"),
            CommentOp::resolve(1, true),
            CommentOp::delete(5),
        ],
        &stamp,
    )
    .unwrap();
    assert!(out.rejected.is_empty(), "{:#?}", out.rejected);
    files.push(("comments-thread".to_string(), out.bytes));

    let doc = open(&samples::build_comments_legacy());
    let out = comments::apply(
        &doc,
        &[CommentOp::reply(1, "已改。"), CommentOp::resolve(1, true)],
        &stamp,
    )
    .unwrap();
    assert!(out.rejected.is_empty(), "{:#?}", out.rejected);
    files.push(("comments-legacy".to_string(), out.bytes));

    let md = engine_word::neutral::from_markdown("# 标题\n\n第一段的字。\n\n第二段的字。", &[]);
    let created = create::docx(&md, &Options::default()).unwrap();
    let doc = Document::open(&created.bytes).unwrap();
    let out = comments::apply(
        &doc,
        &[CommentOp::add(2, "第一段", Some("第一段"), "新的批注。")],
        &stamp,
    )
    .unwrap();
    let doc = Document::open(&out.bytes).unwrap();
    let out = comments::apply(&doc, &[CommentOp::reply(1, "回复。")], &stamp).unwrap();
    assert!(out.rejected.is_empty(), "{:#?}", out.rejected);
    files.push(("comments-created".to_string(), out.bytes));
    files
}

/// 手动看：导出的 PDF 在 `local/tmp/word/word-check/comments/`，批注在页边，回复跟在原批注下面，已解决的变灰。
///   cargo test --features samples --test word_app word_opens_commented_files -- --ignored --nocapture
#[test]
#[ignore = "要本机装的 Word；走 core 的槽位，不用授权"]
fn word_opens_commented_files() {
    let keep =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../local/tmp/word/word-check/comments");
    std::fs::create_dir_all(&keep).unwrap();
    let files = commented_files();
    let mut failed = 0;
    for (name, bytes) in &files {
        std::fs::write(keep.join(format!("{name}.docx")), bytes).unwrap();
        match through_office_slot(bytes) {
            Ok(pdf) => {
                let kept = keep.join(format!("{name}.pdf"));
                std::fs::write(&kept, pdf).unwrap();
                println!("✓ {name}：{}", kept.display());
            }
            Err(e) => {
                failed += 1;
                println!("✗ {name}：{e}");
            }
        }
    }
    println!("共 {} 份，不过 {failed} 份", files.len());
    assert_eq!(failed, 0);
}

/// 不开 Word：上面那几份文件造得出来、读得回去（平时的检查里跑）。
#[test]
fn the_commented_files_for_word_build() {
    let files = commented_files();
    assert_eq!(files.len(), 3);
    let want = [8, 2, 2];
    for ((name, bytes), n) in files.iter().zip(want) {
        let doc = Document::open(bytes).unwrap();
        let read = doc.read(&ReadOptions::ALL).unwrap();
        let firsts = read.comments.iter().filter(|c| c.para == 1).count();
        assert_eq!(firsts, n, "{name}");
        assert!(read.comments.iter().any(|c| c.reply_to.is_some()), "{name}");
    }
}

/// 修订样本的四份：原件、全部接受、全部拒绝、只接受一半
fn revision_files() -> Vec<(&'static str, Vec<u8>)> {
    use engine_word::revise::{self, Action, ReviseOps};
    let original = samples::build_revisions().write().unwrap();
    let doc = Document::open(&original).unwrap();
    let run = |ops: ReviseOps| revise::apply(&doc, &ops).unwrap().bytes;
    let all = |a: Action| ReviseOps {
        all: Some(a),
        ..Default::default()
    };
    vec![
        ("revisions-original", original.clone()),
        ("revisions-accepted", run(all(Action::Accept))),
        ("revisions-rejected", run(all(Action::Reject))),
        (
            "revisions-half",
            run(ReviseOps {
                accept: vec![1, 3, 6, 8, 10, 12, 14],
                reject: vec![2, 4, 9, 11, 13, 15, 17],
                ..Default::default()
            }),
        ),
    ]
}

/// 借本机 Word 打开修订样本和接受、拒绝以后的几份，导出 PDF（站主手动跑）
#[test]
#[ignore]
fn word_opens_revised_files() {
    let keep =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../local/tmp/word/word-check/revisions");
    std::fs::create_dir_all(&keep).unwrap();
    let files = revision_files();
    let mut failed = 0;
    for (name, bytes) in &files {
        std::fs::write(keep.join(format!("{name}.docx")), bytes).unwrap();
        match through_office_slot(bytes) {
            Ok(pdf) => {
                let kept = keep.join(format!("{name}.pdf"));
                std::fs::write(&kept, pdf).unwrap();
                println!("✓ {name}：{}", kept.display());
            }
            Err(e) => {
                failed += 1;
                println!("✗ {name}：{e}");
            }
        }
    }
    println!("共 {} 份，不过 {failed} 份", files.len());
    assert_eq!(failed, 0);
}

/// `word_update` 数的页数和 `word_pages` 导出的一样：隐藏文字印不出来，Word 窗口正开着「显示隐藏文字」时也不能数进去
///   cargo test --features samples --test word_app word_counts_printed_pages -- --ignored --nocapture
#[test]
#[ignore = "要本机装的 Word；走 core 的槽位，不用授权"]
fn word_counts_printed_pages() {
    use engine_word::pages::{Export, Local, prepared};
    use engine_word::update::{self, LocalWord};
    // 段落标记也隐藏，整段才不占行
    let hidden = r#"<w:p><w:pPr><w:rPr><w:vanish/></w:rPr></w:pPr><w:r><w:rPr><w:vanish/></w:rPr><w:t>印不出来的一段</w:t></w:r></w:p>"#.repeat(120);
    let body = samples::compare_para("", &samples::compare_run("看得见的一段")) + &hidden;
    let bytes = samples::compare_doc(&body, &[]).write().unwrap();
    let cancel = engine_core::Cancel::new();
    let out = update::run(&bytes, &update::Options::default(), &LocalWord, &cancel).unwrap();
    let (ext, copy) = prepared(&bytes).unwrap();
    let pdf = Local.pdf(ext, &copy, &cancel).unwrap();
    let printed = engine_pdf::Document::from_bytes(&pdf).unwrap().page_count();
    println!("word_update {} 页，导出 {printed} 页", out.pages);
    assert_eq!((out.pages, printed as usize), (1, 1));
}

/// 不开 Word：上面那四份造得出来、读得回去
#[test]
fn the_revision_files_for_word_build() {
    let files = revision_files();
    assert_eq!(files.len(), 4);
    let left: Vec<usize> = files
        .iter()
        .map(|(_, b)| {
            let doc = Document::open(b).unwrap();
            doc.read(&ReadOptions {
                from: 1,
                limit: usize::MAX,
                max_chars: usize::MAX,
                parts: Parts::ALL,
                view: View::Plain,
            })
            .unwrap()
            .counts
            .revisions
        })
        .collect();
    assert_eq!(left, [17, 0, 0, 2]);
}

/// 清过的几份：脏样本默认清、全部拒绝、修订不动，修订样本默认清（名字，字节，Word 该数到几条修订）
fn cleaned_files() -> Vec<(&'static str, Vec<u8>, usize)> {
    use engine_word::clean::{self, Options, Revisions};
    let dirty = Document::open(&samples::build_dirty().write().unwrap()).unwrap();
    let revised = Document::open(&samples::build_revisions().write().unwrap()).unwrap();
    let with = |doc: &Document, revisions: Revisions| {
        clean::run(
            doc,
            &Options {
                revisions,
                ..Options::default()
            },
        )
        .unwrap()
        .bytes
    };
    vec![
        ("dirty-accept", with(&dirty, Revisions::Accept), 0),
        ("dirty-reject", with(&dirty, Revisions::Reject), 0),
        ("dirty-keep", with(&dirty, Revisions::Keep), 2),
        ("revisions-accept", with(&revised, Revisions::Accept), 0),
    ]
}

/// 借本机 Word 打开清过的样本（站主手动跑）：不弹修复，Word 数到的批注是 0、修订是该剩的条数
///
///   cargo test -p engine-word --features samples --test word_app word_opens_cleaned_files -- --ignored --nocapture
#[test]
#[ignore]
fn word_opens_cleaned_files() {
    use engine_core::{Cancel, office};
    const SCRIPT: &str = r#"on run argv
set docName to item 1 of argv
with timeout of 240 seconds
tell application "Microsoft Word"
  repeat 200 times
    if (exists document docName) then exit repeat
    delay 0.2
  end repeat
  if not (exists document docName) then return "missing"
  set d to document docName
  return ((count of Word comments of d) as text) & "|" & ((count of revisions of d) as text)
end tell
end timeout
end run"#;
    let files = cleaned_files();
    let mut failed = 0;
    for (name, bytes, revisions) in &files {
        let said = (|| -> Result<String, String> {
            let cancel = Cancel::new();
            let mut slot =
                office::Slot::take(office::App::Word, &cancel).map_err(|e| e.to_string())?;
            let path = slot.put("docx", bytes).map_err(|e| e.to_string())?;
            slot.open(&path).map_err(|e| e.to_string())?;
            let doc = office::Slot::name(&path);
            slot.script(SCRIPT, &[doc.as_str()], Duration::from_secs(300))
                .map_err(|e| e.to_string())
        })();
        match said {
            Ok(s) if s.trim() == format!("0|{revisions}") => println!("✓ {name}：{}", s.trim()),
            Ok(s) => {
                failed += 1;
                println!(
                    "✗ {name}：Word 数到「批注|修订」= {}，该是 0|{revisions}",
                    s.trim()
                );
            }
            Err(e) => {
                failed += 1;
                println!("✗ {name}：{e}");
            }
        }
    }
    println!("共 {} 份，不过 {failed} 份", files.len());
    assert_eq!(failed, 0);
}

/// 不开 Word：上面那几份造得出来、读得回去
#[test]
fn the_cleaned_files_for_word_build() {
    let files = cleaned_files();
    assert_eq!(files.len(), 4);
    for (name, bytes, revisions) in &files {
        let r = Document::open(bytes)
            .unwrap()
            .read(&ReadOptions {
                from: 1,
                limit: usize::MAX,
                max_chars: usize::MAX,
                parts: Parts::ALL,
                view: View::Plain,
            })
            .unwrap();
        assert_eq!(
            (r.comments.len(), r.counts.revisions),
            (0, *revisions),
            "{name}"
        );
    }
}

/// 名字、旧稿、新稿、对比出的文件
type Compared = (&'static str, Vec<u8>, Vec<u8>, Vec<u8>);

/// 对比的两对：对比样本；润色样本改字、删段、加段
fn compared_files() -> Vec<Compared> {
    use engine_word::compare::{self, Options};
    let opts = Options {
        author: "验收".into(),
        date: "2026-12-08T03:04:05Z".into(),
        track_formats: false,
    };
    let polish = samples::build_polish().write().unwrap();
    let edited = edit::apply(
        &Document::open(&polish).unwrap(),
        &[
            Edit::body(2, "政治效能感", "政治效能感是公民参与政治的前提。"),
            Edit::body(4, "详见", ""),
            Edit::body(7, "本文", "本文的研究问题有三个。\n\n这一段是新加的。"),
        ],
    )
    .unwrap();
    assert_eq!(edited.changed.len(), 3, "{:#?}", edited.rejected);
    let pairs = [
        (
            "compare-sample",
            samples::build_compare_old().write().unwrap(),
            samples::build_compare_new().write().unwrap(),
        ),
        ("compare-polish", polish, edited.bytes),
    ];
    pairs
        .into_iter()
        .map(|(name, old, new)| {
            let out = compare::run(
                &Document::open(&old).unwrap(),
                &Document::open(&new).unwrap(),
                &opts,
            )
            .unwrap();
            (name, old, new, out.bytes)
        })
        .collect()
}

/// Word 打开一份：几条修订；`act` 是 accept / reject 时全部接受 / 拒绝以后还剩几条、正文的字。不存就关
fn word_sees(bytes: &[u8], act: &str) -> Result<(usize, usize, String), String> {
    use engine_core::{Cancel, office};
    const SCRIPT: &str = r#"on run argv
set docName to item 1 of argv
set act to item 2 of argv
with timeout of 240 seconds
tell application "Microsoft Word"
  repeat 200 times
    if (exists document docName) then exit repeat
    delay 0.2
  end repeat
  if not (exists document docName) then return "missing"
  set d to document docName
  set nr to count of revisions of d
  if act is "accept" then accept all revisions d
  if act is "reject" then reject all revisions d
  set nl to count of revisions of d
  return (nr as text) & "|" & (nl as text) & "|" & (content of text object of d)
end tell
end timeout
end run"#;
    let cancel = Cancel::new();
    let mut slot = office::Slot::take(office::App::Word, &cancel).map_err(|e| e.to_string())?;
    let path = slot.put("docx", bytes).map_err(|e| e.to_string())?;
    slot.open(&path).map_err(|e| e.to_string())?;
    let name = office::Slot::name(&path);
    let said = slot
        .script(SCRIPT, &[name.as_str(), act], Duration::from_secs(300))
        .map_err(|e| e.to_string())?;
    let mut it = said.splitn(3, '|');
    let mut num = || {
        it.next()
            .and_then(|x| x.trim().parse::<usize>().ok())
            .ok_or_else(|| {
                format!(
                    "Word 的回答看不懂：{}",
                    said.chars().take(80).collect::<String>()
                )
            })
    };
    let (revisions, left) = (num()?, num()?);
    // 段落用 `\r` 分、格子末尾带 `\u{7}`：只留字
    let text = it
        .next()
        .unwrap_or("")
        .split(['\r', '\n'])
        .map(|l| l.replace('\u{7}', "").trim().to_string())
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("\n");
    Ok((revisions, left, text))
}

/// 借本机 Word：对比出的文件打得开、有修订；Word 自己全部接受的字 = 它读新稿的字，全部拒绝 = 它读旧稿的字
/// （对比样本的脚注不同只列出，不在正文里，不影响）。站主手动跑：
///   cargo test --features samples --test word_app word_opens_compared_files -- --ignored --nocapture --test-threads 1
#[test]
#[ignore = "要本机装的 Word；走 core 的槽位，不用授权"]
fn word_opens_compared_files() {
    let keep =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../local/tmp/word/word-check/compare");
    std::fs::create_dir_all(&keep).unwrap();
    let mut bad = Vec::new();
    for (name, old, new, out) in compared_files() {
        std::fs::write(keep.join(format!("{name}.docx")), &out).unwrap();
        let run = || -> Result<String, String> {
            let (_, _, want_new) = word_sees(&new, "none")?;
            let (_, _, want_old) = word_sees(&old, "none")?;
            let (n, left, accepted) = word_sees(&out, "accept")?;
            let (_, _, rejected) = word_sees(&out, "reject")?;
            if n == 0 || left != 0 {
                return Err(format!("Word 数到 {n} 条修订、接受以后剩 {left} 条"));
            }
            if accepted != want_new {
                return Err(format!(
                    "全部接受的字和新稿不一样：\n{accepted}\n----\n{want_new}"
                ));
            }
            if rejected != want_old {
                return Err(format!(
                    "全部拒绝的字和旧稿不一样：\n{rejected}\n----\n{want_old}"
                ));
            }
            Ok(format!("Word 数到 {n} 条修订"))
        };
        match run() {
            Ok(s) => println!("✓ {name}：{s}"),
            Err(e) => {
                println!("✗ {name}：{e}");
                bad.push(name);
            }
        }
    }
    assert!(bad.is_empty(), "{bad:?}");
}

/// 改过图片的几份：图片样本原样、换了三张（嵌入、浮动、页眉的）、插了两张（一张带图题、
/// 一张在格子里）、删了三张（整段、留空段、文本框里的）
fn image_files() -> Vec<(&'static str, Vec<u8>)> {
    use engine_word::images::{self, ImageOp, OpKind};
    let original = samples::build_image_doc().write().unwrap();
    let doc = Document::open(&original).unwrap();
    let media = samples::sample_images()
        .into_iter()
        .map(|(n, b)| (n.to_string(), b))
        .collect();
    let op = |op, index: Option<usize>, para: Option<usize>, src: Option<&str>| ImageOp {
        op: Some(op),
        index,
        para,
        starts_with: para.map(|_| String::new()),
        src: src.map(str::to_string),
        ..ImageOp::default()
    };
    let run = |ops: Vec<ImageOp>| {
        let a = images::apply(&doc, &ops, &media).unwrap();
        assert!(a.rejected.is_empty(), "{:?}", a.rejected);
        a.bytes
    };
    let mut captioned = op(OpKind::Insert, None, Some(15), Some("tall-300dpi.png"));
    captioned.caption = Some("插的图".into());
    vec![
        ("images-original", original.clone()),
        (
            "images-replaced",
            run(vec![
                op(OpKind::Replace, Some(1), None, Some("wide.png")),
                op(OpKind::Replace, Some(2), None, Some("photo.jpg")),
                op(OpKind::Replace, Some(8), None, Some("anim.gif")),
            ]),
        ),
        (
            "images-inserted",
            run(vec![
                captioned,
                op(OpKind::Insert, None, Some(6), Some("wide.png")),
            ]),
        ),
        (
            "images-deleted",
            run(vec![
                op(OpKind::Delete, Some(1), None, None),
                op(OpKind::Delete, Some(4), None, None),
                op(OpKind::Delete, Some(7), None, None),
            ]),
        ),
    ]
}

/// 借本机 Word 打开改过图片的几份、导出 PDF（站主手动跑）：不弹修复，导得出来
///
///   cargo test -p engine-word --features samples --test word_app word_opens_edited_images -- --ignored --nocapture
#[test]
#[ignore]
fn word_opens_edited_images() {
    let keep = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../local/tmp/word/word-check/images");
    std::fs::create_dir_all(&keep).unwrap();
    let files = image_files();
    let mut failed = 0;
    for (name, bytes) in &files {
        std::fs::write(keep.join(format!("{name}.docx")), bytes).unwrap();
        match through_office_slot(bytes) {
            Ok(pdf) => {
                let kept = keep.join(format!("{name}.pdf"));
                std::fs::write(&kept, pdf).unwrap();
                println!("✓ {name}：{}", kept.display());
            }
            Err(e) => {
                failed += 1;
                println!("✗ {name}：{e}");
            }
        }
    }
    println!("共 {} 份，不过 {failed} 份", files.len());
    assert_eq!(failed, 0);
}

/// 不开 Word：上面那几份造得出来
#[test]
fn the_image_files_for_word_build() {
    let counts: Vec<usize> = image_files()
        .iter()
        .map(|(_, b)| {
            engine_word::images::list(&Document::open(b).unwrap())
                .unwrap()
                .images
                .len()
        })
        .collect();
    assert_eq!(counts, [8, 8, 10, 5]);
}

/// 不开 Word：上面那两对造得出来，对比出的文件有修订
#[test]
fn the_compared_files_for_word_build() {
    let files = compared_files();
    assert_eq!(files.len(), 2);
    for (name, _, _, out) in &files {
        let read = Document::open(out)
            .unwrap()
            .read(&ReadOptions::ALL)
            .unwrap();
        assert!(read.counts.revisions > 0, "{name}");
    }
}

/// 改过表格的几份（名字，字节）：表格样本上每种改动各一份、带 SEQ 表题的新表，
/// 再加 `real_tables` 存在 `local/tmp/word/tables/` 的（有就带上）
fn table_files() -> Vec<(String, Vec<u8>)> {
    use engine_word::table_edit::{self, TableOp};
    let doc = Document::open(&samples::build_tables().write().unwrap()).unwrap();
    let run = |doc: &Document, v: serde_json::Value| {
        let ops: Vec<TableOp> = serde_json::from_value(v).unwrap();
        let out = table_edit::apply(doc, &ops, &engine_core::Cancel::new()).unwrap();
        assert!(out.rejected.is_empty(), "{:?}", out.rejected);
        out.bytes
    };
    let mut files = vec![
        (
            "tables-rows".to_string(),
            run(
                &doc,
                serde_json::json!([
                    {"op": "insert_rows", "table": 2, "after_row": 2, "rows": [["丙", "三"]]},
                    {"op": "insert_rows", "table": 1, "after_row": 3, "rows": [["三", "四"]]},
                    {"op": "delete_rows", "table": 3, "which": [2]}
                ]),
            ),
        ),
        (
            "tables-columns".to_string(),
            run(
                &doc,
                serde_json::json!([
                    {"op": "insert_columns", "table": 2, "after_col": 1, "texts": ["中", "间"]},
                    {"op": "delete_columns", "table": 6, "which": [2]},
                    {"op": "set_cells", "table": 5, "cells": [{"row": 1, "col": 1, "text": "里面\n两段"}]}
                ]),
            ),
        ),
        (
            "tables-create-delete".to_string(),
            run(
                &doc,
                serde_json::json!([
                    {"op": "delete", "table": 2, "was": "表 2"},
                    {"op": "create", "para": 34, "starts_with": "表格说明", "head": ["名称", "数量"], "rows": [["苹果", "3"]], "caption": "水果"},
                    {"op": "create", "para": 1, "starts_with": "以下是", "rows": [["a", "b"]], "look": "grid"}
                ]),
            ),
        ),
    ];
    // 没有表题的文档：新表题是 SEQ 域
    let mut plain = samples::build_tables();
    let xml = plain.get_str("word/document.xml").unwrap();
    let (head, rest) = xml.split_once("<w:body>").unwrap();
    let sect = &rest[rest.find("<w:sectPr").unwrap()..rest.find("</w:body>").unwrap()];
    plain.set(
        "word/document.xml",
        format!(
            "{head}<w:body><w:p><w:r><w:t>第一段。</w:t></w:r></w:p><w:p><w:r><w:t>第二段。</w:t></w:r></w:p>{sect}</w:body></w:document>"
        )
        .into_bytes(),
    );
    let plain = Document::open(&plain.write().unwrap()).unwrap();
    files.push((
        "tables-seq-caption".to_string(),
        run(
            &plain,
            serde_json::json!([{"op": "create", "para": 1, "starts_with": "第一段", "head": ["甲", "乙"], "rows": [["1", "2"]], "caption": "新表"}]),
        ),
    ));
    let real = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../local/tmp/word/tables");
    if let Ok(dir) = std::fs::read_dir(&real) {
        let mut list: Vec<PathBuf> = dir.flatten().map(|e| e.path()).collect();
        list.sort();
        for p in list
            .into_iter()
            .filter(|p| p.extension().is_some_and(|x| x == "docx"))
        {
            let name = format!("real-{}", p.file_stem().unwrap().to_string_lossy());
            files.push((name, std::fs::read(&p).unwrap()));
        }
    }
    files
}

/// 每张不套在格子里的表格几行（Word 的 `tables of document` 只数这些）
fn table_rows(bytes: &[u8]) -> Vec<usize> {
    let r = Document::open(bytes)
        .unwrap()
        .read(&ReadOptions::ALL)
        .unwrap();
    r.tables
        .iter()
        .filter(|t| !t.nested)
        .map(|t| t.rows)
        .collect()
}

/// 借本机 Word 打开改过表格的文件（站主手动跑）：不弹修复，Word 数到的表格数、每张几行和引擎读的一样
///
///   cargo test -p engine-word --features samples --test word_app word_opens_edited_tables -- --ignored --nocapture
#[test]
#[ignore = "要本机装的 Word；走 core 的槽位，不用授权"]
fn word_opens_edited_tables() {
    use engine_core::{Cancel, office};
    const SCRIPT: &str = r#"on run argv
set docName to item 1 of argv
with timeout of 240 seconds
tell application "Microsoft Word"
  repeat 200 times
    if (exists document docName) then exit repeat
    delay 0.2
  end repeat
  if not (exists document docName) then return "missing"
  set d to document docName
  set out to ""
  repeat with i from 1 to (count of tables of d)
    set out to out & ((count of rows of table i of d) as text) & ","
  end repeat
  return out
end tell
end timeout
end run"#;
    let files = table_files();
    let mut failed = 0;
    for (name, bytes) in &files {
        let want: String = table_rows(bytes).iter().map(|n| format!("{n},")).collect();
        let said = (|| -> Result<String, String> {
            let cancel = Cancel::new();
            let mut slot =
                office::Slot::take(office::App::Word, &cancel).map_err(|e| e.to_string())?;
            let path = slot.put("docx", bytes).map_err(|e| e.to_string())?;
            slot.open(&path).map_err(|e| e.to_string())?;
            let doc = office::Slot::name(&path);
            slot.script(SCRIPT, &[doc.as_str()], Duration::from_secs(300))
                .map_err(|e| e.to_string())
        })();
        match said {
            Ok(s) if s.trim() == want => println!("✓ {name}：每张表的行数 {want}"),
            Ok(s) => {
                failed += 1;
                println!("✗ {name}：Word 数到每张表的行数 {}，该是 {want}", s.trim());
            }
            Err(e) => {
                failed += 1;
                println!("✗ {name}：{e}");
            }
        }
    }
    println!("共 {} 份，不过 {failed} 份", files.len());
    assert_eq!(failed, 0);
}

/// 域重算要 Word 认的几份：样本重算好的、样本中间插了带表题的表以后的
fn field_files() -> Vec<(&'static str, Vec<u8>)> {
    use engine_word::fields;
    let doc = Document::open(&samples::build_fields().write().unwrap()).unwrap();
    let once = fields::refresh(&doc).unwrap();
    let refreshed = Document::open(&once.bytes).unwrap();
    let ops: Vec<engine_word::table_edit::TableOp> = serde_json::from_value(serde_json::json!([
        {"op": "create", "para": 4, "starts_with": "图 1-1", "rows": [["甲", "乙"]], "caption": "插进来的"}
    ]))
    .unwrap();
    let table = engine_word::table_edit::apply(&refreshed, &ops, &engine_word::Cancel::new())
        .unwrap()
        .bytes;
    vec![("fields-refreshed", once.bytes), ("fields-table", table)]
}

/// 引擎重算的 SEQ、STYLEREF、REF、NOTEREF 结果和 Word 自己更新的一样：Word 打开，记下每个域的结果，
/// 逐个更新，再记一遍，这几种的前后要一字不差（页码、目录这类不比）。
///
///   cargo test -p engine-word --features samples --test word_app word_agrees_with_refreshed_fields -- --ignored --nocapture
#[test]
#[ignore = "要本机装的 Word；走 core 的槽位，不用授权"]
fn word_agrees_with_refreshed_fields() {
    use engine_core::{Cancel, office};
    const SCRIPT: &str = r#"on run argv
set docName to item 1 of argv
with timeout of 240 seconds
tell application "Microsoft Word"
  repeat 200 times
    if (exists document docName) then exit repeat
    delay 0.2
  end repeat
  if not (exists document docName) then return "missing"
  set d to document docName
  set out to ""
  set n to count of fields of d
  repeat with i from 1 to n
    set f to field i of d
    set oldText to content of result range of f
    update field f
    set newText to content of result range of f
    set out to out & (field type of f as text) & tab & oldText & tab & newText & linefeed
  end repeat
  return out
end tell
end timeout
end run"#;
    let compared = ["sequence", "ref", "note ref", "style ref"];
    let files = field_files();
    let mut failed = 0;
    for (name, bytes) in &files {
        let said = (|| -> Result<String, String> {
            let cancel = Cancel::new();
            let mut slot =
                office::Slot::take(office::App::Word, &cancel).map_err(|e| e.to_string())?;
            let path = slot.put("docx", bytes).map_err(|e| e.to_string())?;
            slot.open(&path).map_err(|e| e.to_string())?;
            let doc = office::Slot::name(&path);
            slot.script(SCRIPT, &[doc.as_str()], Duration::from_secs(300))
                .map_err(|e| e.to_string())
        })();
        match said {
            Ok(s) => {
                let mut n = 0;
                for line in s.lines() {
                    let cols: Vec<&str> = line.split('\t').collect();
                    let [kind, before, after] = cols[..] else {
                        continue;
                    };
                    if !compared.iter().any(|k| kind.contains(k)) {
                        continue;
                    }
                    n += 1;
                    // 书签不在时的错误字照 Word 界面的语言写，引擎不知道：两边都是错误字就算对（`docs/decisions.md`「脚注和域」）
                    let error = |s: &str| s.starts_with("错误!") || s.starts_with("Error!");
                    if error(before) && error(after) {
                        continue;
                    }
                    if before != after {
                        failed += 1;
                        println!("✗ {name}：{kind} 引擎写的「{before}」，Word 更新成「{after}」");
                    }
                }
                println!("{name}：比了 {n} 个域");
            }
            Err(e) => {
                failed += 1;
                println!("✗ {name}：{e}");
            }
        }
    }
    assert_eq!(failed, 0);
}

/// 不开 Word：上面那几份造得出来
#[test]
fn the_field_files_for_word_build() {
    for (name, bytes) in field_files() {
        assert!(!bytes.is_empty(), "{name}");
        Document::open(&bytes).unwrap();
    }
}

/// 不开 Word：上面那几份造得出来、读得回去
#[test]
fn the_table_files_for_word_build() {
    let files = table_files();
    assert!(files.len() >= 4);
    for (name, bytes) in files.iter().take(4) {
        assert!(!table_rows(bytes).is_empty(), "{name}");
    }
}

/// 加、改、删过脚注尾注的几份（名字，字节）：脚注样本上加（拆 run、格子里、尾注）一份、改和删一份，
/// 没有脚注部件的样本上新建两种部件，带圈编号的样本上加一条；再加 `real_notes` 存在 `local/tmp/word/notes/` 的（有就带上）
fn note_files() -> Vec<(String, Vec<u8>)> {
    use engine_word::notes::{self, NoteOp};
    let run = |doc: &Document, v: serde_json::Value| {
        let ops: Vec<NoteOp> = serde_json::from_value(v).unwrap();
        let out = notes::apply(doc, &ops, &engine_core::Cancel::new()).unwrap();
        assert!(out.rejected.is_empty(), "{:?}", out.rejected);
        out.bytes
    };
    let open = |b: Vec<u8>| Document::open(&b).unwrap();
    let full = open(samples::build_notes().write().unwrap());
    let none = open(samples::build_notes_none().write().unwrap());
    let circled = open(samples::build_notes_circled().write().unwrap());
    let mut files = vec![
        (
            "notes-added".to_string(),
            run(
                &full,
                serde_json::json!([
                    {"op": "add", "para": 2, "starts_with": "第一段", "after": "加粗", "text": "拆开的 run"},
                    {"op": "add", "para": 7, "starts_with": "格子一", "text": "格子里的\n两段"},
                    {"op": "add", "in": "endnote", "para": 15, "starts_with": "结尾", "text": "新尾注"}
                ]),
            ),
        ),
        (
            "notes-edited-deleted".to_string(),
            run(
                &full,
                serde_json::json!([
                    {"op": "edit", "note": 3, "text": "改过的脚注"},
                    {"op": "delete", "note": 1},
                    {"op": "delete", "note": 2},
                    {"op": "delete", "in": "endnote", "note": 1}
                ]),
            ),
        ),
        (
            "notes-new-parts".to_string(),
            run(
                &none,
                serde_json::json!([
                    {"op": "add", "para": 2, "starts_with": "这是第一段", "after": "加粗", "text": "第一条脚注"},
                    {"op": "add", "in": "endnote", "para": 3, "starts_with": "第二段", "text": "第一条尾注"}
                ]),
            ),
        ),
        (
            "notes-circled".to_string(),
            run(
                &circled,
                serde_json::json!([{"op": "add", "para": 15, "starts_with": "结尾", "text": "最后一条"}]),
            ),
        ),
    ];
    let real = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../local/tmp/word/notes");
    if let Ok(dir) = std::fs::read_dir(&real) {
        let mut list: Vec<PathBuf> = dir.flatten().map(|e| e.path()).collect();
        list.sort();
        for p in list
            .into_iter()
            .filter(|p| p.extension().is_some_and(|x| x == "docx"))
        {
            let name = format!("real-{}", p.file_stem().unwrap().to_string_lossy());
            files.push((name, std::fs::read(&p).unwrap()));
        }
    }
    files
}

/// 引擎读到的脚注、尾注条数
fn note_counts(bytes: &[u8]) -> (usize, usize) {
    let r = Document::open(bytes)
        .unwrap()
        .read(&ReadOptions::ALL)
        .unwrap();
    (r.counts.footnotes, r.counts.endnotes)
}

/// 借本机 Word 打开加、改、删过脚注尾注的文件（站主手动跑）：不弹修复，
/// Word 数到的脚注、尾注条数和引擎读的一样
///
///   cargo test -p engine-word --features samples --test word_app word_opens_edited_notes -- --ignored --nocapture
#[test]
#[ignore = "要本机装的 Word；走 core 的槽位，不用授权"]
fn word_opens_edited_notes() {
    use engine_core::{Cancel, office};
    const SCRIPT: &str = r#"on run argv
set docName to item 1 of argv
with timeout of 240 seconds
tell application "Microsoft Word"
  repeat 200 times
    if (exists document docName) then exit repeat
    delay 0.2
  end repeat
  if not (exists document docName) then return "missing"
  set d to document docName
  return ((count of footnotes of d) as text) & "," & ((count of endnotes of d) as text)
end tell
end timeout
end run"#;
    let files = note_files();
    let mut failed = 0;
    for (name, bytes) in &files {
        let (f, e) = note_counts(bytes);
        let want = format!("{f},{e}");
        let said = (|| -> Result<String, String> {
            let cancel = Cancel::new();
            let mut slot =
                office::Slot::take(office::App::Word, &cancel).map_err(|e| e.to_string())?;
            let path = slot.put("docx", bytes).map_err(|e| e.to_string())?;
            slot.open(&path).map_err(|e| e.to_string())?;
            let doc = office::Slot::name(&path);
            slot.script(SCRIPT, &[doc.as_str()], Duration::from_secs(300))
                .map_err(|e| e.to_string())
        })();
        match said {
            Ok(s) if s.trim() == want => println!("✓ {name}：脚注、尾注 {want}"),
            Ok(s) => {
                failed += 1;
                println!("✗ {name}：Word 数到脚注、尾注 {}，该是 {want}", s.trim());
            }
            Err(e) => {
                failed += 1;
                println!("✗ {name}：{e}");
            }
        }
    }
    println!("共 {} 份，不过 {failed} 份", files.len());
    assert_eq!(failed, 0);
}

/// 不开 Word：上面那几份造得出来、读得回去
#[test]
fn the_note_files_for_word_build() {
    let counts: Vec<(usize, usize)> = note_files()
        .iter()
        .take(4)
        .map(|(_, b)| note_counts(b))
        .collect();
    assert_eq!(counts, [(6, 3), (2, 1), (1, 1), (5, 2)]);
}

/// 照模板填的几份：简历（区块重复、表格行重复、页眉脚注文本框）、合同（每种内容控件、重复区）、
/// 照第 N 段写的简历
fn filled_files() -> Vec<(&'static str, Vec<u8>)> {
    use engine_word::fill::{self, FillArgs};
    let run = |pkg: engine_word::package::Package, v: serde_json::Value| {
        let doc = Document::open(&pkg.write().unwrap()).unwrap();
        let args: FillArgs = serde_json::from_value(v).unwrap();
        fill::apply(&doc, &args, &engine_word::Cancel::new())
            .unwrap()
            .bytes
    };
    vec![
        (
            "filled-resume",
            run(
                samples::build_fill_resume(),
                serde_json::json!({"values": {
                    "name": "林小柚", "phone": "138-0000-0000", "email": "xiaoyou@example.com",
                    "jobs": [
                        {"company": "柚子科技", "period": "2023 – 至今", "points": ["写引擎", "写测试"]},
                        {"company": "橙子工作室", "period": "2020 – 2023", "points": ["做网站"]}
                    ],
                    "skills": [{"name": "Rust", "level": "熟练"}, {"name": "SQL", "level": "会用"}],
                    "langs": [{"lang": "英语", "score": "六级"}, {"lang": "日语", "score": "N2"}],
                    "awards": ["一等奖"], "wechat": "xiaoyou", "school": "示例大学"
                }}),
            ),
        ),
        (
            "filled-contract",
            run(
                samples::build_fill_contract(),
                serde_json::json!({"values": {
                    "party_a": "柚子科技有限公司", "signed": "2026-12-08", "pay": "cash", "城市": "杭州",
                    "urgent": true, "terms": "第一条 交货\n第二条 付款",
                    "items": [{"item": "苹果", "qty": 3}, {"item": "梨", "qty": 5}, {"item": "橙", "qty": 7}],
                    "note": "无"
                }}),
            ),
        ),
        (
            "filled-lines",
            run(
                samples::build_fill_sample(),
                serde_json::json!({"lines": [
                    {"like": 1, "text": "王小橙"},
                    {"like": 2, "text": "电话 139\t邮箱 o@example.com"},
                    {"like": 3, "text": ""},
                    {"like": 4, "text": "项目经历"},
                    {"like": 5, "text": "**橙子项目**\t2024"},
                    {"like": 6, "text": "做了**很多**事\n第二行"}
                ], "replace": {"from": 1, "to": 10}}),
            ),
        ),
    ]
}

/// 借本机 Word 打开照模板填的几份、导出 PDF（站主手动跑）：不弹修复，导得出来
///
///   cargo test -p engine-word --features samples --test word_app word_opens_filled_templates -- --ignored --nocapture
#[test]
#[ignore]
fn word_opens_filled_templates() {
    let keep = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../local/tmp/word/word-check/fill");
    std::fs::create_dir_all(&keep).unwrap();
    let files = filled_files();
    let mut failed = 0;
    for (name, bytes) in &files {
        std::fs::write(keep.join(format!("{name}.docx")), bytes).unwrap();
        match through_office_slot(bytes) {
            Ok(pdf) => {
                let kept = keep.join(format!("{name}.pdf"));
                std::fs::write(&kept, pdf).unwrap();
                println!("✓ {name}：{}", kept.display());
            }
            Err(e) => {
                failed += 1;
                println!("✗ {name}：{e}");
            }
        }
    }
    println!("共 {} 份，不过 {failed} 份", files.len());
    assert_eq!(failed, 0);
}

/// 不开 Word：上面那几份造得出来
#[test]
fn the_filled_files_for_word_build() {
    let files = filled_files();
    assert_eq!(files.len(), 3);
    for (name, bytes) in &files {
        let read = Document::open(bytes)
            .unwrap()
            .read(&ReadOptions::ALL)
            .unwrap();
        assert!(!read.paras.iter().any(|p| p.text.contains("{{")), "{name}");
    }
}

/// 加删过题注、书签、交叉引用、超链接的几份（`build_refs` 上做）
fn ref_files() -> Vec<(&'static str, Vec<u8>)> {
    use engine_word::refs::{self, RefOp};
    let doc = Document::open(&samples::build_refs().write().unwrap()).unwrap();
    let none = Document::open(&samples::build_notes_none().write().unwrap()).unwrap();
    let run = |doc: &Document, v: serde_json::Value| {
        let ops: Vec<RefOp> = serde_json::from_value(v).unwrap();
        let out = refs::apply(doc, &ops, &engine_core::Cancel::new()).unwrap();
        assert!(out.rejected.is_empty(), "{:?}", out.rejected);
        out.bytes
    };
    vec![
        (
            "refs-captions",
            run(
                &doc,
                serde_json::json!([
                    {"op": "add_caption", "table": 2, "title": "第二张表"},
                    {"op": "add_caption", "image": 3, "title": "新图"},
                    {"op": "add_cross_ref", "para": 25, "starts_with": "结尾", "to": {"caption": "表 1"}},
                    {"op": "add_cross_ref", "para": 9, "starts_with": "下面", "to": {"caption": "图 1"}, "show": "above_below"}
                ]),
            ),
        ),
        (
            "refs-marks-notes",
            run(
                &doc,
                serde_json::json!([
                    {"op": "add_bookmark", "para": 25, "starts_with": "结尾", "quote": "一段", "bookmark": "末段"},
                    {"op": "add_cross_ref", "para": 16, "starts_with": "第一条", "to": {"bookmark": "末段"}, "show": "page"},
                    {"op": "add_cross_ref", "para": 9, "starts_with": "下面", "to": {"note": "1"}},
                    {"op": "delete_caption", "para": 13, "starts_with": "图 2"}
                ]),
            ),
        ),
        (
            "refs-links",
            run(
                &doc,
                serde_json::json!([
                    {"op": "add_link", "para": 15, "starts_with": "这里", "quote": "关键结论", "url": "https://example.com/a?b=1&c=2", "tooltip": "提示"},
                    {"op": "edit_link", "link": 1, "text": "新官网", "url": "https://example.net/"},
                    {"op": "delete_link", "link": 2}
                ]),
            ),
        ),
        (
            "refs-new-style",
            run(
                &none,
                serde_json::json!([{"op": "add_link", "para": 2, "starts_with": "这是", "quote": "加粗", "url": "mailto:someone@example.org"}]),
            ),
        ),
    ]
}

/// 正文里的超链接个数（样本里没有文本框、兼容副本里的）
fn link_count(bytes: &[u8]) -> usize {
    Document::open(bytes)
        .unwrap()
        .package()
        .get_str("word/document.xml")
        .unwrap()
        .matches("<w:hyperlink ")
        .count()
}

/// 借本机 Word 打开加删过题注、书签、交叉引用、超链接的文件（站主手动跑）：不弹修复，
/// Word 数到的超链接个数和引擎列的一样
///
///   cargo test -p engine-word --features samples --test word_app word_opens_edited_refs -- --ignored --nocapture
#[test]
#[ignore = "要本机装的 Word；走 core 的槽位，不用授权"]
fn word_opens_edited_refs() {
    use engine_core::{Cancel, office};
    const SCRIPT: &str = r#"on run argv
set docName to item 1 of argv
with timeout of 240 seconds
tell application "Microsoft Word"
  repeat 200 times
    if (exists document docName) then exit repeat
    delay 0.2
  end repeat
  if not (exists document docName) then return "missing"
  set d to document docName
  return ((count of hyperlink objects of d) as text) & "," & ((count of fields of d) as text)
end tell
end timeout
end run"#;
    let files = ref_files();
    let mut failed = 0;
    for (name, bytes) in &files {
        let links = link_count(bytes);
        let said = (|| -> Result<String, String> {
            let cancel = Cancel::new();
            let mut slot =
                office::Slot::take(office::App::Word, &cancel).map_err(|e| e.to_string())?;
            let path = slot.put("docx", bytes).map_err(|e| e.to_string())?;
            slot.open(&path).map_err(|e| e.to_string())?;
            let doc = office::Slot::name(&path);
            slot.script(SCRIPT, &[doc.as_str()], Duration::from_secs(300))
                .map_err(|e| e.to_string())
        })();
        match said {
            Ok(s) if s.trim().split(',').next() == Some(links.to_string().as_str()) => {
                println!("✓ {name}：超链接、域 {}", s.trim())
            }
            Ok(s) => {
                failed += 1;
                println!(
                    "✗ {name}：Word 数到超链接、域 {}，超链接该是 {links}",
                    s.trim()
                );
            }
            Err(e) => {
                failed += 1;
                println!("✗ {name}：{e}");
            }
        }
    }
    println!("共 {} 份，不过 {failed} 份", files.len());
    assert_eq!(failed, 0);
}

/// 不开 Word：上面那几份造得出来
#[test]
fn the_ref_files_for_word_build() {
    let files = ref_files();
    assert_eq!(files.len(), 4);
    let links: Vec<usize> = files.iter().map(|(_, b)| link_count(b)).collect();
    assert_eq!(links, [2, 2, 2, 1]);
}

/// `word_pages` 借本机 Word 出页图（`docs/decisions.md`「借本机 Word 和 Pages」）。样本（带目录的、多页的、有图的、有公式的、有域的、
/// textutil 转的 .doc）加三份真实副本（`ENGINE_WORD_REAL`：两份论文 .docx、一份 .doc）：不走缓存导一遍，页数要和 Word 自己数的
/// （`compute statistics … statistic pages`）一样，每页的页图不空；再调一次走缓存、不借 Word。页图存到 `local/tmp/word/word-check/pages/`。
///   ENGINE_WORD_REAL=<主目录>/local/word cargo test --features samples --test word_app word_pages_through_word -- --ignored --nocapture
#[test]
#[ignore = "要本机装的 Word；走 core 的槽位，不用授权"]
fn word_pages_through_word() {
    use engine_core::{Cancel, office};
    use engine_word::pages::{self, Export, Local, PagesAsk, Via};

    /// 不缓存的本机导出：每份都真借 Word
    struct Fresh;
    impl Export for Fresh {
        fn word(&self) -> bool {
            Local.word()
        }
        fn pdf(&self, ext: &str, copy: &[u8], cancel: &Cancel) -> engine_word::Result<Vec<u8>> {
            Local.pdf(ext, copy, cancel)
        }
        fn thumbnail(
            &self,
            ext: &str,
            bytes: &[u8],
            max_side: u32,
            cancel: &Cancel,
        ) -> engine_word::Result<Vec<u8>> {
            Local.thumbnail(ext, bytes, max_side, cancel)
        }
        fn cache_dir(&self) -> Option<PathBuf> {
            None
        }
    }

    /// Word 自己数几页（两种数法），不存就关
    fn word_counts(ext: &str, copy: &[u8]) -> Result<(u32, u32), String> {
        const SCRIPT: &str = r#"on run argv
set docName to item 1 of argv
with timeout of 280 seconds
tell application "Microsoft Word"
  repeat 300 times
    if (exists document docName) then exit repeat
    delay 0.2
  end repeat
  if not (exists document docName) then return "missing"
  set d to document docName
  set a to compute statistics d statistic statistic pages
  set b to get range information (text object of d) information type number of pages in document
  return (a as text) & "|" & (b as text)
end tell
end timeout
end run"#;
        let cancel = Cancel::new();
        let mut slot = office::Slot::take(office::App::Word, &cancel).map_err(|e| e.to_string())?;
        let path = slot.put(ext, copy).map_err(|e| e.to_string())?;
        slot.open(&path).map_err(|e| e.to_string())?;
        let name = office::Slot::name(&path);
        let said = slot
            .script(SCRIPT, &[name.as_str()], Duration::from_secs(300))
            .map_err(|e| e.to_string())?;
        let (a, b) = said
            .split_once('|')
            .ok_or(format!("Word 的回答看不懂：{said}"))?;
        Ok((
            a.trim().parse().map_err(|_| said.clone())?,
            b.trim().parse().map_err(|_| said.clone())?,
        ))
    }

    let keep = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../local/tmp/word/word-check/pages");
    std::fs::create_dir_all(&keep).unwrap();
    let mut files: Vec<(String, Vec<u8>)> = vec![
        (
            "thesis-like".into(),
            samples::build_thesis_like().write().unwrap(),
        ),
        (
            "real-like".into(),
            samples::build_real_like().write().unwrap(),
        ),
        (
            "v05-images".into(),
            samples::build_images().write().unwrap(),
        ),
        ("v05-math".into(), samples::build_math().write().unwrap()),
        (
            "v12-fields".into(),
            samples::build_fields().write().unwrap(),
        ),
    ];
    // textutil 转的 .doc
    let html = keep.join("old.html");
    std::fs::write(
        &html,
        "<html><body><h1>旧格式</h1><p>一段字。</p></body></html>",
    )
    .unwrap();
    let doc = keep.join("old.doc");
    assert!(
        Command::new("/usr/bin/textutil")
            .args(["-convert", "doc", "-output"])
            .arg(&doc)
            .arg(&html)
            .status()
            .unwrap()
            .success()
    );
    files.push(("textutil-doc".into(), std::fs::read(&doc).unwrap()));
    if let Some(dir) = std::env::var_os("ENGINE_WORD_REAL") {
        let dir = PathBuf::from(dir);
        for (i, rel) in [
            "real-thesis/src/毕业论文_终稿.docx",
            "real-thesis/src/Requirement_1.doc",
            "public/hust_bachelor.docx",
        ]
        .iter()
        .enumerate()
        {
            match std::fs::read(dir.join(rel)) {
                Ok(b) => files.push((format!("real-{}", i + 1), b)),
                Err(e) => println!("（没有 {rel}：{e}）"),
            }
        }
    } else {
        println!("（没设 ENGINE_WORD_REAL：只跑样本）");
    }

    let mut failed = 0;
    for (name, bytes) in &files {
        let start = Instant::now();
        let ask = PagesAsk {
            pages: Some("1-".into()),
            max_side: 1000,
            png: false,
        };
        let out = match pages::pages(bytes, name, &ask, &Fresh, &Cancel::new()) {
            Ok(o) => o,
            Err(e) => {
                failed += 1;
                println!("✗ {name}：{e}（{}）", e.kind());
                continue;
            }
        };
        let took = start.elapsed();
        let total = out.pages_total.unwrap_or(0);
        let (ext, copy) = pages::prepared(bytes).unwrap();
        let counts = word_counts(ext, &copy);
        let empty = out.images.iter().filter(|im| im.bytes.len() < 2000).count();
        for im in &out.images {
            std::fs::write(keep.join(&im.attachment), &im.bytes).unwrap();
        }
        let ok = out.via == Via::Word
            && empty == 0
            && !out.images.is_empty()
            && counts.as_ref().is_ok_and(|(a, _)| *a == total);
        if !ok {
            failed += 1;
        }
        println!(
            "{} {name}：PDF {total} 页，Word 数 {counts:?}（statistic pages | number of pages in document），交了 {:?}，空图 {empty}，{:.1} 秒",
            if ok { "✓" } else { "✗" },
            out.pages,
            took.as_secs_f64()
        );
    }
    // 走缓存：第一份用本机的（缓存在系统临时目录）调两次，第二次不借 Word
    let (_, first) = &files[0];
    let a = pages::pages(first, "c", &PagesAsk::default(), &Local, &Cancel::new()).unwrap();
    let start = Instant::now();
    let b = pages::pages(first, "c", &PagesAsk::default(), &Local, &Cancel::new()).unwrap();
    println!(
        "缓存：第二次 cached={}，{:.2} 秒（第一次 cached={}）",
        b.cached,
        start.elapsed().as_secs_f64(),
        a.cached
    );
    assert!(b.cached);
    let _ = std::fs::remove_file(std::env::temp_dir().join(pages::cache_name(first)));
    println!("共 {} 份，不过 {failed} 份", files.len());
    assert_eq!(failed, 0);
}

/// `word_update` 借本机 Word 更新目录、页码和域（`docs/decisions.md`「借本机 Word 和 Pages」）。样本（目录、PAGEREF、NUMPAGES 都是旧的，
/// 题注编号插乱了，一级标题段前分页）加五份真实副本（`ENGINE_WORD_REAL`）：更新、搬回、核对都过；再借 Word 更新一遍
/// 搬好的文件，目录不再变（= 目录的页码和 Word 自己再更新的一样）；PAGEREF 搬回来的是数字；页数是 Word 数的。
/// 另把两份 .doc 转成 .docx，读得出段落。改好的存到 `local/tmp/word/word-check/update/`。
///   ENGINE_WORD_REAL=<主目录>/local/word cargo test --features samples --test word_app word_updates_fields -- --ignored --nocapture
#[test]
#[ignore = "要本机装的 Word；走 core 的槽位，不用授权"]
fn word_updates_fields() {
    use engine_core::Cancel;
    use engine_word::package::Package;
    use engine_word::update::{self, LocalWord, Options};

    let keep = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../local/tmp/word/word-check/update");
    std::fs::create_dir_all(&keep).unwrap();
    // 样本：build_fields，一级标题段前分页，末尾加一段 NUMPAGES（旧的 99）
    let stale = {
        let mut pkg = Package::read(&samples::build_fields().write().unwrap()).unwrap();
        let styles = pkg.get_str("word/styles.xml").unwrap();
        let re = regex::Regex::new(r#"(<w:style [^>]*w:styleId="1"[^>]*>.*?<w:pPr>)"#).unwrap();
        assert!(re.is_match(&styles), "一级标题样式没有 pPr");
        let styles = re.replace(&styles, "${1}<w:pageBreakBefore/>").into_owned();
        pkg.set("word/styles.xml", styles.into_bytes());
        let doc = pkg.get_str("word/document.xml").unwrap();
        let at = doc.rfind("<w:sectPr").unwrap();
        let para = format!(
            "<w:p><w:r><w:t xml:space=\"preserve\">共 </w:t></w:r>{}<w:r><w:t xml:space=\"preserve\"> 页</w:t></w:r></w:p>",
            samples::compare_field("NUMPAGES", "99")
        );
        pkg.set(
            "word/document.xml",
            format!("{}{para}{}", &doc[..at], &doc[at..]).into_bytes(),
        );
        pkg.write().unwrap()
    };
    let mut files: Vec<(String, Vec<u8>)> = vec![("v13-stale".into(), stale)];
    let real = std::env::var_os("ENGINE_WORD_REAL").map(PathBuf::from);
    if let Some(root) = &real {
        for rel in [
            "real-thesis/src/毕业论文_终稿.docx",
            "public/hust_master_thesis.docx",
            "public/nankai_mba.docx",
            "public/weibofilter_thesis_final.docx",
            "public/ucas_thesis_template.docx",
        ] {
            if let Ok(b) = std::fs::read(root.join(rel)) {
                files.push((rel.to_string(), b));
            }
        }
    }
    let cancel = Cancel::new();
    let mut bad: Vec<String> = Vec::new();
    for (name, bytes) in &files {
        let t = Instant::now();
        let out = match update::run(bytes, &Options::default(), &LocalWord, &cancel) {
            Ok(o) => o,
            Err(e) => {
                bad.push(format!("{name}：{e}（{}）", e.kind()));
                continue;
            }
        };
        let ms = t.elapsed().as_millis();
        let new = out.bytes.clone().unwrap();
        let file = keep.join(format!(
            "{}.docx",
            name.replace('/', "_").trim_end_matches(".docx")
        ));
        std::fs::write(&file, &new).unwrap();
        println!(
            "{name}：{} 页 {:?}，目录 {:?}，域 {} 处（一样的 {}），没搬 {}，skip {}，页眉页脚每页不同 {}，书签 {}，样式 {:?}，{ms} ms",
            out.pages,
            out.sections.iter().map(|s| s.last_page).collect::<Vec<_>>(),
            out.tocs
                .iter()
                .map(|t| (t.para, t.paras_before, t.paras_after))
                .collect::<Vec<_>>(),
            out.fields.len(),
            out.same,
            out.skipped.len(),
            out.kept,
            out.per_page,
            out.bookmarks.len(),
            out.styles
        );
        for s in out.skipped.iter().take(5) {
            println!("  没搬：{:?} {}「{}」：{}", s.para, s.part, s.code, s.why);
        }
        for f in out.fields.iter().take(8) {
            println!("  域：{:?}「{}」{} → {}", f.para, f.code, f.before, f.after);
        }
        for w in &out.warnings {
            println!("  提醒：{w}");
        }
        if out.pages == 0 {
            bad.push(format!("{name}：Word 没数出页数"));
        }
        for f in out.fields.iter().filter(|f| f.code.starts_with("PAGEREF")) {
            if f.after.trim().is_empty()
                || !f
                    .after
                    .trim()
                    .chars()
                    .all(|c| c.is_ascii_digit() || c.is_alphabetic())
            {
                bad.push(format!("{name}：PAGEREF 搬回来的不是页码：{:?}", f.after));
            }
        }
        // 再借 Word 更新一遍：目录不再变
        match update::run(&new, &Options::default(), &LocalWord, &cancel) {
            Ok(again) => {
                if !again.tocs.is_empty() {
                    bad.push(format!(
                        "{name}：再更新一遍目录又变了：{:?}",
                        again.tocs.iter().map(|t| &t.entries).collect::<Vec<_>>()
                    ));
                }
                if again.pages != out.pages {
                    println!("  （再更新一遍页数 {} → {}）", out.pages, again.pages);
                }
                println!(
                    "  再更新一遍：目录 {}，域 {}，没搬 {}",
                    again.tocs.len(),
                    again.fields.len(),
                    again.skipped.len()
                );
            }
            Err(e) => bad.push(format!("{name}：再更新一遍：{e}（{}）", e.kind())),
        }
        if name == "v13-stale" {
            let t = &out.tocs;
            if t.len() != 1 || !t[0].entries.iter().any(|e| !e.ends_with(" 1")) {
                bad.push(format!("{name}：目录的页码没更新：{t:?}"));
            }
            if !out
                .fields
                .iter()
                .any(|f| f.code == "NUMPAGES" && f.after == out.pages.to_string())
            {
                bad.push(format!("{name}：NUMPAGES 没换成 {}", out.pages));
            }
        }
    }
    // 两份 .doc 转成 .docx
    if let Some(root) = &real {
        for rel in [
            "real-thesis/src/Requirement_1.doc",
            "real-thesis/src/Requirement_2.doc",
        ] {
            let Ok(bytes) = std::fs::read(root.join(rel)) else {
                bad.push(format!("{rel}：没有这份"));
                continue;
            };
            let t = Instant::now();
            match update::run(&bytes, &Options::default(), &LocalWord, &cancel) {
                Ok(out) => {
                    let new = out.bytes.unwrap();
                    let doc = Document::open(&new).unwrap();
                    let n = engine_word::preview::read_all(&doc).unwrap().paras.len();
                    println!(
                        "{rel}：转成 .docx，{} 页，{n} 段，目录 {}，域 {}，没搬 {}，{} ms",
                        out.pages,
                        out.tocs.len(),
                        out.fields.len(),
                        out.skipped.len(),
                        t.elapsed().as_millis()
                    );
                    if out.converted.is_none() || n == 0 {
                        bad.push(format!("{rel}：转得不对"));
                    }
                    let file = keep.join(format!(
                        "{}.docx",
                        rel.rsplit('/').next().unwrap().trim_end_matches(".doc")
                    ));
                    std::fs::write(file, &new).unwrap();
                }
                Err(e) => bad.push(format!("{rel}：{e}（{}）", e.kind())),
            }
        }
    }
    for b in &bad {
        println!("✗ {b}");
    }
    assert!(bad.is_empty(), "{} 处不对", bad.len());
}

// ---------- 排版小项：四线表合计线、脚注接续分隔线（`docs/decisions.md`「排版」） ----------

/// 排好的两份：合计线 1.5 磅的四线表、长到跨页的脚注（接续分隔线跟着改 / `continuation: false` 不动）
fn rule_files() -> Vec<(&'static str, Vec<u8>)> {
    use engine_word::package::Package;
    let mut base = samples::build_extras();
    // 正文垫几十段，脚注 1 拉长：让它跨到下一页，Word 才画接续分隔线
    let doc = base.get_str("word/document.xml").unwrap();
    let at = doc.find(r#"<w:footnoteReference w:id="1"/>"#).unwrap();
    let p = doc[..at].rfind("<w:p>").unwrap();
    let filler: String = (1..=30)
        .map(|i| format!("<w:p><w:r><w:t>垫页的第 {i} 段，让脚注落在页面下方。</w:t></w:r></w:p>"))
        .collect();
    let mut d = doc.clone();
    // 引用那段后面也垫上：下一页有正文，接着排的脚注才在正文下面（Word 画接续分隔线）
    let end = at + d[at..].find("</w:p>").unwrap() + "</w:p>".len();
    d.insert_str(end, &filler);
    d.insert_str(p, &filler);
    base.set("word/document.xml", d.into_bytes());
    let f = base.get_str("word/footnotes.xml").unwrap();
    let at = f.find(r#"w:id="1""#).unwrap();
    let close = at + f[at..].find("</w:p>").unwrap() + "</w:p>".len();
    let long: String = (1..=90)
        .map(|i| {
            format!(
                "<w:p><w:r><w:t>脚注的第 {i} 行：这一条很长，用来跨到下一页。</w:t></w:r></w:p>"
            )
        })
        .collect();
    let mut g = f.clone();
    g.insert_str(close, &long);
    base.set("word/footnotes.xml", g.into_bytes());
    let base = Package::read(&base.write().unwrap()).unwrap();
    let doc = Document::open(&base.write().unwrap()).unwrap();
    let spec = |cont: &str| {
        engine_word::spec::Spec::from_json(&format!(
            r#"{{ "name": "x", "structure": {{ "three_line_tables": true, "four_line_tables": true, "four_line_rule_pt": 1.5, "footnote_separator": {{ "length_ratio": 0.25, "width_pt": 1.5{cont} }} }} }}"#
        ))
        .unwrap()
    };
    let mut files: Vec<(&'static str, Vec<u8>)> = [
        ("rules-continuation", ""),
        ("rules-no-continuation", r#", "continuation": false"#),
    ]
    .into_iter()
    .map(|(name, cont)| {
        let done = engine_word::format::run(&doc, &spec(cont), &Default::default()).unwrap();
        assert!(done.problems.is_empty(), "{:?}", done.problems);
        assert!(done.checks.iter().all(|c| c.ok), "{:?}", done.checks);
        (name, done.bytes.unwrap())
    })
    .collect();
    // 没排的原样（对照：Word 自己画的两条线）
    files.push(("rules-original", base.write().unwrap()));
    files
}

/// 经 core 的槽位让 Word 打开、另存成 .docx（Word 自己重写一遍 XML），交回另存的字节
fn word_resaves(bytes: &[u8]) -> Result<Vec<u8>, String> {
    word_decides_and_saves(bytes, "none")
}

fn word_decides_and_saves(bytes: &[u8], action: &str) -> Result<Vec<u8>, String> {
    use engine_core::{Cancel, office};
    const SCRIPT: &str = r#"on run argv
set docName to item 1 of argv
set outPath to item 2 of argv
with timeout of 240 seconds
tell application "Microsoft Word"
  repeat 200 times
    if (exists document docName) then exit repeat
    delay 0.2
  end repeat
  if not (exists document docName) then return "missing"
  set d to document docName
  if item 3 of argv is "accept" then accept all revisions d
  if item 3 of argv is "reject" then reject all revisions d
  if item 3 of argv is not "none" and (count of revisions of d) is not 0 then return "left"
  save as document docName file name outPath file format format document
  return "ok"
end tell
end timeout
end run"#;
    let cancel = Cancel::new();
    let mut slot = office::Slot::take(office::App::Word, &cancel).map_err(|e| e.to_string())?;
    let path = slot.put("docx", bytes).map_err(|e| e.to_string())?;
    slot.open(&path).map_err(|e| e.to_string())?;
    let name = office::Slot::name(&path);
    let out = slot.reserve("docx");
    slot.renamed(&out);
    let said = slot
        .script(
            SCRIPT,
            &[name.as_str(), &out.to_string_lossy(), action],
            Duration::from_secs(300),
        )
        .map_err(|e| e.to_string())?;
    if said != "ok" {
        return Err(format!("Word 里没有这份文档（{said}）"));
    }
    slot.read(&out).map_err(|e| e.to_string())
}

/// 脚注部件里接续分隔符那条脚注：(还有 Word 的线, 下边框的粗细, 右缩进)
fn continuation_in(bytes: &[u8]) -> (bool, Option<String>, Option<String>) {
    let pkg = engine_word::package::Package::read(bytes).unwrap();
    let f = pkg.get_str("word/footnotes.xml").unwrap();
    let at = f.find(r#"w:type="continuationSeparator""#).unwrap();
    let note = &f[at..at + f[at..].find("</w:footnote>").unwrap()];
    let attr = |tag: &str, key: &str| {
        let t = note.find(&format!("<w:{tag} "))?;
        let rest = &note[t..];
        let rest = &rest[..rest.find('>')?];
        let k = rest.find(&format!("w:{key}=\""))? + key.len() + 4;
        Some(rest[k..k + rest[k..].find('"')?].to_string())
    };
    let bottom = note.find("<w:pBdr>").and_then(|_| attr("bottom", "sz"));
    (
        note.contains("<w:continuationSeparator/>"),
        bottom,
        attr("ind", "right"),
    )
}

/// 借本机 Word：合计线 1.5 磅的四线表、跨页的长脚注各导出 PDF（`local/tmp/word/word-check/rules/`，看页图：合计线和顶线、
/// 底线一样粗，栏目线细；分隔线四分之一版心、1.5 磅）。Mac 版 Word 导出 PDF 时跨页接着排的脚注上面画的也是分隔符
/// （没排的原样也这样），接续分隔线在页图上看不出，所以再让 Word 另存一遍、读它写回的接续分隔符：
/// 跟着改的是 1.5 磅、全宽的下边框、没有 Word 的线；`continuation: false` 和没排的还是 Word 的线。
///   cargo test --features samples --test word_app word_draws_total_rules_and_separators -- --ignored --nocapture
#[test]
#[ignore = "要本机装的 Word；走 core 的槽位，不用授权"]
fn word_draws_total_rules_and_separators() {
    let keep = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../local/tmp/word/word-check/rules");
    std::fs::create_dir_all(&keep).unwrap();
    let mut failed = 0;
    for (name, bytes) in rule_files() {
        std::fs::write(keep.join(format!("{name}.docx")), &bytes).unwrap();
        match through_office_slot(&bytes) {
            Ok(pdf) => {
                let kept = keep.join(format!("{name}.pdf"));
                std::fs::write(&kept, pdf).unwrap();
                println!("✓ {name}：{}", kept.display());
            }
            Err(e) => {
                failed += 1;
                println!("✗ {name}：{e}");
            }
        }
        match word_resaves(&bytes) {
            Ok(saved) => {
                std::fs::write(keep.join(format!("{name}-word.docx")), &saved).unwrap();
                let got = continuation_in(&saved);
                let ok = if name == "rules-continuation" {
                    !got.0
                        && got.1.as_deref() == Some("12")
                        && got.2.as_deref().is_none_or(|r| r == "0")
                } else {
                    got.0 && got.1.is_none()
                };
                println!(
                    "{} {name}：Word 另存后的接续分隔符 {got:?}",
                    if ok { "✓" } else { "✗" }
                );
                if !ok {
                    failed += 1;
                }
            }
            Err(e) => {
                failed += 1;
                println!("✗ {name} 另存：{e}");
            }
        }
    }
    assert_eq!(failed, 0);
}

/// 不开 Word：上面三份排得出、核对过（平时的检查里跑）
#[test]
fn the_rule_files_for_word_build() {
    assert_eq!(rule_files().len(), 3);
}

/// 排好的编号公式（同一段的、两个公式中间有字的、手打点线的；Word 自己的编号写法原样）交给 Word 导出 PDF，
/// 量编号和公式的位置：编号的右边贴着版心右边、公式（连中间的字）的中线在版心中线上。导出的 PDF 存在
/// `local/tmp/word/word-check/equations/`。
///   cargo test --features samples --test word_app word_lays_out_numbered_equations -- --ignored --nocapture
#[cfg(target_os = "macos")]
#[test]
#[ignore = "要本机装的 Word；走 core 的槽位，不用授权"]
fn word_lays_out_numbered_equations() {
    use engine_word::plan::Plan;
    use engine_word::spec::Spec;
    let keep =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../local/tmp/word/word-check/equations");
    std::fs::create_dir_all(&keep).unwrap();
    // 只排编号公式；A4、左 2.5 + 装订线 1、右 2.5 cm
    let spec = Spec::from_json(
        r#"{ "name": "编号公式", "page": { "paper": "A4", "margins_cm": { "top": 3.0, "bottom": 2.5, "left": 2.5, "right": 2.5 }, "gutter_cm": 1.0 }, "structure": { "equation_numbers": true } }"#,
    )
    .unwrap();
    let mut pkg = samples::build_equations();
    engine_word::format::apply_with_plan(&mut pkg, &spec, &Plan::default()).unwrap();
    let bytes = pkg.write().unwrap();
    std::fs::write(keep.join("equations.docx"), &bytes).unwrap();
    let pdf = through_office_slot(&bytes).unwrap_or_else(|e| panic!("Word 导不出：{e}"));
    std::fs::write(keep.join("equations.pdf"), &pdf).unwrap();
    use engine_pdf::find::{self, Query};
    use engine_pdf::{Cancel, Document as Pdf, ImageFormat};
    let doc = Pdf::from_bytes(&pdf).unwrap();
    let cm = 72.0 / 2.54;
    let (left, right) = (3.5 * cm, 595.3 - 2.5 * cm);
    let middle = (left + right) / 2.0;
    let pages: Vec<u32> = (1..=doc.page_count()).collect();
    let opts = find::Options { ocr: None };
    let mut bad = Vec::new();
    let mut seen = 0;
    for number in [
        "（1.1）",
        "(1.3)",
        "（3.1）",
        "（3.2）",
        "（3.5）",
        "(3.6)",
        "(3.7)",
        "（3.8）",
        "(3.9)",
    ] {
        let found = find::find(
            &doc,
            &pages,
            &Query::new(number),
            &opts,
            &Cancel::new(),
            &|_, _| {},
        )
        .unwrap();
        // 编号：版心右半边的那一处
        let Some((page, rect)) = found
            .hits
            .iter()
            .flat_map(|h| h.location.rects.iter().map(|r| (h.location.page, *r)))
            .find(|(_, r)| r.x > middle)
        else {
            bad.push(format!("{number}：PDF 里没找到"));
            continue;
        };
        seen += 1;
        // 页图上编号那一条横带里哪几列有墨：编号左边的是公式（连中间的字），最右的是编号的右边
        let pb = doc.page_box(page).unwrap();
        let img = doc.render(page, ImageFormat::Gray, 2400).unwrap();
        let on = pb.on_image(&rect);
        let (w, h) = (img.width as usize, img.height as usize);
        let rows = ((on.y * h as f64) as usize)..(((on.y + on.height) * h as f64) as usize).min(h);
        let start = (on.x * w as f64) as usize;
        let ink: Vec<usize> = (0..w)
            .filter(|&x| rows.clone().any(|y| img.bytes[y * w + x] < 128))
            .collect();
        let pt = |x: usize| pb.crop.x + x as f64 / w as f64 * pb.crop.width;
        // 编号的右边按字框量（全角「）」的墨只在字框左半边）
        let end = rect.x + rect.width;
        let body: Vec<usize> = ink.iter().copied().filter(|&x| x + 2 < start).collect();
        let (Some(&from), Some(&to)) = (body.first(), body.last()) else {
            bad.push(format!("{number}：编号左边没有公式"));
            continue;
        };
        let (from, to) = (pt(from), pt(to + 1));
        let center = (from + to) / 2.0;
        println!(
            "第 {page} 页 {number}：行右边 {end:.1}（版心右边 {right:.1}），公式 {from:.1}–{to:.1}，中线 {center:.1}（版心中线 {middle:.1}）"
        );
        if (end - right).abs() > 3.0 {
            bad.push(format!("{number} 没靠右：右边 {end:.1}"));
        }
        if (center - middle).abs() > 6.0 {
            bad.push(format!("{number} 公式没居中：中线 {center:.1}"));
        }
    }
    println!(
        "量了 {seen} 处；PDF：{}",
        keep.join("equations.pdf").display()
    );
    assert!(bad.is_empty(), "{bad:#?}");
}

/// 双面对称页边距：三页的文档（左 4、右 2、装订线 1 cm）交给 Word 导出 PDF，量每页第一行的左边：
/// 单数页离纸边 5 cm（内侧加装订线），双数页离纸边 2 cm（外侧）；没开的三页都是 5 cm。
///   cargo test --features samples --test word_app word_mirrors_margins -- --ignored --nocapture
#[cfg(target_os = "macos")]
#[test]
#[ignore = "要本机装的 Word；走 core 的槽位，不用授权"]
fn word_mirrors_margins() {
    use engine_pdf::find::{self, Query};
    use engine_pdf::{Cancel, Document as Pdf};
    use engine_word::neutral::{Block, Doc, Inline};
    use engine_word::plan::Plan;
    use engine_word::spec::Spec;
    let marks = ["FIRSTPAGE", "SECONDPAGE", "THIRDPAGE"];
    let mut doc = Doc::default();
    for (i, m) in marks.iter().enumerate() {
        if i > 0 {
            doc.blocks.push(Block::PageBreak);
        }
        doc.blocks.push(Block::Para {
            inlines: vec![Inline::text(*m)],
            align: None,
            bookmark: None,
        });
    }
    let bytes = create::docx(&doc, &Options::default()).unwrap().bytes;
    let cm = 72.0 / 2.54;
    for (mirror, want) in [(true, [5.0, 2.0, 5.0]), (false, [5.0, 5.0, 5.0])] {
        let spec = Spec::from_json(&format!(
            r#"{{ "name": "双面", "page": {{ "paper": "A4", "margins_cm": {{ "left": 4, "right": 2 }}, "gutter_cm": 1, "mirror_margins": {mirror} }} }}"#
        ))
        .unwrap();
        let out =
            engine_word::format::run(&Document::open(&bytes).unwrap(), &spec, &Plan::default())
                .unwrap();
        assert_eq!(out.failed(), 0);
        let pdf = through_office_slot(&out.bytes.unwrap()).unwrap();
        let pdf = Pdf::from_bytes(&pdf).unwrap();
        let pages: Vec<u32> = (1..=pdf.page_count()).collect();
        for (i, m) in marks.iter().enumerate() {
            let found = find::find(
                &pdf,
                &pages,
                &Query::new(*m),
                &find::Options { ocr: None },
                &Cancel::new(),
                &|_, _| {},
            )
            .unwrap();
            let at = &found.hits[0].location;
            let x = at.rects[0].x / cm;
            println!(
                "对称 {mirror}，第 {} 页：左边 {x:.2} cm（应 {}）",
                at.page, want[i]
            );
            assert_eq!(at.page as usize, i + 1);
            assert!((x - want[i]).abs() < 0.1);
        }
    }
}

/// 经 core 的槽位交给 Word 打开、原样另存成 .docx，交回另存的字节。打开之前先关掉提示，做完改回原来的。
fn resave_through_word(bytes: &[u8]) -> Result<Vec<u8>, String> {
    use engine_core::{Cancel, office};
    const QUIET: &str = r#"tell application "Microsoft Word"
with timeout of 30 seconds
set a to display alerts
set display alerts to alerts none
if a is alerts all then return "all"
if a is alerts message box then return "message box"
return "none"
end timeout
end tell"#;
    const SCRIPT: &str = r#"on run argv
set docName to item 1 of argv
set outPath to item 2 of argv
with timeout of 240 seconds
tell application "Microsoft Word"
  repeat 200 times
    if (exists document docName) then exit repeat
    delay 0.2
  end repeat
  if not (exists document docName) then return "missing"
  save as document docName file name outPath file format format document
  return "ok"
end tell
end timeout
end run"#;
    let cancel = Cancel::new();
    let mut slot = office::Slot::take(office::App::Word, &cancel).map_err(|e| e.to_string())?;
    let was = slot
        .script(QUIET, &[], Duration::from_secs(45))
        .map_err(|e| e.to_string())?;
    let out = (|| {
        let path = slot.put("docx", bytes).map_err(|e| e.to_string())?;
        let saved = slot.reserve("docx");
        slot.renamed(&saved);
        slot.open(&path).map_err(|e| e.to_string())?;
        let name = office::Slot::name(&path);
        let said = slot
            .script(
                SCRIPT,
                &[name.as_str(), &saved.to_string_lossy()],
                Duration::from_secs(300),
            )
            .map_err(|e| e.to_string())?;
        if said != "ok" {
            return Err(format!("Word 里没有这份文档（{said}）"));
        }
        slot.read(&saved).map_err(|e| e.to_string())
    })();
    let level = match was.as_str() {
        "all" => "alerts all",
        "message box" => "alerts message box",
        _ => "alerts none",
    };
    if level != "alerts none" {
        let _ = slot.script(
            &format!(
                "tell application \"Microsoft Word\"\nwith timeout of 10 seconds\nset display alerts to {level}\nend timeout\nend tell"
            ),
            &[],
            Duration::from_secs(15),
        );
    }
    out
}

/// 读回：Word 打开、原样另存一遍，内容指纹不变、各节都是空的（设计稿 §12.17「核对」）。
/// 生成的原样副本、用 `create` 现做的一份报告（标题、正文、列表、表格、脚注、行内公式）、几种悬挂缩进和
/// 「重新开始于 1」的编号，加 `ENGINE_WORD_REAL` 下
/// `public/` 里的几份（有就取）。原样副本和另存的都写到 `local/tmp/word-resave/<名字>/`，方便看 Word 改了什么；
/// 不一样时打印每节的条数和前 5 条。
///   ENGINE_WORD_REAL=local/word cargo test -p engine-word --features samples --test word_app word_resave_reads_back_the_same -- --ignored --nocapture
#[test]
#[ignore = "要本机装的 Word；走 core 的槽位，不用授权"]
fn word_resave_reads_back_the_same() {
    use engine_word::readback;
    let mut files: Vec<(String, Vec<u8>)> = samples::v14_readback()
        .into_iter()
        .filter(|(name, _)| *name == "readback-original")
        .map(|(name, pkg)| (name.to_string(), pkg.write().unwrap()))
        .collect();
    let report = engine_word::neutral::from_markdown(
        "# 资料核对报告\n\n## 一、背景\n\n这份报告汇总了调查中收集的全部公开资料，计算口径见脚注。[^1]\n\n\
         样本的平均值记为 $\\bar{x} = \\frac{1}{n}\\sum_{i=1}^{n} x_i$，标准差另列。\n\n\
         ## 二、结果\n\n- 甲组的记录完整\n- 乙组缺两期\n\n1. 先核对来源\n2. 再复算结果\n\n\
         | 区域 | 资料 | 份数 |\n| --- | --- | --- |\n| 甲组 | 公开记录 | 12 |\n| 乙组 | 访谈 | 7 |\n\n\
         最后一轮复查确认计算过程可以复现。\n\n[^1]: 口径照第三版统计手册。",
        &[],
    );
    let made = create::docx(&report, &Options::default()).unwrap();
    files.push(("created-report".into(), made.bytes));
    files.push((
        "indents-and-restart".into(),
        samples::readback::indents_and_restart().write().unwrap(),
    ));
    if let Some(root) = std::env::var_os("ENGINE_WORD_REAL") {
        let public = PathBuf::from(root).join("public");
        let mut found: Vec<PathBuf> = std::fs::read_dir(&public)
            .into_iter()
            .flatten()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|x| x == "docx"))
            .collect();
        found.sort();
        for path in found.into_iter().take(12) {
            let name = path.file_stem().unwrap().to_string_lossy().into_owned();
            files.push((name, std::fs::read(&path).unwrap()));
        }
    }
    let keep = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../local/tmp/word-resave");
    let mut failed = 0;
    for (name, bytes) in &files {
        let dir = keep.join(name);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("original.docx"), bytes).unwrap();
        let saved = match resave_through_word(bytes) {
            Ok(b) => b,
            Err(e) => {
                failed += 1;
                println!("✗ {name}：{e}");
                continue;
            }
        };
        std::fs::write(dir.join("resaved.docx"), &saved).unwrap();
        let out = readback::run(
            &Document::open(bytes).unwrap(),
            &Document::open(&saved).unwrap(),
            &readback::Options::default(),
            &engine_word::Cancel::new(),
        )
        .unwrap();
        let empty = out.text.is_empty()
            && out.format.is_empty()
            && out.uniform.is_empty()
            && out.styles.is_empty()
            && out.page.is_empty()
            && out.revisions.is_empty()
            && out.comments.iter().all(|c| !c.new);
        if out.same_content && empty {
            println!("✓ {name}（{}）", dir.display());
            continue;
        }
        failed += 1;
        println!(
            "✗ {name}：same_content = {}（{}）",
            out.same_content,
            dir.display()
        );
        fn head<T: serde::Serialize>(name: &str, total: usize, items: &[T]) {
            if total == 0 {
                return;
            }
            println!("  {name}：{total} 条");
            for item in items.iter().take(5) {
                println!("    {}", serde_json::to_string(item).unwrap());
            }
        }
        let c = &out.counts;
        head("text", c.changed + c.added + c.deleted, &out.text);
        head("format", c.format, &out.format);
        head("uniform", c.uniform, &out.uniform);
        head("styles", c.styles, &out.styles);
        head("page", c.page, &out.page);
        let new: Vec<_> = out.comments.iter().filter(|c| c.new).collect();
        head("comments（new）", new.len(), &new);
        head("revisions", c.revisions, &out.revisions);
        head("warnings", out.warnings.len(), &out.warnings);
    }
    println!("共 {} 份，不过 {failed} 份", files.len());
    assert_eq!(failed, 0);
}

/// 经 core 的槽位让 Word 打开、照 `actions`（AppleScript，文档是变量 `d`）改、另存成 .docx，交回另存的字节
fn word_edits(bytes: &[u8], actions: &str) -> Result<Vec<u8>, String> {
    use engine_core::{Cancel, office};
    let script = format!(
        r#"on run argv
set docName to item 1 of argv
set outPath to item 2 of argv
with timeout of 240 seconds
tell application "Microsoft Word"
  repeat 200 times
    if (exists document docName) then exit repeat
    delay 0.2
  end repeat
  if not (exists document docName) then return "missing"
  set d to document docName
{actions}
  save as d file name outPath file format format document
  return "ok"
end tell
end timeout
end run"#
    );
    let cancel = Cancel::new();
    let mut slot = office::Slot::take(office::App::Word, &cancel).map_err(|e| e.to_string())?;
    let path = slot.put("docx", bytes).map_err(|e| e.to_string())?;
    slot.open(&path).map_err(|e| e.to_string())?;
    let name = office::Slot::name(&path);
    let out = slot.reserve("docx");
    slot.renamed(&out);
    let said = slot
        .script(
            &script,
            &[name.as_str(), &out.to_string_lossy()],
            Duration::from_secs(300),
        )
        .map_err(|e| e.to_string())?;
    if said != "ok" {
        return Err(format!("Word 没改成（{said}）"));
    }
    slot.read(&out).map_err(|e| e.to_string())
}

/// 借本机 Word 真改：替换一个词、改几个字的字号（Pith 的验收「改一个字、改一处字号」），再开着修订改一处；
/// 读回要列出那个词、字号的前后值，修订另列、文字改动带修订编号。另存的文件在 `local/tmp/word-edit/`。
///   cargo test --features samples --test word_app word_edits_read_back -- --ignored --nocapture
#[test]
#[ignore]
fn word_edits_read_back() {
    use engine_word::readback;
    let report = engine_word::neutral::from_markdown(
        "# 资料核对报告\n\n## 一、背景\n\n这份报告汇总了调查中收集的全部公开资料。\n\n\
         - 甲组的记录完整\n- 乙组缺两期\n\n最后一轮复查确认计算过程可以复现。",
        &[],
    );
    let original = create::docx(&report, &Options::default()).unwrap().bytes;
    let find = |what: &str, with: &str| {
        format!(
            "  set f to find object of text object of d\n  execute find f find text \"{what}\" replace with \"{with}\" replace replace one"
        )
    };
    let size = "  set f to find object of selection\n  execute find f find text \"最后一轮复查\"\n  set font size of font object of selection to 14";
    let dir = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../local/tmp/word-edit");
    std::fs::create_dir_all(&dir).unwrap();
    std::fs::write(dir.join("original.docx"), &original).unwrap();
    let open = |b: &[u8]| Document::open(b).unwrap();
    let run = |b: &[u8]| {
        readback::run(
            &open(&original),
            &open(b),
            &readback::Options::default(),
            &engine_word::Cancel::new(),
        )
        .unwrap()
    };

    let edited = word_edits(
        &original,
        &format!("{}\n{size}", find("公开资料", "参考资料")),
    )
    .unwrap();
    std::fs::write(dir.join("edited.docx"), &edited).unwrap();
    let out = run(&edited);
    println!("{}", serde_json::to_string_pretty(&out).unwrap());
    assert!(!out.same_content);
    assert_eq!(out.text.len(), 1, "{:?}", out.text);
    let span = &out.text[0].spans[0];
    assert_eq!((&*span.before, &*span.after), ("公开", "参考"));
    let sizes: Vec<_> = out
        .format
        .iter()
        .flat_map(|f| &f.changes)
        .filter(|c| c.prop == "size")
        .collect();
    assert_eq!(sizes.len(), 1, "{:?}", out.format);
    assert_eq!(&*sizes[0].after, "14 磅");
    assert_eq!(sizes[0].quote.as_deref(), Some("最后一轮复查"));
    assert!(
        out.styles.is_empty() && out.page.is_empty(),
        "{:?} {:?}",
        out.styles,
        out.page
    );

    let tracked = word_edits(
        &original,
        &format!(
            "  set track revisions of d to true\n{}",
            find("记录完整", "记录基本完整")
        ),
    )
    .unwrap();
    std::fs::write(dir.join("tracked.docx"), &tracked).unwrap();
    let out = run(&tracked);
    println!("{}", serde_json::to_string_pretty(&out).unwrap());
    assert!(!out.revisions.is_empty());
    assert_eq!(out.text.len(), 1, "{:?}", out.text);
    assert_eq!(out.text[0].after, "甲组的记录基本完整");
    assert!(!out.text[0].revisions.is_empty());
}

/// 在装有 Word 的 Mac 上运行：
/// cargo test -p engine-word --features samples --offline --test word_app word_toggle_matches_engine -- --ignored --exact --nocapture
#[test]
#[ignore = "要本机装的 Word；走 core 的槽位"]
fn word_toggle_matches_engine() {
    use engine_core::{Cancel, office};
    use engine_word::readback;

    let probe = r#"on run argv
set docName to item 1 of argv
with timeout of 45 seconds
tell application "Microsoft Word"
  repeat 100 times
    if (exists document docName) then exit repeat
    delay 0.2
  end repeat
  if not (exists document docName) then return "missing"
  set storyRange to text object of document docName
  set flags to ""
  repeat with i from 1 to 3
    set ch to character i of storyRange
    if bold of ch then
      set flags to flags & "1"
    else
      set flags to flags & "0"
    end if
  end repeat
  return flags
end tell
end timeout
end run"#;
    let cancel = Cancel::new();
    for (case, pkg, control, expected) in samples::readback::toggle_cases() {
        let bytes = pkg.write().unwrap();
        let doc = Document::open(&bytes).unwrap();
        let control = Document::open(&control.write().unwrap()).unwrap();
        let out = readback::run(&doc, &control, &readback::Options::default(), &cancel).unwrap();
        let mut engine = ['0'; 3];
        for change in out
            .format
            .iter()
            .flat_map(|f| &f.changes)
            .filter(|c| c.prop == "bold")
        {
            assert_eq!(change.after, "不加粗", "{case}");
            let [start, end] = change.chars.unwrap_or([0, 3]);
            engine[start..end].fill('1');
        }
        let engine: String = engine.into_iter().collect();
        assert_eq!(engine, if expected { "111" } else { "000" }, "{case}");

        let mut slot = office::Slot::take(office::App::Word, &cancel).unwrap();
        let path = slot.put("docx", &bytes).unwrap();
        slot.open(&path).unwrap();
        let name = office::Slot::name(&path);
        let word = slot
            .script(probe, &[&name], Duration::from_secs(50))
            .unwrap();
        assert_eq!(word.trim(), engine, "{case}");
    }
}

/// 正文以外各处改过的几份（`build_places` 上做）：名字、文件、Word 该数到几条批注
fn place_files() -> Vec<(&'static str, Vec<u8>, usize)> {
    use engine_core::Cancel;
    use engine_word::comments::{self, CommentOp, Stamp};
    use engine_word::images::{self, ImageOp};
    use engine_word::refs::{self, RefOp};
    use engine_word::table_edit::{self, TableOp};
    use serde_json::{from_value, json};
    let doc = Document::open(&samples::build_places(false).write().unwrap()).unwrap();
    let ops: Vec<CommentOp> = from_value(json!([
        {"op":"delete","comment":2},
        {"op":"add","para":2,"starts_with":"甲段","text":"核对脚注"},
        {"op":"add","para":6,"starts_with":"甲","text":"核对单元格"}
    ]))
    .unwrap();
    let talk = comments::apply(&doc, &ops, &Stamp::now("甲")).unwrap();
    assert!(talk.rejected.is_empty(), "{:?}", talk.rejected);

    let doc = Document::open(&talk.bytes).unwrap();
    let ops: Vec<RefOp> = from_value(json!([
        {"op": "add_cross_ref", "in": "header", "para": 1, "starts_with": "页眉", "to": {"caption": "表 1"}},
        {"op": "add_cross_ref", "in": "footnote", "note": 1, "para": 2, "starts_with": "第一条的", "to": {"caption": "表 1"}},
        {"op": "add_cross_ref", "para": 9, "starts_with": "框里", "to": {"note": 2}},
        {"op":"add_caption","table":2,"title":"框里的表"},
        {"op":"add_cross_ref","para":23,"starts_with":"结尾","to":{"caption":"表 2"}},
        {"op": "add_link", "in": "endnote", "note": 1, "para": 1, "starts_with": "", "quote": "尾注", "url": "https://example.org/"}
    ]))
    .unwrap();
    let cited = refs::apply(&doc, &ops, &Cancel::new()).unwrap();
    assert!(cited.rejected.is_empty(), "{:?}", cited.rejected);

    let spots = [
        json!({"in": "footnote", "note": 1, "para": 2, "starts_with": "第一条的"}),
        json!({"in": "endnote", "note": 1, "para": 1, "starts_with": ""}),
        json!({"in": "header", "para": 1, "starts_with": "页眉"}),
        json!({"in": "footer", "para": 1, "starts_with": "页脚"}),
        json!({"para": 9, "starts_with": "框里"}),
    ];
    let fill = |more: serde_json::Value| -> serde_json::Value {
        spots
            .iter()
            .map(|s| {
                let mut v = s.clone();
                v.as_object_mut()
                    .unwrap()
                    .extend(more.as_object().unwrap().clone());
                v
            })
            .collect()
    };
    let ops: Vec<TableOp> = from_value(fill(
        json!({"op": "create", "head": ["项", "值"], "rows": [["一", "二"]]}),
    ))
    .unwrap();
    let tabled = table_edit::apply(&doc, &ops, &Cancel::new()).unwrap();
    assert!(tabled.rejected.is_empty(), "{:?}", tabled.rejected);
    let (name, bytes) = samples::sample_images().into_iter().next().unwrap();
    let ops: Vec<ImageOp> =
        from_value(fill(json!({"op": "insert", "src": name, "width_cm": 1.5}))).unwrap();
    let media = [(name.to_string(), bytes)].into_iter().collect();
    let drawn = images::apply(&doc, &ops, &media).unwrap();
    assert!(drawn.rejected.is_empty(), "{:?}", drawn.rejected);
    vec![
        ("places-comments", talk.bytes, 3),
        ("places-refs", cited.bytes, 3),
        ("places-tables", tabled.bytes, 3),
        ("places-images", drawn.bytes, 3),
    ]
}

/// 借本机 Word 打开正文以外各处改过的文件：不弹修复，核对正文批注数和另存后的对象、域结果，
/// 导出的 PDF 在 `local/tmp/word/word-check/places/`。手动看：正文批注、各处的表和图、「表 1」和「表 2」都在该在的地方，页眉两节都有
///
///   cargo test -p engine-word --features samples --test word_app word_opens_edits_outside_the_body -- --ignored --nocapture
#[test]
#[ignore = "要本机装的 Word；走 core 的槽位，不用授权"]
fn word_opens_edits_outside_the_body() {
    use engine_core::{Cancel, office};
    const SCRIPT: &str = r#"on run argv
set docName to item 1 of argv
with timeout of 240 seconds
tell application "Microsoft Word"
  repeat 200 times
    if (exists document docName) then exit repeat
    delay 0.2
  end repeat
  if not (exists document docName) then return "missing"
  return (count of Word comments of document docName) as text
end tell
end timeout
end run"#;
    let keep = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../local/tmp/word/word-check/places");
    std::fs::create_dir_all(&keep).unwrap();
    let count = |bytes: &[u8]| -> Result<String, String> {
        let cancel = Cancel::new();
        let mut slot = office::Slot::take(office::App::Word, &cancel).map_err(|e| e.to_string())?;
        let path = slot.put("docx", bytes).map_err(|e| e.to_string())?;
        slot.open(&path).map_err(|e| e.to_string())?;
        let doc = office::Slot::name(&path);
        slot.script(SCRIPT, &[doc.as_str()], Duration::from_secs(300))
            .map_err(|e| e.to_string())
    };
    let mut failed = 0;
    for (name, bytes, want) in &place_files() {
        std::fs::write(keep.join(format!("{name}.docx")), bytes).unwrap();
        let said = count(bytes).and_then(|n| {
            let pdf = through_office_slot(bytes)?;
            std::fs::write(keep.join(format!("{name}.pdf")), pdf).map_err(|e| e.to_string())?;
            let saved = word_resaves(bytes)?;
            std::fs::write(keep.join(format!("{name}-saved.docx")), &saved)
                .map_err(|e| e.to_string())?;
            check_places(name, &saved, *want);
            Ok(n)
        });
        match said {
            Ok(n) if n.trim() == want.to_string() => println!("✓ {name}：批注 {want}"),
            Ok(n) => {
                failed += 1;
                println!("✗ {name}：Word 数到批注 {}，该是 {want}", n.trim());
            }
            Err(e) => {
                failed += 1;
                println!("✗ {name}：{e}");
            }
        }
    }
    assert_eq!(failed, 0);
}

/// 不开 Word：上面那几份造得出来、读得回去
#[test]
fn the_place_files_for_word_build() {
    for (name, bytes, want) in &place_files() {
        check_places(name, bytes, *want);
    }
}

fn check_places(name: &str, bytes: &[u8], want: usize) {
    let doc = Document::open(bytes).unwrap();
    let read = doc.read(&ReadOptions::ALL).unwrap();
    assert_eq!(read.counts.comments, want, "{name}");
    assert!(read.comments.iter().all(|p| p.plain != "脚注的批注"));
    for p in read.paras.iter().chain(&read.notes).chain(&read.headers) {
        assert!(
            !p.plain.contains("Error!") && !p.plain.contains("错误!"),
            "{name} {}：{}",
            p.label,
            p.plain
        );
    }
    let data = common::call_docx("word_outline", serde_json::json!({"file":"a.docx"}), bytes)
        .unwrap()
        .data;
    assert_eq!(
        data["tables"].as_array().unwrap().len(),
        if name == "places-tables" { 11 } else { 5 },
        "{name}"
    );
    assert_eq!(
        data["images"].as_array().unwrap().len(),
        if name == "places-images" { 6 } else { 1 },
        "{name}"
    );
    let names = engine_word::fields::bookmark_names(&doc).unwrap();
    assert!(names.iter().any(|n| n == "_Ref500"), "{names:?}");
    let refs = data["cross_refs"].as_array().unwrap();
    for field in refs {
        let target = field["bookmark"].as_str().unwrap();
        assert!(names.iter().any(|n| n == target), "{target} {names:?}");
    }
    assert_eq!(
        refs.len(),
        if name == "places-refs" { 5 } else { 1 },
        "{refs:?}"
    );
    if name == "places-refs" {
        assert!(read.paras.iter().any(|p| p.plain.contains("表 2 框里的表")));
        assert!(
            read.paras
                .iter()
                .any(|p| p.plain.contains("结尾的一段。表 2"))
        );
    }
}

#[test]
#[ignore = "用真实 Word 更新两次按章公式编号并另存"]
fn word_keeps_chapter_equation_fields() {
    use engine_word::{math::edit, refs, update};
    let d = Document::open(&samples::build_fields().write().unwrap()).unwrap();
    let ops:Vec<edit::MathOp>=serde_json::from_value(serde_json::json!([
        {"op":"insert","para":1,"starts_with":"绪论","latex":r"\frac{x}{y}","number":"(1.1)","number_mode":"seq"},
        {"op":"insert","para":1,"starts_with":"绪论","latex":r"\sum_{i=1}^n x_i","number":"auto","number_mode":"seq"},
        {"op":"insert","para":9,"starts_with":"方法","latex":"a+b+c+d+e+f+g+h+i+j+k+l=m+n+o+p+q+r+s","number":"auto","number_mode":"seq"}
    ])).unwrap();
    let out = edit::apply(&d, &ops).unwrap();
    let linked: Vec<refs::RefOp> = serde_json::from_value(serde_json::json!([
        {"op":"add_cross_ref","para":4,"starts_with":"本章引言","to":{"math":3}}
    ]))
    .unwrap();
    let cancel = engine_core::Cancel::new();
    let r = refs::apply(&Document::open(&out.bytes).unwrap(), &linked, &cancel).unwrap();
    assert!(r.rejected.is_empty(), "{:?}", r.rejected);
    let mut b = r.bytes;
    for _ in 0..2 {
        let u = update::run(
            &b,
            &update::Options {
                toc: false,
                ..Default::default()
            },
            &update::LocalWord,
            &cancel,
        )
        .unwrap();
        assert!(
            u.skipped.iter().all(|v| !v.code.contains("SEQ Equation")),
            "{:?}",
            u.skipped
        );
        b = word_resaves(u.bytes.as_deref().unwrap_or(&b)).unwrap();
        let d = Document::open(&b).unwrap();
        let f = engine_word::math::list(&d).unwrap();
        let tags: Vec<_> = f.iter().filter_map(|x| x.number.as_deref()).collect();
        assert_eq!(tags, ["(1.1)", "(1.2)", "(2.1)"]);
        assert!(
            engine_word::fields::bookmarks(&d)
                .unwrap()
                .iter()
                .any(|b| b.text == "(2.1)")
        );
    }
}

/// 真 Word 决定后另存。两份原稿也经 Word 另存，避开 Word 自动补的默认属性。
fn decisions_in_word(old: String, new: String, formats: bool) {
    use engine_word::compare;
    let make = |body: &str| samples::compare_doc(body, &[]).write().unwrap();
    let (o, n) = (make(&old), make(&new));
    let opts = compare::Options {
        track_formats: formats,
        ..compare::Options::now("核对")
    };
    let edited = compare::run(
        &Document::open(&o).unwrap(),
        &Document::open(&n).unwrap(),
        &opts,
    )
    .unwrap();
    let snapshot = |b: &[u8]| {
        let d = Document::open(b).unwrap();
        let xml = d.package().get_str(d.main_part()).unwrap();
        let t = roxmltree::Document::parse(&xml).unwrap();
        let mut rows = 0;
        let mut chars = Vec::new();
        for e in t.descendants().filter(|n| n.is_element()) {
            if e.tag_name().name() == "tr" {
                rows += 1;
            }
            if e.tag_name().name() != "t" {
                continue;
            }
            let mut props = Vec::new();
            for owner in e
                .ancestors()
                .filter(|a| matches!(a.tag_name().name(), "r" | "p"))
            {
                for k in owner
                    .children()
                    .filter(|k| matches!(k.tag_name().name(), "pPr" | "rPr"))
                    .flat_map(|p| p.children())
                    .filter(|k| {
                        matches!(k.tag_name().name(), "b" | "sz" | "color" | "jc" | "pStyle")
                    })
                {
                    props.push((
                        k.tag_name().name().to_string(),
                        k.attributes()
                            .find(|v| v.name() == "val")
                            .map(|v| v.value().to_string()),
                    ));
                }
            }
            chars.extend(
                e.text()
                    .unwrap_or("")
                    .chars()
                    .map(|c| (rows, c, props.clone())),
            );
        }
        (rows, chars)
    };
    for (action, want) in [("accept", n), ("reject", o)] {
        let actual = word_decides_and_saves(&edited.bytes, action).unwrap();
        assert_eq!(
            snapshot(&actual),
            snapshot(&word_resaves(&want).unwrap()),
            "{action}"
        );
    }
}

#[test]
#[ignore]
fn word_compare_deleted_rows() {
    use samples::compare_table as table;
    decisions_in_word(
        table(&[&["甲", "一"], &["乙", "二"], &["丙", "三"], &["丁", "四"]]) + "<w:p/>",
        table(&[&["乙", "二"], &["丁", "四"]]) + "<w:p/>",
        false,
    );
}

#[test]
#[ignore]
fn word_compare_format_changes() {
    use samples::{compare_para as p, compare_run as r};
    let old = p(
        r#"<w:jc w:val="center"/>"#,
        &(r("开头")
            + r#"<w:r><w:rPr><w:b/><w:color w:val="FF0000"/><w:sz w:val="32"/></w:rPr><w:t>正文</w:t></w:r>"#),
    );
    decisions_in_word(old, p("", &r("开头正文")), true);
}
