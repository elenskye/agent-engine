//! 本机逐字稿管理，不经模型工具。
use engine_audio::store::{self, Cleared, Listing, Store};
use engine_core::{
    Cancel,
    call::ToolError,
    command::{self, Context, Parsed},
};
use serde_json::{Value, json};
use std::{
    io,
    time::{Duration, SystemTime},
};

pub fn run(parsed: Parsed, cancel: &Cancel) -> u8 {
    let json_output = parsed.json;
    match execute(parsed, cancel) {
        Ok((text, data)) => {
            if json_output {
                println!("{data}");
            } else {
                println!("{text}");
            }
            0
        }
        Err(e) => {
            if json_output {
                println!("{}", json!({"error":e}));
            } else {
                eprintln!("{}", e.message);
            }
            if e.kind == "bad_args" { 2 } else { 1 }
        }
    }
}

fn execute(parsed: Parsed, cancel: &Cancel) -> Result<(String, Value), ToolError> {
    let bad =
        |message: &str| ToolError::new("bad_args", message, "用 engine help 看命令用法。", false);
    let context = match parsed.context {
        Some(source) => {
            command::read_context(&source, &mut io::stdin().lock()).map_err(|e| bad(&e))?
        }
        None => Context::default(),
    };
    let yes = parsed.yes;
    let older = parsed
        .older_than
        .map(|days| {
            days.checked_mul(86400)
                .and_then(|s| SystemTime::now().checked_sub(Duration::from_secs(s)))
                .ok_or_else(|| bad("older-than 太大。"))
        })
        .transpose()?;
    let store = Store::at(&context.ledger());
    let error =
        |e: engine_audio::Error| ToolError::new(e.kind(), e.to_string(), e.hint(), e.retry());
    let words: Vec<&str> = parsed.command[1..].iter().map(String::as_str).collect();
    match words.as_slice() {
        ["list"] if !yes => {
            let rows = store
                .map(|s| s.list())
                .transpose()
                .map_err(error)?
                .unwrap_or_default();
            Ok(listing(&rows))
        }
        ["clear"] => {
            let Some(store) = store else {
                return Ok(if yes { cleared(&[]) } else { listing(&[]) });
            };
            let rows = store.clear(older, yes).map_err(error)?;
            if yes {
                return Ok(cleared(&rows));
            }
            let (text, data) = listing(&rows);
            Ok((format!("待清理（加 --yes 执行）：\n{text}"), data))
        }
        ["forget", file] if !yes => {
            let path = context.allowed_path(file)?;
            let fingerprint = store::fingerprint_file(&path, cancel).map_err(error)?;
            let done = store
                .map(|s| s.forget(&fingerprint))
                .transpose()
                .map_err(error)?
                .unwrap_or_default();
            let (skipped, why) = left(&done);
            let mut text = format!("已清理 {} 份稿。", done.removed);
            let mut data = json!({"removed":done.removed,"skipped":skipped});
            if skipped > 0 {
                text = format!("删了 {} 份稿，跳过 {skipped} 份：{why}。", done.removed);
                data["why"] = json!(why);
            }
            Ok((text, data))
        }
        _ => Err(bad("engine transcripts 的参数不对。")),
    }
}

/// 没删的几份，和为什么。
fn left(done: &Cleared) -> (usize, String) {
    let why: Vec<_> = [
        (done.kept, "有结果不明或还没取回的付费请求，或状态读不懂"),
        (done.busy, "正在转写或刚用过"),
    ]
    .into_iter()
    .filter(|(n, _)| *n > 0)
    .map(|(_, why)| why)
    .collect();
    (done.kept + done.busy, why.join("；"))
}

fn line(row: &Listing) -> (String, Value) {
    let last_used = engine_core::callers::utc_timestamp(row.last_used);
    let text = format!(
        "\n{}：{} 份稿，{}，{}，最后使用 {last_used}",
        &row.recording[..12],
        row.versions,
        engine_audio::time::label(row.duration_ms),
        row.routes.join("、"),
    );
    let data = json!({"recording":row.recording,"versions":row.versions,"duration_ms":row.duration_ms,"routes":row.routes,"last_used":last_used});
    (text, data)
}

fn listing(rows: &[Listing]) -> (String, Value) {
    let mut text = format!("共 {} 份录音。", rows.len());
    let recordings: Vec<_> = rows
        .iter()
        .map(|row| {
            let (line, data) = line(row);
            text.push_str(&line);
            data
        })
        .collect();
    (text, json!({"recordings":recordings}))
}

fn cleared(rows: &[Listing]) -> (String, Value) {
    let (mut removed, mut skipped) = (0, 0);
    let mut lines = String::new();
    let mut recordings = vec![];
    for row in rows {
        let gone = row.cleared.removed;
        let (kept, why) = left(&row.cleared);
        removed += gone;
        skipped += kept;
        let (text, mut data) = line(row);
        lines.push_str(&text);
        lines.push_str(&format!("；删 {gone}、跳过 {kept}"));
        data["removed"] = json!(gone);
        data["skipped"] = json!(kept);
        if !why.is_empty() {
            lines.push_str(&format!("（{why}）"));
            data["why"] = json!(why);
        }
        recordings.push(data);
    }
    (
        format!("删了 {removed} 份稿，跳过 {skipped} 份。{lines}"),
        json!({"removed":removed,"skipped":skipped,"recordings":recordings}),
    )
}
