//! `word_readback` 的工具外壳：打开两份文件、计算原字节摘要、写给站主看的清单。

use std::fmt::Write as _;

use engine_core::call::{Ctx, Output, Quote, ToolError};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{DATA_NOTE, file_label, tool_error_in};
use crate::Document;
use crate::readback::{self, Change, Cursor, Kind, Options, RevisionView, Section};
use crate::revisions::clip;

const LIST: usize = 20;

pub(crate) fn word_readback(
    _: &(),
    args: &Value,
    ctx: &Ctx<'_>,
    _: Option<&Quote>,
) -> Result<Output, ToolError> {
    let bad = |why: String| {
        ToolError::new(
            "bad_args",
            why,
            "file 写站主改过的 .docx，original 写排版时留下的原样副本。",
            true,
        )
    };
    let path = |key: &str| {
        args[key]
            .as_str()
            .map(str::trim)
            .filter(|p| !p.is_empty())
            .ok_or_else(|| bad(format!("{key} 要写 .docx 的路径")))
    };
    let (original, file) = (path("original")?, path("file")?);
    let limit = match &args["limit"] {
        Value::Null => Options::default().limit,
        n => n
            .as_u64()
            .filter(|n| (1..=3000).contains(n))
            .map(|n| n as usize)
            .ok_or_else(|| bad("limit 要填 1 到 3000 的整数".into()))?,
    };
    let after = if args["after"].is_null() {
        None
    } else {
        Some(
            serde_json::from_value::<Cursor>(args["after"].clone())
                .map_err(|_| bad("after 要填上次 data.next 中的一条续取位置".into()))?,
        )
    };
    let (original, original_sha256) = open(original, ctx, "原样副本")?;
    let (file, file_sha256) = open(file, ctx, "站主那份")?;
    let out = readback::run_after(&original, &file, &Options { limit }, after, ctx.cancel)
        .map_err(|e| tool_error_in("word_readback", e))?;
    let c = &out.counts;
    let remaining = |section, total: usize| {
        total.saturating_sub(
            after
                .filter(|p| p.section == section)
                .map_or(0, |p| p.offset),
        )
    };
    let mut text = if out.same_content {
        "两份内容一样，没有要读回的改动".to_string()
    } else {
        // 只写有的几样
        let mut parts = Vec::new();
        let mut words = Vec::new();
        for (n, what) in [
            (c.changed, "改了 {} 段字"),
            (c.added, "加了 {} 段"),
            (c.deleted, "删了 {} 段"),
        ] {
            if n > 0 {
                words.push(what.replace("{}", &n.to_string()));
            }
        }
        if !words.is_empty() {
            parts.push(format!("站主{}", words.join("、")));
        }
        if c.format > 0 {
            parts.push(if c.uniform > 0 {
                format!("格式改了 {} 段（{} 处可能全文统一）", c.format, c.uniform)
            } else {
                format!("格式改了 {} 段", c.format)
            });
        }
        for (n, what) in [
            (c.styles, "样式改了 {} 个"),
            (c.page, "页面设置改了 {} 节"),
            (c.comments, "批注 {} 条（当修改意见，不是正文）"),
            (c.revisions, "修订 {} 条"),
        ] {
            if n > 0 {
                parts.push(what.replace("{}", &n.to_string()));
            }
        }
        if parts.is_empty() {
            "读回好了：内容指纹变了，但列得出的改动里没有（可能改了超链接地址或域代码），请站主说一下改了什么。".to_string()
        } else {
            format!("读回好了：{}。", parts.join("；"))
        }
    };
    if c.revisions > 0 {
        let viewing = match out.revision_view {
            RevisionView::Accepted => "按全部接受以后的样子比的",
            RevisionView::Partial => "只接受了其中一部分修订",
            RevisionView::None | RevisionView::Original => "按带修订的原样比的",
        };
        let _ = write!(text, "\n站主那份里有 {} 条修订（{viewing}）", c.revisions);
    }
    section(
        &mut text,
        "文字",
        remaining(Section::Text, c.changed + c.added + c.deleted),
        out.text.iter().map(|it| {
            let before = clip(&it.before, 65);
            let after = clip(&it.after, 65);
            let change = match it.kind {
                Kind::Changed => format!("「{before}」→「{after}」"),
                Kind::Added => format!("新增「{after}」"),
                Kind::Deleted => format!("删掉「{before}」"),
            };
            let mut line = format!("{}　{change}", it.label);
            if let Some(note) = &it.note {
                let _ = write!(line, "（{note}）");
            }
            if !it.revisions.is_empty() {
                let _ = write!(
                    line,
                    "（修订 {}）",
                    it.revisions
                        .iter()
                        .map(usize::to_string)
                        .collect::<Vec<_>>()
                        .join("、")
                );
            }
            line
        }),
    );
    section(
        &mut text,
        "格式",
        remaining(Section::Format, c.format),
        out.format.iter().map(|it| {
            format!(
                "{}（{}）　{}",
                it.label,
                it.style,
                show_changes(&it.changes)
            )
        }),
    );
    section(
        &mut text,
        "全文统一候选",
        remaining(Section::Uniform, c.uniform),
        out.uniform.iter().map(|it| {
            format!(
                "「{}」的 {} 由 {} 改成 {}，共 {} 段",
                it.style,
                it.name,
                it.before,
                it.after,
                it.paras.len()
            )
        }),
    );
    if !out.uniform.is_empty() {
        add_line(&mut text, "问站主存成派生模板，还是只算这篇的格式备注。");
    }
    section(
        &mut text,
        "样式",
        remaining(Section::Styles, c.styles),
        out.styles.iter().map(|it| {
            let what = match it.kind {
                Kind::Added => "新增",
                Kind::Deleted => "删除",
                Kind::Changed => "修改",
            };
            format!(
                "{what}「{}」（{} 段使用）　{}",
                it.style,
                it.used,
                show_changes(&it.changes)
            )
        }),
    );
    section(
        &mut text,
        "页面",
        remaining(Section::Page, c.page),
        out.page
            .iter()
            .map(|it| format!("第 {} 节　{}", it.section, show_changes(&it.changes))),
    );
    section(
        &mut text,
        "批注",
        remaining(Section::Comments, c.comments),
        out.comments.iter().map(|c| {
            let mut line = format!("{} · {}", c.label, c.author);
            if let Some(day) = &c.date {
                let _ = write!(line, " · {day}");
            }
            if let Some(p) = c.para {
                let _ = write!(line, " · 第 {p} 段「{}」", clip(&c.quote, 30));
            }
            if let Some(reply) = c.reply_to {
                let _ = write!(line, " · 回复批注 {reply}");
            }
            if c.resolved {
                line.push_str(" · 已解决");
            }
            if c.new {
                line.push_str(" · 新增");
            }
            if c.moved {
                line.push_str(" · 位置变了");
                if let Some(old) = &c.previous_anchor {
                    let _ = write!(
                        line,
                        "（原在第 {} 段第 {} 字处）",
                        old.start.para,
                        old.start.char_index + 1
                    );
                }
            }
            let _ = write!(line, "　{}", clip(&c.text, 100));
            line
        }),
    );
    section(
        &mut text,
        "修订",
        remaining(Section::Revisions, c.revisions),
        out.revisions.iter().map(|r| {
            let day = r
                .date
                .as_deref()
                .map_or(String::new(), |d| format!(" · {d}"));
            format!(
                "修订 {} · {}{day} · {}　{}{}",
                r.revision,
                r.author,
                r.kind.label(),
                r.label,
                crate::revisions::display_text(&r.text, r.context.as_ref())
            )
        }),
    );
    for warning in &out.warnings {
        add_line(&mut text, &format!("提醒：{warning}"));
    }
    if out.truncated {
        add_line(
            &mut text,
            "有些条目超过 limit，将 data.next 中的一条原样传给 after 可续取该节。",
        );
    }
    add_line(&mut text, DATA_NOTE);
    let mut data = serde_json::to_value(out).map_err(|_| ToolError::of("internal"))?;
    data["fingerprint"]["original_sha256"] = json!(original_sha256);
    data["fingerprint"]["file_sha256"] = json!(file_sha256);
    Ok(Output {
        text,
        data,
        ..Output::default()
    })
}

