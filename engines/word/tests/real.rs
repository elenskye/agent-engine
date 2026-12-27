//! 真实副本的本机批量核对（不进 Git、默认不跑）：
//!
//!   ENGINE_WORD_REAL=local cargo test --test real -- --ignored --nocapture
//!
//! `ENGINE_WORD_REAL` 指向放真实副本的目录（递归找 .docx，旧格式只认格式）；对照默认在它下面的 `baseline/`
//! （当初用 Pith docx-engine 的代码写的，按相对路径 + `.json`），可用 `ENGINE_WORD_BASELINE` 另指。
//!
//! 每份 .docx 核对：认得出、打得开；读进来不改直接写回，每个部件的原压缩字节和解压后的字节都和原文件一样，
//! 写出的文件和 Pith 的对照逐字节一样；每个 XML 部件解析后原样写回。
//! `outline`、`doc_text`、`verify::snapshot`、计划预览和 Pith 的对照逐字段一样；「读」的编号和纯文字和
//! `outline` 一样，脚注、页眉页脚、批注都读得出。.doc 认得出，macOS 上用 textutil 读得出字。
//! 工具包：`word_read` 照 `next` 一页页读完，段落不重不漏，脚注、批注合起来一条不少；
//! 从每份文件里挑段落截一句去 `word_find`，要在原处找到；`word_outline` 出得来。
//! 段落的稳定编号：分页读的和整份读的一样、一份文件里不重。
//!
//! 排版（`real_format`）：`<ENGINE_WORD_REAL>/real-thesis/format-cases.json` 的每个用例（论文、规范、计划）
//! 用本引擎排一遍，和 `<对照>/v0.4/format/`（Pith docx-engine 的代码写的）比：排出的文件逐字节一样，报告、
//! 保真问题、规范核对、只检查的项都一样。
//!
//!   ENGINE_WORD_REAL=local cargo test --test real real_format -- --ignored --nocapture
//!
//! 三个工具（`real_tools`）：`word_format` 照 `format-cases.json` 排十次，交回的文件和对照逐字节一样；
//! `word_count` 五项都数得出；`word_style` 每份论文跑三组（`format_cases::style_runs`），读回来文字一字不差、
//! 段落数不变。改好的文件存到 `local/tmp/word/word-style/`，给 `tests/word_app.rs` 拿去让 Word 打开。
//!
//!   ENGINE_WORD_REAL=local cargo test --test real real_tools -- --ignored --nocapture
//!
//! 新补的几样（`real_extras`）：`<ENGINE_WORD_REAL>/real-thesis/extras-cases.json` 的每个用例
//! （两份论文按带新补几样的规范排；公开样本只排目录和编号公式）排一遍：保真全过、规范核对全符合，
//! 排出的文件存到 `local/tmp/word/extras/`，给 `tests/word_app.rs` 拿去让 Word 打开、更新域。
//!
//!   ENGINE_WORD_REAL=local cargo test --test real real_extras -- --ignored --nocapture
//!
//! 全文字数（`real_word_count`）：`<ENGINE_WORD_REAL>/checks/word-counts.json` 里每份文件 Word 自己数的
//! 字数（`local/word/checks/word_counts.py` 借本机 Word 数的），引擎数的要一字不差。
//!
//!   ENGINE_WORD_REAL=local cargo test --test real real_word_count -- --ignored --nocapture
//!
//! 公式读成 LaTeX（`real_math`）：每份 .docx 的每个公式都读得出、不崩，正文里的 `m:oMath` 一个不漏，
//! LaTeX 的花括号、`\left`/`\right`、`\begin`/`\end` 配得上；读不准的列出来。全部公式写进
//! `local/word/math-real.md` 给人看（同名覆盖）。
//!
//!   ENGINE_WORD_REAL=local cargo test --release --features samples --test real real_math -- --ignored --nocapture
//!
//! 公式反着写回去（`real_math_roundtrip`）：每个读得准（unsure 为空、LaTeX 非空）的 Word 公式，
//! `math::compile(LaTeX)` 写成 OMML 再读回来，记号和原来的 LaTeX 一样；失败的全列出来。只读，不往目录里写东西。
//!
//!   ENGINE_WORD_REAL=local cargo test --release -p engine-word --features samples --test real real_math_roundtrip -- --ignored --nocapture
//!
//! 批注、修订（`real_review`）：每份 .docx——挑几段用 `word_edit` 写成修订，再用 `word_revise` 全部接受
//! （= 直接改的结果）、全部拒绝（= 原文）；本来带修订的再整份全部接受、全部拒绝一遍；加三条批注、回复一条、
//! 标解决一条、删一条，读回来条数对、正文一字不差。只读，不往目录里写东西。
//!
//!   ENGINE_WORD_REAL=local cargo test --release -p engine-word --features samples --test real real_review -- --ignored --nocapture
//!
//! 两份对比（`real_compare`）：每份 .docx（带修订的先全部接受）当旧稿，用 `edit::apply` 改一段的字、
//! 删一段、加一段当新稿，`compare::run` 对比（自己的核对在里面）；另用 `revise::apply` 全部接受 = 新稿、全部拒绝 =
//! 旧稿；自己和自己比没有修订。只读，不往目录里写东西。
//!
//!   ENGINE_WORD_REAL=local cargo test --release -p engine-word --features samples --test real real_compare -- --ignored --nocapture
//!
//! 图片（`real_images`）：每份 .docx 列出图片；正文中间一段后面插一张带图题的、换第一张能改的、
//! 删中间一张能改的，每次都过 `word_image` 自己的核对，读回来张数对。只读，不往目录里写东西。
//!
//!   ENGINE_WORD_REAL=local cargo test --release -p engine-word --features samples --test real real_images -- --ignored --nocapture
//!
//! 域重算（`real_fields`）：每份 .docx 跑 `fields::refresh`，数算了的域里和存着的不一样的几处、逐处打出来，
//! 重算出错、第二遍还改的算不对。只读。
//!
//!   ENGINE_WORD_REAL=local cargo test --release -p engine-word --features samples --test real real_fields -- --ignored --nocapture
//!
//! 正文以外（`real_places`）：每份 .docx 的脚注、尾注、页眉页脚、文本框各挑几个，在里面核对新批注被拒绝、
//! 插表、插图、加书签再从正文引用它；每次都过工具自己的核对，不许报 `verify_failed`、`bad_doc`，正文的字一字不差。只读。
//!
//!   ENGINE_WORD_REAL=local cargo test --release -p engine-word --features samples --test real real_places -- --ignored --nocapture
//!
//! 文本框里的字（`real_boxes`）：每份 .docx 的每个能改的文本框段、锚着文本框的段都加两个字，直接改一遍、写成修订
//! 一遍，过 `word_edit` 自己的核对；读回来说好的都改了、别的段一字不差、兼容副本和正本一样。只读。
//!
//!   ENGINE_WORD_REAL=local cargo test --release -p engine-word --features samples --test real real_boxes -- --ignored --nocapture
//!
//! 脚注、尾注（`real_notes`）：每份 .docx 在正文两段各加一条脚注、加一条尾注，改脚注 1、删最后一条脚注，
//! 每次都过 `word_note` 自己的核对，读回来条数对。只读，改好的几份存到 `local/tmp/word/notes/`。
//!
//!   ENGINE_WORD_REAL=local cargo test --release -p engine-word --features samples --test real real_notes -- --ignored --nocapture

use std::io::{Cursor, Read};
use std::path::{Path, PathBuf};

use engine_word::Cancel;
use engine_word::package::Package;
use engine_word::plan::Plan;
use engine_word::read::{Parts, ReadOptions};
use engine_word::{Document, Error, Format, legacy, outline, sniff, verify, xml};
use serde_json::Value;
use zip::ZipArchive;

mod format_cases;

mod common;
use common::hex;

/// Pith `tests/outline.rs` 里的计划，对照的 preview 是用它生成的
const PLAN: &str = r#"{
  "style_map": { "Normal (Web)": "Normal", "p1": "Normal" },
  "paragraph_rules": [ { "pattern": "^(图|表)\\s*\\d+(\\s|：)", "max_chars": 40, "style": "caption" } ],
  "protect_sections": [1]
}"#;

fn files(dir: &Path, skip: &Path, out: &mut Vec<PathBuf>) {
    let mut entries: Vec<PathBuf> = std::fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .collect();
    entries.sort();
    for p in entries {
        let name = p.file_name().unwrap().to_string_lossy().to_string();
        // 引擎自己生成的（Word 核对、各版本的中间产物、临时的）不是真实副本
        let generated = p.is_dir() && matches!(name.as_str(), "word-check" | "runs" | "tmp");
        if p == skip || generated || name.starts_with('.') || name.starts_with("~$") {
            continue;
        }
        // 文件夹式的 Pages 包算一份文件
        if p.is_dir() && p.extension().is_none_or(|x| x != "pages") {
            files(&p, skip, out);
        } else {
            out.push(p);
        }
    }
}

/// 每个部件：(名字, CRC, 原压缩字节)
fn raw_entries(bytes: &[u8]) -> Vec<(String, u32, Vec<u8>)> {
    let mut z = ZipArchive::new(Cursor::new(bytes)).unwrap();
    (0..z.len())
        .filter_map(|i| {
            let mut f = z.by_index_raw(i).unwrap();
            if f.is_dir() {
                return None;
            }
            let mut raw = Vec::new();
            f.read_to_end(&mut raw).unwrap();
            Some((f.name().unwrap().into_owned(), f.crc32(), raw))
        })
        .collect()
}

fn check_docx(bytes: &[u8], base: Option<&Value>, problems: &mut Vec<String>) -> String {
    if sniff(bytes) != Format::Docx {
        problems.push(format!("认成了 {:?}", sniff(bytes)));
    }
    if let Err(e) = Document::open(bytes) {
        problems.push(format!("打不开：{e}（{:?}）", e.detail()));
    }
    let pkg = match Package::read(bytes) {
        Ok(p) => p,
        Err(e) => {
            problems.push(format!("读不了包：{e}"));
            return String::new();
        }
    };
    let written = pkg.write().unwrap();
    let back = Package::read(&written).unwrap();
    let same_data = back.entries.len() == pkg.entries.len()
        && back
            .entries
            .iter()
            .zip(&pkg.entries)
            .all(|(a, b)| a.name == b.name && a.data == b.data);
    if !same_data {
        problems.push("写回后部件内容变了".into());
    }
    if raw_entries(&written) != raw_entries(bytes) {
        problems.push("写回后部件的原压缩字节变了".into());
    }
    let mut xml_parts = 0;
    for e in pkg
        .entries
        .iter()
        .filter(|e| e.name.ends_with(".xml") || e.name.ends_with(".rels"))
    {
        let Ok(s) = std::str::from_utf8(&e.data) else {
            problems.push(format!("{} 不是 UTF-8", e.name));
            continue;
        };
        match xml::parse(s) {
            Ok(d) if d.to_xml() == s => xml_parts += 1,
            Ok(_) => problems.push(format!("{} 解析后写回不一样", e.name)),
            Err(err) => problems.push(format!("{} 解析失败：{:?}", e.name, err.detail())),
        }
    }
    let mut note = format!("{} 个部件，{xml_parts} 个 XML 原样写回", pkg.entries.len());
    match base {
        None => note.push_str("；没有对照"),
        Some(b) => {
            let want: Vec<(String, String)> = b["parts"]
                .as_array()
                .unwrap()
                .iter()
                .map(|p| (p[0].as_str().unwrap().into(), p[1].as_str().unwrap().into()))
                .collect();
            let got: Vec<(String, String)> = pkg
                .entries
                .iter()
                .map(|e| (e.name.clone(), hex(&e.data)))
                .collect();
            if got != want {
                problems.push("部件和 Pith 的对照不一样".into());
            }
            if hex(&written) != b["roundtrip"]["sha256"] {
                problems.push("写回的文件和 Pith 的对照不一样".into());
            }
            note.push_str(if hex(&written) == hex(bytes) {
                "；写回和原文件逐字节一样"
            } else {
                "；写回和原文件的压缩包外壳不同、部件一样"
            });
            // 结构摘要、纯文字、快照、预览逐字段一样
            let o = outline::read(&pkg).unwrap();
            let plan = Plan::from_json(PLAN).unwrap();
            for (what, got) in [
                ("outline", serde_json::to_value(&o).unwrap()),
                ("doc_text", Value::String(outline::doc_text(&pkg).unwrap())),
                (
                    "snapshot",
                    serde_json::to_value(verify::snapshot(&pkg).unwrap()).unwrap(),
                ),
                (
                    "preview",
                    serde_json::to_value(outline::preview(&o, &plan)).unwrap(),
                ),
            ] {
                if got != b[what] {
                    problems.push(format!("{what} 和 Pith 的对照不一样"));
                }
            }
        }
    }
    // 读
    if let Ok(doc) = Document::open(bytes) {
        let o = doc.outline().unwrap();
        let r = doc
            .read(&ReadOptions {
                parts: Parts::ALL,
                view: engine_word::View::Marked,
                ..ReadOptions::ALL
            })
            .unwrap();
        let same = r.paras.len() == o.paragraphs.len()
            && r.paras
                .iter()
                .zip(&o.paragraphs)
                .all(|(p, q)| p.para == q.index && p.plain == q.text && p.style == q.style);
        if !same {
            problems.push("读的编号或文字和 outline 不一样".into());
        }
        let fixed = r
            .paras
            .iter()
            .filter(|p| p.fixed.is_some_and(|f| f != "空段"))
            .count();
        let _ = std::fmt::Write::write_fmt(
            &mut note,
            format_args!(
                "；读 {} 段（不能改 {fixed}）、表格 {}、脚注 {}、页眉页脚 {}、批注 {}，{} 字",
                r.total,
                o.tables,
                r.counts.footnotes + r.counts.endnotes,
                r.counts.headers,
                r.counts.comments,
                r.to_text().chars().count()
            ),
        );
    }
    note
}

