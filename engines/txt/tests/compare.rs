//! 和 Pith concept-engine 逐块对照（v0.3.0 Phase 3，`docs/compare-epub.md`）。
//!
//! 先在 `local/compare/` 跑一遍小程序，用 Pith 本机的 concept-engine 读夹具和真书、存成 JSON：
//! `cd local/compare && cargo run --release -- "$PWD/.."`；
//! 再跑 `ENGINE_TXT_LOCAL=$PWD/local cargo test --release --features samples --test compare -- --nocapture`。
//! 没设 `ENGINE_TXT_LOCAL`、或 JSON 不在，就跳过。
//!
//! 比的是：元数据、页码来源、提示、每一块（文字、id、段内分页点、注释引用、HTML 线索；Pith 按字的位置换成字节）、
//! 目录（标题、层级、指到哪一块）。故意不一样的（`decisions/0007`）归到下面 `KNOWN` 里的种类，别的都算错。

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use engine_txt::{Document, Loc, Options, OutlineItem, PageSource, Unit, samples};
use serde_json::Value;

/// 故意和 Pith 不一样的种类（`decisions/0007`），出现了照样列出来，但不算错。
const KNOWN: &[(&str, &str)] = &[
    ("pre", "`pre` 里的换行和缩进照留，Pith 合并成一个空格"),
    (
        "split-toc",
        "目录指到拆分前的文件名：引擎对上拆分后的第一份，Pith 跳过",
    ),
    (
        "more-files",
        "文件名大小写对不上：引擎不分大小写再找一次，读到了 Pith 跳过的正文",
    ),
    (
        "warning",
        "引擎多出的提示（目录项跳过、加密了别的文件），或少了 Pith 因为读不到而写的提示",
    ),
    (
        "identifier",
        "`Meta.identifier` 只有一个：先取 `unique-identifier` 指的那个",
    ),
];

fn root() -> Option<PathBuf> {
    let dir = PathBuf::from(std::env::var_os("ENGINE_TXT_LOCAL")?);
    dir.join("compare/out").is_dir().then_some(dir)
}

#[derive(Default)]
struct Tally {
    blocks: usize,
    ids: usize,
    pages: usize,
    noterefs: usize,
    toc: usize,
    diffs: Vec<(String, String)>,
}

impl Tally {
    fn diff(&mut self, kind: &str, detail: String) {
        self.diffs.push((kind.to_string(), detail));
    }
}

fn s(v: &Value) -> &str {
    v.as_str().unwrap_or("")
}

fn strings(v: &Value) -> Vec<String> {
    v.as_array()
        .map(|a| a.iter().map(|x| s(x).to_string()).collect())
        .unwrap_or_default()
}

/// Pith 按字的位置 → 本引擎按字节的位置
fn byte_at(text: &str, chars: u64) -> usize {
    text.char_indices()
        .nth(chars as usize)
        .map_or(text.len(), |(b, _)| b)
}

fn collapse(t: &str) -> String {
    t.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn file_of(u: &Unit) -> &str {
    match &u.loc {
        Loc::Epub { file, .. } => file,
        _ => "",
    }
}

fn flatten<'a>(items: &'a [OutlineItem], out: &mut Vec<&'a OutlineItem>) {
    for it in items {
        out.push(it);
        flatten(&it.children, out);
    }
}

fn source_name(p: Option<PageSource>) -> &'static str {
    match p {
        Some(PageSource::Nav) => "page-list",
        Some(PageSource::Ncx) => "ncx-pagelist",
        Some(PageSource::PageMap) => "page-map",
        Some(PageSource::Anchors) => "anchors",
        _ => "none",
    }
}

/// 拆分后的文件名（calibre 的 `*_split_000.html`）→ 拆分前的
fn unsplit(file: &str) -> Option<String> {
    let (stem, ext) = file.rsplit_once('.')?;
    let (base, n) = stem.rsplit_once("_split_")?;
    n.chars()
        .all(|c| c.is_ascii_digit())
        .then(|| format!("{base}.{ext}"))
}