fn open(file: &str, ctx: &Ctx<'_>, which: &str) -> Result<(Document, String), ToolError> {
    let bytes = ctx.files.read(file).map_err(|mut error| {
        error.message = format!("{which}「{}」读不出来", file_label(file));
        error
    })?;
    ctx.cancel.check()?;
    let doc = Document::open(&bytes).map_err(|e| {
        let mut error = if matches!(e, crate::Error::Unsupported(_)) {
            ToolError::new(
                "strict_ooxml",
                "使用 Strict Open XML 格式",
                super::manifest_hint("word_readback", "strict_ooxml").unwrap_or_default(),
                false,
            )
        } else {
            tool_error_in("word_readback", e)
        };
        if error.kind == "damaged" {
            error.message = format!("{which}「{}」损坏，读不出来", file_label(file));
        } else {
            error.message = format!("{which}「{}」{}", file_label(file), error.message);
        }
        error
    })?;
    Ok((doc, crate::verify::hex(&Sha256::digest(&bytes))))
}

/// 另起一行写（前面已经换了行就不再空一行）
fn add_line(text: &mut String, line: &str) {
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(line);
}

fn section(text: &mut String, name: &str, total: usize, lines: impl Iterator<Item = String>) {
    let mut lines = lines.peekable();
    if lines.peek().is_none() {
        return;
    }
    if !text.ends_with('\n') {
        text.push('\n');
    }
    let _ = writeln!(text, "\n### {name}");
    let mut shown = 0;
    for line in lines.take(LIST) {
        let _ = writeln!(text, "- {}", line.replace(['\n', '\t'], " "));
        shown += 1;
    }
    if shown < total {
        let _ = writeln!(text, "……另有 {} 处", total - shown);
    }
}

fn show_changes(changes: &[Change]) -> String {
    changes
        .iter()
        .map(|c| {
            let range = c.chars.map_or(String::new(), |[lo, hi]| {
                let quote = c.quote.as_deref().unwrap_or("");
                format!("（第 {}–{hi} 字「{}」）", lo + 1, clip(quote, 20))
            });
            // 值里已经带着名字的（「不加粗 → 加粗」）不再写名字
            if c.before.contains(c.name) || c.after.contains(c.name) {
                format!("{} → {}{range}", c.before, c.after)
            } else {
                format!("{} {} → {}{range}", c.name, c.before, c.after)
            }
        })
        .collect::<Vec<_>>()
        .join("；")
}
