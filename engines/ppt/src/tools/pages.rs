use super::{Input, fence, tool_error};
use crate::{
    Document, Error, Format, Limits,
    model::{Element, Kind, SpanKind, TextBody},
    office::{self, Source},
};
use engine_core::{
    Cancel,
    call::{Attachment, AttachmentContent, Ctx, Output, Quote, ToolError},
    find::normalize,
    office::App,
};
use engine_pdf::{Document as Pdf, Image, ImageFormat};
use serde_json::{Value, json};
use std::{collections::BTreeSet, fmt::Write};

pub(super) fn run(
    limits: &Limits,
    args: &Value,
    ctx: &Ctx<'_>,
    _: Option<&Quote>,
) -> Result<Output, ToolError> {
    let shows = args["show"]
        .as_array()
        .ok_or_else(|| ToolError::of("bad_args"))?;
    if shows.is_empty() {
        return Err(ToolError::of("bad_args"));
    }
    let show = |s| shows.iter().any(|v| v.as_str() == Some(s));
    let file = args["file"].as_str().unwrap_or_default();
    let input = Input::get(limits, file, ctx)?;
    let (doc, converted) = input.open(limits, file, ctx)?;
    let stamp = engine_core::cursor::Stamp::new(args, doc.fingerprint_source().as_bytes())?;
    let total = doc.deck().pages.len();
    let wanted = crate::read::Scope {
        pages: args["pages"].as_str().map(str::to_owned),
        ..Default::default()
    }
    .selected(total)
    .map_err(tool_error)?;
    let hidden = |p: usize| doc.deck().pages[p - 1].hidden;
    let mut via = match doc.format() {
        Format::Keynote => "keynote",
        Format::Ppt => "powerpoint",
        _ => "none",
    };
    let mut cached = doc.converted_cached;
    let mut images = vec![];
    let mut attachments = vec![];
    let mut body = String::new();
    let mut next_pages = None;
    let mut next_overview = None;
    if show("images") || show("overview") {
        let (app, ext, copy) = if doc.format() == Format::Keynote {
            (App::Keynote, "key", None)
        } else {
            let source = converted
                .as_deref()
                .or(match &input {
                    Input::Bytes(bytes) => Some(bytes),
                    _ => None,
                })
                .ok_or_else(|| tool_error(Error::NotPptx))?;
            (
                App::PowerPoint,
                "pptx",
                Some(office::prepared(source, ctx.cancel).map_err(tool_error)?),
            )
        };
        if !cfg!(target_os = "macos") {
            return Err(tool_error(Error::NoOffice(app)));
        }
        via = if app == App::Keynote {
            "keynote"
        } else {
            "powerpoint"
        };
        let source = copy
            .as_deref()
            .map_or_else(|| input.source(), Source::Bytes);
        let valid = |b: &[u8]| {
            let pdf = Pdf::from_bytes(b).map_err(|_| {
                Error::Office(engine_core::office::Error::Script(format!(
                    "{} 导出的 PDF 无法读取",
                    app.label()
                )))
            })?;
            match_pages(&doc, &pdf, ctx.cancel)
        };
        let (pdf, hit) = office::cached_export(
            office::tool_borrow(),
            app,
            source,
            ext,
            "pdf",
            doc.fingerprint_source(),
            limits.file,
            valid,
            ctx.cancel,
        )
        .map_err(tool_error)?;
        cached = hit;
        let pdf = Pdf::from_bytes(&pdf).map_err(|_| tool_error(Error::PageMismatch))?;
        let max = args["max_side"].as_u64().unwrap_or(1568) as u32;
        let png = args["format"].as_str() == Some("png");
        let (fmt, suffix, mime) = if png {
            (ImageFormat::Png, "png", "image/png")
        } else {
            (ImageFormat::Jpeg, "jpg", "image/jpeg")
        };
        let filename = std::path::Path::new(file.rsplit(['/', '\\']).next().unwrap_or(file))
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("演示文稿");
        let safe = super::written::file_name(filename);
        let stem = safe.trim_end_matches(".pptx");
        let mut attach = |image: Image, name: String, meta: Value, mime: &str| {
            let mut item = meta;
            item["width"] = json!(image.width);
            item["height"] = json!(image.height);
            item["attachment"] = json!(name);
            images.push(item);
            attachments.push(Attachment {
                filename: name,
                mime_type: mime.into(),
                content: AttachmentContent::Bytes(image.bytes),
            });
        };
        let failed = || {
            tool_error(Error::Office(engine_core::office::Error::Script(format!(
                "{} 导出的 PDF 画不出页图",
                app.label()
            ))))
        };
        if show("images") {
            let limit = args["limit"].as_u64().unwrap_or(5) as usize;
            for &p in wanted.iter().take(limit) {
                ctx.cancel.check()?;
                let image = pdf.render(p as u32, fmt, max).map_err(|_| failed())?;
                let name = format!("{stem}-{p}.{suffix}");
                let _ = writeln!(
                    body,
                    "- 第 {p} 页{}：{}",
                    if hidden(p) { "（隐藏）" } else { "" },
                    fence(&name)
                );
                attach(image, name, json!({"page":p,"hidden":hidden(p)}), mime);
            }
            if wanted.len() > limit {
                let next = spec(&wanted[limit..], total);
                let _ = writeln!(body, "还有页图没交，接着用 pages=\"{next}\"。");
                next_pages = Some(next);
            }
        }
        if show("overview") {
            body.push_str("缩略总览（格子下面是页码，隐藏的页写着「隐藏」）：\n");
            for pages in wanted.chunks(12).take(5) {
                ctx.cancel.check()?;
                let marked: Vec<_> = pages.iter().map(|&p| (p as u32, hidden(p))).collect();
                let image = pdf.overview(&marked, max, ctx.cancel);
                ctx.cancel.check()?;
                let image = image.map_err(|_| failed())?;
                let name = format!("{stem}-总览-{}.jpg", spec(pages, 0));
                let _ = writeln!(body, "- 第 {} 页：{}", spec(pages, 0), fence(&name));
                let hidden_pages: Vec<_> = pages.iter().copied().filter(|&p| hidden(p)).collect();
                attach(
                    image,
                    name,
                    json!({"pages":pages,"hidden":hidden_pages}),
                    "image/jpeg",
                );
            }
            if wanted.len() > 60 {
                let next = spec(&wanted[60..], total);
                let _ = writeln!(
                    body,
                    "还有缩略总览没交，接着用 show=[\"overview\"]、pages=\"{next}\"。"
                );
                next_overview = Some(next);
            }
        }
    }
    let mut checks = vec![];
    if show("check") {
        if doc.format() == Format::Keynote {
            body.push_str("体检按 Keynote 转出的 .pptx 估算。\n");
        }
        body.push_str("体检（按字宽、位置估算）：\n");
        checks = crate::check::check(doc.deck(), Some(&wanted), ctx.cancel).map_err(tool_error)?;
        if checks
            .iter()
            .all(|c| c.kind == crate::check::FindingKind::CannotTell)
        {
            body.push_str("没查出问题。\n");
        }
        let flat = |s: &str| fence(&crate::read::render::flat(s));
        body.push_str("<file-text>\n");
        for c in &checks {
            let kind = match c.kind {
                crate::check::FindingKind::Overflow => "装不下",
                crate::check::FindingKind::OutOfPage => "出界",
                crate::check::FindingKind::Overlap => "重叠",
                crate::check::FindingKind::EmptyPlaceholder => "空占位符",
                crate::check::FindingKind::FontMissing => "缺字体",
                crate::check::FindingKind::LowContrast => "对比度低",
                crate::check::FindingKind::CannotTell => "判断不了",
            };
            let _ = writeln!(
                body,
                "- 第 {} 页，{} {}，{kind}：{}",
                c.page,
                flat(&c.id),
                flat(&c.name),
                flat(&c.detail)
            );
        }
        body.push_str("</file-text>\n");
    }
    let mut warnings: Vec<_> = doc.deck().warnings.iter().take(30).cloned().collect();
    let external: Vec<_> = wanted
        .iter()
        .copied()
        .filter(|&p| {
            doc.deck().pages[p - 1].walk().any(|element| {
                matches!(&element.kind, Kind::Picture(pic) if pic.external)
                    || matches!(&element.kind, Kind::Chart(chart) if chart.external)
            })
        })
        .collect();
    if !external.is_empty() {
        warnings.push(format!(
            "第 {} 页有外链的图或图表数据，副本不会取外链图。",
            spec(&external, 0)
        ));
    }
    if !warnings.is_empty() {
        body.push_str("提醒：\n<file-text>\n");
        for warning in &warnings {
            let _ = writeln!(body, "- {}", fence(&crate::read::render::flat(warning)));
        }
        body.push_str("</file-text>\n");
    }
    ctx.cancel.check()?;
    let method = match via {
        "keynote" => "借 Keynote",
        "powerpoint" => "借 PowerPoint",
        _ => "引擎自己体检",
    };
    let hidden_pages: Vec<_> = wanted.iter().copied().filter(|&p| hidden(p)).collect();
    let mut text = format!(
        "一共 {total} 页，这次看第 {} 页，{method}{}。{}\n{body}",
        spec(&wanted, 0),
        if via == "none" {
            ""
        } else if cached {
            "（用上次导出的文件）"
        } else {
            "（本次导出）"
        },
        if hidden_pages.is_empty() {
            String::new()
        } else {
            format!("第 {} 页隐藏。", spec(&hidden_pages, 0))
        }
    );
    let mut data = json!({"pages_total":total,"images":images,"checks":checks,"via":via,"cached":cached,"warnings":warnings});
    // 页图和总览的限额不同，分别续取。
    let next = next_pages
        .as_ref()
        .map(|pages| (pages, "images"))
        .or_else(|| next_overview.as_ref().map(|pages| (pages, "overview")))
        .map(|(pages, mode)| stamp.bind(json!({"pages":pages,"show":[mode]})));
    if let Some(n) = &next {
        let _ = write!(text, "\n接着看：ppt_pages 加参数 {n}");
        if next_pages.is_some()
            && let Some(pages) = &next_overview
        {
            let overview = stamp.bind(json!({"pages":pages,"show":["overview"]}));
            let _ = write!(text, "\n单独续取总览：ppt_pages 加参数 {overview}");
        }
    }
    if let Some(pages) = next_pages {
        data["next_pages"] = json!(pages);
    }
    if let Some(pages) = next_overview {
        data["next_overview"] = json!(pages);
    }
    Ok(Output {
        text,
        data,
        attachments,
        next,
        ..Default::default()
    })
}

