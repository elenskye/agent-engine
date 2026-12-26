use std::fmt::Write;

use serde_json::{Value, json};

#[cfg(feature = "pdfium")]
use crate::edit::ObjectKind;
use crate::edit::{AnnotationKind, OutlineItem, Target};
use crate::ocr::{OcrText, PageTable, Tables};
use crate::{
    Content, Document, Error, Flow, Image, ImageFormat, NoTextReason, Ocr, Page, ReadOptions,
    Render, mathpix,
};

use super::{
    Ctx, Output, Quote, ToolError, attachment, file, languages, open_main, report, selected, uint,
};

pub(super) fn info(
    _: &mathpix::Options,
    args: &Value,
    ctx: &Ctx<'_>,
    _: Option<&Quote>,
) -> Result<Output, ToolError> {
    let doc = open_main(args, ctx)?;
    let info = doc.info();
    let mut out = Output {
        text: format!(
            "{}页 PDF，{}。",
            doc.page_count(),
            if info.encrypted {
                "已加密"
            } else {
                "未加密"
            }
        ),
        data: json!({"page_count": doc.page_count(), "info": info, "bibliography":doc.bibliography()}),
        ..Output::default()
    };
    for (name, value) in [("标题", info.title), ("作者", info.author)] {
        if let Some(value) = value {
            let _ = write!(out.text, "\n- {name}　{value}");
        }
    }
    if args["image_counts"] == true {
        let counts = doc.image_counts(ctx.cancel)?;
        let mut csv = String::from("page,image_count\n");
        for (page, count) in &counts {
            let _ = writeln!(csv, "{page},{count}");
        }
        let _ = write!(out.text, "\n{} 页包含图片。", counts.len());
        out.data["pages_with_images"] = json!(counts.len());
        out.data["image_counts_attachment"] = json!("image-counts.csv");
        out.attachments
            .push(attachment("image-counts.csv", "text/csv", csv.into_bytes()));
    }
    Ok(out)
}

/// 文字层只有几行、页图上还有大段字（`read::hidden_text`）时加在那一页后面。
const HIDDEN_TEXT: &str = "提示：这页的文字层只有这几行，页图上还有大段字不在文字层里（像是扫描页）。要读正文，用 pdf_ocr 识别这一页，或用 pdf_mathpix。";
/// 文字层被切成一两个字一行、PDFium 也没取到整行（`read::fragmented`）时加在那一页后面。
const FRAGMENTED: &str = "提示：这页的文字层被切成一两个字一行（Notion、网页打印成的 PDF 常见），字都在但不成句。要读正文，用 pdf_ocr 识别这一页，或带 ocr: true 再读。";
/// 本机识别不太准（`OcrText::uncertain`）时加在那一页后面。
const UNCERTAIN_OCR: &str =
    "提示：这页本机识别的置信度偏低，可能有错字、漏字；要准的话用 pdf_mathpix（要花钱）。";

fn image_attachment(out: &mut Output, name: &str, image: Image) -> String {
    let (extension, mime) = match image.format {
        ImageFormat::Jpeg => ("jpg", "image/jpeg"),
        ImageFormat::Png => ("png", "image/png"),
        ImageFormat::Gray => unreachable!("工具清单只支持 JPEG 和 PNG"),
    };
    let name = format!("{name}.{extension}");
    out.attachments.push(attachment(&name, mime, image.bytes));
    name
}

fn excerpt(text: &str) -> (&str, bool) {
    match text.char_indices().nth(4000) {
        Some((end, _)) => (&text[..end], true),
        None => (text, false),
    }
}

fn heading(markdown: &mut String, index: u32, label: Option<&str>) {
    let _ = write!(markdown, "## 第 {index} 页");
    if let Some(label) = label {
        let _ = write!(markdown, "（{label}）");
    }
    markdown.push_str("\n\n");
}

