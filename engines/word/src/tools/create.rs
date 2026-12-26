//! `word_create` 的工具外壳：读中性文档或 Markdown、收图、调 `create`、交回新文件。

use std::collections::BTreeMap;
use std::fmt::Write as _;

use engine_core::call::{Ctx, Output, Quote, ToolError};
use serde_json::{Value, json};

use super::{DOCX_MIME, file_name, paper, tool_error};
use crate::Error;
use crate::create::{self, Created};
use crate::error::json_why;
use crate::lang::Lang;
use crate::neutral::{self, Block, Doc, Inline, Look};

fn bad_doc(why: impl Into<String>) -> ToolError {
    tool_error(Error::BadDoc(why.into()))
}

/// 中性文档里用到的图（块和行内的 `src`，链接、跳转、脚注里的也算），按先后、不重复
fn picture_sources(doc: &Doc) -> Vec<String> {
    fn inl(list: &[Inline], out: &mut Vec<String>) {
        for i in list {
            match i {
                Inline::Picture { src, .. } => out.push(src.clone()),
                Inline::Link { inlines, .. }
                | Inline::Ref { inlines, .. }
                | Inline::Footnote { inlines } => inl(inlines, out),
                Inline::Text { .. } | Inline::Bookmark { .. } | Inline::Math { .. } => {}
            }
        }
    }
    let mut out = Vec::new();
    for b in &doc.blocks {
        match b {
            Block::Picture { src, .. } => out.push(src.clone()),
            Block::Heading { inlines, .. }
            | Block::Para { inlines, .. }
            | Block::Quote { inlines, .. }
            | Block::Note { inlines } => inl(inlines, &mut out),
            Block::List { items, .. } => items.iter().for_each(|i| inl(&i.inlines, &mut out)),
            Block::Table { head, rows } => {
                for cells in head.iter().chain(rows.iter().map(|r| &r.cells)) {
                    cells.iter().for_each(|c| inl(c, &mut out));
                }
            }
            Block::Code { .. }
            | Block::Rule
            | Block::Toc { .. }
            | Block::PageBreak
            | Block::Math { .. } => {}
        }
    }
    let mut seen = Vec::new();
    out.retain(|s| {
        let new = !seen.contains(s);
        if new {
            seen.push(s.clone());
        }
        new
    });
    out
}

pub(super) fn word_create(
    _: &(),
    args: &Value,
    ctx: &Ctx<'_>,
    _: Option<&Quote>,
) -> Result<Output, ToolError> {
    let given = |k: &str| args.get(k).filter(|v| !v.is_null());
    let mut warnings = Vec::new();
    let lang = match args["lang"].as_str() {
        Some("en") => Lang::En,
        _ => Lang::Zh,
    };
    let mut doc = match (args["markdown"].as_str(), given("doc")) {
        (Some(_), Some(_)) => return Err(bad_doc("markdown 和 doc 只给一样")),
        (None, None) => return Err(bad_doc("要给 markdown 或 doc")),
        (Some(md), None) => {
            let sources: Vec<String> = args["sources"]
                .as_array()
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let (doc, notes) = neutral::from_markdown_in(md, &sources, lang);
            warnings = notes;
            doc
        }
        (None, Some(v)) => serde_json::from_value::<Doc>(v.clone())
            .map_err(|e| bad_doc(format!("doc 的写法不对（{}）", json_why(&e))))?,
    };
    if let Some(t) = args["title"].as_str().filter(|t| !t.trim().is_empty())
        && doc.title.trim().is_empty()
    {
        doc.title = t.trim().to_string();
    }
    if let Some(l) = given("look") {
        doc.look = serde_json::from_value::<Look>(l.clone())
            .map_err(|e| bad_doc(format!("look 的写法不对（{}）", json_why(&e))))?;
    }
    let mut media = BTreeMap::new();
    for src in picture_sources(&doc) {
        let bytes = ctx.files.read(&src).map_err(|_| {
            ToolError::new(
                "file",
                format!("读不了图片「{src}」"),
                "确认图片的路径对、文件还在、App 允许读它；或者先去掉这张图。",
                false,
            )
        })?;
        ctx.cancel.check()?;
        media.insert(src, bytes);
    }
    let template = match args["template"].as_str().filter(|t| !t.trim().is_empty()) {
        Some(path) => Some(ctx.files.read(path).map_err(|_| {
            ToolError::new(
                "file",
                "读不了模板文件",
                "确认模板的路径对、文件还在、App 允许读它；或者不用模板。",
                false,
            )
        })?),
        None => None,
    };
    ctx.cancel.check()?;
    let mut created: Created = create::docx_with_equations(
        &doc,
        &create::Options {
            media,
            template,
            lang,
        },
        ctx.cancel,
        args["number_mode"] == "seq",
    )
    .map_err(tool_error)?;
    // 图片的提醒和没写成的公式分开说，data.warnings 里都有
    let formulas = warnings.len();
    warnings.append(&mut created.warnings);
    created.warnings = warnings;
    ctx.cancel.check()?;
    // 没给文件名用标题，没有标题用第一个标题段
    let first_heading = doc.blocks.iter().find_map(|b| match b {
        Block::Heading { inlines, .. } => Some(neutral::plain(inlines)),
        _ => None,
    });
    let name = file_name(
        args["name"].as_str(),
        if doc.title.trim().is_empty() {
            first_heading.as_deref().unwrap_or("")
        } else {
            &doc.title
        },
    );
    let pg = &created.page;
    let twips = |cm: f64| (cm * 567.0).round() as i64;
    let mut extras: Vec<&str> = Vec::new();
    if pg.header {
        extras.push("有页眉");
    }
    if pg.page_numbers {
        extras.push("有页码");
    }
    if pg.toc {
        extras.push("有目录（页码在 Word 里更新域后显示）");
    }
    let mut text = format!(
        "写好了「{name}」：正文 {} 段，标题 {} 个、列表 {} 个、表格 {} 个、图 {} 张、脚注 {} 条。",
        created.paragraphs,
        created.headings,
        created.lists,
        created.tables,
        created.pictures,
        created.footnotes
    );
    if pg.from_template {
        text.push_str("用的是模板的样式和页面");
    } else {
        let m = pg.margins_cm;
        let _ = write!(
            text,
            "{}，页边距上 {} 右 {} 下 {} 左 {} 厘米",
            paper(twips(pg.width_cm), twips(pg.height_cm)),
            m[0],
            m[1],
            m[2],
            m[3]
        );
    }
    if !extras.is_empty() {
        let _ = write!(text, "，{}", extras.join("，"));
    }
    text.push_str("。文件在附件里，存到哪由用户定；读回来核对过了。");
    if created.formulas > 0 {
        let _ = write!(text, "公式 {} 个。", created.formulas);
    }
    let (formulas, pictures) = created.warnings.split_at(formulas);
    for w in pictures {
        let _ = write!(text, "\n提醒：{w}");
    }
    if !formulas.is_empty() {
        let _ = write!(
            text,
            "\n\n有 {} 处公式没写成，留成了字（照提醒改好 LaTeX 再生成一次）：",
            formulas.len()
        );
        for w in formulas {
            let _ = write!(text, "\n- {w}");
        }
    }
    let mut data = serde_json::to_value(&created).map_err(|_| ToolError::of("internal"))?;
    data["name"] = json!(name);
    let check_only = crate::preview::check_only(args);
    crate::preview::deliver(
        None,
        created.bytes,
        name,
        DOCX_MIME,
        check_only,
        text,
        data,
        crate::origin::whole("create"),
        ctx.cancel,
    )
}
