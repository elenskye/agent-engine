//! 排版和 Pith docx-engine 的对照（v0.4.0）：照 `tools/pith-baseline format` 的做法用本引擎排一遍，逐项比。
//! 样本（`tests/format_baseline.rs`）和真实副本（`tests/real.rs`）共用。
//!
//! 每个用例比：输入一样；排出的文件逐字节一样（不一样时列出哪几个部件不同）；`Report`、保真问题、规范核对、
//! 只检查的项、报告的 Markdown 都一样（带结构类要求的也一样，v0.4.0 Phase 3 起）。
//! `outputs` 交出每个用例排出的文件（`tests/word_app.rs` 拿去给 Word 打开）。

#![allow(dead_code)]

use std::collections::BTreeMap;
use std::path::Path;

use engine_word::package::Package;
use engine_word::plan::Plan;
use engine_word::spec::Spec;
use engine_word::{Error, checks, format, outline, report, verify};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

pub fn hex(b: &[u8]) -> String {
    Sha256::digest(b)
        .iter()
        .map(|x| format!("{x:02x}"))
        .collect()
}

#[derive(Default)]
pub struct Tally {
    /// 和对照一样的用例
    pub same: Vec<String>,
    /// 哪里不一样
    pub problems: Vec<String>,
}

type Only = Vec<(checks::Kind, Option<f64>, Option<f64>)>;

/// 和 `tools/pith-baseline` 的 `format_case` 同一个顺序
fn run(
    input: &[u8],
    spec: &Spec,
    plan: &Plan,
    only: &Only,
) -> Result<(Value, Vec<u8>, String), Error> {
    let original = Package::read(input)?;
    let mut pkg = original.clone();
    let rep = format::apply_with_plan(&mut pkg, spec, plan)?;
    let bytes = pkg.write()?;
    let after = Package::read(&bytes)?;
    let (problems, spec_checks) = verify::verify_all(&original, &after, spec, plan)?;
    let o = outline::read(&after)?;
    let outcomes: Vec<checks::Outcome> = only
        .iter()
        .map(|(k, min, max)| checks::run(&o, *k, *min, *max))
        .collect();
    let md = report::markdown(Some(&rep), &problems, &spec_checks);
    let v = json!({
        "output": {
            "sha256": hex(&bytes),
            "parts": after.entries.iter().map(|e| json!([e.name, hex(&e.data)])).collect::<Vec<_>>(),
        },
        "report": serde_json::to_value(&rep).unwrap(),
        "delivered": problems.is_empty(),
        "problems": serde_json::to_value(&problems).unwrap(),
        "checks": serde_json::to_value(&spec_checks).unwrap(),
        "only_checks": serde_json::to_value(&outcomes).unwrap(),
    });
    Ok((v, bytes, md))
}