pub(super) fn read(
    _: &mathpix::Options,
    args: &Value,
    ctx: &Ctx<'_>,
    _: Option<&Quote>,
) -> Result<Output, ToolError> {
    let doc = open_main(args, ctx)?;
    let stamp = engine_core::cursor::Stamp::new(args, doc.original_bytes())?;
    let start = uint(args, "start_page");
    let total = doc.page_count();
    let implicit = args.get("pages").is_none();
    let pages = if implicit {
        if start > total {
            return Err(Error::PageOutOfRange { page: start, total }.into());
        }
        (start..=start.saturating_add(4).min(total)).collect()
    } else {
        let pages = selected(args)?;
        if let Some(&page) = pages.iter().find(|&&page| page > total) {
            return Err(Error::PageOutOfRange { page, total }.into());
        }
        pages
    };
    let max_side = uint(args, "max_side");
    // App 按模型的上下文窗口定一次附几张（Peck 每 5 万 token 一张）；超出的页说明怎么拿到图。
    let max_images = uint(args, "max_images") as usize;
    let images = args["images"] == true && max_images > 0;
    let opts = ReadOptions {
        render: images.then(|| {
            let render = if args["format"] == "png" {
                Render::png(max_side)
            } else {
                Render::jpeg(max_side)
            };
            render.at_most(max_images)
        }),
        ocr: if args["ocr"] == true {
            Ocr::Auto(languages(args))
        } else {
            Ocr::Off
        },
        ..ReadOptions::default()
    };

    let mut data = Vec::with_capacity(pages.len());
    let mut out = Output::default();
    crate::read_each(&doc, &pages, &opts, ctx.cancel, |read| {
        let index = read.index;
        let record = read_page(&doc, read, data.len() + 1, images, &mut out);
        data.push(record);
        report(
            ctx,
            data.len(),
            pages.len(),
            format!("已读取第 {index} 页。"),
        );
        Flow::Continue
    })?;
    ctx.cancel.check()?;
    out.data = json!({"pages": data});
    if let Some(&last) = pages.last().filter(|&&last| implicit && last < total) {
        out.next = Some(stamp.bind(json!({
            "file": file(args), "start_page": last + 1, "images": args["images"],
            "max_images": args["max_images"],
            "format": args["format"], "max_side": args["max_side"], "ocr": args["ocr"],
            "languages": args["languages"],
        })));
    }
    Ok(out)
}

/// 读出来的一页排成 Markdown 加进 `out`，交回这一页的 data。`nth` 是这一页在这次结果里的序号（附件名用）。
fn read_page(doc: &Document, read: Page, nth: usize, images: bool, out: &mut Output) -> Value {
    heading(&mut out.text, read.index, read.label.as_deref());
    let name = format!("page-{}-{nth}", read.index);
    let mut record = json!({"index": read.index});
    if let Some(label) = read.label {
        record["label"] = json!(label);
    }
    let mut note = None;
    let (source, text) = match read.content {
        Content::Text(text) => {
            // 提示只是锦上添花：看页图出错就当没有。
            if crate::read::hidden_text(doc, read.index, &text).unwrap_or(false) {
                note = Some(("hidden_text", HIDDEN_TEXT));
            }
            ("text", text)
        }
        Content::SearchableText(text) => ("ocr", text),
        Content::Ocr(result) => {
            if result.uncertain() {
                note = Some(("uncertain_ocr", UNCERTAIN_OCR));
            }
            ("ocr", result.text)
        }
        Content::Blank => {
            out.text.push_str("空白页。\n");
            ("blank", String::new())
        }
        Content::NoText { reason, partial } => {
            if reason == NoTextReason::Fragmented {
                out.text
                    .push_str("本页的文字层被切碎了，下面是原样的碎行。\n");
                note = Some(("fragmented", FRAGMENTED));
            } else {
                out.text.push_str("本页没有可用的完整文字。\n");
            }
            ("no_text", partial)
        }
        Content::Failed(error) => {
            let _ = writeln!(out.text, "{error}");
            record["error"] = json!(ToolError::from(error));
            ("failed", String::new())
        }
    };
    record["source"] = json!(source);
    if !text.is_empty() {
        let (visible, truncated) = excerpt(&text);
        let _ = writeln!(out.text, "{visible}");
        record["text"] = json!(visible);
        if truncated {
            let path = format!("{name}.txt");
            record["text_attachment"] = json!(path);
            let _ = writeln!(out.text, "\n全文见附件 `{path}`。");
            out.attachments
                .push(attachment(path, "text/plain", text.into_bytes()));
        }
    }
    if let Some((kind, hint)) = note {
        let _ = writeln!(out.text, "\n{hint}");
        record["note"] = json!(kind);
    }
    if let Some(image) = read.image {
        record["image_attachment"] = json!(image_attachment(out, &name, image));
    } else if images && !matches!(source, "blank" | "failed") {
        out.text
            .push_str("（这次附的页图满了，单独读这一页能拿到图。）\n");
        record["image_omitted"] = json!(true);
    }
    out.text.push('\n');
    record
}

