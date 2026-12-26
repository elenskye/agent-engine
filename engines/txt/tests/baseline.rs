//! Markdown 改之前的结果（加 Pomelo 的写法之前存的）：Pomelo 的写法加进来以后，单元、位置、目录、元数据要和改之前逐字一样。
//!
//! 存：`ENGINE_TXT_LOCAL=$PWD/local ENGINE_TXT_BASELINE=write cargo test --features samples --test baseline`
//! 比：`ENGINE_TXT_LOCAL=$PWD/local cargo test --features samples --test baseline -- --nocapture`
//!
//! 存在 `local/baseline/markdown.json`（不进 Git），每份连原文一起存，以后改了本仓库的文档也照样比。
//! 文档：生成样本里的 Markdown、本仓库的文档、`local/md/` 下的全部（公开文档和见字如面的笔记）。
//! 什么能变、什么不能变见 `diff`；结论见 `docs/decisions.md`「Pomelo 的 Markdown 写法」。

use std::path::{Path, PathBuf};

use engine_txt::{Options, samples};
use serde_json::{Map, Value, json};

fn root() -> Option<PathBuf> {
    let dir = PathBuf::from(std::env::var_os("ENGINE_TXT_LOCAL")?);
    dir.is_dir().then_some(dir)
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        if p.is_dir() {
            walk(&p, out);
        } else if p.extension().is_some_and(|x| x == "md") {
            out.push(p);
        }
    }
}

/// （名字，原文）
fn docs(local: &Path) -> Vec<(String, String)> {
    let mut out = vec![];
    for s in samples::generate() {
        if s.name.ends_with(".md") {
            out.push((
                format!("samples/{}", s.name),
                String::from_utf8(s.bytes).unwrap(),
            ));
        }
    }
    let repo = Path::new(env!("CARGO_MANIFEST_DIR"));
    let mut files = vec![];
    for f in [
        "README.md",
        "../../ROADMAP.md",
        "../../HANDOFF.md",
        "../../CHANGELOG.md",
    ] {
        files.push(repo.join(f));
    }
    walk(&repo.join("docs"), &mut files);
    walk(&local.join("md"), &mut files);
    files.sort();
    for p in files {
        let name = p
            .strip_prefix(local)
            .or_else(|_| p.strip_prefix(repo))
            .unwrap()
            .to_string_lossy()
            .into_owned();
        out.push((name, std::fs::read_to_string(&p).unwrap()));
    }
    out
}

/// 一份文档读出来的样子：单元（种类、位置、文字、find 比的字）、目录、元数据。
fn snapshot(source: &str) -> Value {
    let d = engine_txt::from_bytes(source.as_bytes(), Some("a.md"), &Options::default()).unwrap();
    let units: Vec<Value> = d
        .units
        .iter()
        .map(|u| {
            json!({
                "kind": u.kind,
                "loc": u.loc,
                "text": u.text,
                "ids": u.ids,
                "plain": engine_txt::testing::markdown_plain(&u.text),
            })
        })
        .collect();
    json!({
        "units": units,
        "outline": d.outline,
        "meta": {
            "title": d.meta.title,
            "creators": d.meta.creators,
            "language": d.meta.language,
            "date": d.meta.date,
            "front_matter": d.meta.front_matter,
            "lines": d.meta.lines,
        },
    })
}

fn path(local: &Path) -> PathBuf {
    local.join("baseline/markdown.json")
}

#[test]
fn markdown_reads_the_same_as_before() {
    let Some(local) = root() else {
        eprintln!("没设 ENGINE_TXT_LOCAL，跳过");
        return;
    };
    let file = path(&local);
    if std::env::var("ENGINE_TXT_BASELINE").is_ok_and(|v| v == "write") {
        let mut all = Map::new();
        for (name, source) in docs(&local) {
            let snap = snapshot(&source);
            all.insert(name, json!({ "source": source, "read": snap }));
        }
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(&file, serde_json::to_string_pretty(&all).unwrap()).unwrap();
        eprintln!("存了 {} 份：{}", all.len(), file.display());
        return;
    }
    let Ok(saved) = std::fs::read_to_string(&file) else {
        eprintln!("{} 不在，跳过", file.display());
        return;
    };
    let saved: Map<String, Value> = serde_json::from_str(&saved).unwrap();
    let (mut bad, mut changed, mut fixed) = (vec![], 0, 0);
    for (name, entry) in &saved {
        let now = snapshot(entry["source"].as_str().unwrap());
        let pomelo = name.starts_with("md/pomelo/") || name == "samples/pomelo-note.md";
        // 存的结果里有旧的错：文档中间两条 `---` 之间的内容被 pulldown-cmark 当成 front matter 丢掉了
        if entry["read"]["meta"]["front_matter"]["first"]
            .as_u64()
            .is_some_and(|l| l > 1)
        {
            match recovered(&entry["read"], &now) {
                Ok(n) => {
                    fixed += 1;
                    eprintln!("（修了）{name}：找回 {n} 个单元");
                }
                Err(e) => bad.push(format!("{name}：{e}")),
            }
            continue;
        }
        for (strict, d) in diff(&entry["read"], &now, pomelo) {
            if strict {
                bad.push(format!("{name}：{d}"));
            } else {
                changed += 1;
                eprintln!("（可以变）{name}：{d}");
            }
        }
    }
    for b in &bad {
        eprintln!("{b}");
    }
    eprintln!(
        "比了 {} 份；标题、find 比的字照新写法变了 {changed} 处；修了 front matter 的 {fixed} 份；不该变的变了 {} 处",
        saved.len(),
        bad.len()
    );
    assert!(bad.is_empty());
}

