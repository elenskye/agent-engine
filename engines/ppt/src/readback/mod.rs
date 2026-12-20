//! 对照留底，读回设计内容的变化。
mod comments;
mod diff;
mod extras;
mod narrow;
mod pair;
pub(crate) mod render;
mod snapshot;
mod text;
mod uniform;

use crate::{Document, Error, Format, OldFormat, Result};
use engine_core::Cancel;
use serde::Serialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;

pub use snapshot::{Snapshot, snapshot};

pub const SECTIONS: [(&str, &str); 12] = [
    ("unmatched", "对不准"),
    ("pages", "页"),
    ("text", "文字"),
    ("comments", "批注（修改意见）"),
    ("notes", "备注"),
    ("objects", "对象"),
    ("geometry", "位置尺寸"),
    ("format", "格式"),
    ("masters", "母版、版式和主题"),
    ("uniform", "全稿统一候选"),
    ("repeated", "重复的调整"),
    ("uncovered", "没覆盖到的改动"),
];

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Change {
    pub page: Option<usize>,
    pub old_page: Option<usize>,
    pub id: Option<String>,
    pub old_id: Option<String>,
    pub label: String,
    pub prop: String,
    pub before: Value,
    pub after: Value,
    #[serde(skip_serializing_if = "Value::is_null")]
    pub details: Value,
}

#[derive(Debug, Clone, Serialize)]
pub struct Fingerprints {
    pub original: String,
    pub file: String,
    pub original_sha256: String,
    pub file_sha256: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Readback {
    pub same_content: bool,
    pub fingerprints: Fingerprints,
    pub counts: BTreeMap<String, usize>,
    pub sections: BTreeMap<String, Vec<Change>>,
    pub incomplete: Vec<String>,
    pub uncovered: bool,
    pub warnings: Vec<String>,
    pub next: BTreeMap<String, String>,
}

fn check_format(doc: &Document) -> Result<()> {
    match doc.format() {
        Format::Ppt => Err(Error::OldFormat(OldFormat::Ppt)),
        Format::Keynote => Err(Error::OldFormat(OldFormat::Keynote)),
        _ => Ok(()),
    }
}
fn digest(bytes: &[u8]) -> String {
    Sha256::digest(bytes)
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

pub fn fingerprint(doc: &Document, cancel: &Cancel) -> Result<String> {
    Ok(snapshot(doc, cancel)?.fingerprint())
}

pub fn same_content(original: &Document, file: &Document, cancel: &Cancel) -> Result<bool> {
    check_format(original)?;
    check_format(file)?;
    cancel.check()?;
    if original.fingerprint_source() == file.fingerprint_source() {
        return Ok(true);
    }
    let (a, b) = (snapshot(original, cancel)?, snapshot(file, cancel)?);
    Ok(a.fingerprint() == b.fingerprint()
        && a.incomplete.is_empty()
        && b.incomplete.is_empty()
        && a.uncovered.is_empty()
        && b.uncovered.is_empty())
}

pub fn run(original: &Document, file: &Document, cancel: &Cancel) -> Result<Readback> {
    let (a, b) = (snapshot(original, cancel)?, snapshot(file, cancel)?);
    let fingerprints = Fingerprints {
        original: a.fingerprint(),
        file: b.fingerprint(),
        original_sha256: original.fingerprint_source().into(),
        file_sha256: file.fingerprint_source().into(),
    };
    let identical = fingerprints.original_sha256 == fingerprints.file_sha256;
    let mut out = Readback {
        same_content: identical,
        fingerprints,
        counts: BTreeMap::new(),
        sections: BTreeMap::new(),
        incomplete: vec![],
        uncovered: false,
        warnings: vec![],
        next: BTreeMap::new(),
    };
    if !identical {
        out.incomplete
            .extend(a.incomplete.iter().map(|s| format!("原稿：{s}")));
        out.incomplete
            .extend(b.incomplete.iter().map(|s| format!("修改稿：{s}")));
        diff::compare(&a, &b, &mut out, cancel)?;
        for (which, snapshot) in [("原稿", &a), ("修改稿", &b)] {
            for reason in &snapshot.uncovered {
                out.push(
                    "uncovered",
                    Change {
                        page: None,
                        old_page: None,
                        id: None,
                        old_id: None,
                        label: format!("{which} {reason}"),
                        prop: "chart_cache".into(),
                        before: Value::Null,
                        after: Value::Null,
                        details: Value::Null,
                    },
                );
            }
        }
        out.same_content = out.fingerprints.original == out.fingerprints.file
            && out.incomplete.is_empty()
            && out.sections.values().all(Vec::is_empty);
    }
    for entries in out.sections.values_mut() {
        for change in entries {
            narrow::change(change);
        }
    }
    out.uncovered = out.sections.get("uncovered").is_some_and(|v| !v.is_empty());
    for (section, _) in SECTIONS {
        out.counts.insert(
            section.into(),
            out.sections.get(section).map_or(0, Vec::len),
        );
    }
    Ok(out)
}

impl Readback {
    fn push(&mut self, section: &str, change: Change) {
        self.sections
            .entry(section.into())
            .or_default()
            .push(change);
    }
}