pub(super) fn render(
    _: &mathpix::Options,
    args: &Value,
    ctx: &Ctx<'_>,
    _: Option<&Quote>,
) -> Result<Output, ToolError> {
    let doc = open_main(args, ctx)?;
    let page_number = uint(args, "page");
    let format = if args["format"] == "png" {
        ImageFormat::Png
    } else {
        ImageFormat::Jpeg
    };
    let image = doc.render(page_number, format, uint(args, "max_side"))?;
    ctx.cancel.check()?;
    let (width, height) = (image.width, image.height);
    let mut out = Output {
        text: format!("第 {page_number} 页，{width} × {height} 像素。"),
        ..Output::default()
    };
    let name = image_attachment(&mut out, &format!("page-{page_number}"), image);
    out.data = json!({"page":page_number, "format":args["format"], "width":width, "height":height, "attachment":name});
    Ok(out)
}

pub(super) fn ocr(
    _: &mathpix::Options,
    args: &Value,
    ctx: &Ctx<'_>,
    _: Option<&Quote>,
) -> Result<Output, ToolError> {
    let doc = open_main(args, ctx)?;
    let pages = selected(args)?;
    let options = languages(args);
    let with_tables = args["tables"] == true;
    let mut out = Output::default();
    let mut records = Vec::with_capacity(pages.len());
    // 上一页最后那张表，看这页的是不是接着它。
    let mut last: Option<(u32, PageTable)> = None;
    let mut unavailable = false;
    for page in pages.iter().copied() {
        ctx.cancel.check()?;
        let read = if with_tables {
            doc.ocr_tables(page, &options, ctx.cancel)
                .map(|(ocr, tables)| (ocr, Some(tables)))
        } else {
            doc.ocr_cancellable(page, &options, ctx.cancel)
                .map(|ocr| (ocr, None))
        };
        ctx.cancel.check()?;
        let (ocr, tables) = read?;
        let label = doc.label(page);
        heading(&mut out.text, page, label.as_deref());
        let tables = match tables {
            Some(Tables::Found(tables)) => Some(tables),
            Some(Tables::Unavailable) => {
                unavailable = true;
                None
            }
            None => None,
        };
        let before = last.take().filter(|(p, _)| p.checked_add(1) == Some(page));
        let follows = tables
            .as_ref()
            .and_then(|t| t.first())
            .zip(before)
            .is_some_and(|(table, (_, last))| table.continues(&last));
        let (composed, truncated) = match &tables {
            Some(tables) if !tables.is_empty() => with_tables_inline(&ocr, tables, follows),
            _ => {
                let (visible, truncated) = excerpt(&ocr.text);
                (visible.to_owned(), truncated)
            }
        };
        let visible = composed.as_str();
        let _ = write!(out.text, "识别置信度 {:.0}%。\n\n", ocr.confidence * 100.0);
        if visible.is_empty() {
            out.text.push_str("未识别到文字。\n");
        } else {
            let _ = writeln!(out.text, "{visible}");
            if truncated {
                out.text.push_str("\n完整结果见结构化的识别行。\n");
            }
        }
        out.text.push('\n');
        let uncertain = ocr.uncertain();
        if uncertain {
            let _ = writeln!(out.text, "\n{UNCERTAIN_OCR}");
        }
        let mut record = json!({"index":page, "confidence":ocr.confidence, "lines":ocr.lines});
        if uncertain {
            record["note"] = json!("uncertain_ocr");
        }
        if let Some(label) = label {
            record["label"] = json!(label);
        }
        if let Some(mut tables) = tables {
            let list = tables.iter().enumerate();
            record["tables"] = list
                .map(|(i, table)| table_json(table, i + 1, follows && i == 0))
                .collect();
            last = tables.pop().map(|table| (page, table));
        }
        records.push(record);
        report(
            ctx,
            records.len(),
            pages.len(),
            format!("已识别第 {page} 页。"),
        );
    }
    ctx.cancel.check()?;
    out.data = json!({"pages": records});
    if unavailable {
        out.data["tables_unavailable"] = json!(true);
        out.text
            .insert_str(0, "认表格的行列要 macOS 26，这里只有识别出的文字。\n\n");
    }
    Ok(out)
}