/// 中间的 `---` 不再当 front matter：改之前的单元（文字和起止行）都还在，front matter 没了。交回多出来几个单元。
fn recovered(was: &Value, now: &Value) -> Result<usize, String> {
    if !now["meta"]["front_matter"].is_null() {
        return Err("还有 front matter".into());
    }
    let key = |u: &Value| {
        (
            u["text"].clone(),
            u["loc"]["first"].clone(),
            u["loc"]["last"].clone(),
        )
    };
    let (a, b) = (
        was["units"].as_array().unwrap(),
        now["units"].as_array().unwrap(),
    );
    let have: Vec<_> = b.iter().map(key).collect();
    if let Some(u) = a.iter().find(|u| !have.contains(&key(u))) {
        return Err(format!("改之前的单元没了：{}", u["text"]));
    }
    Ok(b.len() - a.len())
}

/// 两次读出来哪里不一样，一处一条（是不是不该变的，说明）。
///
/// front matter 的列表属性是后来认的（`items`，一行一个 `- 项` 的整条）：去掉再比。
fn without_lists(meta: &Value, was: &Value) -> Value {
    let mut meta = meta.clone();
    let had: Vec<Value> = was["front_matter"]["fields"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|f| f["key"].clone())
        .collect();
    let fields = meta
        .get_mut("front_matter")
        .and_then(|f| f.get_mut("fields"));
    if let Some(fields) = fields.and_then(Value::as_array_mut) {
        fields.retain(|f| f["items"].is_null() || had.contains(&f["key"]));
        for f in fields {
            if let Some(f) = f.as_object_mut() {
                f.remove("items");
            }
        }
    }
    meta
}

/// 一律不能变：单元数、每个单元的文字、id、起止行、第几段；种类只许引用变成提示框（`> [!NOTE]`）。
/// 见字如面的笔记里标题（目录、标题路径）、find 比的字可以变（去掉 Bear 的记号、柚子链接换成显示的字、公式留原文）；
/// 别的文档也只许有 `[[` 的单元的 find 比的字变。
fn diff(was: &Value, now: &Value, pomelo: bool) -> Vec<(bool, String)> {
    let mut out = vec![];
    for key in ["outline", "meta"] {
        let new = if key == "meta" {
            without_lists(&now[key], &was[key])
        } else {
            now[key].clone()
        };
        if was[key] != new {
            out.push((!pomelo, format!("{key}：{} → {}", was[key], new)));
        }
    }
    let (a, b) = (
        was["units"].as_array().unwrap(),
        now["units"].as_array().unwrap(),
    );
    if a.len() != b.len() {
        out.push((true, format!("单元数 {} → {}", a.len(), b.len())));
        return out;
    }
    for (i, (x, y)) in a.iter().zip(b).enumerate() {
        let at = |key: &str| format!("第 {} 个单元的 {key}：{} → {}", i + 1, x[key], y[key]);
        for key in ["text", "ids"] {
            if x[key] != y[key] {
                out.push((true, at(key)));
            }
        }
        if x["kind"] != y["kind"] {
            let callout = x["kind"]["kind"] == "quote" && y["kind"]["kind"] == "callout";
            out.push((!callout, at("kind")));
        }
        if x["loc"] != y["loc"] {
            let mut p = x["loc"].clone();
            p["path"] = y["loc"]["path"].clone();
            out.push((!pomelo || p != y["loc"], at("loc")));
        }
        if x["plain"] != y["plain"] {
            let wiki = x["text"].as_str().is_some_and(|t| t.contains("[["));
            out.push((!pomelo && !wiki, at("plain")));
        }
    }
    out
}
