//! `word_outline` 的「题注」「书签」「交叉引用」「超链接」四节：没有的不列，文字和 `data` 都和以前一样。

use std::fmt::Write as _;

use serde_json::{Map, Value, json};

use super::walk;
use crate::caption::{self, Kind};
use crate::document::Document;
use crate::package::relationships;
use crate::patch::rels_path;
use crate::read::Reading;
use crate::{Result, fields, outline};

const LIMIT: usize = 50;

fn kind_name(k: Kind) -> &'static str {
    match k {
        Kind::Table => "table",
        Kind::Figure => "figure",
        Kind::Other => "other",
    }
}

/// 四节的文字（每节前面空一行）和 `data` 里加的键
pub(crate) fn outline_sections(
    doc: &Document,
    reading: &Reading,
) -> Result<(String, Map<String, Value>)> {
    let mut text = String::new();
    let mut data = Map::new();
    let more = |text: &mut String, n: usize, key: &str| {
        if n > LIMIT {
            let _ = writeln!(text, "……还有 {} 个没列（data.{key} 里全有）。", n - LIMIT);
        }
    };

    // 目录、图表目录这类域里认出来的不算
    let seen: Vec<caption::Seen> = caption::scan(doc)?
        .into_iter()
        .filter(|s| {
            !reading
                .paras
                .get(s.para - 1)
                .is_some_and(|p| p.fixed.is_some_and(|f| f.starts_with("域")))
        })
        .collect();
    if !seen.is_empty() {
        let _ = writeln!(text, "\n题注（{} 个）：", seen.len());
        for s in seen.iter().take(LIMIT) {
            let _ = writeln!(
                text,
                "- 第 {} 段：{} {}（{}）「{}」",
                s.para,
                s.label,
                s.number,
                if s.seq_field.is_some() {
                    "域"
                } else {
                    "手写"
                },
                outline::snippet(&s.plain, 40)
            );
        }
        more(&mut text, seen.len(), "captions");
        data.insert(
            "captions".into(),
            json!(
                seen.iter()
                    .map(|s| json!({
                        "para": s.para,
                        "kind": kind_name(s.kind),
                        "label": s.label,
                        "number": s.number,
                        "field": s.seq_field.is_some(),
                        "text": s.plain,
                    }))
                    .collect::<Vec<_>>()
            ),
        );
    }

    let marks = fields::bookmarks(doc)?;
    let shown: Vec<&fields::Bookmark> = marks.iter().filter(|b| !b.hidden).collect();
    let hidden = marks.len() - shown.len();
    if !marks.is_empty() {
        let _ = writeln!(
            text,
            "\n书签（{} 个{}）：",
            shown.len(),
            if hidden > 0 {
                format!("，另有 {hidden} 个「_」开头的隐藏书签没列")
            } else {
                String::new()
            }
        );
        for b in shown.iter().take(LIMIT) {
            let _ = writeln!(
                text,
                "- 「{}」：{}「{}」{}",
                b.name,
                b.label,
                outline::snippet(&b.text, 30),
                if b.spans { "（跨段）" } else { "" }
            );
        }
        more(&mut text, shown.len(), "bookmarks");
        data.insert(
            "bookmarks".into(),
            json!(
                shown
                    .iter()
                    .map(|b| json!({
                        "name": b.name,
                        "para": b.para,
                        "where": b.label,
                        "text": b.text,
                        "spans": b.spans,
                    }))
                    .collect::<Vec<_>>()
            ),
        );
        data.insert("hidden_bookmarks".into(), json!(hidden));
    }

    let main = doc.main_part();
    let src = doc.package().get_str(main)?;
    let w = walk::plain(&src)?;
    let refs: Vec<&walk::WField> = w
        .fields
        .iter()
        .filter(|f| !f.copy && f.target().is_some())
        .collect();
    if !refs.is_empty() {
        let _ = writeln!(text, "\n交叉引用（正文里 {} 个）：", refs.len());
        for f in refs.iter().take(LIMIT) {
            let _ = writeln!(
                text,
                "- 第 {} 段 → 书签「{}」{}（{}），现在显示「{}」",
                f.para,
                f.target().unwrap_or_default(),
                f.target()
                    .and_then(|t| w.mark(&t))
                    .map(|m| format!("（包着「{}」）", outline::snippet(&m.text, 20)))
                    .unwrap_or_default(),
                f.word(),
                outline::snippet(&f.result, 30)
            );
        }
        more(&mut text, refs.len(), "cross_refs");
        data.insert(
            "cross_refs".into(),
            json!(
                refs.iter()
                    .map(|f| json!({
                        "para": f.para,
                        "field": f.word(),
                        "bookmark": f.target(),
                        "shown": f.result,
                        "code": f.code.trim(),
                    }))
                    .collect::<Vec<_>>()
            ),
        );
    }

    let links = w.numbered_links();
    if !links.is_empty() {
        let rels = relationships(doc.package(), &rels_path(main));
        let url = |rid: &Option<String>| {
            rid.as_ref()
                .and_then(|r| rels.iter().find(|x| &x.0 == r))
                .map(|x| x.2.clone())
        };
        let _ = writeln!(text, "\n超链接（{} 个）：", links.len());
        for (i, l) in links.iter().enumerate().take(LIMIT) {
            let to = match (url(&l.rid), &l.anchor) {
                (Some(u), _) => u,
                (None, Some(a)) => format!("书签「{a}」"),
                (None, None) => "（没有目标）".into(),
            };
            let _ = writeln!(
                text,
                "- 超链接 {}：第 {} 段「{}」→ {}",
                i + 1,
                l.para,
                outline::snippet(&l.text, 30),
                outline::snippet(&to, 60)
            );
        }
        more(&mut text, links.len(), "links");
        data.insert(
            "links".into(),
            json!(
                links
                    .iter()
                    .enumerate()
                    .map(|(i, l)| json!({
                        "index": i + 1,
                        "para": l.para,
                        "text": l.text,
                        "url": url(&l.rid),
                        "bookmark": l.anchor,
                        "tooltip": l.tooltip,
                    }))
                    .collect::<Vec<_>>()
            ),
        );
    }
    if !data.is_empty() {
        text.push_str(
            "加删题注、书签、交叉引用、超链接用 word_ref（超链接写「超链接 N」的 N）。\n",
        );
    }
    Ok((text, data))
}