/// 页上的字按阅读顺序，写进表格的行换成 Markdown 表。字数上限只管表格以外的字。
fn with_tables_inline(ocr: &OcrText, tables: &[PageTable], follows: bool) -> (String, bool) {
    let mut out = String::new();
    let mut chars = 0;
    let mut truncated = false;
    let mut end = 0;
    let write_table = |out: &mut String, index: usize| {
        let table = &tables[index].table;
        if !out.is_empty() {
            out.truncate(out.trim_end().len());
            out.push_str("\n\n");
        }
        out.push_str(&table.caption(index + 1));
        if follows && index == 0 {
            out.push_str("，像是接着上一页最后那张");
        }
        out.push('\n');
        out.push_str(&table.markdown());
        if !table.missed.is_empty() {
            let _ = writeln!(out, "没放进格子的字：{}", table.missed.join("；"));
        }
        out.push('\n');
    };
    for (index, table) in tables.iter().enumerate() {
        if table.table.lines.is_empty() {
            write_table(&mut out, index);
        }
    }
    for (index, line) in ocr.lines.iter().enumerate() {
        for (i, table) in tables.iter().enumerate() {
            if table.table.lines.first() == Some(&index) {
                write_table(&mut out, i);
            }
        }
        // 行在全文里依次出现，两行之间是换行或空一行。
        let at = end + ocr.text[end..].find(&line.text).expect("行都在全文里");
        let gap = &ocr.text[end..at];
        end = at + line.text.len();
        if tables.iter().any(|t| t.table.lines.contains(&index)) {
            continue;
        }
        chars += line.text.chars().count();
        if chars > 4000 {
            truncated = true;
            continue;
        }
        if !out.is_empty() && !out.ends_with("\n\n") {
            out.push_str(gap);
        }
        out.push_str(&line.text);
    }
    out.truncate(out.trim_end().len());
    (out, truncated)
}

fn table_json(page_table: &PageTable, n: usize, continues: bool) -> Value {
    let table = &page_table.table;
    let cells = table.cells.iter().zip(&page_table.cells);
    let cells: Vec<_> = cells
        .map(|(cell, bounds)| {
            let mut out = json!({
                "row": cell.rows.start + 1,
                "col": cell.cols.start + 1,
                "text": cell.text,
                "bounds": bounds,
            });
            if cell.rows.len() > 1 {
                out["row_span"] = json!(cell.rows.len());
            }
            if cell.cols.len() > 1 {
                out["col_span"] = json!(cell.cols.len());
            }
            if !cell.text.is_empty() {
                out["confidence"] = json!(cell.confidence);
            }
            if cell.doubtful {
                out["doubtful"] = json!(true);
            }
            if let Some(other) = &cell.other {
                out["other"] = json!(other);
            }
            if cell.unread {
                out["unread"] = json!(true);
            }
            out
        })
        .collect();
    let mut out = json!({
        "n": n,
        "rows": table.rows,
        "cols": table.cols,
        "bounds": page_table.bounds,
        "cells": cells,
        "missed": table.missed,
    });
    if continues {
        out["continues"] = json!(true);
    }
    out
}

fn item_range<T>(items: &[T], args: &Value) -> std::ops::Range<usize> {
    let start = (uint(args, "offset") as usize).min(items.len());
    start
        ..start
            .saturating_add(uint(args, "limit") as usize)
            .min(items.len())
}

fn items(
    args: &Value,
    stamp: engine_core::cursor::Stamp,
    page_number: Option<u32>,
    title: &str,
    text: String,
    records: Value,
    progress: (usize, usize),
) -> Output {
    let (end, total) = progress;
    let mut data = json!({"items":records, "total":total});
    let mut next = (end < total)
        .then(|| stamp.bind(json!({"file":file(args), "offset":end, "limit":args["limit"]})));
    if let Some(page) = page_number {
        data["page"] = json!(page);
        if let Some(next) = &mut next {
            next["page"] = json!(page);
        }
    }
    Output {
        text: format!("{title}共 {total} 项。{text}"),
        data,
        next,
        ..Output::default()
    }
}

fn outline_items<'a>(
    entries: &'a [OutlineItem],
    path: &mut Vec<usize>,
    out: &mut Vec<(Vec<usize>, &'a OutlineItem)>,
    ctx: &Ctx<'_>,
) -> Result<(), ToolError> {
    for (index, item) in entries.iter().enumerate() {
        ctx.cancel.check()?;
        path.push(index + 1);
        out.push((path.clone(), item));
        outline_items(&item.children, path, out, ctx)?;
        path.pop();
    }
    Ok(())
}

pub(super) fn outline(
    _: &mathpix::Options,
    args: &Value,
    ctx: &Ctx<'_>,
    _: Option<&Quote>,
) -> Result<Output, ToolError> {
    let mut entries = Vec::new();
    let doc = open_main(args, ctx)?;
    let stamp = engine_core::cursor::Stamp::new(args, doc.original_bytes())?;
    let outline = doc.outline();
    outline_items(&outline, &mut Vec::new(), &mut entries, ctx)?;
    let range = item_range(&entries, args);
    let mut text = String::new();
    let candidates = entries[range.clone()]
        .iter()
        .map(|(path, item)| {
            let OutlineItem { title, target, .. } = item;
            let destination = match target {
                Target::Page { page, .. } => format!("第 {page} 页"),
                Target::Url { url } => url.clone(),
                Target::None => "无阅读目标".into(),
            };
            let _ = write!(
                text,
                "\n{}- {title}（{destination}）",
                "  ".repeat(path.len() - 1)
            );
            json!({"path":path,"title":title,"target":target})
        })
        .collect::<Vec<_>>();
    Ok(items(
        args,
        stamp,
        None,
        "目录",
        text,
        json!(candidates),
        (range.end, entries.len()),
    ))
}

