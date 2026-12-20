//! `word_readback` 的工具外壳：打开两份文件、计算原字节摘要、写给站主看的清单。

use std::fmt::Write as _;

use engine_core::call::{Ctx, Output, Quote, ToolError};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use super::{DATA_NOTE, file_label, tool_error_in};
use crate::Document;
use crate::readback::{self, Change, Cursor, Kind, Options, RevisionView, Section, TextChange};
use crate::revisions::clip;

const LIST_CHARS: usize = 20_000;
const SECTION_CHARS: usize = 2_000;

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
    let read = |file, which| {
        let bytes = ctx.files.read(file).map_err(|mut error| {
            error.message = format!("{which}「{}」读不出来", file_label(file));
            error
        })?;
        ctx.cancel.check()?;
        let sha256 = crate::verify::hex(&Sha256::digest(&bytes));
        Ok::<_, ToolError>((bytes, sha256))
    };
    let (original_bytes, original_sha256) = read(original, "原样副本")?;
    let (file_bytes, file_sha256) = read(file, "站主那份")?;
    let digest = Sha256::digest(format!("{original_sha256}{file_sha256}"));
    let files = u64::from_be_bytes(digest[..8].try_into().unwrap());
    if after.and_then(|p| p.files).is_some_and(|id| id != files) {
        return Err(ToolError::new(
            "stale_cursor",
            "文件在两次读回之间变了",
            "不带 after，从头读回。",
            true,
        ));
    }
    let original = open(original_bytes, original, "原样副本")?;
    let file = open(file_bytes, file, "站主那份")?;
    let mut out = readback::run_after(&original, &file, &Options { limit }, after, ctx.cancel)
        .map_err(|e| tool_error_in("word_readback", e))?;
    let c = &out.counts;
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
    let sections = [
        (
            Section::Text,
            "文字",
            out.text
                .iter()
                .map(|it| {
                    let change = match it.kind {
                        Kind::Changed => show_spans(it),
                        Kind::Added => format!("新增「{}」", it.after),
                        Kind::Deleted => format!("删掉「{}」", it.before),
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
                })
                .collect::<Vec<_>>(),
        ),
        (
            Section::Format,
            "格式",
            out.format
                .iter()
                .map(|it| {
                    format!(
                        "{}（{}）　{}",
                        it.label,
                        it.style,
                        show_changes(&it.changes)
                    )
                })
                .collect::<Vec<_>>(),
        ),
        (
            Section::Uniform,
            "全文统一候选",
            out.uniform
                .iter()
                .map(|it| {
                    format!(
                        "「{}」的 {} 由 {} 改成 {}，共 {} 段",
                        it.style,
                        it.name,
                        it.before,
                        it.after,
                        it.paras.len()
                    )
                })
                .collect::<Vec<_>>(),
        ),
        (
            Section::Styles,
            "样式",
            out.styles
                .iter()
                .map(|it| {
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
                })
                .collect::<Vec<_>>(),
        ),
        (
            Section::Page,
            "页面",
            out.page
                .iter()
                .map(|it| format!("第 {} 节　{}", it.section, show_changes(&it.changes)))
                .collect(),
        ),
        (
            Section::Comments,
            "批注",
            out.comments
                .iter()
                .map(|c| {
                    let mut line = format!("{} · {}", c.label, c.author);
                    if let Some(day) = &c.date {
                        let _ = write!(line, " · {day}");
                    }
                    if let Some(p) = c.para {
                        let _ = write!(line, " · 第 {p} 段「{}」", c.quote);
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
                    let _ = write!(line, "　{}", c.text);
                    line
                })
                .collect::<Vec<_>>(),
        ),
        (
            Section::Revisions,
            "修订",
            out.revisions
                .iter()
                .map(|r| {
                    let day = r
                        .date
                        .as_deref()
                        .map_or(String::new(), |d| format!(" · {d}"));
                    let content = match &r.context {
                        Some([before, after]) => format!("「{before}【{}】{after}」", r.text),
                        None => format!("「{}」", r.text),
                    };
                    let whitespace =
                        if !r.text.is_empty() && r.text.chars().all(char::is_whitespace) {
                            format!(
                                "（{}）",
                                r.text
                                    .replace(' ', "␣")
                                    .replace('\t', "⇥")
                                    .replace(['\r', '\n'], "↵")
                                    .replace('\u{a0}', "⍽")
                                    .replace('\u{3000}', "□")
                            )
                        } else {
                            String::new()
                        };
                    format!(
                        "修订 {} · {}{day} · {}　{}{content}{whitespace}",
                        r.revision,
                        r.author,
                        r.kind.label(),
                        r.label,
                    )
                })
                .collect::<Vec<_>>(),
        ),
    ];
    let lengths = sections.each_ref().map(|(_, _, lines)| {
        lines
            .iter()
            .map(|line| line.chars().count() + 3)
            .collect::<Vec<_>>()
    });
    let mut shown = [0; 7];
    let mut remaining = LIST_CHARS;
    // 每节先取保底份额，再按顺序用余量补齐。首条无论多长都完整列出。
    for (i, sizes) in lengths.iter().enumerate() {
        let mut reserve = SECTION_CHARS;
        for &size in sizes {
            if shown[i] != 0 && size > reserve {
                break;
            }
            shown[i] += 1;
            reserve = reserve.saturating_sub(size);
            remaining = remaining.saturating_sub(size);
        }
    }
    for (i, sizes) in lengths.iter().enumerate() {
        for &size in &sizes[shown[i]..] {
            if size > remaining {
                break;
            }
            shown[i] += 1;
            remaining -= size;
        }
    }
    out.next.clear();
    for ((section, name, lines), shown) in sections.into_iter().zip(shown) {
        if after.is_some_and(|p| p.section != section) {
            continue;
        }
        let total = c.total(section);
        if total == 0 {
            continue;
        }
        let offset = after.map_or(0, |p| p.offset);
        let end = offset + shown;
        let range = if shown == 0 {
            "本次无条目".to_string()
        } else {
            format!("本次第 {} 到第 {end} 条", offset + 1)
        };
        let _ = writeln!(text, "\n\n### {name}（共 {total} 条，{range}）");
        for line in lines.into_iter().take(shown) {
            // 一条占一行：文件里的换行压成空格，原样的在 data 里
            let _ = writeln!(text, "- {}", line.replace(['\n', '\r', '\t'], " "));
        }
        if end < total {
            let cursor = Cursor {
                section,
                offset: end,
                files: Some(files),
            };
            let _ = writeln!(text, "续取该节：after 传 {}", json!(cursor));
            out.next.push(cursor);
        }
        match section {
            Section::Text => out.text.truncate(shown),
            Section::Format => out.format.truncate(shown),
            Section::Uniform => {
                out.uniform.truncate(shown);
                if shown > 0 {
                    add_line(&mut text, "问站主存成派生模板，还是只算这篇的格式备注。");
                }
            }
            Section::Styles => out.styles.truncate(shown),
            Section::Page => out.page.truncate(shown),
            Section::Comments => out.comments.truncate(shown),
            Section::Revisions => out.revisions.truncate(shown),
        }
    }
    out.truncated = !out.next.is_empty();
    for warning in &out.warnings {
        add_line(&mut text, &format!("提醒：{warning}"));
    }
    if out.truncated {
        add_line(
            &mut text,
            "将 data.next 中的一条原样传给 after 可续取该节。",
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

fn open(bytes: Vec<u8>, file: &str, which: &str) -> Result<Document, ToolError> {
    Document::open(&bytes).map_err(|e| {
        let mut error = tool_error_in("word_readback", e);
        if error.kind == "damaged" {
            error.message = format!("{which}「{}」损坏，读不出来", file_label(file));
        } else {
            error.message = format!("{which}「{}」{}", file_label(file), error.message);
        }
        error
    })
}

/// 另起一行写（前面已经换了行就不再空一行）
fn add_line(text: &mut String, line: &str) {
    if !text.is_empty() && !text.ends_with('\n') {
        text.push('\n');
    }
    text.push_str(line);
}

fn show_spans(it: &TextChange) -> String {
    const CONTEXT: usize = 8;
    // 字没变、只有附注（换图、断行）：给段头几个字认地方
    if it.spans.is_empty() {
        return format!("「{}」", clip(&it.after, 30));
    }
    let before: Vec<_> = it.before.chars().collect();
    let after: Vec<_> = it.after.chars().collect();
    let mut groups: Vec<([usize; 2], [usize; 2])> = Vec::new();
    let (mut old_end, mut new_end) = (0, 0);
    for span in &it.spans {
        let start = new_end + (span.at - old_end);
        let gap = span.at - old_end;
        old_end = span.at + span.before.chars().count();
        new_end = start + span.after.chars().count();
        if let Some((old, new)) = groups.last_mut()
            && gap <= CONTEXT * 2
        {
            old[1] = old_end;
            new[1] = new_end;
        } else {
            groups.push(([span.at, old_end], [start, new_end]));
        }
    }
    let context = |chars: &[char], [lo, hi]: [usize; 2]| {
        let start = lo.saturating_sub(CONTEXT);
        let end = (hi + CONTEXT).min(chars.len());
        let value: String = chars[start..end].iter().collect();
        format!(
            "{}{}{}",
            if start > 0 { "…" } else { "" },
            value,
            if end < chars.len() { "…" } else { "" }
        )
    };
    groups
        .into_iter()
        .map(|(old, new)| format!("「{}」→「{}」", context(&before, old), context(&after, new)))
        .collect::<Vec<_>>()
        .join("；")
}

fn show_changes(changes: &[Change]) -> String {
    changes
        .iter()
        .map(|c| {
            let range = c.chars.map_or(String::new(), |[lo, hi]| {
                let quote = c.quote.as_deref().unwrap_or("");
                format!("（第 {}–{hi} 字「{}」）", lo + 1, quote)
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