fn parts_differ(want: &Value, got: &Value) -> String {
    let list = |v: &Value| -> Vec<(String, String)> {
        v.as_array()
            .map(|a| {
                a.iter()
                    .map(|p| {
                        (
                            p[0].as_str().unwrap().to_string(),
                            p[1].as_str().unwrap().to_string(),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default()
    };
    let (w, g) = (list(want), list(got));
    if w.iter().map(|p| &p.0).ne(g.iter().map(|p| &p.0)) {
        return "部件的名单或顺序不同".into();
    }
    let diff: Vec<&str> = w
        .iter()
        .zip(&g)
        .filter(|(a, b)| a.1 != b.1)
        .map(|(a, _)| a.0.as_str())
        .collect();
    if diff.is_empty() {
        "各部件一样、压缩包的字节不同".into()
    } else {
        format!("不同的部件：{}", diff.join("、"))
    }
}

/// 一个用例：名字、输入的字节、规范、计划
pub struct Case {
    pub name: String,
    pub input: Vec<u8>,
    pub spec: Spec,
    pub plan: Plan,
    /// 引擎修了 Pith 的 Bug、和对照不同的只检查的项：kind → 现在应该数出的值（`cases.json` 的 `differs`）
    pub differs: BTreeMap<String, String>,
}

/// 读 `cases` 列的用例和只检查的项。`doc` 按名字生成样本（`sample` 这类）。
pub fn load(cases: &Path, doc: &dyn Fn(&str) -> Vec<u8>) -> (Vec<Case>, Only) {
    let list: Value =
        serde_json::from_slice(&std::fs::read(cases).expect("读 cases.json")).unwrap();
    let root = cases
        .parent()
        .unwrap()
        .join(list["root"].as_str().unwrap_or("."));
    let read = |rel: &str| std::fs::read(root.join(rel)).unwrap_or_else(|e| panic!("{rel}：{e}"));
    let only_list: Value = match list["checks_file"].as_str() {
        Some(f) => serde_json::from_slice(&read(f)).unwrap(),
        None => list["checks"].clone(),
    };
    let only: Only = only_list
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            (
                serde_json::from_value(c["kind"].clone()).unwrap(),
                c["min"].as_f64(),
                c["max"].as_f64(),
            )
        })
        .collect();
    let all = list["cases"]
        .as_array()
        .unwrap()
        .iter()
        .map(|c| {
            let name = c["name"].as_str().unwrap().to_string();
            let input = match (c["doc"].as_str(), c["file"].as_str()) {
                (Some(d), _) => doc(d),
                (None, Some(f)) => read(f),
                _ => panic!("{name}：doc 或 file 写得不对"),
            };
            let text = |k: &str| c[k].as_str().map(|f| String::from_utf8(read(f)).unwrap());
            let spec = Spec::from_json(&text("spec").unwrap()).unwrap();
            let plan = text("plan").map_or_else(Plan::default, |p| Plan::from_json(&p).unwrap());
            let differs = c["differs"]
                .as_object()
                .map(|m| {
                    m.iter()
                        .map(|(k, v)| (k.clone(), v.as_str().unwrap().to_string()))
                        .collect()
                })
                .unwrap_or_default();
            Case {
                name,
                input,
                spec,
                plan,
                differs,
            }
        })
        .collect();
    (all, only)
}

/// 每个用例排出的文件
pub fn outputs(cases: &Path, doc: &dyn Fn(&str) -> Vec<u8>) -> Vec<(String, Vec<u8>)> {
    let (all, only) = load(cases, doc);
    all.into_iter()
        .map(|c| {
            let (_, bytes, _) = run(&c.input, &c.spec, &c.plan, &only)
                .unwrap_or_else(|e| panic!("{}：{e:?}", c.name));
            (c.name, bytes)
        })
        .collect()
}

/// 跑 `cases` 里的每个用例，和 `baseline` 目录下 pith-baseline 写的结果比。`doc` 按名字生成样本（`sample` 这类）。
pub fn check_all(cases: &Path, baseline: &Path, doc: &dyn Fn(&str) -> Vec<u8>) -> Tally {
    let (all, only) = load(cases, doc);
    let mut tally = Tally::default();
    for Case {
        name,
        input,
        spec,
        plan,
        differs,
    } in all
    {
        let want: Value = serde_json::from_slice(
            &std::fs::read(baseline.join(format!("{name}.json")))
                .unwrap_or_else(|e| panic!("{name} 的对照：{e}")),
        )
        .unwrap();
        let mut bad = |what: String| tally.problems.push(format!("{name}：{what}"));
        if hex(&input) != want["input_sha256"].as_str().unwrap() {
            bad("输入和对照的不是同一个文件".into());
            continue;
        }
        let result = run(&input, &spec, &plan, &only);
        let (got, bytes, md) = match result {
            Ok(r) => r,
            Err(e) => {
                bad(format!("排版出错：{e:?}（对照：{}）", want["error"]));
                continue;
            }
        };
        let before = tally.problems.len();
        let mut bad = |what: String| tally.problems.push(format!("{name}：{what}"));
        if got["output"]["sha256"] != want["output"]["sha256"] {
            bad(format!(
                "排出的文件和对照不一样（{}）",
                parts_differ(&want["output"]["parts"], &got["output"]["parts"])
            ));
        }
        // 引擎修过的只检查的项：数出的应是 differs 里写的值，说明照引擎的写法；别的照对照比
        let mut want = want;
        if let Some(list) = want["only_checks"].as_array_mut() {
            for item in list {
                let kind = item["kind"].as_str().unwrap_or_default().to_string();
                if let Some(now) = differs.get(&kind)
                    && let Some(ours) = got["only_checks"]
                        .as_array()
                        .and_then(|a| a.iter().find(|x| x["kind"] == kind.as_str()))
                    && ours["value"] == now.as_str()
                {
                    *item = ours.clone();
                }
            }
        }
        for k in ["report", "delivered", "problems", "checks", "only_checks"] {
            if got[k] != want[k] {
                bad(format!(
                    "{k} 不一样：\n  对照 {}\n  现在 {}",
                    want[k], got[k]
                ));
            }
        }
        let want_md =
            String::from_utf8(std::fs::read(baseline.join(format!("{name}.md"))).unwrap()).unwrap();
        if md != want_md {
            bad("报告的 Markdown 不一样".into());
        }
        let want_docx = std::fs::read(baseline.join(format!("{name}.docx"))).unwrap();
        if bytes != want_docx {
            bad("排出的文件和对照里存的 .docx 不一样".into());
        }
        if tally.problems.len() == before {
            if differs.is_empty() {
                tally.same.push(name);
            } else {
                let kinds: Vec<&str> = differs.keys().map(String::as_str).collect();
                tally.same.push(format!(
                    "{name}（只检查的项 {} 和 Pith 不同：引擎修过）",
                    kinds.join("、")
                ));
            }
        }
    }
    tally
}

/// `word_style` 在真实论文上跑的几组（v0.4.0 Phase 4）：名字、参数（不含 file）
pub fn style_runs() -> Vec<(&'static str, Value)> {
    vec![
        (
            "body-headings",
            json!({ "styles": [
                { "style": "正文", "font_latin": "Times New Roman", "font_east_asia": "宋体", "size_pt": 12, "line_spacing": 1.5, "first_line_indent_chars": 2, "align": "both" },
                { "style": "标题 1", "font_east_asia": "黑体", "size_pt": 16, "bold": true, "align": "center", "space_before_pt": 24, "space_after_pt": 18 },
                { "style": "标题 2", "font_east_asia": "黑体", "size_pt": 14, "align": "left" }
            ] }),
        ),
        (
            "page-landscape",
            json!({ "page": { "paper": "A4", "orientation": "landscape", "margins_cm": { "top": 2, "bottom": 2, "left": 3, "right": 2 }, "header_cm": 1.2, "footer_cm": 1.2, "gutter_cm": 0 } }),
        ),
        (
            "bib-caption-letter",
            json!({
                "styles": [
                    { "style": "参考文献", "font_latin": "Times New Roman", "font_east_asia": "宋体", "size_pt": 10.5, "line_spacing_exact_pt": 16 },
                    { "style": "题注", "italic": true, "size_pt": 10.5, "align": "center" },
                    { "style": "页眉", "size_pt": 9, "color": "404040" }
                ],
                "page": { "paper": "Letter", "orientation": "portrait" }
            }),
        ),
    ]
}
