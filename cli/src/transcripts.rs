//! 本机逐字稿管理，不经模型工具。
use engine_audio::store::{self, Listing, Store};
use engine_core::{
    Cancel,
    call::ToolError,
    command::{self, Context},
};
use serde_json::{Value, json};
use std::{
    ffi::OsString,
    io,
    time::{Duration, SystemTime},
};

pub fn run(args: &[OsString], cancel: &Cancel) -> u8 {
    let json_output = args.iter().any(|a| a == "--json");
    match execute(args, cancel) {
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

fn execute(args: &[OsString], cancel: &Cancel) -> Result<(String, Value), ToolError> {
    let bad =
        |message: &str| ToolError::new("bad_args", message, "用 engine help 看命令用法。", false);
    let mut command_args = vec![];
    let mut context = Context::default();
    let mut yes = false;
    let mut older = None;
    let mut args = args.iter();
    while let Some(arg) = args.next() {
        let arg = arg.to_str().ok_or_else(|| bad("参数不是有效的 UTF-8。"))?;
        match arg {
            "--yes" => yes = true,
            "--json" => {}
            "--context" => {
                let source = args
                    .next()
                    .and_then(|a| a.to_str())
                    .ok_or_else(|| bad("缺少 context 文件。"))?;
                context =
                    command::read_context(source, &mut io::stdin().lock()).map_err(|e| bad(&e))?;
            }
            "--older-than" => {
                let days = args
                    .next()
                    .and_then(|a| a.to_str())
                    .and_then(|s| s.parse::<u64>().ok())
                    .and_then(|n| n.checked_mul(86400))
                    .ok_or_else(|| bad("older-than 须为非负整数天。"))?;
                older = Some(
                    SystemTime::now()
                        .checked_sub(Duration::from_secs(days))
                        .ok_or_else(|| bad("older-than 太大。"))?,
                );
            }
            _ if arg.starts_with("--") => return Err(bad("未知选项。")),
            _ => command_args.push(arg),
        }
    }
    let store = Store::at(&context.ledger());
    let error =
        |e: engine_audio::Error| ToolError::new(e.kind(), e.to_string(), e.hint(), e.retry());
    match command_args.as_slice() {
        ["list"] if !yes && older.is_none() => {
            let rows = store
                .map(|s| s.list())
                .transpose()
                .map_err(error)?
                .unwrap_or_default();
            Ok(listing(rows, false))
        }
        ["clear"] => {
            let rows = store
                .map(|s| s.clear(older, yes))
                .transpose()
                .map_err(error)?
                .unwrap_or_default();
            let (text, data) = listing(rows, yes);
            Ok((
                if yes {
                    text
                } else {
                    format!("待清理（加 --yes 执行）：\n{text}")
                },
                data,
            ))
        }
        ["forget", file] if !yes && older.is_none() => {
            let path = context.allowed_path(file)?;
            let fingerprint = store::fingerprint_file(&path, cancel).map_err(error)?;
            let removed = store
                .map(|s| s.forget(&fingerprint))
                .transpose()
                .map_err(error)?
                .unwrap_or(0);
            Ok((
                format!("已清理 {removed} 份稿。"),
                json!({"removed":removed}),
            ))
        }
        _ => Err(bad("engine transcripts 的参数不对。")),
    }
}

fn listing(rows: Vec<Listing>, removed: bool) -> (String, Value) {
    let mut text = format!(
        "{} {} 份录音。",
        if removed { "已清理" } else { "共" },
        rows.len()
    );
    let recordings:Vec<_>=rows.into_iter().map(|row|{
        let last_used=engine_core::callers::utc_timestamp(row.last_used);
        text.push_str(&format!("\n{}：{} 份稿，{}，{}，最后使用 {}",&row.recording[..12],row.versions,engine_audio::time::label(row.duration_ms),row.routes.join("、"),last_used));
        json!({"recording":row.recording,"versions":row.versions,"duration_ms":row.duration_ms,"routes":row.routes,"last_used":last_used})
    }).collect();
    (text, json!({"recordings":recordings,"removed":removed}))
}