/// 工具包在真实文件上跑一遍
fn check_tools(f: &Path, problems: &mut Vec<String>) -> String {
    use engine_core::call::LocalHost;
    use serde_json::json;
    let host = LocalHost { yes: false };
    let cancel = Cancel::new();
    let ctx = host.ctx(&cancel);
    let file = f.to_str().unwrap();
    let call = |name: &str, args: Value| engine_word::tools::call(name, &args, &ctx);
    // 一页页读完
    let mut args = json!({ "file": file });
    let (mut seen, mut notes, mut pages) = (Vec::new(), Vec::new(), 0);
    let mut keys: Vec<String> = Vec::new();
    let mut total;
    let mut paras: Vec<(u64, String, Value)> = Vec::new();
    loop {
        let out = match call("word_read", args.clone()) {
            Ok(o) => o,
            Err(e) => {
                problems.push(format!("word_read：{}（{}）", e.message, e.kind));
                return String::new();
            }
        };
        pages += 1;
        total = out.data["total"].as_u64().unwrap();
        for p in out.data["paras"].as_array().unwrap() {
            let n = p["para"].as_u64().unwrap();
            seen.push(n);
            keys.push(p["key"].as_str().unwrap_or("").to_string());
            let mut container = p["container"].clone();
            container["copy"] = p["copy"].clone();
            paras.push((n, p["plain"].as_str().unwrap().to_string(), container));
        }
        for k in ["notes", "comments"] {
            for p in out.data[k].as_array().unwrap() {
                notes.push(p["label"].as_str().unwrap().to_string());
            }
        }
        match out.next {
            Some(n) => args
                .as_object_mut()
                .unwrap()
                .extend(n.as_object().unwrap().clone()),
            None => break,
        }
        if pages > 10_000 {
            problems.push("word_read 读不完".into());
            break;
        }
    }
    if seen != (1..=total).collect::<Vec<_>>() {
        problems.push("word_read 一页页读下来段落有重有漏".into());
    }
    if let Ok(doc) = Document::open(&std::fs::read(f).unwrap_or_default()) {
        let all = doc
            .read(&ReadOptions {
                parts: Parts::ALL,
                ..ReadOptions::ALL
            })
            .unwrap();
        // 段落的稳定编号：分页读的和整份读的一样，一份文件里不重，就是按纯文字算的那份
        let whole: Vec<String> = all.paras.iter().map(|p| p.key.clone()).collect();
        let plains = all.paras.iter().map(|p| p.plain.as_str());
        if keys != whole || whole != engine_core::stable_id::assign(plains) {
            problems.push("分页读的段落编号 key 和整份读的不一样".into());
        }
        let mut uniq = whole.clone();
        uniq.sort();
        uniq.dedup();
        if uniq.len() != whole.len() {
            problems.push("段落编号 key 有重复".into());
        }
        let mut want: Vec<String> = all
            .notes
            .iter()
            .chain(&all.comments)
            .map(|p| p.label.clone())
            .collect();
        let mut got = notes.clone();
        want.sort();
        got.sort();
        if got != want {
            problems.push(format!(
                "分页读的脚注、批注 {} 条，整份读 {} 条",
                got.len(),
                want.len()
            ));
        }
    }
    // 挑段落截一句去找：要在原处找到
    let mut seed: u64 = 0x2545_F491_4F6C_DD1D ^ total;
    let mut pick = || {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        seed
    };
    // 兼容副本（`copy`，文本框在 `mc:Fallback` 里的那一份）find 跳过、命中落在原来那份上，不拿来截句
    let candidates: Vec<&(u64, String, Value)> = paras
        .iter()
        .filter(|(_, t, c)| t.trim().chars().count() >= 16 && c["copy"] != json!(true))
        .collect();
    let (mut tried, mut found) = (0, 0);
    for _ in 0..candidates.len().min(20) {
        let (n, text, container) = candidates[pick() as usize % candidates.len()];
        let chars: Vec<char> = text.chars().collect();
        let len = 12.min(chars.len());
        let start = pick() as usize % (chars.len() - len + 1);
        let q: String = chars[start..start + len].iter().collect();
        if q.trim().chars().count() < 6 {
            continue;
        }
        tried += 1;
        match call(
            "word_find",
            json!({ "file": file, "query": q, "max_hits": 100 }),
        ) {
            Ok(out) => {
                let hits = out.data["hits"].as_array().unwrap();
                if hits.iter().any(|h| {
                    h["location"]["para"] == json!(n)
                        && h["location"]["in"] == container["in"]
                        && h["how"] == "phrase"
                }) {
                    found += 1;
                } else {
                    problems.push(format!("第 {n} 段的「{q}」没在原处找到"));
                }
            }
            Err(e) => problems.push(format!("word_find：{}", e.message)),
        }
    }
    let outline = match call("word_outline", json!({ "file": file })) {
        Ok(o) => format!("标题 {}", o.data["headings_total"]),
        Err(e) => {
            problems.push(format!("word_outline：{}", e.message));
            String::new()
        }
    };
    format!("；工具：读 {pages} 页、{total} 段，找 {found}/{tried}，{outline}")
}

/// 旧格式和 Pages 读得出字（macOS）。同名的 .txt（Pith 以前用 textutil 转的）在的话，读出来要逐字一样；
/// Pages 导出的 .docx 要打得开、读得了。
fn check_legacy(f: &Path, list: &[PathBuf], problems: &mut Vec<String>) -> String {
    if !cfg!(target_os = "macos") {
        return "不是 macOS，跳过".into();
    }
    let t = match legacy::text_at(f, &Cancel::new()) {
        Ok(t) => t,
        Err(e) => {
            problems.push(format!("读不出字：{e}（{:?}）", e.detail()));
            return String::new();
        }
    };
    if t.text.trim().is_empty() {
        problems.push("读出来是空的".into());
    }
    let mut note = format!("{:?}，读出 {} 字", t.format, t.text.chars().count());
    let stem = f.file_stem().unwrap().to_string_lossy().to_string();
    if let Some(txt) = list.iter().find(|p| {
        p.file_name()
            .is_some_and(|n| n.to_string_lossy() == format!("{stem}.txt"))
    }) {
        if std::fs::read_to_string(txt).unwrap() == t.text {
            note.push_str("，和同名 .txt 逐字一样");
        } else {
            problems.push("和同名 .txt 不一样".into());
        }
    }
    if t.format == Format::Pages {
        match legacy::pages_to_docx_at(f, &Cancel::new()).and_then(|d| Document::open(&d)) {
            Ok(doc) => {
                let r = doc.read(&ReadOptions::default()).unwrap();
                note.push_str(&format!("，导出的 .docx 读出 {} 段", r.total));
            }
            Err(e) => problems.push(format!("导出的 .docx 打不开：{e}")),
        }
    }
    note
}

#[test]
#[ignore = "真实副本只在本机：ENGINE_WORD_REAL=<目录>"]
fn real_files() {
    let Some(root) = std::env::var_os("ENGINE_WORD_REAL").map(PathBuf::from) else {
        panic!("先设 ENGINE_WORD_REAL=<放真实副本的目录>");
    };
    let baseline = std::env::var_os("ENGINE_WORD_BASELINE")
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("baseline"));
    let mut list = Vec::new();
    files(&root, &baseline, &mut list);
    let mut failed = 0;
    let mut docx = 0;
    for f in &list {
        let rel = f.strip_prefix(&root).unwrap();
        let ext = f
            .extension()
            .map(|x| x.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        let mut problems = Vec::new();
        let mut note = match ext.as_str() {
            "docx" | "docm" | "dotx" | "dotm" => {
                let bytes = std::fs::read(f).unwrap();
                docx += 1;
                let base: Option<Value> =
                    std::fs::read_to_string(baseline.join(format!("{}.json", rel.display())))
                        .ok()
                        .map(|s| serde_json::from_str(&s).unwrap());
                check_docx(&bytes, base.as_ref(), &mut problems)
            }
            "doc" => {
                let bytes = std::fs::read(f).unwrap();
                if sniff(&bytes) != Format::Doc {
                    problems.push(format!("认成了 {:?}", sniff(&bytes)));
                }
                if !matches!(
                    Document::open(&bytes),
                    Err(Error::NotDocx { found: Format::Doc })
                ) {
                    problems.push("应报旧版 .doc".into());
                }
                check_legacy(f, &list, &mut problems)
            }
            "pages" => check_legacy(f, &list, &mut problems),
            _ => continue,
        };
        if cfg!(target_os = "macos") || !matches!(ext.as_str(), "doc" | "pages") {
            note.push_str(&check_tools(f, &mut problems));
        }
        if problems.is_empty() {
            println!("✓ {}：{note}", rel.display());
        } else {
            failed += 1;
            println!("✗ {}：{}", rel.display(), problems.join("；"));
        }
    }
    println!("共 {} 份（.docx {docx} 份），不过 {failed} 份", list.len());
    assert!(docx > 0, "{} 下没找到 .docx", root.display());
    assert_eq!(failed, 0);
}

#[test]
#[ignore = "真实副本只在本机：ENGINE_WORD_REAL=<目录>"]
fn real_format() {
    let Some(root) = std::env::var_os("ENGINE_WORD_REAL").map(PathBuf::from) else {
        panic!("先设 ENGINE_WORD_REAL=<放真实副本的目录>");
    };
    let baseline = std::env::var_os("ENGINE_WORD_BASELINE")
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("baseline"));
    let t = format_cases::check_all(
        &root.join("real-thesis/format-cases.json"),
        &baseline.join("v0.4/format"),
        &|d: &str| panic!("真实副本的用例不该用样本 {d}"),
    );
    for n in &t.same {
        println!("✓ {n}：和 Pith 逐字节一样");
    }
    for p in &t.problems {
        println!("✗ {p}");
    }
    assert!(t.problems.is_empty());
    assert_eq!(t.same.len(), 10, "{:?}", t.same);
}

#[test]
#[ignore = "真实副本只在本机：ENGINE_WORD_REAL=<目录>"]
fn real_tools() {
    use engine_core::call::AttachmentContent;
    use engine_core::call::LocalHost;
    let Some(root) = std::env::var_os("ENGINE_WORD_REAL").map(PathBuf::from) else {
        panic!("先设 ENGINE_WORD_REAL=<放真实副本的目录>");
    };
    let baseline = std::env::var_os("ENGINE_WORD_BASELINE")
        .map(PathBuf::from)
        .unwrap_or_else(|| root.join("baseline"));
    let host = LocalHost { yes: false };
    let cancel = Cancel::new();
    let call = |name: &str, args: &Value| engine_word::tools::call(name, args, &host.ctx(&cancel));
    let bytes_of = |out: &engine_core::call::Output| match &out.attachments[0].content {
        AttachmentContent::Bytes(b) => b.clone(),
        _ => panic!("附件应是字节"),
    };
    let thesis = root.join("real-thesis");
    let cases: Value =
        serde_json::from_slice(&std::fs::read(thesis.join("format-cases.json")).unwrap()).unwrap();
    let mut failed = Vec::new();
    // word_format：和 Pith 的对照逐字节一样
    for c in cases["cases"].as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        let text = |k: &str| -> Value {
            c[k].as_str().map_or(Value::Null, |f| {
                serde_json::from_slice(&std::fs::read(thesis.join(f)).unwrap()).unwrap()
            })
        };
        let file = thesis.join(c["file"].as_str().unwrap());
        let args = serde_json::json!({ "file": file.to_string_lossy(), "spec": text("spec"), "plan": text("plan") });
        match call("word_format", &args) {
            Ok(out) => {
                let want =
                    std::fs::read(baseline.join(format!("v0.4/format/{name}.docx"))).unwrap();
                if bytes_of(&out) == want && out.data["failed"] == 0 {
                    println!("✓ word_format {name}：和 Pith 逐字节一样，规范核对全符合");
                } else {
                    failed.push(format!(
                        "word_format {name}：和对照不一样或有不符合的项（{}）",
                        out.data["failed"]
                    ));
                }
            }
            Err(e) => failed.push(format!("word_format {name}：{e:?}")),
        }
    }
    let out_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../local/tmp/word/word-style");
    std::fs::create_dir_all(&out_dir).unwrap();
    for (stem, short) in [("毕业论文_终稿", "final"), ("毕业论文_完整稿_1.0", "draft")]
    {
        let file = thesis.join(format!("src/{stem}.docx"));
        let path = file.to_string_lossy().to_string();
        // word_count：五项
        match call("word_count", &serde_json::json!({ "file": path })) {
            Ok(out) => {
                let items = out.data["items"].as_array().unwrap();
                let shown: Vec<String> = items
                    .iter()
                    .map(|i| {
                        format!(
                            "{} {}",
                            i["label"].as_str().unwrap(),
                            i["value"].as_str().unwrap()
                        )
                    })
                    .collect();
                if items.iter().any(|i| i["ok"].is_null()) {
                    failed.push(format!(
                        "word_count {short}：有没数出来的：{}",
                        shown.join("、")
                    ));
                } else {
                    println!("✓ word_count {short}：{}", shown.join("、"));
                }
            }
            Err(e) => failed.push(format!("word_count {short}：{e:?}")),
        }
        // 摘要字数的两种数法：都数得出，报两个数
        let abs = |method: &str| {
            call(
                "word_count",
                &serde_json::json!({ "file": path, "items": [{ "kind": "abstract_zh_chars", "method": method }] }),
            )
            .ok()
            .and_then(|o| o.data["items"][0]["value"].as_str().map(String::from))
        };
        match (abs("pith"), abs("word")) {
            (Some(p), Some(w)) if p != "没找到" && w != "没找到" => {
                println!("✓ word_count {short} 摘要：pith {p}、word {w}")
            }
            other => failed.push(format!("word_count {short} 摘要两种数法：{other:?}")),
        }
        // word_style：几组，读回来文字一字不差
        let before = Document::open(&std::fs::read(&file).unwrap()).unwrap();
        let (text0, paras0) = (
            before.text().unwrap(),
            before.outline().unwrap().paragraphs.len(),
        );
        for (run, args) in format_cases::style_runs() {
            let mut args = args.clone();
            args["file"] = Value::String(path.clone());
            match call("word_style", &args) {
                Ok(out) => {
                    let bytes = bytes_of(&out);
                    let after = Document::open(&bytes).unwrap();
                    let same = after.text().unwrap() == text0
                        && after.outline().unwrap().paragraphs.len() == paras0;
                    if same {
                        std::fs::write(out_dir.join(format!("{short}-{run}.docx")), &bytes)
                            .unwrap();
                        println!(
                            "✓ word_style {short} {run}：{} 项核对都生效，清掉 run {} 处、段落 {} 处，页面 {} 节",
                            out.data["checks"].as_array().unwrap().len(),
                            out.data["runs_cleaned"],
                            out.data["paragraphs_cleaned"],
                            out.data["sections"]
                        );
                    } else {
                        failed.push(format!(
                            "word_style {short} {run}：读回来的文字或段落数变了"
                        ));
                    }
                }
                Err(e) => failed.push(format!("word_style {short} {run}：{e:?}")),
            }
        }
    }
    for f in &failed {
        println!("✗ {f}");
    }
    assert!(failed.is_empty());
}

/// 全文（连表格、文本框）有几段像「两个公式中间有字」「手打点线」「Word 自己的编号写法」的编号公式
fn equation_shapes(pkg: &engine_word::package::Package) -> (usize, usize, usize) {
    use engine_word::equation_numbers as eq;
    let xml = pkg.get_str("word/document.xml").unwrap();
    let doc = roxmltree::Document::parse_with_options(
        &xml,
        roxmltree::ParsingOptions {
            allow_dtd: true,
            ..Default::default()
        },
    )
    .unwrap();
    let mut n = (0, 0, 0);
    for p in doc.descendants().filter(|x| {
        x.tag_name().name() == "p" && x.tag_name().namespace() == Some(engine_word::NS_W)
    }) {
        let toks = eq::tokens(p);
        n.0 += usize::from(eq::number_words(&toks).is_some());
        n.1 += usize::from(eq::number_leader(&toks).is_some());
        n.2 += usize::from(eq::native_number(p).is_some());
    }
    n
}