fn spec(pages: &[usize], total: usize) -> String {
    let mut parts = vec![];
    let mut i = 0;
    while i < pages.len() {
        let start = pages[i];
        let mut end = start;
        i += 1;
        while i < pages.len() && pages[i] == end + 1 {
            end = pages[i];
            i += 1;
        }
        parts.push(if end == total && start != end {
            format!("{start}-")
        } else if start == end {
            start.to_string()
        } else {
            format!("{start}-{end}")
        });
    }
    parts.join(",")
}

fn compact(s: &str) -> String {
    normalize(s)
        .text
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect()
}

fn words(elements: &[Element], out: &mut BTreeSet<String>) {
    let body = |b: &TextBody, out: &mut BTreeSet<String>| {
        for para in &b.paras {
            let text = compact(
                &para
                    .spans
                    .iter()
                    .filter(|s| !matches!(s.what, SpanKind::Field(_)))
                    .map(|s| s.text.as_str())
                    .collect::<String>(),
            );
            let chars: Vec<_> = text.chars().collect();
            for chunk in chars.chunks(6).filter(|c| c.len() >= 5) {
                out.insert(chunk.iter().collect());
            }
        }
    };
    for e in elements.iter().filter(|e| !e.hidden) {
        if let Some(text) = &e.text {
            body(text, out);
        }
        match &e.kind {
            Kind::Group(children) => words(children, out),
            Kind::Table(t) => t
                .rows
                .iter()
                .flat_map(|r| &r.cells)
                .for_each(|c| body(&c.text, out)),
            _ => {}
        }
    }
}

