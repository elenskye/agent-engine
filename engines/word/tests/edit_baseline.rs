//! v0.3 Phase 4：Pomelo 的润色写回用例（`tests/fixtures/baseline/v0.3/edit/`，Phase 1 用旧代码跑出来的）走引擎，
//! 改出的 `word/document.xml` 逐字节一样；Pomelo 拒绝的，引擎也不改、说得出原因。
//!
//! 编号换算（设计稿 §4）：Pomelo 一段一项、一个表格一项（从 0 起）；引擎每段一个编号（从 1 起，表格格子里的段也编）。
//! 改表格的项换成改那几格的段。Pomelo 按「项」才有的几种（把整个表格改成一段字、删整个表格、加行、格子里有
//! 好几段时整格改）引擎的改动里写不出来，单独列在 `NOT_EXPRESSIBLE`。

use std::path::{Path, PathBuf};

use engine_word::Document;
use engine_word::edit::{self, Edit};
use engine_word::package::Package;
use engine_word::read::{Container, Parts, ReadOptions, View};
use serde_json::Value;

fn dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/baseline/v0.3/edit")
}

fn json(path: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

/// Pomelo 的「项」写成引擎的改动写不出来的用例：（名字，为什么）
const NOT_EXPRESSIBLE: &[(&str, &str)] = &[
    (
        "sample-table-as-text",
        "把整个表格改成一段字：引擎按段改，表格的行列不变",
    ),
    (
        "sample-table-deleted",
        "删整个表格：引擎按段改，格子里的段只能把字删光",
    ),
    ("table-row-added", "加一行：改表格结构在 v0.5 的 word_table"),
    (
        "table-two-paras",
        "格子里有两段时整格改：引擎里两段各有编号，分开改",
    ),
];

/// 一项在引擎里是哪几段
enum Unit {
    Para(usize),
    Table(usize),
}

/// 表格的项写成的行：「| a | b |」一行一行（照 Pomelo `table_rows`）
fn table_rows(s: &str) -> Vec<Vec<String>> {
    s.lines()
        .map(str::trim)
        .filter(|l| {
            !l.is_empty()
                && !(l.contains("---") && l.chars().all(|c| matches!(c, '|' | '-' | ':' | ' ')))
        })
        .map(|l| {
            let l = l.strip_prefix('|').unwrap_or(l);
            let l = l.strip_suffix('|').unwrap_or(l);
            l.split('|').map(|c| c.trim().to_string()).collect()
        })
        .collect()
}

fn reading(bytes: &[u8]) -> engine_word::Reading {
    Document::open(bytes)
        .unwrap()
        .read(&ReadOptions {
            parts: Parts::ALL,
            view: View::Marked,
            ..ReadOptions::ALL
        })
        .unwrap()
}

/// Pomelo 的改动 → 引擎的改动；写不出来的交 None
fn convert(bytes: &[u8], items: &Value, edits: &Value) -> Option<Vec<Edit>> {
    let r = reading(bytes);
    let mut units: Vec<Unit> = Vec::new();
    for p in &r.paras {
        match p.container {
            Container::Table { table, .. } => {
                if !matches!(units.last(), Some(Unit::Table(t)) if *t == table) {
                    units.push(Unit::Table(table));
                }
            }
            _ => units.push(Unit::Para(p.para)),
        }
    }
    let items = items.as_array().unwrap();
    assert_eq!(units.len(), items.len(), "项数和引擎对不上");
    let mut out = Vec::new();
    for e in edits.as_array().unwrap() {
        let i = e[0].as_u64().unwrap() as usize;
        let new = e[1].as_str().unwrap();
        let item = &items[i];
        let old_text = item["text"].as_str().unwrap();
        match units[i] {
            Unit::Para(no) => {
                assert!(!item["table"].as_bool().unwrap());
                let starts: String = r.paras[no - 1].text.chars().take(6).collect();
                out.push(Edit::body(no, starts, new));
            }
            Unit::Table(t) => {
                assert!(item["table"].as_bool().unwrap());
                let (old, want) = (table_rows(old_text), table_rows(new));
                let shape = |x: &[Vec<String>]| x.iter().map(Vec::len).collect::<Vec<_>>();
                if new.trim().is_empty() || shape(&old) != shape(&want) {
                    return None;
                }
                for (ri, row) in want.iter().enumerate() {
                    for (ci, text) in row.iter().enumerate() {
                        if *text == old[ri][ci] {
                            continue;
                        }
                        let paras: Vec<_> = r
                            .paras
                            .iter()
                            .filter(|p| {
                                p.container
                                    == Container::Table {
                                        table: t,
                                        row: ri + 1,
                                        col: ci + 1,
                                    }
                            })
                            .collect();
                        if paras.len() != 1 {
                            return None;
                        }
                        out.push(Edit::body(paras[0].para, "", text.clone()));
                    }
                }
            }
        }
    }
    Some(out)
}

fn document_xml(bytes: &[u8]) -> Vec<u8> {
    Package::read(bytes)
        .unwrap()
        .get("word/document.xml")
        .unwrap()
        .to_vec()
}

#[test]
fn pomelo_cases_come_out_byte_for_byte() {
    let d = dir();
    let cases = json(&d.join("cases.json"));
    let mut made: Vec<(String, Vec<u8>)> = Vec::new();
    let (mut same, mut refused, mut skipped) = (0, 0, 0);
    for c in cases.as_array().unwrap() {
        let name = c["name"].as_str().unwrap();
        let input = c["input"].as_str().unwrap();
        let (bytes, items) = match input.strip_prefix("case:") {
            Some(prev) => {
                let bytes = made.iter().find(|m| m.0 == prev).unwrap().1.clone();
                let prev_case = cases
                    .as_array()
                    .unwrap()
                    .iter()
                    .find(|x| x["name"] == prev)
                    .unwrap();
                (bytes, prev_case["result"]["ok"]["items"].clone())
            }
            None => (
                std::fs::read(d.join(format!("{input}.docx"))).unwrap(),
                json(&d.join(format!("{input}.items.json"))),
            ),
        };
        let Some(edits) = convert(&bytes, &items, &c["edits"]) else {
            assert!(
                NOT_EXPRESSIBLE.iter().any(|(n, _)| *n == name),
                "{name}：写不成引擎的改动"
            );
            skipped += 1;
            continue;
        };
        assert!(
            !NOT_EXPRESSIBLE.iter().any(|(n, _)| *n == name),
            "{name}：在 NOT_EXPRESSIBLE 里，却写得出来"
        );
        let doc = Document::open(&bytes).unwrap();
        let out = edit::apply(&doc, &edits).unwrap_or_else(|e| panic!("{name}：{e}"));
        match c["result"].get("ok") {
            Some(_) => {
                assert!(out.rejected.is_empty(), "{name}：{:?}", out.rejected);
                let want = std::fs::read(d.join(format!("{name}.document.xml"))).unwrap();
                let got = document_xml(&out.bytes);
                assert_eq!(
                    String::from_utf8_lossy(&got),
                    String::from_utf8_lossy(&want),
                    "{name}：document.xml"
                );
                // 别的部件逐字节不变
                let (a, b) = (
                    Package::read(&bytes).unwrap(),
                    Package::read(&out.bytes).unwrap(),
                );
                for e in &a.entries {
                    if e.name != "word/document.xml" {
                        assert_eq!(
                            b.get(&e.name),
                            Some(e.data.as_slice()),
                            "{name}：{}",
                            e.name
                        );
                    }
                }
                made.push((name.to_string(), out.bytes));
                same += 1;
            }
            None => {
                // Pomelo 整批不改；引擎只不改不行的那一处，别的照改（站主 2026-11-30 定）
                let pomelo = c["result"]["err"].as_str().unwrap();
                assert_eq!(out.rejected.len(), 1, "{name}：{:?}", out.rejected);
                let partial = edits.len() > 1 || out.changed.iter().any(|c| c.partial);
                assert_eq!(
                    out.changed.is_empty(),
                    !partial,
                    "{name}：Pomelo 拒绝了（{pomelo}），引擎改了 {:?}",
                    out.changed
                );
                println!(
                    "{name}：Pomelo「{pomelo}」→ 引擎「{}」{}",
                    out.rejected[0].why,
                    if out.changed.is_empty() {
                        ""
                    } else {
                        "，别的照改"
                    }
                );
                refused += 1;
            }
        }
    }
    println!("逐字节一样 {same} 个，照旧拒绝 {refused} 个，写不出来 {skipped} 个");
    assert_eq!((same, refused, skipped), (16, 5, 4));
}