#[test]
#[ignore = "真实副本只在本机：ENGINE_WORD_REAL=<目录>"]
fn real_extras() {
    let Some(root) = std::env::var_os("ENGINE_WORD_REAL").map(PathBuf::from) else {
        panic!("先设 ENGINE_WORD_REAL=<放真实副本的目录>");
    };
    let cases: Value =
        serde_json::from_slice(&std::fs::read(root.join("real-thesis/extras-cases.json")).unwrap())
            .unwrap();
    let out = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../local/tmp/word/extras");
    std::fs::create_dir_all(&out).unwrap();
    let mut failed = Vec::new();
    for c in cases["cases"].as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        let read = |k: &str| {
            c[k].as_str()
                .map(|f| std::fs::read_to_string(root.join(f)).unwrap())
        };
        let spec = engine_word::spec::Spec::from_json(&read("spec").unwrap()).unwrap();
        let plan = read("plan").map_or_else(Plan::default, |p| Plan::from_json(&p).unwrap());
        let doc = Document::open(&std::fs::read(root.join(c["file"].as_str().unwrap())).unwrap())
            .unwrap();
        let looks = equation_shapes(doc.package());
        let done = match engine_word::format::run(&doc, &spec, &plan) {
            Ok(d) => d,
            Err(e) => {
                println!("✗ {name}：{e}");
                failed.push(name.to_string());
                continue;
            }
        };
        let st = done.report.structure.as_ref();
        let toc = st
            .and_then(|s| s.toc.as_ref())
            .map_or("目录没动".to_string(), |t| {
                format!(
                    "目录{}（{} 条，带编号 {}，加书签 {}）",
                    if t.action == "generated" {
                        "新生成"
                    } else {
                        "更新"
                    },
                    t.entries,
                    t.numbered_headings,
                    t.bookmarks_added
                )
            });
        // 别的几个正文目录、换成复杂域的、夹着分节符的
        let toc = match st.map(|s| &s.more_tocs).filter(|m| !m.is_empty()) {
            Some(m) => format!(
                "{toc}，另 {} 个目录（{} 条，换成复杂域 {}，分节符 {}）",
                m.len(),
                m.iter().map(|t| t.entries).sum::<usize>(),
                m.iter().filter(|t| t.converted).count(),
                m.iter().map(|t| t.section_breaks).sum::<usize>()
            ),
            None => toc,
        };
        let eq = st.map_or(String::from("0"), |s| {
            format!(
                "{}（下一段 {}、表格 {}、中间有字 {}、点线 {} 删 {} 字；Word 自己排 {}；全文连文本框像的：中间有字 {}、点线 {}、Word 自己排 {}）",
                s.equations.len(),
                s.equations_hidden.len(),
                s.equations_table.len(),
                s.equations_words.len(),
                s.equations_leader.len(),
                s.equations_leader.iter().map(|x| x.1).sum::<usize>(),
                s.equations_native.len(),
                looks.0,
                looks.1,
                looks.2
            )
        });
        let more = st.map_or(String::new(), |s| {
            format!(
                "，三线表 {} 个（四线表 {:?}），表注 {:?}（不紧跟 {:?}），分隔线 {}（接续分隔线{}）",
                s.three_line.len(),
                s.four_line,
                s.table_notes,
                s.table_notes_loose,
                s.footnote_separator.as_deref().unwrap_or("没改"),
                if s.footnote_continuation { "跟着改" } else { "没动" }
            )
        });
        let notes: Vec<&String> = st.map(|s| s.notes.iter().collect()).unwrap_or_default();
        let bad: Vec<String> = done
            .checks
            .iter()
            .filter(|c| !c.ok)
            .map(|c| format!("{}：{}", c.item, c.detail))
            .collect();
        if let Some(b) = &done.bytes {
            std::fs::write(out.join(format!("{name}.docx")), b).unwrap();
        }
        if done.problems.is_empty() && bad.is_empty() {
            println!(
                "✓ {name}：{toc}，编号公式 {eq} 段{more}{}",
                if notes.is_empty() {
                    String::new()
                } else {
                    format!("；提示 {notes:?}")
                }
            );
        } else {
            println!(
                "✗ {name}：{toc}，编号公式 {eq} 段{more}；保真 {:?}；不符合 {bad:?}；提示 {notes:?}",
                done.problems
                    .iter()
                    .map(|p| format!("{} {} {}", p.part, p.kind, p.detail))
                    .collect::<Vec<_>>()
            );
            failed.push(name.to_string());
        }
    }
    assert!(failed.is_empty(), "{failed:?}");
}

#[test]
#[ignore = "真实副本只在本机：ENGINE_WORD_REAL=<目录>"]
fn real_word_count() {
    let Some(root) = std::env::var_os("ENGINE_WORD_REAL").map(PathBuf::from) else {
        panic!("先设 ENGINE_WORD_REAL=<放真实副本的目录>");
    };
    let want: std::collections::BTreeMap<String, usize> = serde_json::from_slice(
        &std::fs::read(root.join("checks/word-counts.json"))
            .expect("先用 local/checks/word_counts.py 借 Word 数一遍"),
    )
    .unwrap();
    let mut bad = Vec::new();
    for (rel, w) in &want {
        let Ok(bytes) = std::fs::read(root.join(rel)) else {
            println!("- {rel}：文件不在了，跳过");
            continue;
        };
        let pkg = Package::read(&bytes).unwrap();
        let (n, _) = engine_word::wordcount::document(&pkg).unwrap();
        if n == *w {
            println!("✓ {rel}：{n}");
        } else {
            println!("✗ {rel}：Word {w}，引擎 {n}");
            bad.push(rel.clone());
        }
    }
    println!("共 {} 份，不对 {} 份", want.len(), bad.len());
    assert!(!want.is_empty() && bad.is_empty(), "{bad:?}");
}

/// LaTeX 配不配得上：花括号（不算 `\{`）、`\left`/`\right`、`\begin`/`\end`
fn latex_balanced(s: &str) -> Result<(), String> {
    let toks = engine_word::math::tokens(s);
    let mut depth = 0i64;
    for t in &toks {
        match t.as_str() {
            "{" => depth += 1,
            "}" => {
                depth -= 1;
                if depth < 0 {
                    return Err("花括号多了右边的".into());
                }
            }
            _ => {}
        }
    }
    let n = |x: &str| toks.iter().filter(|t| *t == x).count();
    if depth != 0 {
        return Err("花括号没配上".into());
    }
    if n("\\left") != n("\\right") {
        return Err("\\left、\\right 没配上".into());
    }
    if n("\\begin") != n("\\end") {
        return Err("\\begin、\\end 没配上".into());
    }
    Ok(())
}

#[test]
#[ignore = "真实副本只在本机：ENGINE_WORD_REAL=<目录>"]
fn real_math() {
    use engine_word::math::{self, Kind};
    let Some(root) = std::env::var_os("ENGINE_WORD_REAL").map(PathBuf::from) else {
        panic!("先设 ENGINE_WORD_REAL=<放真实副本的目录>");
    };
    let mut list = Vec::new();
    files(&root, &root.join("baseline"), &mut list);
    let (mut omml, mut ole, mut unsure_n) = (0, 0, 0);
    let mut bad = Vec::new();
    let mut report = String::from("# v0.5.0 真实副本的公式（`real_math` 写的）\n");
    let mut unsure_examples: Vec<String> = Vec::new();
    for f in list
        .iter()
        .filter(|f| f.extension().is_some_and(|x| x == "docx"))
    {
        let rel = f.strip_prefix(&root).unwrap().display().to_string();
        let bytes = std::fs::read(f).unwrap();
        let Ok(doc) = Document::open(&bytes) else {
            continue;
        };
        let found = match math::list(&doc) {
            Ok(x) => x,
            Err(e) => {
                bad.push(format!("{rel}：列不出公式：{e}"));
                continue;
            }
        };
        // 正文里的 m:oMath（不算兼容副本、公式里套的）一个不漏
        let xml = doc.package().get_str(doc.main_part()).unwrap();
        let tree = roxmltree::Document::parse_with_options(
            &xml,
            roxmltree::ParsingOptions {
                allow_dtd: true,
                ..Default::default()
            },
        )
        .unwrap();
        let in_body = tree
            .descendants()
            .filter(|n| {
                n.tag_name().name() == "oMath"
                    && n.tag_name().namespace() == Some(engine_word::NS_M)
            })
            .filter(|n| {
                !n.ancestors()
                    .skip(1)
                    .any(|a| a.tag_name().name() == "oMath" || a.tag_name().name() == "Fallback")
            })
            .count();
        let n_omml = found.iter().filter(|x| x.kind == Kind::Omml).count();
        if n_omml != in_body {
            bad.push(format!("{rel}：正文 {in_body} 个公式，列出 {n_omml} 个"));
        }
        if found.is_empty() {
            continue;
        }
        let _ = std::fmt::Write::write_fmt(&mut report, format_args!("\n## {rel}\n\n"));
        for x in &found {
            match x.kind {
                Kind::Omml => {
                    omml += 1;
                    if let Err(e) = latex_balanced(&x.latex) {
                        bad.push(format!("{rel} 公式 {}：{e}：{}", x.index, x.latex));
                    }
                    if !x.unsure.is_empty() {
                        unsure_n += 1;
                        if unsure_examples.len() < 10 {
                            unsure_examples.push(format!("{rel} 公式 {}：{:?}", x.index, x.unsure));
                        }
                    }
                }
                Kind::Ole => ole += 1,
            }
            let _ = std::fmt::Write::write_fmt(
                &mut report,
                format_args!(
                    "- 公式 {}（{}{}{}）：{}{}\n",
                    x.index,
                    x.label,
                    if x.display { "，独立" } else { "" },
                    x.number
                        .as_deref()
                        .map(|n| format!("，编号{n}"))
                        .unwrap_or_default(),
                    match x.kind {
                        Kind::Omml => format!("`${}$`", x.latex),
                        Kind::Ole => format!("{} 对象", x.program.as_deref().unwrap_or("?")),
                    },
                    if x.unsure.is_empty() {
                        String::new()
                    } else {
                        format!(" 读不准：{:?}", x.unsure)
                    }
                ),
            );
        }
        println!(
            "✓ {rel}：公式 {}（嵌入对象 {}）",
            found.len(),
            found.iter().filter(|x| x.kind == Kind::Ole).count()
        );
    }
    let out = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../local/word");
    std::fs::create_dir_all(&out).unwrap();
    std::fs::write(out.join("math-real.md"), &report).unwrap();
    println!("Word 公式 {omml} 个，嵌入对象 {ole} 个，读不准的 {unsure_n} 个");
    for u in &unsure_examples {
        println!("  读不准：{u}");
    }
    for b in &bad {
        println!("✗ {b}");
    }
    assert!(omml > 0 && bad.is_empty(), "{} 处不对", bad.len());
}

#[test]
#[ignore]
fn real_math_roundtrip() {
    use engine_word::math::{self, Kind};
    let Some(root) = std::env::var_os("ENGINE_WORD_REAL").map(PathBuf::from) else {
        panic!("先设 ENGINE_WORD_REAL=<放真实副本的目录>");
    };
    let mut list = Vec::new();
    files(&root, &root.join("baseline"), &mut list);
    let (mut tried, mut ok) = (0, 0);
    let mut bad = Vec::new();
    for f in list
        .iter()
        .filter(|f| f.extension().is_some_and(|x| x == "docx"))
    {
        let rel = f.strip_prefix(&root).unwrap().display().to_string();
        let bytes = std::fs::read(f).unwrap();
        let Ok(doc) = Document::open(&bytes) else {
            continue;
        };
        let Ok(found) = math::list(&doc) else {
            continue;
        };
        for x in found
            .iter()
            .filter(|x| x.kind == Kind::Omml && x.unsure.is_empty() && !x.latex.trim().is_empty())
        {
            tried += 1;
            match math::compile(&x.latex) {
                Ok(w) if math::tokens(&w.latex) == math::tokens(&x.latex) => ok += 1,
                Ok(w) => bad.push(format!(
                    "{rel} 公式 {}：{}\n    读回不一样：{}",
                    x.index, x.latex, w.latex
                )),
                Err(e) => bad.push(format!("{rel} 公式 {}：{}\n    {e}", x.index, x.latex)),
            }
        }
    }
    println!("读得准的 Word 公式 {tried} 个，写回去读回一样的 {ok} 个");
    for b in &bad {
        println!("✗ {b}");
    }
    assert!(tried > 0 && bad.is_empty(), "{} 个往返不了", bad.len());
}

#[test]
#[ignore]
fn real_review() {
    use engine_word::comments::{self, CommentOp, Stamp};
    use engine_word::edit::{self, Edit, Options, Track};
    use engine_word::read::{Reading, View};
    use engine_word::revise::{self, Action, ReviseOps};
    const DATE: &str = "2026-12-08T03:04:05Z";
    const WHO: &str = "engine 验收";
    let Some(root) = std::env::var_os("ENGINE_WORD_REAL").map(PathBuf::from) else {
        panic!("先设 ENGINE_WORD_REAL=<放真实副本的目录>");
    };
    let read = |b: &[u8]| -> Reading {
        Document::open(b)
            .unwrap()
            .read(&ReadOptions {
                parts: Parts::ALL,
                view: View::Marked,
                ..ReadOptions::ALL
            })
            .unwrap()
    };
    let texts = |r: &Reading| -> Vec<String> {
        r.paras
            .iter()
            .chain(&r.notes)
            .chain(&r.headers)
            .map(|p| p.text.clone())
            .collect()
    };
    let plains = |r: &Reading| -> Vec<String> { r.paras.iter().map(|p| p.plain.clone()).collect() };
    let mut list = Vec::new();
    files(&root, &root.join("baseline"), &mut list);
    let (mut docs, mut tracked_paras, mut had_revisions, mut commented) = (0, 0, 0, 0);
    let mut bad: Vec<String> = Vec::new();
    for f in list
        .iter()
        .filter(|f| f.extension().is_some_and(|x| x == "docx"))
    {
        let rel = f.strip_prefix(&root).unwrap().display().to_string();
        let bytes = std::fs::read(f).unwrap();
        let Ok(doc) = Document::open(&bytes) else {
            continue;
        };
        let Ok(before) = doc.read(&ReadOptions {
            parts: Parts::ALL,
            view: View::Marked,
            ..ReadOptions::ALL
        }) else {
            continue;
        };
        docs += 1;
        let mut line = format!("{rel}：");

        // 1. 本来带修订的：整份全部接受、全部拒绝（核对在里面做，过不了会报错）
        if before.counts.revisions > 0 {
            had_revisions += 1;
            for action in [Action::Accept, Action::Reject] {
                let ops = ReviseOps {
                    all: Some(action),
                    ..ReviseOps::default()
                };
                match revise::apply(&doc, &ops) {
                    Ok(out) => {
                        let left = read(&out.bytes).counts.revisions;
                        if left != out.left {
                            bad.push(format!(
                                "{rel}：{action:?} 说剩 {} 条，读回 {left} 条",
                                out.left
                            ));
                        }
                        line += &format!(
                            "原有修订 {} 条 {action:?} 做了 {}、没做 {}；",
                            before.counts.revisions,
                            out.changed.len(),
                            out.rejected.len()
                        );
                    }
                    Err(e) => bad.push(format!("{rel}：原有修订 {action:?}：{e}（{}）", e.kind())),
                }
            }
        }

        // 2. 挑几段写成修订，再全部接受、全部拒绝（只动这次的作者）
        let able: Vec<_> = before
            .paras
            .iter()
            .filter(|p| {
                p.fixed.is_none() && p.locked.is_empty() && p.plain.chars().count() >= 6 && !p.copy
            })
            .collect();
        let step = (able.len() / 12).max(1);
        let edits: Vec<Edit> = able
            .iter()
            .step_by(step)
            .take(12)
            .map(|p| Edit::for_para(p, format!("{}（验收）", p.text)))
            .collect();
        if !edits.is_empty() {
            let opts = Options {
                track: Some(Track {
                    author: WHO.into(),
                    date: DATE.into(),
                }),
            };
            match (
                edit::apply(&doc, &edits),
                edit::apply_with(&doc, &edits, &opts),
            ) {
                (Ok(d), Ok(t)) if !t.changed.is_empty() => {
                    // 直接改能做而写成修订不做的（表格前的段这类）会让两边不一样：只比两边都做了的情形
                    let same_set = d.changed.len() == t.changed.len();
                    tracked_paras += t.changed.len();
                    let tdoc = Document::open(&t.bytes).unwrap();
                    // 文本框里的 `word_revise` 不做：每段正好一条没做，别的照样要全做掉、字对得上
                    let boxed: Vec<usize> = able
                        .iter()
                        .filter(|p| p.container == engine_word::read::Container::TextBox)
                        .map(|p| p.para)
                        .filter(|n| t.changed.iter().any(|c| c.para == *n))
                        .collect();
                    // 框里写了修订的段和它的兼容副本不比字
                    let outside = |mut list: Vec<String>| {
                        for (p, text) in before.paras.iter().zip(&mut list) {
                            let twin = |n: &usize| before.paras[n - 1].plain == p.plain;
                            if boxed.contains(&p.para) || (p.copy && boxed.iter().any(twin)) {
                                text.clear();
                            }
                        }
                        list
                    };
                    for (action, want) in [
                        (Action::Accept, same_set.then(|| texts(&read(&d.bytes)))),
                        (Action::Reject, Some(texts(&before))),
                    ] {
                        let ops = ReviseOps {
                            all: Some(action),
                            author: Some(WHO.into()),
                            ..ReviseOps::default()
                        };
                        match revise::apply(&tdoc, &ops) {
                            Ok(out) => {
                                if out.rejected.len() != boxed.len()
                                    || out.rejected.iter().any(|r| !r.why.contains("文本框"))
                                {
                                    bad.push(format!(
                                        "{rel}：写成修订后 {action:?} 有 {} 条没做（{}）",
                                        out.rejected.len(),
                                        out.rejected.first().map_or("", |r| r.why.as_str())
                                    ));
                                } else if let Some(want) = want
                                    && outside(texts(&read(&out.bytes))) != outside(want)
                                {
                                    bad.push(format!(
                                        "{rel}：写成修订后 {action:?} 的字和预期不一样"
                                    ));
                                }
                            }
                            Err(e) => bad
                                .push(format!("{rel}：写成修订后 {action:?}：{e}（{}）", e.kind())),
                        }
                    }
                    line += &format!("写成修订 {} 段；", t.changed.len());
                }
                (Ok(_), Ok(_)) => {}
                (d, t) => {
                    for (side, r) in [("直接改", d), ("写成修订", t)] {
                        if let Err(e) = r {
                            bad.push(format!("{rel}：{side}改不成：{e:?}"));
                        }
                    }
                }
            }
        }

        // 3. 批注：加三条，再回复一条、标解决一条、删一条
        let stamp = Stamp {
            author: WHO.into(),
            date: DATE.into(),
        };
        let spots: Vec<_> = before
            .paras
            .iter()
            .filter(|p| {
                p.fixed.is_none()
                    && p.locked.is_empty()
                    && p.revisions.is_empty()
                    && p.plain.chars().count() >= 6
                    && !p.copy
                    && matches!(
                        p.container,
                        engine_word::read::Container::Body
                            | engine_word::read::Container::Table { .. }
                    )
            })
            .collect();
        if spots.len() >= 3 {
            let pick = [spots[0], spots[spots.len() / 2], spots[spots.len() - 1]];
            let start = |p: &engine_word::read::Para| p.plain.chars().take(6).collect::<String>();
            let quote =
                |p: &engine_word::read::Para| p.plain.chars().skip(1).take(3).collect::<String>();
            let ops: Vec<CommentOp> = pick
                .iter()
                .enumerate()
                .map(|(k, p)| {
                    let q = quote(p);
                    CommentOp::add(
                        p.para,
                        &start(p),
                        (k != 1).then_some(q.as_str()),
                        &format!("验收批注 {}", k + 1),
                    )
                })
                .collect();
            let had = before.comments.iter().filter(|c| c.para == 1).count();
            match comments::apply(&doc, &ops, &stamp) {
                Ok(out) if out.changed.len() == 3 => {
                    let mid = read(&out.bytes);
                    let mine: Vec<usize> = out.changed.iter().filter_map(|c| c.comment).collect();
                    let ops2 = [
                        CommentOp::reply(mine[0], "验收回复"),
                        CommentOp::resolve(mine[1], true),
                        CommentOp::delete(mine[2]),
                    ];
                    match comments::apply(&Document::open(&out.bytes).unwrap(), &ops2, &stamp) {
                        Ok(out2) if out2.rejected.is_empty() => {
                            let after = read(&out2.bytes);
                            let n = after.comments.iter().filter(|c| c.para == 1).count();
                            if n != had + 3 {
                                bad.push(format!("{rel}：批注该是 {} 条，读回 {n} 条", had + 3));
                            }
                            if plains(&after) != plains(&before) || plains(&mid) != plains(&before)
                            {
                                bad.push(format!("{rel}：加批注以后正文的字变了"));
                            }
                            if !after.comments.iter().any(|c| c.resolved)
                                || !after.comments.iter().any(|c| c.reply_to.is_some())
                            {
                                bad.push(format!("{rel}：读回没有已解决或回复"));
                            }
                            commented += 1;
                            line += "批注加 3、回复 1、解决 1、删 1；";
                        }
                        Ok(out2) => bad.push(format!(
                            "{rel}：第二轮批注没做 {} 处（{}）",
                            out2.rejected.len(),
                            out2.rejected[0].why
                        )),
                        Err(e) => bad.push(format!("{rel}：第二轮批注：{e}（{}）", e.kind())),
                    }
                }
                Ok(out) => bad.push(format!(
                    "{rel}：加批注只做了 {} 处（{}）",
                    out.changed.len(),
                    out.rejected.first().map(|r| r.why.as_str()).unwrap_or("")
                )),
                Err(e) => bad.push(format!("{rel}：加批注：{e}（{}）", e.kind())),
            }
        }
        println!("{line}");
    }
    println!(
        "{docs} 份：写成修订共 {tracked_paras} 段，本来带修订的 {had_revisions} 份，加了批注的 {commented} 份"
    );
    for b in &bad {
        println!("✗ {b}");
    }
    assert!(docs > 0 && bad.is_empty(), "{} 处不对", bad.len());
}