fn match_pages(doc: &Document, pdf: &Pdf, cancel: &Cancel) -> crate::Result<()> {
    if pdf.page_count() as usize != doc.deck().pages.len() {
        return Err(Error::PageMismatch);
    }
    let mut text = vec![];
    for page in 1..=pdf.page_count() {
        cancel.check()?;
        text.push(compact(&pdf.text(page).unwrap_or_default()));
    }
    for (i, page) in doc.deck().pages.iter().enumerate() {
        cancel.check()?;
        let mut keys = BTreeSet::new();
        words(&page.elements, &mut keys);
        if keys.len() < 4 {
            continue;
        }
        let count = |s: &str| keys.iter().filter(|k| s.contains(k.as_str())).count();
        let current = count(&text[i]);
        if current == keys.len() {
            continue;
        }
        for (j, s) in text.iter().enumerate() {
            cancel.check()?;
            if i == j {
                continue;
            }
            let other = count(s);
            if other == keys.len()
                || (other * 4 >= keys.len() * 3 && other.saturating_sub(current) * 2 >= keys.len())
            {
                return Err(Error::PageMismatch);
            }
        }
    }
    Ok(())
}

#[cfg(all(test, feature = "samples", target_os = "macos"))]
mod tests {
    use super::*;

    #[test]
    fn page_mismatch_detects_wrong_count_and_clear_text_swap() {
        for (a, b) in [
            (
                "alpha elephant mountain seven sixteen elephant sunset",
                "bravo yellow forest ocean butterfly silver landscape",
            ),
            ("aaaaaabbbbbbccccccdddddd", "aaaaaabbbbbbeeeeeeffffff"),
            ("aaaaaabbbbbbccccccdddddd", "aaaaaabbbbbbcccccceeeeee"),
        ] {
            let plan = serde_json::from_value(json!({"name":"test","pages":[
                {"layout":"仅标题","fill":[{"slot":"标题","text":a}]},
                {"layout":"仅标题","fill":[{"slot":"标题","text":b}]}
            ]}))
            .unwrap();
            let cancel = Cancel::new();
            let made = crate::edit::create(
                crate::template::builtin(),
                &plan,
                &|_| Err("无图片".into()),
                Limits::default(),
                &cancel,
            )
            .unwrap();
            let doc = Document::open(made.bytes, &Default::default()).unwrap();
            let valid = Pdf::from_bytes(&office::pdf_with_text(2, &[a, b])).unwrap();
            assert!(match_pages(&doc, &valid, &cancel).is_ok());
            let swapped = Pdf::from_bytes(&office::pdf_with_text(2, &[b, a])).unwrap();
            assert_eq!(
                match_pages(&doc, &swapped, &cancel),
                Err(Error::PageMismatch)
            );
            let short = Pdf::from_bytes(&office::fake_pdf(1)).unwrap();
            assert_eq!(match_pages(&doc, &short, &cancel), Err(Error::PageMismatch));
            let no_text = Pdf::from_bytes(&office::fake_pdf(2)).unwrap();
            assert!(match_pages(&doc, &no_text, &cancel).is_ok());
        }
    }
}
