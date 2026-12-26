//! `word_outline` 的「题注」「书签」「交叉引用」「超链接」四节：没有的不列，文字和 `data` 都和以前一样。

use std::fmt::Write as _;

use serde_json::{Map, Value, json};

use super::walk;
use crate::caption::{self, Kind};
use crate::focus::{At, Stories};
use crate::package::relationships;
use crate::patch::rels_path;
use crate::read::Container;
use crate::{Result, fields, outline};

const LIMIT: usize = 50;

fn kind_name(k: Kind) -> &'static str {
    match k {
        Kind::Table => "table",
        Kind::Figure => "figure",
        Kind::Other => "other",
    }
}

/// 不在正文里的：记上在哪（`in` 是容器、`where` 是给人看的位置）
fn placed(mut v: Value, at: Option<&At>) -> Value {
    if let Some(at) = at {
        let c = at.spot.container.clone().unwrap_or(Container::TextBox);
        v["container"] = json!(c);
        v["where"] = json!(at.label);
    }
    v
}

fn label(para: usize, at: Option<&At>) -> String {
    at.map_or_else(|| format!("第 {para} 段"), |a| a.label.clone())
}

/// 四节的文字（每节前面空一行）和 `data` 里加的键
pub(crate) fn outline_sections(st: &Stories) -> Result<(String, Map<String, Value>)> {
    let (doc, reading) = (st.doc, &st.reading);
    let mut text = String::new();
    let mut data = Map::new();
    let more = |text: &mut String, n: usize, key: &str| {
        if n > LIMIT {
            let _ = writeln!(text, "……还有 {} 个没列（data.{key} 里全有）。", n - LIMIT);
        }
    };

    // 目录、图表目录这类域里认出来的不算
    let mut seen: Vec<(Option<At>, caption::Seen)> = caption::scan(doc)?
        .into_iter()
        .filter(|s| {
            !reading
                .paras
                .get(s.para - 1)
                .is_some_and(|p| p.fixed.is_some_and(|f| f.starts_with("域")))
        })
        .map(|s| (None, s))
        .collect();
    seen.extend(st.captions().into_iter().map(|(at, s)| (Some(at), s)));
    if !seen.is_empty() {
        let _ = writeln!(text, "\n题注（{} 个）：", seen.len());
        for (at, s) in seen.iter().take(LIMIT) {
            let _ = writeln!(
                text,
                "- {}：{} {}（{}）「{}」",
                label(s.para, at.as_ref()),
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
                    .map(|(at, s)| placed(
                        json!({
                            "para": s.para,
                            "kind": kind_name(s.kind),
                            "label": s.label,
                            "number": s.number,
                            "field": s.seq_field.is_some(),
                            "text": s.plain,
                        }),
                        at.as_ref()
                    ))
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

    // 正文先，再按脚注、尾注、页眉页脚：「超链接 N」和 word_ref 的编号一样
    let main = doc.main_part();
    let walks = st.walks()?;
    let at_of = |part: &str, ps: &[roxmltree::Node], para: usize| {
        (part != main)
            .then(|| {
                ps.get(para.wrapping_sub(1))
                    .and_then(|p| st.at_of(part, *p))
            })
            .flatten()
    };
    let wrapped = |name: &str| walks.iter().find_map(|(_, w, _)| w.mark(name));
    let mut refs: Vec<(Option<At>, &walk::WField)> = Vec::new();
    let mut links: Vec<(Option<At>, &walk::WLink, Option<String>)> = Vec::new();
    for (part, w, ps) in &walks {
        for f in w.fields.iter().filter(|f| !f.copy && f.target().is_some()) {
            refs.push((at_of(part, ps, f.para), f));
        }
        let list = w.numbered_links();
        if list.is_empty() {
            continue;
        }
        let rels = relationships(doc.package(), &rels_path(part));
        for l in list {
            let url = l
                .rid
                .as_ref()
                .and_then(|r| rels.iter().find(|x| &x.0 == r))
                .map(|x| x.2.clone());
            links.push((at_of(part, ps, l.para), l, url));
        }
    }
    if !refs.is_empty() {
        let inside = refs.iter().filter(|(at, _)| at.is_none()).count();
        let _ = writeln!(
            text,
            "\n交叉引用（正文里 {inside} 个{}）：",
            if refs.len() > inside {
                format!("，脚注、页眉这些里 {} 个", refs.len() - inside)
            } else {
                String::new()
            }
        );
        for (at, f) in refs.iter().take(LIMIT) {
            let _ = writeln!(
                text,
                "- {} → 书签「{}」{}（{}），现在显示「{}」",
                label(f.para, at.as_ref()),
                f.target().unwrap_or_default(),
                f.target()
                    .and_then(|t| wrapped(&t))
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
                    .map(|(at, f)| {
                        let v = json!({
                            "para": at.as_ref().map_or(f.para, |a| a.para),
                            "field": f.word(),
                            "bookmark": f.target(),
                            "shown": f.result,
                            "code": f.code.trim(),
                        });
                        placed(v, at.as_ref())
                    })
                    .collect::<Vec<_>>()
            ),
        );
    }

    if !links.is_empty() {
        let _ = writeln!(text, "\n超链接（{} 个）：", links.len());
        for (i, (at, l, url)) in links.iter().enumerate().take(LIMIT) {
            let to = match (url, &l.anchor) {
                (Some(u), _) => u.clone(),
                (None, Some(a)) => format!("书签「{a}」"),
                (None, None) => "（没有目标）".into(),
            };
            let _ = writeln!(
                text,
                "- 超链接 {}：{}「{}」→ {}",
                i + 1,
                label(l.para, at.as_ref()),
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
                    .map(|(i, (at, l, url))| {
                        let v = json!({
                            "index": i + 1,
                            "para": at.as_ref().map_or(l.para, |a| a.para),
                            "text": l.text,
                            "url": url,
                            "bookmark": l.anchor,
                            "tooltip": l.tooltip,
                        });
                        placed(v, at.as_ref())
                    })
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