/// 清稿（`real_clean`）：每份 .docx 照默认清一遍（接受修订、删批注、去隐藏文字、清属性）：核对过、
/// 读得出、不剩批注和修订（引擎做不了的那几条除外）；本来就干净的照实报。只读，不往目录里写东西。
///
///   ENGINE_WORD_REAL=local cargo test -p engine-word --features samples --test real real_clean -- --ignored --nocapture
#[test]
#[ignore]
fn real_clean() {
    use engine_word::clean::{self, Options};
    use engine_word::read::View;
    let Some(root) = std::env::var_os("ENGINE_WORD_REAL").map(PathBuf::from) else {
        panic!("先设 ENGINE_WORD_REAL=<放真实副本的目录>");
    };
    let mut list = Vec::new();
    files(&root, &root.join("baseline"), &mut list);
    let (mut docs, mut cleaned, mut already) = (0, 0, 0);
    let (mut revs, mut notes, mut hidden, mut props) = (0, 0, 0, 0);
    let mut bad: Vec<String> = Vec::new();
    for f in list
        .iter()
        .filter(|f| f.extension().is_some_and(|x| x == "docx"))
    {
        let rel = f.strip_prefix(&root).unwrap().display().to_string();
        let bytes = std::fs::read(f).unwrap();
        let Ok(doc) = Document::open(&bytes) else {
            continue;
        };
        docs += 1;
        let out = match clean::run(&doc, &Options::default()) {
            Ok(o) => o,
            Err(e) => {
                bad.push(format!("{rel}：{e}（{}）", e.kind()));
                continue;
            }
        };
        if out.clean {
            already += 1;
            println!("{rel}：本来就干净");
            continue;
        }
        cleaned += 1;
        let r = out.removed.revisions.as_ref().map_or(0, |r| r.done);
        let c = out.removed.comments.as_ref().map_or(0, |c| c.count);
        revs += r;
        notes += c;
        hidden += out.removed.hidden.len();
        props += out.removed.properties.len();
        let new = match Document::open(&out.bytes).and_then(|d| {
            d.read(&ReadOptions {
                parts: Parts::ALL,
                view: View::Marked,
                ..ReadOptions::ALL
            })
        }) {
            Ok(x) => x,
            Err(e) => {
                bad.push(format!("{rel}：清好的读不出：{e}"));
                continue;
            }
        };
        let left = out.removed.revisions.as_ref().map_or(0, |r| r.left);
        if new.counts.revisions != left {
            bad.push(format!(
                "{rel}：该剩 {left} 条修订，读回 {} 条",
                new.counts.revisions
            ));
        }
        if !new.comments.is_empty() {
            bad.push(format!("{rel}：还剩 {} 条批注", new.comments.len()));
        }
        println!(
            "{rel}：修订 {r}、批注 {c}、隐藏 {}、属性 {}；没做的修订 {}；提醒 {}",
            out.removed.hidden.len(),
            out.removed.properties.len(),
            out.rejected.len(),
            out.warnings.len()
        );
    }
    println!(
        "{docs} 份：清了 {cleaned} 份、本来就干净 {already} 份；共接受修订 {revs} 条、删批注 {notes} 条、去隐藏 {hidden} 处、清属性 {props} 项"
    );
    for b in &bad {
        println!("✗ {b}");
    }
    assert!(docs > 0 && bad.is_empty(), "{} 处不对", bad.len());
}

#[test]
#[ignore]
fn real_compare() {
    use engine_word::compare::{self, Options};
    use engine_word::edit::{self, Edit};
    use engine_word::read::{Container, Reading};
    use engine_word::revise::{self, Action, ReviseOps};
    let Some(root) = std::env::var_os("ENGINE_WORD_REAL").map(PathBuf::from) else {
        panic!("先设 ENGINE_WORD_REAL=<放真实副本的目录>");
    };
    let opts = Options {
        author: "engine 验收".into(),
        date: "2026-12-08T03:04:05Z".into(),
        track_formats: std::env::var_os("ENGINE_COMPARE_FORMATS").is_some(),
    };
    let read = |d: &Document| -> Reading { d.read(&ReadOptions::ALL).unwrap() };
    let plains = |r: &Reading| -> Vec<String> { r.paras.iter().map(|p| p.plain.clone()).collect() };
    let all = |d: &Document, action| {
        revise::apply(
            d,
            &ReviseOps {
                all: Some(action),
                ..ReviseOps::default()
            },
        )
    };
    let mut list = Vec::new();
    files(&root, &root.join("baseline"), &mut list);
    let (mut docs, mut revisions, mut unmarked) = (0, 0, 0);
    let mut bad: Vec<String> = Vec::new();
    for f in list
        .iter()
        .filter(|f| f.extension().is_some_and(|x| x == "docx"))
    {
        let rel = f.strip_prefix(&root).unwrap().display().to_string();
        let bytes = std::fs::read(f).unwrap();
        let Ok(doc) = Document::open(&bytes) else {
            continue;
        };
        let Ok(first) = doc.read(&ReadOptions::ALL) else {
            continue;
        };
        // 旧稿：带修订的先全部接受（对比只收没有修订的新稿，新稿从旧稿改出来）
        let old = if first.counts.revisions > 0 {
            match all(&doc, Action::Accept) {
                Ok(r) if r.rejected.is_empty() && r.left == 0 => Document::open(&r.bytes).unwrap(),
                _ => {
                    println!("{rel}：原有修订接受不全，跳过");
                    continue;
                }
            }
        } else {
            doc
        };
        let before = read(&old);
        let able: Vec<_> = before
            .paras
            .iter()
            .filter(|p| {
                matches!(p.container, Container::Body)
                    && p.fixed.is_none()
                    && p.locked.is_empty()
                    && p.plain.chars().count() >= 6
                    && !p.copy
            })
            .collect();
        if able.len() < 3 {
            continue;
        }
        let (a, b, c) = (
            able[able.len() / 4],
            able[able.len() / 2],
            able[able.len() * 3 / 4],
        );
        let edits = vec![
            Edit::for_para(a, format!("{}（验收改）", a.text)),
            Edit::for_para(b, ""),
            Edit::for_para(c, format!("{}\n\n验收加的一段。", c.text)),
        ];
        // 改不成的几处（如终稿里那几段不能改）照 word_edit 的规矩跳过，改成了的照样比
        let new = match edit::apply(&old, &edits) {
            Ok(e) if !e.changed.is_empty() => {
                if let Some(r) = e.rejected.first() {
                    println!("{rel}：改稿没改成 {} 处（{}）", e.rejected.len(), r.why);
                }
                Document::open(&e.bytes).unwrap()
            }
            Ok(_) => {
                println!("{rel}：改稿一处都没改成，跳过");
                continue;
            }
            Err(e) => {
                bad.push(format!("{rel}：改稿：{e}"));
                continue;
            }
        };
        docs += 1;
        match compare::run(&old, &old, &opts) {
            Ok(out) if out.same && out.bytes.is_empty() => {}
            Ok(out) => bad.push(format!("{rel}：自己和自己比有 {} 条修订", out.revisions)),
            Err(e) => bad.push(format!("{rel}：自己和自己比：{e}（{}）", e.kind())),
        }
        let t = std::time::Instant::now();
        let out = match compare::run(&old, &new, &opts) {
            Ok(out) => out,
            Err(e) => {
                bad.push(format!("{rel}：对比：{e}（{}）", e.kind()));
                continue;
            }
        };
        let ms = t.elapsed().as_millis();
        if out.bytes.is_empty() {
            bad.push(format!("{rel}：对比没出文件"));
            continue;
        }
        revisions += out.revisions;
        unmarked += out.counts.unmarked;
        let res = Document::open(&out.bytes).unwrap();
        for (action, want) in [
            (Action::Accept, plains(&read(&new))),
            (Action::Reject, plains(&before)),
        ] {
            match all(&res, action) {
                Ok(r) if !r.rejected.is_empty() => bad.push(format!(
                    "{rel}：{action:?} 有 {} 条没做（{}）",
                    r.rejected.len(),
                    r.rejected[0].why
                )),
                Ok(r) => {
                    let got = plains(&read(&Document::open(&r.bytes).unwrap()));
                    if got != want && !(action == Action::Reject && out.counts.unmarked > 0) {
                        let at = got.iter().zip(&want).position(|(x, y)| x != y);
                        bad.push(format!(
                            "{rel}：{action:?} 以后的字不对（{} 段 / 该是 {} 段，第一处在 {at:?}）",
                            got.len(),
                            want.len()
                        ));
                    }
                }
                Err(e) => bad.push(format!("{rel}：{action:?}：{e}（{}）", e.kind())),
            }
        }
        let c = &out.counts;
        println!(
            "{rel}：改 {}、加 {}、删 {}、格式 {}、没写成修订 {}，{} 条修订，{ms} ms",
            c.changed, c.added, c.deleted, c.format, c.unmarked, out.revisions
        );
    }
    println!("{docs} 份：共 {revisions} 条修订，没写成修订的 {unmarked} 处");
    for b in &bad {
        println!("✗ {b}");
    }
    assert!(docs > 0 && bad.is_empty(), "{} 处不对", bad.len());
}