pub(super) fn annotations(
    _: &mathpix::Options,
    args: &Value,
    ctx: &Ctx<'_>,
    _: Option<&Quote>,
) -> Result<Output, ToolError> {
    let page = uint(args, "page");
    let doc = open_main(args, ctx)?;
    let stamp = engine_core::cursor::Stamp::new(args, doc.original_bytes())?;
    let entries = doc.annotations(page)?;
    let range = item_range(&entries, args);
    let mut text = String::new();
    for entry in &entries[range.clone()] {
        let label = match &entry.kind {
            AnnotationKind::Highlight => "高亮",
            AnnotationKind::Underline => "下划线",
            AnnotationKind::Strikeout => "删除线",
            AnnotationKind::Note => "便签",
            AnnotationKind::TextBox => "文本框",
            AnnotationKind::Ink => "绘图",
            AnnotationKind::Rectangle => "矩形",
            AnnotationKind::Ellipse => "椭圆",
            AnnotationKind::Line => "直线",
            AnnotationKind::Arrow => "箭头",
            AnnotationKind::Image => "图章",
            AnnotationKind::Link { .. } => "链接",
            AnnotationKind::Other { subtype } => subtype,
        };
        let _ = write!(
            text,
            "\n- #{} {label}（{:.1}, {:.1}）{}",
            entry.id.index,
            entry.rect.x,
            entry.rect.y,
            entry.contents.as_deref().unwrap_or_default()
        );
    }
    Ok(items(
        args,
        stamp,
        Some(page),
        &format!("第 {page} 页标注"),
        text,
        json!(&entries[range.clone()]),
        (range.end, entries.len()),
    ))
}

pub(super) fn fields(
    _: &mathpix::Options,
    args: &Value,
    ctx: &Ctx<'_>,
    _: Option<&Quote>,
) -> Result<Output, ToolError> {
    let doc = open_main(args, ctx)?;
    let stamp = engine_core::cursor::Stamp::new(args, doc.original_bytes())?;
    let entries = doc.fields(ctx.cancel)?;
    let range = item_range(&entries, args);
    let mut text = String::new();
    for entry in &entries[range.clone()] {
        let kind = json!(entry.kind);
        let value = json!(entry.value);
        let _ = write!(
            text,
            "\n- {}（{}） {}",
            entry.name,
            kind.as_str().unwrap_or_default(),
            value
        );
    }
    Ok(items(
        args,
        stamp,
        None,
        "表单字段",
        text,
        json!(&entries[range.clone()]),
        (range.end, entries.len()),
    ))
}

#[cfg(feature = "pdfium")]
pub(super) fn objects(
    _: &mathpix::Options,
    args: &Value,
    ctx: &Ctx<'_>,
    _: Option<&Quote>,
) -> Result<Output, ToolError> {
    let page = uint(args, "page");
    let doc = open_main(args, ctx)?;
    let stamp = engine_core::cursor::Stamp::new(args, doc.original_bytes())?;
    let entries = doc.objects(page)?;
    let range = item_range(&entries, args);
    let mut text = String::new();
    for entry in &entries[range.clone()] {
        let kind = match entry.kind {
            ObjectKind::Text => "文字",
            ObjectKind::Image => "图片",
            ObjectKind::Path => "路径",
            ObjectKind::Other => "其他对象",
        };
        let _ = write!(
            text,
            "\n- #{} {kind}（{:.1}, {:.1}）",
            entry.id, entry.bounds.x, entry.bounds.y
        );
        if let Some(content) = &entry.text {
            let mut shown = content.chars().take(60).collect::<String>();
            if shown.len() < content.len() {
                shown.push('…');
            }
            let _ = write!(text, " {}", shown.replace('\n', " "));
        }
    }
    Ok(items(
        args,
        stamp,
        Some(page),
        &format!("第 {page} 页对象"),
        text,
        json!(&entries[range.clone()]),
        (range.end, entries.len()),
    ))
}

#[cfg(not(feature = "pdfium"))]
pub(super) fn objects(
    _: &mathpix::Options,
    _: &Value,
    _: &Ctx<'_>,
    _: Option<&Quote>,
) -> Result<Output, ToolError> {
    Err(Error::PdfiumUnavailable.into())
}
