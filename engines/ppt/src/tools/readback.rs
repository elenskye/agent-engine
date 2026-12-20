//! 读回的工具入口和按节续取。
use crate::{
    Document, Error, Limits, Open,
    readback::{self, SECTIONS},
};
use engine_core::call::{Ctx, Output, Quote, ToolError};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::fmt::Write;

fn open(limits: &Limits, file: &str, ctx: &Ctx<'_>) -> Result<Document, ToolError> {
    let old = || {
        ToolError::new(
            "old_format",
            "读回只认 Open XML 演示文稿。",
            "请在 PowerPoint 或 Keynote 里另存成 .pptx。",
            false,
        )
    };
    if ctx.files.local_path(file).is_some_and(|p| p.is_dir()) {
        return Err(old());
    }
    if super::written::larger(ctx.files, file, limits.file) {
        return Err(super::tool_error(Error::TooLarge));
    }
    let bytes = ctx.files.read(file)?;
    Document::open(
        bytes,
        &Open {
            limits: *limits,
            name: Some(file.rsplit(['/', '\\']).next().unwrap_or(file).into()),
            cancel: Some(ctx.cancel.clone()),
        },
    )
    .map_err(|e| {
        if matches!(e, Error::OldFormat(_)) {
            old()
        } else {
            super::tool_error(e)
        }
    })
}
pub(super) fn run(
    limits: &Limits,
    args: &Value,
    ctx: &Ctx<'_>,
    _: Option<&Quote>,
) -> Result<Output, ToolError> {
    let old = open(limits, args["original"].as_str().unwrap_or_default(), ctx)?;
    let new = open(limits, args["file"].as_str().unwrap_or_default(), ctx)?;
    let digest = Sha256::digest(format!(
        "{}{}",
        old.fingerprint_source(),
        new.fingerprint_source()
    ));
    let hash: String = digest[..8].iter().map(|v| format!("{v:02x}")).collect();
    let bad = || ToolError::of("bad_args");
    let after = if let Some(cursor) = args["after"].as_str() {
        let mut fields = cursor.split(':');
        let section = fields
            .next()
            .filter(|s| SECTIONS.iter().any(|(k, _)| k == s))
            .ok_or_else(bad)?;
        let offset = fields
            .next()
            .and_then(|s| s.parse::<usize>().ok())
            .ok_or_else(bad)?;
        let given = fields.next().ok_or_else(bad)?;
        if fields.next().is_some() {
            return Err(bad());
        }
        if given != hash {
            return Err(super::tool_error(Error::StaleCursor));
        }
        Some((section, offset))
    } else {
        None
    };
    let limit = args["limit"].as_u64().unwrap_or(100) as usize;
    let mut result = readback::run(&old, &new, ctx.cancel).map_err(super::tool_error)?;
    let mut text = if result.same_content {
        "两份内容一样，没有要读回的改动。".to_owned()
    } else {
        let counts = SECTIONS
            .iter()
            .filter_map(|(k, n)| {
                let count = result.counts[*k];
                (count > 0).then(|| format!("{n} {count} 条"))
            })
            .collect::<Vec<_>>();
        if counts.is_empty() && !result.incomplete.is_empty() {
            "没看出改动，但有地方没读全。".into()
        } else {
            format!("读回好了。{}", counts.join("、"))
        }
    };
    if after.is_some_and(|(s, o)| o >= result.counts[s]) {
        return Err(bad());
    }
    let mut lines: Vec<_> = SECTIONS
        .iter()
        .map(|(key, _)| {
            if after.is_some_and(|(s, _)| s != *key) {
                return Vec::new();
            }
            let offset = after.map_or(0, |(_, o)| o);
            result
                .sections
                .get(*key)
                .into_iter()
                .flatten()
                .skip(offset)
                .take(limit)
                .map(readback::render::line)
                .collect::<Vec<_>>()
        })
        .collect();
    let mut remaining = 20000usize;
    let mut shown = [0usize; 12];
    for (i, lines) in lines.iter().enumerate() {
        let mut reserve = 1500usize;
        for line in lines {
            let size = line.chars().count() + 3;
            if shown[i] > 0 && size > reserve {
                break;
            }
            shown[i] += 1;
            reserve = reserve.saturating_sub(size);
            remaining = remaining.saturating_sub(size);
        }
    }
    for (i, lines) in lines.iter().enumerate() {
        for line in &lines[shown[i]..] {
            let size = line.chars().count() + 3;
            if size > remaining {
                break;
            }
            shown[i] += 1;
            remaining -= size;
        }
    }
    for (i, (key, name)) in SECTIONS.iter().enumerate() {
        if after.is_some_and(|(s, _)| s != *key) {
            result.sections.remove(*key);
            continue;
        }
        let total = result.counts[*key];
        if total == 0 {
            continue;
        }
        let offset = after.map_or(0, |(_, o)| o);
        let end = offset + shown[i];
        let _ = write!(
            text,
            "\n\n### {name}（共 {total} 条，本次第 {} 到第 {end} 条）\n",
            offset + 1
        );
        for line in lines[i].drain(..shown[i]) {
            let _ = writeln!(text, "- {}", super::fence(&line));
        }
        if end < total {
            let cursor = format!("{key}:{end}:{hash}");
            let _ = writeln!(text, "续取该节：after 传 {cursor}");
            result.next.insert((*key).into(), cursor);
        }
        if let Some(items) = result.sections.get_mut(*key) {
            *items = items.drain(offset..end).collect();
        }
        if *key == "uniform" && shown[i] > 0 {
            text.push_str("问站主是否将这些统一改动用于以后生成的文稿。\n");
        }
    }
    for warning in result.incomplete.iter().chain(&result.warnings) {
        let _ = writeln!(text, "\n提醒：{}", super::fence(warning));
    }
    if result.counts["unmatched"] > 0 {
        text.push_str("\n对不准的地方请先问站主。\n");
    }
    if !result.next.is_empty() {
        text.push_str("\n将 data.next 中的一条原样传给 after，续取该节。\n");
    }
    text.push_str(super::DATA_NOTE);
    Ok(Output {
        text,
        data: json!(result),
        ..Output::default()
    })
}