/// 不相干的两份对比（`real_compare_pairs`）：`public/` 里的 .docx 两两来回各比一遍，再拿每份和 `real-thesis/src/`
/// 里的论文比。要么交回核对过的文件（全部接受做得完的，读回来和新稿一样），要么在写之前报说得清的错误；
/// `verify_failed` 算不对。只读。只跑几对就设 `ENGINE_WORD_PAIR=<旧稿名里的字>,<新稿名里的字>`。
///
///   ENGINE_WORD_REAL=local/word cargo test --release -p engine-word --features samples --test real real_compare_pairs -- --ignored --nocapture
#[test]
#[ignore]
fn real_compare_pairs() {
    use engine_word::compare::{self, Options};
    use engine_word::revise::{self, Action, ReviseOps};
    let Some(root) = std::env::var_os("ENGINE_WORD_REAL").map(PathBuf::from) else {
        panic!("先设 ENGINE_WORD_REAL=<放真实副本的目录>");
    };
    let only = std::env::var("ENGINE_WORD_PAIR").ok();
    let only = only.as_deref().and_then(|s| s.split_once(','));
    let opts = Options {
        author: "engine 验收".into(),
        date: "2026-12-08T03:04:05Z".into(),
        track_formats: std::env::var_os("ENGINE_COMPARE_FORMATS").is_some(),
    };
    let plains = |d: &Document| -> Vec<String> {
        let r = d.read(&ReadOptions::ALL).unwrap();
        r.paras.iter().map(|p| p.plain.clone()).collect()
    };
    let load = |dir: &str| -> Vec<(String, Document)> {
        let mut list = Vec::new();
        files(&root.join(dir), &root.join("baseline"), &mut list);
        list.iter()
            .filter(|f| f.extension().is_some_and(|x| x == "docx"))
            .filter_map(|f| {
                let doc = Document::open(&std::fs::read(f).unwrap()).ok()?;
                Some((f.file_name()?.to_string_lossy().into_owned(), doc))
            })
            .collect()
    };
    let (public, thesis) = (load("public"), load("real-thesis/src"));
    let mut pairs = Vec::new();
    for a in &public {
        pairs.extend(public.iter().filter(|b| b.0 != a.0).map(|b| (a, b)));
        pairs.extend(thesis.iter().flat_map(|b| [(a, b), (b, a)]));
    }
    let (mut done, mut refused) = (0, 0);
    let mut bad: Vec<String> = Vec::new();
    for (o, n) in pairs {
        if only.is_some_and(|(a, b)| !o.0.contains(a) || !n.0.contains(b)) {
            continue;
        }
        let name = format!("{} → {}", o.0, n.0);
        let t = std::time::Instant::now();
        let out = match compare::run(&o.1, &n.1, &opts) {
            Ok(out) => out,
            Err(e @ (Error::NotEditable(_) | Error::Unsupported(_))) => {
                refused += 1;
                println!("{name}：没做（{e}）");
                continue;
            }
            Err(e) => {
                bad.push(format!(
                    "{name}：{e}（{}）{}",
                    e.kind(),
                    e.detail().unwrap_or_default()
                ));
                continue;
            }
        };
        done += 1;
        let ms = t.elapsed().as_millis();
        let res = Document::open(&out.bytes).unwrap();
        // 自己写的修订自己做得完：全部接受 = 新稿；全部拒绝核对得过（字照 `compare` 自己的核对）
        let mut left = [0, 0];
        for (k, action) in [Action::Accept, Action::Reject].into_iter().enumerate() {
            let ops = ReviseOps {
                all: Some(action),
                ..ReviseOps::default()
            };
            match revise::apply(&res, &ops) {
                Ok(r) => {
                    left[k] = r.rejected.len();
                    if k == 0
                        && left[k] == 0
                        && plains(&Document::open(&r.bytes).unwrap()) != plains(&n.1)
                    {
                        bad.push(format!("{name}：全部接受以后和新稿不一样"));
                    }
                }
                Err(e) => bad.push(format!(
                    "{name}：{action:?}：{e}（{}）{}",
                    e.kind(),
                    e.detail().unwrap_or_default()
                )),
            }
        }
        let c = &out.counts;
        println!(
            "{name}：改 {}、加 {}、删 {}、没写成修订 {}，{} 条修订（接受不了 {} 条、拒绝不了 {} 条），{ms} ms",
            c.changed, c.added, c.deleted, c.unmarked, out.revisions, left[0], left[1]
        );
    }
    println!("做成 {done} 对，没做 {refused} 对");
    for b in &bad {
        println!("✗ {b}");
    }
    assert!(done > 0 && bad.is_empty(), "{} 对不对", bad.len());
}

/// 表格（`real_tables`）：每份 .docx 的前三张表格各做一遍改格子、末尾加行、删中间一行、加一列、
/// 删最后一列，正文最后一段后插一张带表题的三线表，再删第一张表格（连表题）；每次单独做，自己的核对在里面。
/// 不能改的（文本框里、有修订、合并格会切开）记下原因不算错。改好的前 12 份存到 `local/tmp/word/tables/`，
/// 给 `tests/word_app.rs` 的 `word_opens_edited_tables` 让 Word 打开。不往真实副本的目录里写东西。
///
///   ENGINE_WORD_REAL=local/word cargo test --release -p engine-word --features samples --test real real_tables -- --ignored --nocapture
#[test]
#[ignore]
fn real_tables() {
    use engine_word::read::Container;
    use engine_word::table_edit::{self, TableOp};
    let Some(root) = std::env::var_os("ENGINE_WORD_REAL").map(PathBuf::from) else {
        panic!("先设 ENGINE_WORD_REAL=<放真实副本的目录>");
    };
    let out_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../local/tmp/word/tables");
    std::fs::create_dir_all(&out_dir).unwrap();
    let mut list = Vec::new();
    files(&root, &root.join("baseline"), &mut list);
    let (mut docs, mut done, mut refused, mut saved) = (0, 0, 0, 0);
    let mut kinds: std::collections::BTreeMap<String, usize> = Default::default();
    let mut bad: Vec<String> = Vec::new();
    let cancel = Cancel::new();
    for f in list
        .iter()
        .filter(|f| f.extension().is_some_and(|x| x == "docx"))
    {
        let rel = f.strip_prefix(&root).unwrap().display().to_string();
        let Ok(doc) = Document::open(&std::fs::read(f).unwrap()) else {
            continue;
        };
        let Ok(r) = doc.read(&ReadOptions::ALL) else {
            continue;
        };
        let mut runs: Vec<(String, Value)> = Vec::new();
        for t in r.tables.iter().filter(|t| !t.nested).take(3) {
            let n = t.index;
            runs.push((
                format!("表格 {n} 改格子"),
                serde_json::json!([{"op": "set_cells", "table": n, "cells": [{"row": 1, "col": 1, "text": "验收改的格子"}]}]),
            ));
            runs.push((
                format!("表格 {n} 末尾加行"),
                serde_json::json!([{"op": "insert_rows", "table": n, "after_row": t.rows, "rows": [["验收加的行"]]}]),
            ));
            if t.rows >= 3 {
                runs.push((
                    format!("表格 {n} 删中间一行"),
                    serde_json::json!([{"op": "delete_rows", "table": n, "which": [t.rows / 2 + 1]}]),
                ));
            }
            runs.push((
                format!("表格 {n} 加一列"),
                serde_json::json!([{"op": "insert_columns", "table": n, "after_col": t.cols, "texts": ["验收加的列"]}]),
            ));
            if t.cols >= 2 {
                runs.push((
                    format!("表格 {n} 删最后一列"),
                    serde_json::json!([{"op": "delete_columns", "table": n, "which": [t.cols]}]),
                ));
            }
        }
        if let Some(p) = r
            .paras
            .iter()
            .rev()
            .find(|p| matches!(p.container, Container::Body))
        {
            let start: String = p.plain.chars().take(6).collect();
            runs.push((
                "插一张三线表".into(),
                serde_json::json!([{"op": "create", "para": p.para, "starts_with": start, "head": ["项目", "数值"], "rows": [["验收", "1"]], "caption": "验收插的表"}]),
            ));
        }
        if let Some(t) = r.tables.iter().find(|t| !t.nested) {
            let was: String = t
                .first_row
                .split(" | ")
                .next()
                .unwrap_or("")
                .chars()
                .take(4)
                .collect();
            if !was.trim().is_empty() {
                runs.push((
                    format!("删表格 {}", t.index),
                    serde_json::json!([{"op": "delete", "table": t.index, "was": was}]),
                ));
            }
        }
        if runs.is_empty() {
            continue;
        }
        docs += 1;
        let mut line = Vec::new();
        for (name, v) in runs {
            let ops: Vec<TableOp> = serde_json::from_value(v).unwrap();
            let t = std::time::Instant::now();
            match table_edit::apply(&doc, &ops, &cancel) {
                Ok(out) if !out.bytes.is_empty() => {
                    done += 1;
                    // 交回的文件再读一遍：段数照 shifts 变
                    let r2 = Document::open(&out.bytes)
                        .unwrap()
                        .read(&ReadOptions::ALL)
                        .unwrap();
                    let moved: i64 = out.shifts.iter().map(|s| s.by).sum();
                    if r2.paras.len() as i64 != r.paras.len() as i64 + moved {
                        bad.push(format!("{rel}：{name}：段数和 shifts 对不上"));
                    }
                    if saved < 12 {
                        saved += 1;
                        std::fs::write(out_dir.join(format!("{saved:02}.docx")), &out.bytes)
                            .unwrap();
                    }
                    line.push(format!("{name} ✓ {} ms", t.elapsed().as_millis()));
                }
                Ok(out) => {
                    refused += 1;
                    let rj = &out.rejected[0];
                    *kinds.entry(rj.kind.to_string()).or_default() += 1;
                    line.push(format!("{name} 没做（{}：{}）", rj.kind, rj.why));
                }
                Err(Error::BadRange(e)) => {
                    refused += 1;
                    *kinds.entry("bad_range".into()).or_default() += 1;
                    line.push(format!("{name} 没做（{e}）"));
                }
                Err(e) => bad.push(format!("{rel}：{name}：{e:?}")),
            }
        }
        println!("{rel}：{}", line.join("；"));
    }
    println!(
        "{docs} 份：做成 {done} 次，没做 {refused} 次 {kinds:?}；存了 {saved} 份到 local/tmp/word/tables/"
    );
    for b in &bad {
        println!("✗ {b}");
    }
    assert!(docs > 0 && bad.is_empty(), "{} 处不对", bad.len());
}

#[test]
#[ignore]
fn real_images() {
    use engine_word::images::{self, ImageOp, OpKind};
    use engine_word::read::Container;
    let Some(root) = std::env::var_os("ENGINE_WORD_REAL").map(PathBuf::from) else {
        panic!("先设 ENGINE_WORD_REAL=<放真实副本的目录>");
    };
    // 新图用进 Git 的样本文件（不开 feature samples 也能编）
    let media: std::collections::BTreeMap<String, Vec<u8>> = ["wide.png", "photo.jpg"]
        .into_iter()
        .map(|n| {
            let path = Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("samples/images")
                .join(n);
            (n.to_string(), std::fs::read(path).unwrap())
        })
        .collect();
    let mut list = Vec::new();
    files(&root, &root.join("baseline"), &mut list);
    let (mut docs, mut with, mut total, mut done, mut refused) = (0, 0, 0, 0, 0);
    let mut bad: Vec<String> = Vec::new();
    for f in list
        .iter()
        .filter(|f| f.extension().is_some_and(|x| x == "docx"))
    {
        let rel = f.strip_prefix(&root).unwrap().display().to_string();
        let bytes = std::fs::read(f).unwrap();
        let Ok(doc) = Document::open(&bytes) else {
            continue;
        };
        docs += 1;
        let t = std::time::Instant::now();
        let listing = match images::list(&doc) {
            Ok(l) => l,
            Err(e) => {
                bad.push(format!("{rel}：列图片：{e}（{}）", e.kind()));
                continue;
            }
        };
        let ms = t.elapsed().as_millis();
        let imgs = &listing.images;
        total += imgs.len();
        // 插：挑正文中间一段能改的，后面插一张带图题的
        let reading = doc.read(&ReadOptions::ALL).unwrap();
        let able: Vec<_> = reading
            .paras
            .iter()
            .filter(|p| {
                matches!(p.container, Container::Body)
                    && p.fixed.is_none()
                    && !p.copy
                    && !p.plain.is_empty()
            })
            .collect();
        let mut runs: Vec<(&str, Vec<ImageOp>)> = Vec::new();
        if let Some(p) = able.get(able.len() / 2) {
            runs.push((
                "插",
                vec![ImageOp {
                    op: Some(OpKind::Insert),
                    para: Some(p.para),
                    starts_with: Some(p.plain.chars().take(6).collect()),
                    src: Some("wide.png".into()),
                    caption: Some("验收插的图".into()),
                    ..ImageOp::default()
                }],
            ));
        }
        let editable: Vec<_> = imgs
            .iter()
            .filter(|i| i.fixed.is_none() && !i.linked && i.part.is_some())
            .collect();
        if let Some(i) = editable.first() {
            runs.push((
                "换",
                vec![ImageOp {
                    op: Some(OpKind::Replace),
                    index: Some(i.index),
                    src: Some("photo.jpg".into()),
                    ..ImageOp::default()
                }],
            ));
        }
        if let Some(i) = editable.get(editable.len() / 2) {
            runs.push((
                "删",
                vec![ImageOp {
                    op: Some(OpKind::Delete),
                    index: Some(i.index),
                    ..ImageOp::default()
                }],
            ));
        }
        if !imgs.is_empty() {
            with += 1;
        }
        let mut notes = Vec::new();
        for (what, ops) in runs {
            match images::apply(&doc, &ops, &media) {
                Ok(a) if !a.changed.is_empty() => {
                    done += 1;
                    let after = images::list(&Document::open(&a.bytes).unwrap())
                        .unwrap()
                        .images
                        .len();
                    let want = match what {
                        "插" => imgs.len() + 1,
                        "删" => imgs.len() - 1,
                        _ => imgs.len(),
                    };
                    if after != want {
                        bad.push(format!("{rel}：{what}了以后 {after} 张，应该 {want} 张"));
                    }
                    notes.push(format!("{what}✓"));
                }
                Ok(a) => {
                    refused += 1;
                    let r = &a.rejected[0];
                    notes.push(format!("{what}没做（{}：{}）", r.kind, r.why));
                }
                Err(e) => bad.push(format!(
                    "{rel}：{what}：{e}（{}，{}）",
                    e.kind(),
                    e.detail().unwrap_or("")
                )),
            }
        }
        if !imgs.is_empty() || !notes.is_empty() {
            let kinds = imgs.iter().filter(|i| i.kind == "floating").count();
            println!(
                "{rel}：{} 张（浮动 {kinds}、链接 {}、不能改 {}），图表 {}、对象 {}，列 {ms} ms；{}",
                imgs.len(),
                imgs.iter().filter(|i| i.linked).count(),
                imgs.iter().filter(|i| i.fixed.is_some()).count(),
                listing.charts,
                listing.objects,
                notes.join("、")
            );
        }
    }
    println!("{docs} 份，{with} 份有图片，共 {total} 张；做成 {done} 次，没做 {refused} 次");
    for b in &bad {
        println!("✗ {b}");
    }
    assert!(docs > 0 && bad.is_empty(), "{} 处不对", bad.len());
}

/// 域重算：每份 .docx 跑一遍 `fields::refresh`（只算、不写回目录），数算了的域里和存着的结果
/// 不一样的几处，逐处打出来查（真文件的字只打在本机终端，不进仓库）；重算出错、第二遍还改的算不对。
#[test]
#[ignore]
fn real_fields() {
    use engine_word::fields;
    let Some(root) = std::env::var_os("ENGINE_WORD_REAL").map(PathBuf::from) else {
        panic!("先设 ENGINE_WORD_REAL=<放真实副本的目录>");
    };
    let mut list = Vec::new();
    files(&root, &root.join("baseline"), &mut list);
    let (mut docs, mut with, mut same, mut changed, mut layout, mut skipped) = (0, 0, 0, 0, 0, 0);
    let mut bad: Vec<String> = Vec::new();
    for f in list
        .iter()
        .filter(|f| f.extension().is_some_and(|x| x == "docx"))
    {
        let rel = f.strip_prefix(&root).unwrap().display().to_string();
        let bytes = std::fs::read(f).unwrap();
        let Ok(doc) = Document::open(&bytes) else {
            continue;
        };
        docs += 1;
        let t = std::time::Instant::now();
        let r = match fields::refresh(&doc) {
            Ok(r) => r,
            Err(e) => {
                bad.push(format!("{rel}：重算：{e}（{}）", e.kind()));
                continue;
            }
        };
        let ms = t.elapsed().as_millis();
        let lay = r.pending.iter().filter(|p| p.kind == "layout").count();
        let skip = r.pending.len() - lay;
        if r.same + r.changes.len() + r.pending.len() > 0 {
            with += 1;
        }
        same += r.same;
        changed += r.changes.len();
        layout += lay;
        skipped += skip;
        println!(
            "{rel}：算了 {}（不一样 {}），要排版 {lay}，没算 {skip}，提醒 {}，{ms} ms",
            r.same + r.changes.len(),
            r.changes.len(),
            r.warnings.len()
        );
        for c in &r.changes {
            println!("  ≠ {}「{}」：{} → {}", c.label, c.code, c.before, c.after);
        }
        for p in r.pending.iter().filter(|p| p.kind == "skipped") {
            println!("  ? {}「{}」：{}", p.label, p.code, p.why);
        }
        for w in &r.warnings {
            println!("  ! {w}");
        }
        // 正文中间一段后面插一张带表题的表（word_table 写好以后重算）：重算不能退回 F9，结果再算一遍不改
        let reading = doc.read(&ReadOptions::ALL).unwrap();
        let able: Vec<_> = reading
            .paras
            .iter()
            .filter(|p| {
                matches!(p.container, engine_word::read::Container::Body)
                    && p.fixed.is_none()
                    && !p.copy
                    && !p.plain.is_empty()
            })
            .collect();
        if let Some(p) = able.get(able.len() / 2) {
            let ops: Vec<engine_word::table_edit::TableOp> =
                serde_json::from_value(serde_json::json!([{
                    "op": "create", "para": p.para,
                    "starts_with": p.plain.chars().take(6).collect::<String>(),
                    "rows": [["甲", "乙"]], "caption": "插进来的"
                }]))
                .unwrap();
            match engine_word::table_edit::apply(&doc, &ops, &Cancel::new()) {
                Ok(out) if out.bytes.is_empty() => {}
                Ok(out) => {
                    if out.warnings.iter().any(|w| w.contains("没能自动改好")) {
                        bad.push(format!("{rel}：插表以后重算退回了 F9：{:?}", out.warnings));
                    }
                    println!("  插表：重算改了 {} 处", out.fields.len());
                    match Document::open(&out.bytes).and_then(|d| fields::refresh(&d)) {
                        Ok(again) if again.changes.is_empty() => {}
                        Ok(again) => bad.push(format!(
                            "{rel}：插表重算以后又改了 {} 处：{:?}",
                            again.changes.len(),
                            again.changes.first()
                        )),
                        Err(e) => bad.push(format!("{rel}：插表以后：{e}（{}）", e.kind())),
                    }
                }
                Err(e) => bad.push(format!("{rel}：插表：{e}（{}）", e.kind())),
            }
        }
        if r.bytes.is_empty() {
            continue;
        }
        // 重算的结果再算一遍：不再改
        match Document::open(&r.bytes).and_then(|d| fields::refresh(&d)) {
            Ok(again) if again.changes.is_empty() => {}
            Ok(again) => bad.push(format!(
                "{rel}：第二遍又改了 {} 处：{:?}",
                again.changes.len(),
                again.changes.first()
            )),
            Err(e) => bad.push(format!("{rel}：第二遍：{e}（{}）", e.kind())),
        }
    }
    println!(
        "\n{docs} 份，{with} 份有域；算了 {}，和存着的不一样 {changed}；要排版的 {layout}，没算的 {skipped}",
        same + changed
    );
    for b in &bad {
        println!("✗ {b}");
    }
    assert!(docs > 0 && bad.is_empty(), "{} 处不对", bad.len());
}