fn compare(pith: &Value, doc: &Document, t: &mut Tally) {
    let m = &doc.meta;
    let opt = |o: &Option<String>| o.clone().unwrap_or_default();
    for (name, ours) in [
        ("title", opt(&m.title)),
        ("language", opt(&m.language)),
        ("publisher", opt(&m.publisher)),
        ("date", opt(&m.date)),
    ] {
        if s(&pith[name]) != ours {
            t.diff(
                "meta",
                format!("{name}：Pith「{}」，引擎「{ours}」", s(&pith[name])),
            );
        }
    }
    if strings(&pith["creators"]) != m.creators {
        t.diff(
            "meta",
            format!("作者：Pith {:?}，引擎 {:?}", pith["creators"], m.creators),
        );
    }
    let ids = strings(&pith["identifiers"]);
    match &m.identifier {
        Some(id) if ids.first() == Some(id) => {}
        Some(id) if ids.contains(id) => t.diff(
            "identifier",
            format!("引擎取「{id}」，Pith 第一个是「{}」", ids[0]),
        ),
        other => t.diff("meta", format!("标识：Pith {ids:?}，引擎 {other:?}")),
    }
    // v0.4.0：全部标识和 Pith 存的一样（`identifier` 只是其中 unique-identifier 指的那一个）
    if m.identifiers != ids {
        t.diff(
            "meta",
            format!("全部标识：Pith {ids:?}，引擎 {:?}", m.identifiers),
        );
    }
    if s(&pith["page_source"]) != source_name(m.page_source) {
        t.diff(
            "page-source",
            format!(
                "Pith {}，引擎 {}",
                s(&pith["page_source"]),
                source_name(m.page_source)
            ),
        );
    }
    let pw = strings(&pith["warnings"]);
    for w in &pw {
        if !m.warnings.contains(w) {
            t.diff("warning", format!("引擎没有 Pith 的提示「{w}」"));
        }
    }
    for w in &m.warnings {
        if !pw.contains(w) {
            t.diff("warning", format!("引擎多出提示「{w}」"));
        }
    }

    // ---- 块 ----
    // 引擎的单元按文件分组（书脊顺序），和 Pith 的 docs 逐份对；没有块的 doc 在引擎里没有单元。
    let mut groups: Vec<(&str, &[Unit])> = Vec::new();
    let mut i = 0;
    while i < doc.units.len() {
        let f = file_of(&doc.units[i]);
        let n = doc.units[i..]
            .iter()
            .take_while(|u| file_of(u) == f)
            .count();
        groups.push((f, &doc.units[i..i + n]));
        i += n;
    }
    let docs = pith["docs"].as_array().unwrap();
    // 每份 Pith doc 的第一块在平铺的块里的下标（目录对照用；引擎多读到正文时会错开，那时另有 more-files）
    let mut start: BTreeMap<String, usize> = BTreeMap::new();
    let mut flat: Vec<(&str, &Value)> = Vec::new();
    for d in docs {
        start.insert(s(&d["file"]).to_string(), flat.len());
        flat.extend(
            d["blocks"]
                .as_array()
                .unwrap()
                .iter()
                .map(|b| (s(&d["file"]), b)),
        );
    }
    let mut g = groups.iter().peekable();
    for d in docs {
        let file = s(&d["file"]);
        let blocks = d["blocks"].as_array().unwrap();
        for (id, _) in d["loose_ids"]
            .as_array()
            .unwrap()
            .iter()
            .filter_map(|x| Some((x.get(0)?.as_str()?, ())))
        {
            t.diff(
                "loose-id",
                format!("{file}：没有块的正文里的 id「{id}」，引擎没交出来"),
            );
        }
        // 引擎多读到的正文（Pith 读不到的）
        while let Some((f, units)) = g.peek()
            && *f != file
            && !docs.iter().any(|d| s(&d["file"]) == *f)
        {
            t.diff(
                "more-files",
                format!("引擎多读到 {f}（{} 个单元）", units.len()),
            );
            g.next();
        }
        if blocks.is_empty() {
            continue;
        }
        let Some((f, units)) = g.next() else {
            t.diff("doc", format!("引擎少了 {file}"));
            continue;
        };
        if *f != file {
            t.diff("doc", format!("Pith 是 {file}，引擎是 {f}"));
            continue;
        }
        if units.len() != blocks.len() {
            t.diff(
                "blocks",
                format!(
                    "{file}：Pith {} 块，引擎 {} 个单元",
                    blocks.len(),
                    units.len()
                ),
            );
        }
        for (k, (b, u)) in blocks.iter().zip(units.iter()).enumerate() {
            t.blocks += 1;
            if !block(b, u, &format!("{file} 第 {k} 块"), t) {
                break; // 一份正文里错开了，后面的都会错，看第一处就够
            }
        }
    }
    for (f, units) in g {
        t.diff(
            "more-files",
            format!("引擎多读到 {f}（{} 个单元）", units.len()),
        );
    }

    // ---- 目录 ----
    let mut ours = Vec::new();
    flatten(&doc.outline, &mut ours);
    let mut ours = ours.into_iter().peekable();
    let units = &doc.units;
    for e in pith["toc"].as_array().unwrap() {
        let (label, file, depth) = (s(&e["label"]).trim(), s(&e["file"]), e["depth"].as_u64());
        let Some(d) = docs.iter().find(|d| s(&d["file"]) == file) else {
            // Pith 跳过；引擎对得上拆分后的文件时会多出这一项
            if let Some(o) = ours.peek()
                && o.title == label
                && let Loc::Epub { file: of, .. } = &o.loc
                && unsplit(of).as_deref() == Some(file)
            {
                t.diff("split-toc", format!("「{label}」→ {file} 引擎对到 {of}"));
                ours.next();
            }
            continue;
        };
        // 指到哪一块（照 Pith `text.rs`）：#片段所在的块（找不到就是第一块），没有块的正文就是下一份的第一块；
        // 再照引擎的规矩：是没有字的块时取同一份正文里后面第一块有字的
        let blocks = d["blocks"].as_array().unwrap();
        let offset = match e["fragment"].as_str() {
            Some(f) => blocks
                .iter()
                .position(|b| {
                    b["ids"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .any(|x| x[0].as_str() == Some(f))
                })
                .unwrap_or(0),
            None => 0,
        };
        let pos = start[file] + offset;
        if pos >= flat.len() {
            continue; // 指到最后一份没有块的正文：两边都不收
        }
        let here = flat[pos].0;
        let at = flat[pos..]
            .iter()
            .take_while(|(f, _)| *f == here)
            .position(|(_, b)| !s(&b["text"]).is_empty())
            .map_or(pos, |p| pos + p);
        let want = at;
        t.toc += 1;
        let Some(o) = ours.next() else {
            t.diff("toc", format!("引擎的目录少了「{label}」"));
            continue;
        };
        if o.title != label || Some(o.level as u64) != depth {
            t.diff(
                "toc",
                format!(
                    "Pith「{label}」第 {depth:?} 级，引擎「{}」第 {} 级",
                    o.title, o.level
                ),
            );
            continue;
        }
        let mut expect = units.get(want).map(|u| u.loc.clone());
        if let (Some(Loc::Epub { chapter, .. }), Loc::Epub { chapter: c, .. }) =
            (&mut expect, &o.loc)
        {
            chapter.clone_from(c);
        }
        if expect.as_ref() != Some(&o.loc) {
            t.diff(
                "toc",
                format!(
                    "「{label}」引擎指到 {}，Pith 指到 {}",
                    o.loc.label(),
                    expect.map(|l| l.label()).unwrap_or_default()
                ),
            );
        }
    }
    for o in ours {
        t.diff("toc", format!("引擎的目录多了「{}」", o.title));
    }
}

/// 比一块；文字对不上就返回 false
fn block(b: &Value, u: &Unit, at: &str, t: &mut Tally) -> bool {
    let h = u.html.as_ref().expect("EPUB 的单元都有 html");
    let text = s(&b["text"]);
    let pre = h.tag == "pre" || h.ancestors.iter().any(|a| a == "pre");
    if text != u.text {
        if pre && collapse(text) == collapse(&u.text) {
            t.diff("pre", format!("{at}：`pre` 的空白"));
            return true; // 位置按合并后的字算，不再比
        }
        let n = text
            .chars()
            .zip(u.text.chars())
            .take_while(|(a, b)| a == b)
            .count();
        let tail = |x: &str| {
            x.chars()
                .skip(n.saturating_sub(10))
                .take(30)
                .collect::<String>()
        };
        t.diff(
            "text",
            format!(
                "{at}：第 {n} 字起 Pith「{}」，引擎「{}」",
                tail(text),
                tail(&u.text)
            ),
        );
        return false;
    }
    if h.tag != s(&b["tag"])
        || h.ancestors != strings(&b["ancestors"])
        || h.semantics != strings(&b["semantics"])
        || Some(h.emphatic) != b["emphatic"].as_bool()
    {
        t.diff(
            "html",
            format!(
                "{at}：Pith {} {:?} {:?} {}，引擎 {} {:?} {:?} {}",
                b["tag"],
                b["ancestors"],
                b["semantics"],
                b["emphatic"],
                h.tag,
                h.ancestors,
                h.semantics,
                h.emphatic
            ),
        );
    }
    let ids: Vec<(String, usize)> = b["ids"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| (s(&x[0]).to_string(), byte_at(text, x[1].as_u64().unwrap())))
        .collect();
    let ours: Vec<(String, usize)> = u.ids.iter().map(|a| (a.id.clone(), a.at)).collect();
    t.ids += ids.len();
    if ids != ours {
        t.diff("ids", format!("{at}：Pith {ids:?}，引擎 {ours:?}"));
    }
    let pages: Vec<(usize, String)> = b["pages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|x| (byte_at(text, x[0].as_u64().unwrap()), s(&x[1]).to_string()))
        .collect();
    let ours: Vec<(usize, String)> = u.breaks.iter().map(|p| (p.at, p.page.clone())).collect();
    t.pages += pages.len();
    if pages != ours {
        t.diff("pages", format!("{at}：Pith {pages:?}，引擎 {ours:?}"));
    }
    let notes: Vec<(usize, String, String)> = b["noterefs"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| {
            let target = match n["target"].as_array() {
                Some(a) => format!("{}#{}", s(&a[0]), s(&a[1])),
                None => String::new(),
            };
            (
                byte_at(text, n["at"].as_u64().unwrap()),
                s(&n["marker"]).to_string(),
                target,
            )
        })
        .collect();
    let ours: Vec<(usize, String, String)> = u
        .noterefs
        .iter()
        .map(|n| (n.at, n.marker.clone(), n.target.clone()))
        .collect();
    t.noterefs += notes.len();
    if notes != ours {
        t.diff("noterefs", format!("{at}：Pith {notes:?}，引擎 {ours:?}"));
    }
    true
}

fn load(path: &Path) -> Value {
    serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap()
}

fn report(name: &str, t: &Tally, bad: &mut Vec<String>) {
    let mut kinds: BTreeMap<&str, usize> = BTreeMap::new();
    for (k, _) in &t.diffs {
        *kinds.entry(k.as_str()).or_default() += 1;
    }
    let kinds: Vec<String> = kinds.iter().map(|(k, n)| format!("{k} {n}")).collect();
    eprintln!(
        "| {name} | {} | {} | {} | {} | {} | {} |",
        t.blocks,
        t.ids,
        t.pages,
        t.noterefs,
        t.toc,
        if kinds.is_empty() {
            "—".to_string()
        } else {
            kinds.join("、")
        }
    );
    for (k, d) in &t.diffs {
        let known = KNOWN.iter().any(|(x, _)| x == k);
        eprintln!("    {}{k}：{d}", if known { "" } else { "✗ " });
        if !known {
            bad.push(format!("{name}：{k}：{d}"));
        }
    }
}

const HEADER: &str = "| 书 | 块 | id | 分页点 | 注释引用 | 目录项 | 不一样的 |\n| --- | --- | --- | --- | --- | --- | --- |";

#[test]
fn pith_fixtures_read_the_same() {
    let Some(root) = root() else {
        eprintln!("没设 ENGINE_TXT_LOCAL 或没有 compare/out，跳过");
        return;
    };
    let out = root.join("compare/out/fixtures");
    let generated = samples::generate();
    let mut bad = vec![];
    eprintln!("{HEADER}");
    for name in [
        "wealth-en-epub3",
        "wealth-en-epub2-split",
        "wealth-zh-epub2",
    ] {
        let pith = load(&out.join(format!("{name}.json")));
        let pith = &pith["ok"];
        // Pith 现拼的字节
        let bytes = std::fs::read(out.join(format!("{name}.epub"))).unwrap();
        let doc = engine_txt::from_bytes(&bytes, Some("x.epub"), &Options::default()).unwrap();
        let mut t = Tally::default();
        compare(pith, &doc, &mut t);
        report(&format!("{name}（Pith 拼的）"), &t, &mut bad);
        // 本引擎照搬的样本：读出来要和 Pith 拼的一样
        let s = generated
            .iter()
            .find(|s| s.name == format!("{name}.epub"))
            .unwrap();
        let doc = engine_txt::from_bytes(&s.bytes, Some(s.name), &Options::default()).unwrap();
        let mut t = Tally::default();
        compare(pith, &doc, &mut t);
        report(&format!("{name}（引擎的样本）"), &t, &mut bad);
    }
    assert!(bad.is_empty(), "和 Pith 不一样：\n{}", bad.join("\n"));
}

#[test]
fn real_books_read_the_same_as_pith() {
    let Some(root) = root() else {
        eprintln!("没设 ENGINE_TXT_LOCAL 或没有 compare/out，跳过");
        return;
    };
    let out = root.join("compare/out/books");
    let mut jsons: Vec<PathBuf> = std::fs::read_dir(&out)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    jsons.sort();
    let mut bad = vec![];
    eprintln!("{HEADER}");
    for j in jsons {
        let name = j.file_stem().unwrap().to_string_lossy().to_string();
        let book = root.join("epub").join(&name);
        if !book.exists() {
            continue;
        }
        let pith = load(&j);
        let ours = engine_txt::open(&book, &Options::default());
        match (&pith.get("ok"), ours) {
            (Some(p), Ok(doc)) => {
                let mut t = Tally::default();
                compare(p, &doc, &mut t);
                report(&name, &t, &mut bad);
            }
            (None, Err(e)) => eprintln!(
                "| {name} | 都读不了：Pith「{}」，引擎「{e}」 |",
                s(&pith["err"])
            ),
            (Some(_), Err(e)) => bad.push(format!("{name}：Pith 读得了，引擎报「{e}」")),
            (None, Ok(_)) => eprintln!(
                "| {name} | Pith 读不了（{}），引擎读得了 |",
                s(&pith["err"])
            ),
        }
    }
    eprintln!("\n不算错的种类：");
    for (k, why) in KNOWN {
        eprintln!("- {k}：{why}");
    }
    assert!(bad.is_empty(), "和 Pith 不一样：\n{}", bad.join("\n"));
}