#[test]
#[ignore]
fn real_notes() {
    use engine_word::notes::{self, NoteKind, NoteOp};
    use engine_word::read::Container;
    let Some(root) = std::env::var_os("ENGINE_WORD_REAL").map(PathBuf::from) else {
        panic!("先设 ENGINE_WORD_REAL=<放真实副本的目录>");
    };
    let out_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../local/tmp/word/notes");
    std::fs::create_dir_all(&out_dir).unwrap();
    let mut list = Vec::new();
    files(&root, &root.join("baseline"), &mut list);
    let (mut docs, mut done, mut refused, mut saved) = (0, 0, 0, 0);
    let mut kinds: std::collections::BTreeMap<String, usize> = Default::default();
    let mut bad: Vec<String> = Vec::new();
    let mut slowest = (0u128, String::new());
    let cancel = Cancel::new();
    for f in list
        .iter()
        .filter(|f| f.extension().is_some_and(|x| x == "docx"))
    {
        let rel = f.strip_prefix(&root).unwrap().display().to_string();
        let Ok(doc) = Document::open(&std::fs::read(f).unwrap()) else {
            continue;
        };
        let Ok(r) = doc.read(&ReadOptions::ALL) else {
            continue;
        };
        let parts = [
            (NoteKind::Footnote, "word/footnotes.xml".to_string()),
            (NoteKind::Endnote, "word/endnotes.xml".to_string()),
        ]
        .into_iter()
        .collect();
        let Ok(before) = notes::numbers(doc.package(), doc.main_part(), &parts) else {
            bad.push(format!("{rel}：数不出脚注"));
            continue;
        };
        // 能加脚注的段：正文里、没有不能改的原因、字够长
        let ok_paras: Vec<&engine_word::read::Para> = r
            .paras
            .iter()
            .filter(|p| {
                matches!(p.container, Container::Body)
                    && p.fixed.is_none()
                    && p.plain.trim().chars().count() >= 8
            })
            .collect();
        let mut runs: Vec<(String, Value, i64, i64)> = Vec::new();
        if ok_paras.len() >= 2 {
            let a = ok_paras[ok_paras.len() / 3];
            let b = ok_paras[ok_paras.len() * 2 / 3];
            let start =
                |p: &engine_word::read::Para| -> String { p.plain.chars().take(6).collect() };
            let after: String = b.plain.chars().skip(2).take(3).collect();
            runs.push((
                format!("第 {} 段末尾、第 {} 段中间加脚注", a.para, b.para),
                serde_json::json!([
                    {"op": "add", "para": a.para, "starts_with": start(a), "text": "验收加的脚注"},
                    {"op": "add", "para": b.para, "starts_with": start(b), "after": after, "text": "验收加的第二条\n两段"}
                ]),
                2,
                0,
            ));
            runs.push((
                format!("第 {} 段加尾注", a.para),
                serde_json::json!([{"op": "add", "in": "endnote", "para": a.para, "starts_with": start(a), "text": "验收加的尾注"}]),
                0,
                1,
            ));
        }
        let n = before.foot.order.len();
        if n > 0 {
            runs.push((
                "改脚注 1".into(),
                serde_json::json!([{"op": "edit", "note": 1, "text": "验收改的脚注"}]),
                0,
                0,
            ));
            runs.push((
                format!("删脚注 {n}"),
                serde_json::json!([{"op": "delete", "note": n}]),
                -1,
                0,
            ));
        }
        if runs.is_empty() {
            continue;
        }
        docs += 1;
        let mut line = Vec::new();
        for (name, v, dfoot, dend) in runs {
            let ops: Vec<NoteOp> = serde_json::from_value(v).unwrap();
            let t = std::time::Instant::now();
            match notes::apply(&doc, &ops, &cancel) {
                Ok(out) if !out.bytes.is_empty() => {
                    done += 1;
                    let ms = t.elapsed().as_millis();
                    if ms > slowest.0 {
                        slowest = (ms, format!("{rel}：{name}"));
                    }
                    let new = Document::open(&out.bytes).unwrap();
                    let after = notes::numbers(new.package(), new.main_part(), &parts).unwrap();
                    // 部分没做时只比做了的
                    let (mut want_f, mut want_e) = (dfoot, dend);
                    for rj in &out.rejected {
                        let o = &ops[rj.op];
                        let d = match o.op {
                            Some(notes::OpKind::Add) => 1,
                            Some(notes::OpKind::Delete) => -1,
                            _ => 0,
                        };
                        if o.kind == Some(NoteKind::Endnote) {
                            want_e -= d;
                        } else {
                            want_f -= d;
                        }
                    }
                    if after.foot.order.len() as i64 != before.foot.order.len() as i64 + want_f
                        || after.end.order.len() as i64 != before.end.order.len() as i64 + want_e
                    {
                        bad.push(format!("{rel}：{name}：读回来条数不对"));
                    }
                    let r2 = new.read(&ReadOptions::ALL).unwrap();
                    if r2.paras.len() != r.paras.len() {
                        bad.push(format!("{rel}：{name}：段数变了"));
                    }
                    if saved < 12 {
                        saved += 1;
                        std::fs::write(out_dir.join(format!("{saved:02}.docx")), &out.bytes)
                            .unwrap();
                    }
                    let note = if out.rejected.is_empty() {
                        String::new()
                    } else {
                        format!("（{} 处没做：{}）", out.rejected.len(), out.rejected[0].why)
                    };
                    line.push(format!("{name} ✓ {ms} ms{note}"));
                }
                Ok(out) => {
                    refused += 1;
                    let rj = &out.rejected[0];
                    *kinds.entry(rj.kind.to_string()).or_default() += 1;
                    line.push(format!("{name} 没做（{}：{}）", rj.kind, rj.why));
                }
                Err(Error::BadRange(e)) => {
                    refused += 1;
                    *kinds.entry("bad_range".into()).or_default() += 1;
                    line.push(format!("{name} 没做（{e}）"));
                }
                Err(e) => bad.push(format!("{rel}：{name}：{e:?}")),
            }
        }
        println!("{rel}：{}", line.join("；"));
    }
    println!(
        "{docs} 份：做成 {done} 次，没做 {refused} 次 {kinds:?}；最慢 {} ms（{}）；存了 {saved} 份到 local/tmp/word/notes/",
        slowest.0, slowest.1
    );
    for b in &bad {
        println!("✗ {b}");
    }
    assert!(docs > 0 && bad.is_empty(), "{} 处不对", bad.len());
}

/// 照模板填：每份 .docx 正文里前几个够长的 `w:t` 开头两个字换成 `{{x0}}`、`{{x1}}`……当模板，
/// 再用 `word_fill` 把原来的字填回去，读回来每段的字和原文件一样。只读，不往目录里写东西。
///
///   ENGINE_WORD_REAL=local cargo test --release -p engine-word --test real real_fill -- --ignored --nocapture
#[test]
#[ignore = "真实副本只在本机：ENGINE_WORD_REAL=<目录>"]
fn real_fill() {
    use engine_word::fill::{self, FillArgs};
    let Some(root) = std::env::var_os("ENGINE_WORD_REAL").map(PathBuf::from) else {
        panic!("先设 ENGINE_WORD_REAL=<放真实副本的目录>");
    };
    let mut list = Vec::new();
    files(&root, &root.join("baseline"), &mut list);
    let (mut docs, mut done, mut braces, mut short) = (0, 0, 0, 0);
    let mut bad: Vec<String> = Vec::new();
    let all_text = |d: &Document| -> Vec<String> {
        let r = d.read(&ReadOptions::ALL).unwrap();
        r.paras
            .iter()
            .chain(&r.headers)
            .chain(&r.notes)
            .map(|p| p.text.clone())
            .collect()
    };
    for f in list
        .iter()
        .filter(|f| f.extension().is_some_and(|x| x == "docx"))
    {
        let rel = f.strip_prefix(&root).unwrap().display().to_string();
        let bytes = std::fs::read(f).unwrap();
        let Ok(doc) = Document::open(&bytes) else {
            continue;
        };
        docs += 1;
        let main = doc.main_part().to_string();
        let src = doc.package().get_str(&main).unwrap();
        if all_text(&doc)
            .iter()
            .any(|t| t.contains("{{") || t.contains("}}"))
        {
            braces += 1;
            continue;
        }
        // 正文里前 3 个够长、没有转义字符的 w:t：开头两个字换成占位
        let body = src.find("<w:body").unwrap_or(0);
        let mut out = String::with_capacity(src.len());
        let mut values = serde_json::Map::new();
        let mut pos = 0;
        let mut cursor = body;
        while values.len() < 3 {
            let Some(i) = src[cursor..]
                .find("<w:t>")
                .or_else(|| src[cursor..].find("<w:t xml:space=\"preserve\">"))
                .map(|i| i + cursor)
            else {
                break;
            };
            let open_end = i + src[i..].find('>').unwrap() + 1;
            let close = open_end + src[open_end..].find("</w:t>").unwrap();
            let text = &src[open_end..close];
            cursor = close;
            if text.contains('&') || text.chars().count() < 4 || text.trim().is_empty() {
                continue;
            }
            let cut: usize = text.chars().take(2).map(char::len_utf8).sum();
            let key = format!("x{}", values.len());
            values.insert(key.clone(), Value::String(text[..cut].to_string()));
            out.push_str(&src[pos..open_end]);
            out.push_str(&format!("{{{{{key}}}}}"));
            pos = open_end + cut;
        }
        out.push_str(&src[pos..]);
        if values.is_empty() {
            short += 1;
            continue;
        }
        let mut pkg = doc.package().clone();
        pkg.set(&main, out.into_bytes());
        let template = Document::open(&pkg.write().unwrap()).unwrap();
        let args = FillArgs {
            values: Some(values.clone()),
            ..FillArgs::default()
        };
        let t = std::time::Instant::now();
        match fill::apply(&template, &args, &Cancel::new()) {
            Ok(o) => {
                let ms = t.elapsed().as_millis();
                if !o.unfilled.is_empty() || o.filled_count() != values.len() {
                    bad.push(format!(
                        "{rel}：填了 {} 处、没填 {:?}",
                        o.filled_count(),
                        o.unfilled
                    ));
                    continue;
                }
                let back = Document::open(&o.bytes).unwrap();
                let (a, b) = (all_text(&doc), all_text(&back));
                if a != b {
                    let i = a.iter().zip(&b).position(|(x, y)| x != y).unwrap_or(0);
                    bad.push(format!(
                        "{rel}：填回去读出来不一样（第 {} 段，{} 段 vs {} 段）",
                        i + 1,
                        a.len(),
                        b.len()
                    ));
                    continue;
                }
                done += 1;
                println!("{rel}：{} 处，{ms} ms ✓", values.len());
            }
            Err(e) => bad.push(format!(
                "{rel}：{e}（{}，{}）",
                e.kind(),
                e.detail().unwrap_or("")
            )),
        }
    }
    println!(
        "{docs} 份，填回去对的 {done} 份；跳过：本来就有 {{{{ 或 }}}} 的 {braces} 份，正文没有够长的字的 {short} 份"
    );
    for b in &bad {
        println!("✗ {b}");
    }
    assert!(docs > 0 && bad.is_empty(), "{} 处不对", bad.len());
}

/// 题注、书签、交叉引用、超链接（`real_refs`）：每份 .docx 各做几次（各自一次调用）：给第一个没题注的
/// 表格加表题；在一段正文里插指向第一个题注的交叉引用；包一个书签再引用它的页码；把几个字变成网址链接；删掉第一个超链接
/// （有的话）。每次都要核对通过（没做的列原因），读回来段数照说好的变。改好的存几份到 `local/tmp/word/refs/`。
///
///   ENGINE_WORD_REAL=local cargo test --release -p engine-word --test real real_refs -- --ignored --nocapture
#[test]
#[ignore = "真实副本只在本机：ENGINE_WORD_REAL=<目录>"]
fn real_refs() {
    use engine_word::read::Container;
    use engine_word::refs::{self, RefOp};
    let Some(root) = std::env::var_os("ENGINE_WORD_REAL").map(PathBuf::from) else {
        panic!("先设 ENGINE_WORD_REAL=<放真实副本的目录>");
    };
    let out_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../local/tmp/word/refs");
    std::fs::create_dir_all(&out_dir).unwrap();
    let mut list = Vec::new();
    files(&root, &root.join("baseline"), &mut list);
    let (mut docs, mut done, mut refused, mut saved) = (0, 0, 0, 0);
    let mut kinds: std::collections::BTreeMap<String, usize> = Default::default();
    let mut bad: Vec<String> = Vec::new();
    let mut slowest = (0u128, String::new());
    let cancel = Cancel::new();
    let host = engine_core::call::LocalHost { yes: false };
    for f in list
        .iter()
        .filter(|f| f.extension().is_some_and(|x| x == "docx"))
    {
        let rel = f.strip_prefix(&root).unwrap().display().to_string();
        let Ok(doc) = Document::open(&std::fs::read(f).unwrap()) else {
            continue;
        };
        let Ok(r) = doc.read(&ReadOptions::ALL) else {
            continue;
        };
        let Ok(outline) = engine_word::tools::call(
            "word_outline",
            &serde_json::json!({"file": f.to_str().unwrap()}),
            &host.ctx(&cancel),
        ) else {
            bad.push(format!("{rel}：word_outline 出错"));
            continue;
        };
        let ok_paras: Vec<&engine_word::read::Para> = r
            .paras
            .iter()
            .filter(|p| {
                matches!(p.container, Container::Body)
                    && p.fixed.is_none()
                    && p.plain.trim().chars().count() >= 12
            })
            .collect();
        let start = |p: &engine_word::read::Para| -> String { p.plain.chars().take(6).collect() };
        // （说明，ops，段数的变化）
        let mut runs: Vec<(String, Value, i64)> = Vec::new();
        let tables = outline.data["tables"].as_array().map_or(0, Vec::len);
        let captions = outline.data["captions"]
            .as_array()
            .cloned()
            .unwrap_or_default();
        // 第一个没题注的表格：一张张试，「已经有题注」的跳过
        for t in 1..=tables.min(30) {
            let v = serde_json::json!([{"op": "add_caption", "table": t, "title": "验收加的表题"}]);
            let ops: Vec<RefOp> = serde_json::from_value(v.clone()).unwrap();
            match refs::apply(&doc, &ops, &cancel) {
                Ok(out) if out.changed.is_empty() && out.rejected[0].why.contains("已经有题注") =>
                    {}
                _ => {
                    runs.push((format!("给表格 {t} 加表题"), v, 1));
                    break;
                }
            }
        }
        if let (Some(c), Some(p)) = (captions.first(), ok_paras.get(ok_paras.len() / 2)) {
            let cp = c["para"].as_u64().unwrap_or(0).to_string();
            runs.push((
                format!("第 {} 段引用第 {cp} 段的题注", p.para),
                serde_json::json!([
                    {"op": "add_cross_ref", "para": p.para, "starts_with": start(p), "to": {"caption": cp}},
                    {"op": "add_cross_ref", "para": p.para, "starts_with": start(p), "after": start(p), "to": {"caption": cp}, "show": "above_below"}
                ]),
                0,
            ));
        }
        if let Some(p) = ok_paras.get(ok_paras.len() / 3) {
            let text: String = p.plain.chars().skip(2).take(4).collect();
            runs.push((
                format!("第 {} 段包书签、引用它", p.para),
                serde_json::json!([
                    {"op": "add_bookmark", "para": p.para, "starts_with": start(p), "quote": text, "bookmark": "验收书签"},
                    {"op": "add_cross_ref", "para": p.para, "starts_with": start(p), "to": {"bookmark": "验收书签"}, "show": "page"}
                ]),
                0,
            ));
        }
        if let Some(p) = ok_paras.get(ok_paras.len() * 2 / 3) {
            let text: String = p.plain.chars().skip(3).take(3).collect();
            runs.push((
                format!("第 {} 段加网址链接", p.para),
                serde_json::json!([{"op": "add_link", "para": p.para, "starts_with": start(p), "quote": text, "url": "https://example.com/acceptance", "tooltip": "验收"}]),
                0,
            ));
        }
        if outline.data["links"]
            .as_array()
            .is_some_and(|l| !l.is_empty())
        {
            runs.push((
                "去掉超链接 1".into(),
                serde_json::json!([{"op": "delete_link", "link": 1}]),
                0,
            ));
        }
        if runs.is_empty() {
            continue;
        }
        docs += 1;
        let mut line = Vec::new();
        for (name, v, dparas) in runs {
            let ops: Vec<RefOp> = serde_json::from_value(v).unwrap();
            let t = std::time::Instant::now();
            match refs::apply(&doc, &ops, &cancel) {
                Ok(out) if !out.bytes.is_empty() => {
                    done += 1;
                    let ms = t.elapsed().as_millis();
                    if ms > slowest.0 {
                        slowest = (ms, format!("{rel}：{name}"));
                    }
                    let new = Document::open(&out.bytes).unwrap();
                    let r2 = new.read(&ReadOptions::ALL).unwrap();
                    let want = if out.rejected.is_empty() { dparas } else { 0 };
                    if r2.paras.len() as i64 != r.paras.len() as i64 + want {
                        bad.push(format!("{rel}：{name}：段数不对"));
                    }
                    if saved < 12 {
                        saved += 1;
                        std::fs::write(out_dir.join(format!("{saved:02}.docx")), &out.bytes)
                            .unwrap();
                    }
                    let shown: Vec<String> = out
                        .changed
                        .iter()
                        .filter_map(|c| c.shown.clone())
                        .map(|s| s.chars().take(20).collect())
                        .collect();
                    let note = if out.rejected.is_empty() {
                        String::new()
                    } else {
                        format!("（{} 处没做：{}）", out.rejected.len(), out.rejected[0].why)
                    };
                    line.push(format!("{name} ✓ {ms} ms {shown:?}{note}"));
                }
                Ok(out) => {
                    refused += 1;
                    let rj = &out.rejected[0];
                    *kinds.entry(rj.kind.to_string()).or_default() += 1;
                    line.push(format!("{name} 没做（{}：{}）", rj.kind, rj.why));
                }
                Err(Error::BadRange(e)) => {
                    refused += 1;
                    *kinds.entry("bad_range".into()).or_default() += 1;
                    line.push(format!("{name} 没做（{e}）"));
                }
                Err(e) => bad.push(format!("{rel}：{name}：{e:?}")),
            }
        }
        println!("{rel}：{}", line.join("；"));
    }
    println!(
        "{docs} 份：做成 {done} 次，没做 {refused} 次 {kinds:?}；最慢 {} ms（{}）；存了 {saved} 份到 local/tmp/word/refs/",
        slowest.0, slowest.1
    );
    for b in &bad {
        println!("✗ {b}");
    }
    assert!(docs > 0 && bad.is_empty(), "{} 处不对", bad.len());
}

/// 页图（`real_pages_copies`）：每份 .docx、.doc、.rtf、.odt 做出交给 Word 的副本（`pages::prepared`），
/// .docx 除了 `settings.xml`、`[Content_Types].xml` 每个部件逐字节一样，不剩 `updateFields`，读得回来；旧格式原样。不开 Word。
///   ENGINE_WORD_REAL=local cargo test --release -p engine-word --test real real_pages_copies -- --ignored --nocapture
#[test]
#[ignore]
fn real_pages_copies() {
    use engine_word::pages;
    let Some(root) = std::env::var_os("ENGINE_WORD_REAL").map(PathBuf::from) else {
        panic!("先设 ENGINE_WORD_REAL=<放真实副本的目录>");
    };
    let mut list = Vec::new();
    files(&root, &root.join("baseline"), &mut list);
    let (mut docx, mut old, mut stripped, mut skipped) = (0, 0, 0, 0);
    let mut bad: Vec<String> = Vec::new();
    for f in &list {
        let rel = f.strip_prefix(&root).unwrap().display().to_string();
        let Ok(bytes) = std::fs::read(f) else {
            continue;
        };
        match sniff(&bytes) {
            Format::Docx => {}
            Format::Doc | Format::Rtf | Format::Odt => {
                old += 1;
                match pages::prepared(&bytes) {
                    Ok((_, copy)) if copy == bytes => {}
                    other => bad.push(format!("{rel}：旧格式没原样交：{:?}", other.err())),
                }
                continue;
            }
            _ => {
                skipped += 1;
                continue;
            }
        }
        docx += 1;
        let (_, copy) = match pages::prepared(&bytes) {
            Ok(c) => c,
            Err(e) => {
                bad.push(format!("{rel}：{e}（{}）", e.kind()));
                continue;
            }
        };
        let (a, b) = (raw_entries(&bytes), raw_entries(&copy));
        if a.len() != b.len() {
            bad.push(format!("{rel}：部件个数变了"));
            continue;
        }
        for ((na, ca, ra), (nb, cb, rb)) in a.iter().zip(&b) {
            // 关系部件里指到外面的目标（挂在别人机器上的模板这些）在副本里屏蔽掉，1.6.0 起
            let free = na == "[Content_Types].xml"
                || na.ends_with("/settings.xml")
                || na.ends_with(".rels");
            if na != nb || (!free && (ca != cb || ra != rb)) {
                bad.push(format!("{rel}：{na} 不该动"));
            }
        }
        let pkg = Package::read(&copy).unwrap();
        if pkg
            .names()
            .iter()
            .filter(|n| n.ends_with("/settings.xml"))
            .any(|n| pkg.get_str(n).unwrap_or_default().contains("updateFields"))
        {
            bad.push(format!("{rel}：还有 updateFields"));
        }
        if copy != bytes {
            stripped += 1;
            println!("{rel}：去掉了「打开时更新域」、屏蔽了外链或改了模板类型");
        }
        if Document::open(&copy).is_err() {
            bad.push(format!("{rel}：副本打不开"));
        }
    }
    println!(
        ".docx {docx} 份（改了副本的 {stripped} 份），旧格式 {old} 份，别的 {skipped} 份；不对 {} 处",
        bad.len()
    );
    for b in &bad {
        println!("✗ {b}");
    }
    assert!(docx > 0);
    assert!(bad.is_empty());
}

/// 借 Word 更新（`real_update_transplant`，不开 Word）：每份 .docx 拿自己当「Word 存好的」搬一遍，
/// 交回的文件和原件逐字节一样；把每个目录里的数字换掉当「Word 存好的」，只有目录那几段变了。只读。
///
///   ENGINE_WORD_REAL=local cargo test --release -p engine-word --features samples --test real real_update_transplant -- --ignored --nocapture
#[test]
#[ignore]
fn real_update_transplant() {
    use engine_word::update::{self, Job, Options, Saved, Word};
    struct Echo(fn(&[u8]) -> Vec<u8>);
    impl Word for Echo {
        fn update(
            &self,
            copy: &[u8],
            _: &str,
            job: &Job,
            _: &Cancel,
        ) -> engine_word::Result<Saved> {
            Ok(Saved {
                updated: job.save.then(|| (self.0)(copy)),
                pages: 1,
                section_ends: vec![1],
                ..Saved::default()
            })
        }
    }
    /// 目录条目（带 `PAGEREF _Toc` 的段）里显示的数字都加一
    fn bump(copy: &[u8]) -> Vec<u8> {
        let mut pkg = Package::read(copy).unwrap();
        let doc = Document::open(copy).unwrap();
        let main = doc.main_part().to_string();
        let xml = pkg.get_str(&main).unwrap();
        let para = regex::Regex::new(r"(?s)<w:p\b[^>]*>.*?</w:p>").unwrap();
        let text = regex::Regex::new(r"(<w:t(?:\s[^>]*)?>)([^<]*)(</w:t>)").unwrap();
        let new = para.replace_all(&xml, |c: &regex::Captures| {
            let p = &c[0];
            if !p.contains("PAGEREF _Toc") {
                return p.to_string();
            }
            text.replace_all(p, |t: &regex::Captures| {
                let s: String = t[2]
                    .chars()
                    .map(|ch| match ch.to_digit(10) {
                        Some(d) => char::from_digit((d + 1) % 10, 10).unwrap(),
                        None => ch,
                    })
                    .collect();
                format!("{}{s}{}", &t[1], &t[3])
            })
            .into_owned()
        });
        pkg.set(&main, new.into_owned().into_bytes());
        pkg.write().unwrap()
    }
    let Some(root) = std::env::var_os("ENGINE_WORD_REAL").map(PathBuf::from) else {
        panic!("先设 ENGINE_WORD_REAL=<放真实副本的目录>");
    };
    let mut list = Vec::new();
    files(&root, &root.join("baseline"), &mut list);
    let cancel = Cancel::new();
    let (mut docs, mut with_toc, mut moved) = (0, 0, 0);
    let mut bad: Vec<String> = Vec::new();
    for f in list
        .iter()
        .filter(|f| f.extension().is_some_and(|x| x == "docx"))
    {
        let rel = f.strip_prefix(&root).unwrap().display().to_string();
        let bytes = std::fs::read(f).unwrap();
        let Ok(base) = Document::open(&bytes) else {
            continue;
        };
        // Strict 文件整份转成常规写法，不逐部件比（见 `tests/open.rs`）
        if rel.starts_with("strict/") {
            continue;
        }
        docs += 1;
        let t = std::time::Instant::now();
        // 自己当 Word 的：逐字节一样
        match update::run(&bytes, &Options::default(), &Echo(|c| c.to_vec()), &cancel) {
            Ok(out) => {
                if out.bytes.as_deref() != Some(bytes.as_slice()) {
                    bad.push(format!("{rel}：自己搬自己，文件变了"));
                }
                if !(out.tocs.is_empty() && out.fields.is_empty() && out.bookmarks.is_empty()) {
                    bad.push(format!(
                        "{rel}：自己搬自己，搬了 {} 个目录、{} 处域",
                        out.tocs.len(),
                        out.fields.len()
                    ));
                }
            }
            Err(e) => {
                bad.push(format!("{rel}：自己搬自己：{e:?}"));
                continue;
            }
        }
        let ms1 = t.elapsed().as_millis();
        // 目录的数字换掉的
        let t = std::time::Instant::now();
        let out = match update::run(&bytes, &Options::default(), &Echo(bump), &cancel) {
            Ok(out) => out,
            Err(e) => {
                bad.push(format!("{rel}：换目录数字：{e:?}"));
                continue;
            }
        };
        let ms2 = t.elapsed().as_millis();
        let new = out.bytes.clone().unwrap();
        if out.tocs.is_empty() {
            if new != bytes {
                bad.push(format!("{rel}：没有目录，文件却变了"));
            }
            println!(
                "{rel}：没有目录（没搬 {:?}），{ms1} + {ms2} ms",
                out.skipped
                    .iter()
                    .map(|s| (&s.code, &s.why))
                    .collect::<Vec<_>>()
            );
            continue;
        }
        with_toc += 1;
        moved += out.tocs.len();
        if !out.fields.is_empty() {
            bad.push(format!(
                "{rel}：目录外搬了 {} 处域：{:?}",
                out.fields.len(),
                out.fields[0]
            ));
        }
        let ranges: Vec<(usize, usize)> = out
            .tocs
            .iter()
            .filter_map(|t| t.para.map(|p| (p, p + t.paras_before)))
            .collect();
        let items = engine_word::preview::diff(Some(&base), &new).unwrap().items;
        for it in &items {
            let inside = it.container.is_none()
                && it.kind == engine_word::preview::Kind::Changed
                && ranges.iter().any(|(a, b)| (*a..*b).contains(&it.para));
            if !inside {
                bad.push(format!("{rel}：目录外的段变了：{} {:?}", it.label, it.kind));
                break;
            }
        }
        let a = Package::read(&bytes).unwrap();
        let b = Package::read(&new).unwrap();
        for n in a.names() {
            if n != base.main_part() && a.get(n) != b.get(n) {
                bad.push(format!("{rel}：{n} 变了"));
            }
        }
        println!(
            "{rel}：{} 个目录 {:?}，变了 {} 段，没搬 {}，{ms1} + {ms2} ms",
            out.tocs.len(),
            out.tocs
                .iter()
                .map(|t| (t.para, t.paras_before, t.paras_after))
                .collect::<Vec<_>>(),
            items.len(),
            out.skipped.len()
        );
    }
    println!("{docs} 份：{with_toc} 份有目录，换了 {moved} 个");
    for b in &bad {
        println!("✗ {b}");
    }
    assert!(docs > 0 && bad.is_empty(), "{} 处不对", bad.len());
}

/// 每份真实 .docx 模拟 Word 另存，再单改一个字。两份临时稿都留在内存。
/// ENGINE_WORD_REAL=../../local/word cargo test --offline -p engine-word --features samples --test real real_readback -- --ignored
#[cfg(feature = "samples")]
#[test]
#[ignore]
fn real_readback() {
    use engine_core::call::{Ctx, Files, LocalHost, ToolError};
    use engine_word::{NS_W, samples, tools};
    use serde_json::json;

    struct Copies<'a> {
        original: &'a [u8],
        edited: &'a [u8],
    }
    impl Files for Copies<'_> {
        fn read(&self, name: &str) -> Result<Vec<u8>, ToolError> {
            match name {
                "original.docx" => Ok(self.original.to_vec()),
                "edited.docx" => Ok(self.edited.to_vec()),
                _ => Err(ToolError::of("file")),
            }
        }
    }

    let root = std::env::var_os("ENGINE_WORD_REAL")
        .map(PathBuf::from)
        .expect("先设 ENGINE_WORD_REAL=<放真实副本的目录>");
    let mut list = Vec::new();
    files(&root, &root.join("baseline"), &mut list);
    let host = LocalHost { yes: false };
    let cancel = Cancel::new();
    let mut count = 0;
    let mut bad = Vec::new();
    for f in list.iter().filter(|p| {
        p.extension()
            .is_some_and(|x| x.eq_ignore_ascii_case("docx"))
    }) {
        let check = || -> Result<(), Box<dyn std::error::Error>> {
            let original = std::fs::read(f)?;
            let document = Document::open(&original)?;
            let main = document.main_part().to_string();
            let mut pkg = document.into_package();
            let args = json!({"original": "original.docx", "file": "edited.docx"});
            let call = |bytes: &[u8]| {
                let files = Copies {
                    original: &original,
                    edited: bytes,
                };
                tools::call(
                    "word_readback",
                    &args,
                    &Ctx {
                        files: &files,
                        ..host.ctx(&cancel)
                    },
                )
            };
            samples::simulate_resave(&mut pkg)?;
            let out = call(&pkg.write()?)?;
            let sections = [
                "text",
                "format",
                "uniform",
                "styles",
                "page",
                "comments",
                "revisions",
            ];
            if out.data["same_content"] != true || sections.iter().any(|s| out.data[s] != json!([]))
            {
                return Err(format!("模拟另存后还有读回改动 {}", out.data["counts"]).into());
            }

            let mut src = pkg.get_str(&main)?;
            let tree = roxmltree::Document::parse(&src)?;
            let chosen = tree
                .descendants()
                .find_map(|n| {
                    if !n.has_tag_name((NS_W, "t"))
                        || n.ancestors().any(|a| {
                            matches!(
                                a.tag_name().name(),
                                "del" | "moveFrom" | "Fallback" | "txbxContent" | "tbl"
                            )
                        })
                    {
                        return None;
                    }
                    let text = n.first_child().filter(|c| c.is_text())?;
                    let raw = text.text()?;
                    // 找够长的一段，换掉一个可见字符，保证接受修订后段落仍能配对。
                    if raw.chars().filter(|c| c.is_alphanumeric()).count() < 4 {
                        return None;
                    }
                    let (at, ch) = raw.char_indices().find(|(_, c)| c.is_alphanumeric())?;
                    let replacement = if ch == '新' { "旧" } else { "新" };
                    let range = text.range();
                    Some((
                        range,
                        xml::escape_text(&format!(
                            "{}{replacement}{}",
                            &raw[..at],
                            &raw[at + ch.len_utf8()..]
                        )),
                    ))
                })
                .ok_or("没有可用于单字替换的段")?;
            src.replace_range(chosen.0, &chosen.1);
            pkg.set(&main, src.into_bytes());
            let out = call(&pkg.write()?)?;
            if out.data["same_content"] != false
                || out.data["counts"]["changed"] != 1
                || out.data["counts"]["added"] != 0
                || out.data["counts"]["deleted"] != 0
                || out.data["text"].as_array().is_none_or(|t| t.len() != 1)
            {
                return Err(format!("只改一个字的读回结果不对 {}", out.data["counts"]).into());
            }
            Ok(())
        };
        count += 1;
        if let Err(e) = check() {
            bad.push(format!("{}：{e}", f.strip_prefix(&root).unwrap().display()));
        }
    }
    for failure in &bad {
        eprintln!("{failure}");
    }
    println!(
        "核对 {count} 份，通过 {} 份，失败 {} 份",
        count - bad.len(),
        bad.len()
    );
    assert!(count > 0 && bad.is_empty(), "{} 份不对", bad.len());
}

#[cfg(feature = "samples")]
#[test]
#[ignore = "真实副本只在本机：ENGINE_WORD_REAL=<目录>"]
fn real_places() {
    use engine_word::comments::{self, CommentOp, Stamp};
    use engine_word::images::{self, ImageOp};
    use engine_word::read::Container;
    use engine_word::refs::{self, RefOp};
    use engine_word::table_edit::{self, TableOp};
    use serde_json::{from_value, json};
    use std::collections::BTreeMap;
    let Some(root) = std::env::var_os("ENGINE_WORD_REAL").map(PathBuf::from) else {
        panic!("先设 ENGINE_WORD_REAL=<放真实副本的目录>");
    };
    let mut list = Vec::new();
    files(&root, &root.join("baseline"), &mut list);
    let (png, bytes) = engine_word::samples::sample_images()
        .into_iter()
        .next()
        .unwrap();
    let media: BTreeMap<String, Vec<u8>> = [(png.to_string(), bytes)].into_iter().collect();
    let (mut docs, mut spots) = (0, BTreeMap::<&str, usize>::new());
    let mut done: BTreeMap<String, usize> = BTreeMap::new();
    let mut said: BTreeMap<String, usize> = BTreeMap::new();
    let mut bad: Vec<String> = Vec::new();
    for f in list
        .iter()
        .filter(|f| f.extension().is_some_and(|x| x == "docx"))
    {
        let rel = f.strip_prefix(&root).unwrap().display().to_string();
        let Ok(doc) = Document::open(&std::fs::read(f).unwrap()) else {
            continue;
        };
        docs += 1;
        let r = doc.read(&ReadOptions::ALL).unwrap();
        // 每个容器的第一段能改的
        let mut at: Vec<(&str, Value, String)> = Vec::new();
        let mut seen: Vec<Container> = Vec::new();
        let mut last_box = 0;
        for p in r.notes.iter().chain(&r.headers).chain(&r.paras) {
            // 页脚的页码段标着「不能改」（换字），这几件工具能做
            let able = p.fixed.is_none() || matches!(p.container, Container::Footer { .. });
            if p.copy || !able || p.plain.trim().is_empty() {
                continue;
            }
            let kind = |k: &engine_word::read::HeaderKind| json!(k);
            let (name, place) = match &p.container {
                Container::Footnote { id } => ("脚注", json!({"in": "footnote", "id": id})),
                Container::Endnote { id } => ("尾注", json!({"in": "endnote", "id": id})),
                Container::Header { section, kind: k } => (
                    "页眉",
                    json!({"in": "header", "section": section, "kind": kind(k)}),
                ),
                Container::Footer { section, kind: k } => (
                    "页脚",
                    json!({"in": "footer", "section": section, "kind": kind(k)}),
                ),
                Container::TextBox if p.para > last_box + 1 => ("文本框", json!({})),
                Container::TextBox => {
                    last_box = p.para;
                    continue;
                }
                _ => continue,
            };
            if p.container == Container::TextBox {
                last_box = p.para;
            } else if seen.contains(&p.container) {
                continue;
            }
            seen.push(p.container.clone());
            if at.iter().filter(|a| a.0 == name).count() >= 2 {
                continue;
            }
            let mut place = place;
            place["para"] = json!(p.para);
            place["starts_with"] = json!(p.plain.chars().take(6).collect::<String>());
            at.push((name, place, p.label.clone()));
        }
        let words = |d: &Document| -> Vec<String> {
            let r = d.read(&ReadOptions::ALL).unwrap();
            r.paras
                .iter()
                .filter(|p| !p.copy && p.container != Container::TextBox && p.cell.is_none())
                .map(|p| p.plain.clone())
                .collect()
        };
        let was = words(&doc);
        let t = std::time::Instant::now();
        for (name, place, label) in &at {
            *spots.entry(name).or_default() += 1;
            let op = |more: Value| -> Value {
                let mut v = place.clone();
                v.as_object_mut()
                    .unwrap()
                    .extend(more.as_object().unwrap().clone());
                json!([v])
            };
            type Tried = engine_word::Result<(Vec<u8>, Vec<engine_word::patch::Refused>)>;
            let mut tried: Vec<(&str, Tried)> = Vec::new();
            let mut comment = CommentOp::add(
                place["para"].as_u64().unwrap() as usize,
                place["starts_with"].as_str().unwrap(),
                None,
                "看这里",
            );
            if let Some(container) = place.get("in") {
                comment.place = from_value(container.clone()).unwrap();
            }
            let talk = comments::apply(&doc, &[comment], &Stamp::now("甲")).unwrap();
            assert!(
                talk.bytes.is_empty()
                    && talk.rejected.len() == 1
                    && talk.rejected[0].kind == "not_editable",
                "{name}"
            );
            *said.entry(format!("{name}批注：not_editable")).or_default() += 1;
            let ops: Vec<TableOp> = from_value(op(
                json!({"op": "create", "rows": [["甲", "乙"]], "widths_cm": [1.5, 1.5]}),
            ))
            .unwrap();
            tried.push((
                "插表",
                table_edit::apply(&doc, &ops, &Cancel::new()).map(|a| (a.bytes, a.rejected)),
            ));
            let ops: Vec<ImageOp> =
                from_value(op(json!({"op": "insert", "src": png, "width_cm": 1.0}))).unwrap();
            tried.push((
                "插图",
                images::apply(&doc, &ops, &media).map(|a| (a.bytes, a.rejected)),
            ));
            let ops: Vec<RefOp> = from_value(op(
                json!({"op": "add_bookmark", "bookmark": "engine_check"}),
            ))
            .unwrap();
            tried.push((
                "书签",
                refs::apply(&doc, &ops, &Cancel::new()).map(|a| (a.bytes, a.rejected)),
            ));
            for (what, out) in tried {
                match out {
                    Ok((bytes, rejected)) => {
                        for x in &rejected {
                            *said.entry(format!("{name}{what}：{}", x.kind)).or_default() += 1;
                        }
                        if bytes.is_empty() {
                            continue;
                        }
                        *done.entry(format!("{name}{what}")).or_default() += 1;
                        let new = Document::open(&bytes).unwrap();
                        if words(&new) != was {
                            bad.push(format!("{rel} {label} {what}：正文的字变了"));
                        }
                    }
                    Err(e) if matches!(e.kind(), "verify_failed" | "bad_doc") => {
                        bad.push(format!("{rel} {label} {what}：{e}"));
                    }
                    Err(e) => {
                        *said
                            .entry(format!("{name}{what}：{}", e.kind()))
                            .or_default() += 1;
                    }
                }
            }
        }
        println!("{rel}：{} 处，{} ms", at.len(), t.elapsed().as_millis());
    }
    println!("{docs} 份；挑的地方 {spots:?}\n做了 {done:?}\n没做 {said:?}");
    for b in &bad {
        println!("✗ {b}");
    }
    assert!(docs > 0 && bad.is_empty(), "{} 处不对", bad.len());
}

/// 只读副本，域重算的新包留在内存里。
#[test]
#[ignore = "ENGINE_WORD_REAL 指向真实副本目录"]
fn real_math_fields() {
    let root = PathBuf::from(std::env::var_os("ENGINE_WORD_REAL").unwrap());
    let mut paths = Vec::new();
    files(&root, &root.join("baseline"), &mut paths);
    let (
        mut total,
        mut opened,
        mut formulas,
        mut tags,
        mut refreshed,
        mut unsupported,
        mut failures,
    ) = (0, 0, 0, 0, 0, 0, 0);
    for p in paths
        .iter()
        .filter(|p| p.extension().is_some_and(|v| v == "docx"))
    {
        total += 1;
        let Ok(d) = Document::open(&std::fs::read(p).unwrap()) else {
            continue;
        };
        opened += 1;
        let Ok(found) = engine_word::math::list(&d) else {
            failures += 1;
            continue;
        };
        formulas += found.len();
        tags += found.iter().filter(|x| x.number.is_some()).count();
        if !found.is_empty() {
            match engine_word::fields::refresh(&d) {
                Ok(_) => refreshed += 1,
                Err(e) if e.kind() == "unsupported" => unsupported += 1,
                Err(_) => failures += 1,
            }
        }
    }
    println!(
        "docx={total} opened={opened} formulas={formulas} tags={tags} refreshed={refreshed} unsupported={unsupported} failures={failures}"
    );
    assert_eq!(failures, 0);
}

#[test]
#[ignore = "真实副本只在本机：ENGINE_WORD_REAL=<目录>"]
fn real_boxes() {
    use engine_word::edit::{self, Edit, Options, Track};
    use engine_word::read::{Para, View};
    use std::collections::BTreeMap;
    let Some(root) = std::env::var_os("ENGINE_WORD_REAL").map(PathBuf::from) else {
        panic!("先设 ENGINE_WORD_REAL=<放真实副本的目录>");
    };
    let mut list = Vec::new();
    files(&root, &root.join("baseline"), &mut list);
    let opts = ReadOptions {
        parts: Parts::ALL,
        view: View::Marked,
        ..ReadOptions::ALL
    };
    let (mut docs, mut inside, mut hosts) = (0, 0, 0);
    let mut said: BTreeMap<String, usize> = BTreeMap::new();
    let mut bad: Vec<String> = Vec::new();
    for f in list
        .iter()
        .filter(|f| f.extension().is_some_and(|x| x == "docx"))
    {
        let rel = f.strip_prefix(&root).unwrap().display().to_string();
        let Ok(doc) = Document::open(&std::fs::read(f).unwrap()) else {
            continue;
        };
        let Ok(r) = doc.read(&opts) else { continue };
        let all = |r: &engine_word::Reading| -> Vec<Para> {
            let lists = [&r.paras, &r.notes, &r.headers];
            lists.into_iter().flatten().cloned().collect()
        };
        let old = all(&r);
        let boxed = |p: &Para| p.boxed || p.label.starts_with("文本框里");
        let host = |p: &Para| p.has.iter().any(|h| h == "文本框");
        let at: Vec<usize> = (0..old.len())
            .filter(|i| {
                let p = &old[*i];
                p.fixed.is_none() && !p.copy && (boxed(p) || host(p))
            })
            .collect();
        if at.is_empty() {
            continue;
        }
        docs += 1;
        let edits: Vec<Edit> = at
            .iter()
            .map(|i| Edit::for_para(&old[*i], format!("{}改过", old[*i].text)))
            .collect();
        for track in [None, Some(Track::now("Agent"))] {
            let tracked = track.is_some();
            let out = match edit::apply_with(&doc, &edits, &Options { track }) {
                Ok(o) => o,
                Err(e) => {
                    bad.push(format!("{rel}（修订 {tracked}）：{e}"));
                    continue;
                }
            };
            for x in &out.rejected {
                let why = x.why.replace(&x.label, "").chars().take(40).collect();
                *said.entry(why).or_default() += 1;
            }
            if out.changed.is_empty() {
                continue;
            }
            let new = all(&Document::open(&out.bytes).unwrap().read(&opts).unwrap());
            if new.len() != old.len() {
                bad.push(format!("{rel}：段数变了"));
                continue;
            }
            let done: Vec<usize> = out.changed.iter().map(|c| at[c.edit]).collect();
            for (i, (a, b)) in old.iter().zip(&new).enumerate() {
                let want = done.contains(&i);
                if want && b.plain != format!("{}改过", a.plain) {
                    bad.push(format!("{rel} {}：没改对", a.label));
                }
                // 同一个页眉「读」列两次时两处都变；副本跟着变
                if !want
                    && a.plain != b.plain
                    && !a.copy
                    && !matches!(
                        a.container,
                        engine_word::read::Container::Header { .. }
                            | engine_word::read::Container::Footer { .. }
                    )
                {
                    bad.push(format!("{rel} {}：不该变", a.label));
                }
                if want && !tracked {
                    if boxed(a) {
                        inside += 1;
                    } else {
                        hosts += 1;
                    }
                }
            }
            let count = |copy: bool| {
                new.iter()
                    .filter(|p| boxed(p) && p.copy == copy && p.plain.ends_with("改过"))
                    .count()
            };
            if count(true) > count(false) {
                bad.push(format!("{rel}：副本比正本改得多"));
            }
        }
    }
    println!("{docs} 份有文本框：框里改了 {inside} 段，锚着文本框的改了 {hosts} 段");
    for (why, n) in &said {
        println!("  没改 {n} 处：{why}");
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
    assert!(inside > 0);
}
