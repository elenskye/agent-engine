//! `web_extract`（本机文件 → 正文）、`web_find`（在网页里找字），和 `web_fetch` 共用的「正文分段交回」。

use super::{DATA_NOTE, Web, cache_line, fetch_opts, seen_check, tool_error, wrap};
use crate::{
    Article, ExtractOptions, FetchOptions, Fetched, Mode, Rendering, Stopped, extract, fetch,
};
use engine_core::call::{Ctx, Output, Quote, ToolError};
use engine_core::find::{Found, Match, Query};
use serde_json::{Value, json};

/// 参数里的 `mode`。
pub(super) fn mode_of(args: &Value) -> Mode {
    if args["mode"] == "full" {
        Mode::Full
    } else {
        Mode::Article
    }
}

/// 字节 → 正文；挡程序的验证页交 `bot_check`，正文为空交 `no_article`。
pub(super) fn article_of(
    bytes: &[u8],
    content_type: Option<&str>,
    url: &str,
    mode: Mode,
) -> Result<Article, ToolError> {
    let opts = ExtractOptions {
        mode,
        ..Default::default()
    };
    let article = extract(bytes, content_type, url, &opts).map_err(tool_error)?;
    if let Some(by) = article.bot_check {
        return Err(tool_error(crate::Error::BotCheck { by }));
    }
    if article.markdown.trim().is_empty() {
        return Err(ToolError::of("no_article"));
    }
    Ok(article)
}

/// 抓到的网页 → 正文（`crate::pages::read_page`）：网页太薄先换网站的 Markdown 版（v0.5 Phase 4），还薄再渲染（Phase 5）；
/// 挡程序的验证页交 `bot_check`；正文为空交 `no_article`，试过渲染没成的交 `render_failed`。
pub(super) fn fetched_article(
    web: &Web,
    opts: &FetchOptions,
    got: &Fetched,
    mode: Mode,
    ctx: &Ctx<'_>,
) -> Result<(Article, Option<Rendering>), ToolError> {
    let eopts = ExtractOptions {
        mode,
        ..Default::default()
    };
    let (article, rendering) =
        crate::pages::read_page(got, opts, web.transport.as_ref(), ctx.cancel, &eopts)
            .map_err(tool_error)?;
    if let Some(by) = article.bot_check {
        return Err(tool_error(crate::Error::BotCheck { by }));
    }
    if article.markdown.trim().is_empty() {
        return Err(match rendering.and_then(|r| r.failed) {
            Some(e) => tool_error(e),
            None => ToolError::of("no_article"),
        });
    }
    Ok((article, rendering))
}

/// 整篇正文写成 `data.article`（`Web::app_article`，v0.6）：App 自己存网页、切块、引用回跳用。
pub(super) fn article_json(a: &Article) -> Value {
    let mut v = json!({
        "kind": a.kind.key(),
        "encoding": a.encoding,
        "blocks": a.blocks.iter().map(|b| {
            let mut j = json!({
                "key": b.key, "kind": b.kind.key(), "heading_path": b.heading_path,
                "paragraph": b.paragraph, "label": b.label(), "text": b.text,
            });
            if let Some(p) = b.page {
                j["page"] = json!(p);
            }
            j
        }).collect::<Vec<_>>(),
        "images": a.images,
        "listing": a.listing,
        "pages": a.pages,
    });
    for (key, value) in [
        ("title", &a.title),
        ("byline", &a.byline),
        ("published", &a.published),
        ("site", &a.site),
        ("lang", &a.lang),
    ] {
        if let Some(x) = value {
            v[key] = json!(x);
        }
    }
    if let Some(paper) = &a.paper {
        v["paper"] = json!(paper);
    }
    if let Some(rule) = a.rule {
        v["rule"] = json!(rule);
    }
    v
}

/// 渲染的那一行（工具结果开头）和 `data` 里的字段。没试过渲染是 `None`。
pub(super) fn render_line(r: &Rendering) -> (String, Value) {
    match &r.failed {
        None => {
            let why = if r.asked {
                "render: true"
            } else {
                "网页要开 JavaScript 才有正文"
            };
            let cached = r
                .cached_at
                .map(|at| format!("；缓存里的，{}渲染的", crate::cache::ago(at)))
                .unwrap_or_default();
            (
                format!("渲染：用 {} 渲染过（{why}{cached}）", r.by),
                json!({"rendered": true}),
            )
        }
        Some(e) => (
            format!("渲染：用 {} 渲染没成（{e}），下面是没渲染的网页", r.by),
            json!({"rendered": false, "render_error": e.to_string()}),
        ),
    }
}

/// `url` 参数：给了就要是完整的 http(s) 网址。
fn url_arg(args: &Value) -> Result<Option<String>, ToolError> {
    let url = args["url"]
        .as_str()
        .map(str::trim)
        .filter(|u| !u.is_empty())
        .map(str::to_string);
    if let Some(u) = &url
        && !url::Url::parse(u).is_ok_and(|u| matches!(u.scheme(), "http" | "https"))
    {
        return Err(ToolError::new(
            "bad_args",
            "url 要是完整的 http(s) 网址。",
            "给网页原来的网址（用来补全相对链接），不知道就不传。",
            false,
        ));
    }
    Ok(url)
}

/// 读 App 交的文件、取正文。
fn load_file(args: &Value, ctx: &Ctx<'_>) -> Result<(Article, Option<String>, Mode), ToolError> {
    let url = url_arg(args)?;
    let mode = mode_of(args);
    let bytes = ctx.files.read(args["file"].as_str().unwrap_or_default())?;
    ctx.cancel.check()?;
    let article = article_of(
        &bytes,
        args["content_type"].as_str(),
        url.as_deref().unwrap_or(""),
        mode,
    )?;
    ctx.cancel.check()?;
    Ok((article, url, mode))
}

pub(super) fn web_extract(
    _: &Web,
    args: &Value,
    ctx: &Ctx<'_>,
    _: Option<&Quote>,
) -> Result<Output, ToolError> {
    let (article, url, mode) = load_file(args, ctx)?;
    let mut head: Vec<String> = url.iter().map(|u| format!("网址：{u}")).collect();
    if let Some(next) = &article.next_page {
        head.push(format!(
            "下一页：{next}（存好的网页只读这一页；要读后面几页用 web_fetch 取第一页的网址，会自动接着抓）"
        ));
    }
    render(&article, url.as_deref(), head, mode, args, json!({}))
}

/// 这一次怎么交正文：从第几个字起、最多几个字、按问题挑段，是不是几个网址里的一节。
pub(super) struct Shape<'a> {
    pub offset: usize,
    pub max_chars: usize,
    /// 给了 `focus`（去掉空白后不是空的）。
    pub focus: Option<&'a str>,
    /// 几个网址里的一节（`urls`）：不写「资料」那句（开头写过一次），截断时写怎么单独接着取，没有 `next`。
    pub section: bool,
}

impl<'a> Shape<'a> {
    /// 照参数：`offset`、`max_chars`、`focus`。`focus` 和 `offset` 不能一起用。
    pub(super) fn of(args: &'a Value) -> Result<Self, ToolError> {
        let focus = args["focus"]
            .as_str()
            .map(str::trim)
            .filter(|f| !f.is_empty());
        let offset = args["offset"].as_u64().unwrap_or(0) as usize;
        if focus.is_some() && offset > 0 {
            return Err(ToolError::new(
                "bad_args",
                "offset 不能和 focus 一起用。",
                "focus 交回的是挑出的几段，不分段接着取：要接着读全文就去掉 focus、用 offset。",
                false,
            ));
        }
        Ok(Self {
            offset,
            max_chars: max_chars_of(args),
            focus,
            section: false,
        })
    }
}

/// 参数里的 `max_chars`（默认 20000）。
pub(super) fn max_chars_of(args: &Value) -> usize {
    args["max_chars"].as_u64().unwrap_or(20_000) as usize
}

/// 正文分段交回（`web_extract`、`web_fetch` 共用）。`head` 是标题下面另加的几行，`more` 是 `data` 里另加的字段。
pub(super) fn render(
    article: &Article,
    url: Option<&str>,
    head: Vec<String>,
    mode: Mode,
    args: &Value,
    more: Value,
) -> Result<Output, ToolError> {
    render_as(article, url, head, mode, &Shape::of(args)?, args, more)
}

/// 照 `shape` 交正文：给了 `focus` 就只交挑出的几段（`decisions/0010`），不然从 `offset` 起交 `max_chars` 字。
pub(super) fn render_as(
    article: &Article,
    url: Option<&str>,
    head: Vec<String>,
    mode: Mode,
    shape: &Shape<'_>,
    args: &Value,
    more: Value,
) -> Result<Output, ToolError> {
    let total = article.markdown.chars().count();
    let Shape {
        offset, max_chars, ..
    } = *shape;
    if offset > 0 && offset >= total {
        return Err(ToolError::new(
            "bad_args",
            "offset 超过了正文的长度。",
            format!("正文一共 {total} 字，offset 要小于它。"),
            false,
        ));
    }
    // 按 focus 挑段；一段都对不上就照常交开头
    let picked = shape
        .focus
        .map(|q| (q, crate::focus(article, q, crate::focus::TOP)));
    let fitted = picked
        .as_ref()
        .filter(|(_, f)| !f.picked.is_empty())
        .map(|(_, f)| fit(article, f, max_chars));

    let mut text = String::new();
    if let Some(t) = &article.title {
        text += &format!("标题：{t}\n");
    }
    for line in head {
        text += &line;
        text.push('\n');
    }
    let paper_lines = article
        .paper
        .as_ref()
        .map(|p| paper_lines(p, article.published.as_deref()))
        .unwrap_or_default();
    // 有文献信息时作者在那几行里列，这一行不重复
    let byline = if article
        .paper
        .as_ref()
        .is_some_and(|p| !p.authors.is_empty())
    {
        &None
    } else {
        &article.byline
    };
    let meta: Vec<String> = [
        ("作者", byline),
        ("日期", &article.published),
        ("站名", &article.site),
        ("语言", &article.lang),
    ]
    .iter()
    .filter_map(|(k, v)| v.as_ref().map(|v| format!("{k}：{v}")))
    .collect();
    if !meta.is_empty() {
        text += &format!("{}\n", meta.join(" · "));
    }
    // 本机文件（存下的网页）：网页自己写的原网址
    if let (None, Some(u)) = (url, &article.page_url) {
        text += &format!("原网址（网页里写的）：{u}\n");
    }
    for line in &paper_lines {
        text += line;
        text.push('\n');
    }
    let how = if mode == Mode::Full {
        "全部文字"
    } else {
        "正文"
    };
    text += &format!(
        "类型：{} · 编码：{} · {how}一共 {total} 字、{} 段\n",
        article.kind.key(),
        article.encoding,
        article.blocks.len()
    );
    if let Some(src) = &article.markdown_source {
        text += &format!("正文是网站给的 Markdown 版（网页本身要开 JavaScript 才有正文）：{src}\n");
    }
    if article.needs_js {
        text += "正文很短而有脚本：内容可能要开 JavaScript 才出来，下面的不一定全。\n";
    }
    if !shape.section {
        text += DATA_NOTE;
        text.push('\n');
    }

    let mut data = json!({
        "kind": article.kind.key(),
        "encoding": article.encoding,
        "mode": mode.key(),
        "needs_js": article.needs_js,
        "chars": total,
        "blocks": article.blocks.len(),
        // 全文每段的稳定编号（只进 data，不进给模型的文字）
        "keys": article.blocks.iter().map(|b| b.key.as_str()).collect::<Vec<_>>(),
        "links": article.links.iter().map(|l| json!({"text": l.text, "url": l.url})).collect::<Vec<_>>(),
    });
    let mut next = None;
    if let Some((excerpt, f, dropped)) = &fitted {
        let q = shape.focus.unwrap_or_default();
        text += &format!(
            "按 focus 挑了 {} 段（一共 {} 段）：照原文顺序，每段带位置，前后各带一段，标「相关」的是挑中的；去掉 focus 就是全文。{}\n",
            f.picked.len(),
            f.total,
            if *dropped > 0 {
                format!("还有 {dropped} 段放不下 max_chars，没交。")
            } else {
                String::new()
            }
        );
        text += &wrap(url, excerpt);
        let shown: Vec<&crate::Block> = f
            .runs(&article.blocks)
            .into_iter()
            .flatten()
            .map(|i| &article.blocks[i])
            .collect();
        text += &image_lines(
            &article
                .images
                .iter()
                .filter(|im| {
                    shown
                        .iter()
                        .any(|b| im.paragraph == Some(b.paragraph) && im.page == b.page)
                })
                .cloned()
                .collect::<Vec<_>>(),
        );
        data["markdown"] = json!(excerpt);
        data["truncated"] = json!(false);
        data["focus"] = focus_json(article, q, f);
    } else {
        if let Some((q, f)) = &picked {
            text += &format!(
                "focus「{q}」在正文里一段都对不上（按词打分都是 0），下面照常交正文开头；换个说法，或去掉 focus。\n"
            );
            data["focus"] = focus_json(article, q, f);
        }
        let (segment, end) = segment(&article.markdown, offset, max_chars);
        let truncated = end < total;
        text += &wrap(url, segment);
        if truncated {
            text += &match (shape.section, url) {
                (true, Some(u)) => format!(
                    "\n（这一页交了第 {}–{end} 字，一共 {total} 字；要接着读就单独取：url 给 {u}、offset {end}。）",
                    offset + 1
                ),
                _ => format!(
                    "\n（这是第 {}–{end} 字，一共 {total} 字；接着取：offset {end}。）",
                    offset + 1
                ),
            };
        }
        if offset == 0 {
            text += &image_lines(&article.images);
        }
        data["offset"] = json!(offset);
        data["end"] = json!(end);
        data["truncated"] = json!(truncated);
        data["markdown"] = json!(segment);
        if truncated && !shape.section {
            let mut n = args.clone();
            n["offset"] = json!(end);
            next = Some(n);
        }
    }
    for (key, value) in [
        ("title", &article.title),
        ("byline", &article.byline),
        ("published", &article.published),
        ("site", &article.site),
        ("lang", &article.lang),
    ] {
        if let Some(v) = value {
            data[key] = json!(v);
        }
    }
    if let Some(u) = url {
        data["url"] = json!(u);
    }
    if let Some(rule) = article.rule {
        data["rule"] = json!(rule);
    }
    if let Some(paper) = &article.paper {
        data["paper"] = json!(paper);
    }
    if !article.images.is_empty() {
        data["images"] = json!(article.images);
    }
    if article.listing {
        data["listing"] = json!(true);
    }
    if let Some(next) = &article.next_page {
        data["next_page"] = json!(next);
    }
    if !article.pages.is_empty() {
        data["pages"] = json!(article.pages);
    }
    if let Some(link) = &article.markdown_link {
        data["markdown_link"] = json!(link);
    }
    if let Some(src) = &article.markdown_source {
        data["markdown_source"] = json!(src);
    }
    if let Some(u) = &article.page_url {
        data["page_url"] = json!(u);
    }
    if let Value::Object(more) = more {
        for (k, v) in more {
            data[k] = v;
        }
    }
    Ok(Output {
        text,
        data,
        next,
        ..Output::default()
    })
}

/// 这一页照 `shape` 要交多少字（几个网址分 `max_chars` 用）：给了 focus、对得上就是挑出的几段，不然是全文。
pub(super) fn wanted(article: &Article, focus: Option<&str>) -> usize {
    match focus.map(|q| crate::focus(article, q, crate::focus::TOP)) {
        Some(f) if !f.picked.is_empty() => join(article, &f).chars().count(),
        _ => article.markdown.chars().count(),
    }
}

/// 挑出的几段放进 `max_chars`：放不下就先扔分数最低的，只剩一段还放不下就硬截。交回正文、留下的、扔了几段。
fn fit(article: &Article, f: &crate::Focus, max_chars: usize) -> (String, crate::Focus, usize) {
    let mut kept = f.clone();
    loop {
        let text = join(article, &kept);
        if text.chars().count() <= max_chars {
            return (text, kept.clone(), f.picked.len() - kept.picked.len());
        }
        if kept.picked.len() <= 1 {
            let (cut, _) = segment(&text, 0, max_chars);
            return (format!("{cut}……"), kept.clone(), f.picked.len() - 1);
        }
        let worst = kept
            .picked
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| a.score.total_cmp(&b.score).then(b.index.cmp(&a.index)))
            .map(|(i, _)| i)
            .unwrap_or(0);
        kept.picked.remove(worst);
    }
}

/// 挑出的段连着前后各一段写出来；隔开的几组之间是「……」。
fn join(article: &Article, f: &crate::Focus) -> String {
    f.runs(&article.blocks)
        .iter()
        .map(|run| {
            run.iter()
                .map(|&i| crate::focus::line(&article.blocks[i], f.is_picked(i)))
                .collect::<Vec<_>>()
                .join("\n\n")
        })
        .collect::<Vec<_>>()
        .join("\n\n……\n\n")
}

/// `data.focus`：问的话、挑了几段、一共几段、每段的位置和编号、分数。
fn focus_json(article: &Article, query: &str, f: &crate::Focus) -> Value {
    json!({
        "query": query,
        "picked": f.picked.len(),
        "total": f.total,
        "paragraphs": f.picked.iter().map(|p| {
            let b = &article.blocks[p.index];
            let mut v = json!({
                "label": b.label(),
                "key": b.key,
                "paragraph": b.paragraph,
                "score": (p.score * 1000.0).round() / 1000.0,
            });
            if let Some(page) = b.page {
                v["page"] = json!(page);
            }
            v
        }).collect::<Vec<_>>(),
    })
}

/// 参数里的 `max_pages`（默认 10，1 到 20）。
pub(super) fn max_pages_of(args: &Value) -> usize {
    args["max_pages"]
        .as_u64()
        .map_or(crate::DEFAULT_MAX_PAGES, |n| n as usize)
        .clamp(1, crate::MAX_PAGES)
}

/// 本机抓到第一页以后，有下一页就接着抓、合成一篇（`web_fetch`、只给网址的 `web_find` 共用）。
pub(super) fn follow_pages(
    web: &Web,
    fetch_opts: &FetchOptions,
    first: Article,
    url: &str,
    mode: Mode,
    args: &Value,
    ctx: &Ctx<'_>,
) -> Result<crate::Pages, ToolError> {
    let opts = ExtractOptions {
        mode,
        ..Default::default()
    };
    crate::follow(first, url, max_pages_of(args), ctx.cancel, |next| {
        let got = fetch(next, fetch_opts, web.transport.as_ref(), ctx.cancel)?;
        let (a, _) =
            crate::pages::read_page(&got, fetch_opts, web.transport.as_ref(), ctx.cancel, &opts)?;
        Ok((got.url, a))
    })
    .map_err(tool_error)
}

/// 多页的几行：合了几页、停在哪、下一页。
pub(super) fn page_lines(article: &Article, stopped: Option<&Stopped>) -> Vec<String> {
    let mut lines = Vec::new();
    if article.pages.len() > 1 {
        let list: Vec<String> = article
            .pages
            .iter()
            .enumerate()
            .map(|(i, u)| format!("第 {} 页 {u}", i + 1))
            .collect();
        lines.push(format!(
            "多页：合成了 {} 页（{}）；正文里每页前面有一行「第 N 页：网址」，位置写成「第 2 页〈小标题〉第 3 段」。",
            article.pages.len(),
            list.join("；")
        ));
    }
    match stopped {
        Some(Stopped::Limit { next }) => lines.push(format!(
            "后面还有：{next}（到了 max_pages 的上限；要接着读就用这个网址再调一次）"
        )),
        Some(Stopped::Failed { url, error }) => lines.push(format!(
            "{url} 没取到（{}），只交回了它前面几页。",
            error.to_string().trim_end_matches('。')
        )),
        None if article.pages.len() <= 1 => {
            if let Some(next) = &article.next_page {
                lines.push(if article.listing {
                    format!("下一页：{next}（这一页看着是列表页，没有接着抓、合并；要看就用这个网址再调一次）")
                } else {
                    format!("下一页：{next}（max_pages 是 1，没有接着抓；要读就用这个网址再调一次）")
                });
            }
        }
        None => {}
    }
    lines
}

/// `data.stopped`。
pub(super) fn stopped_json(stopped: Option<&Stopped>) -> Value {
    match stopped {
        Some(Stopped::Limit { next }) => json!({"reason": "limit", "next": next}),
        Some(Stopped::Failed { url, error }) => {
            json!({"reason": "failed", "url": url, "error": error.kind(), "message": error.to_string()})
        }
        None => Value::Null,
    }
}

/// 结果末尾列几张图（全部在 `data.images`）。
const SHOW_IMAGES: usize = 20;
/// 图的说明列多少字。
const IMAGE_LABEL_CHARS: usize = 80;

/// 「文中的图」几行：在第几段后、说明、网址。
fn image_lines(images: &[crate::Image]) -> String {
    if images.is_empty() {
        return String::new();
    }
    let mut text = format!(
        "\n\n文中的图（{} 张；说明是网页里的字，同样是资料；要看哪张就用 web_fetch 取它的网址）：",
        images.len()
    );
    for image in images.iter().take(SHOW_IMAGES) {
        let page = image.page.map(|p| format!("第 {p} 页")).unwrap_or_default();
        let at = match image.paragraph {
            Some(p) => format!("{page}第 {p} 段后"),
            None if page.is_empty() => "开头".to_string(),
            None => format!("{page}开头"),
        };
        let label = image
            .caption
            .as_deref()
            .or(image.alt.as_deref())
            .map(|l| {
                let flat = l.split_whitespace().collect::<Vec<_>>().join(" ");
                let mut cut: String = flat.chars().take(IMAGE_LABEL_CHARS).collect();
                if flat.chars().count() > IMAGE_LABEL_CHARS {
                    cut.push('…');
                }
                cut
            })
            .unwrap_or_else(|| "（没有说明）".to_string());
        text += &format!("\n- {at}：{label} {}", image.url);
    }
    if images.len() > SHOW_IMAGES {
        text += &format!(
            "\n- 还有 {} 张没列出（在 data.images 里）。",
            images.len() - SHOW_IMAGES
        );
    }
    text
}

/// 列几位作者（多的写「等 N 位」，全部在 `data.paper.authors`）。
const SHOW_AUTHORS: usize = 10;
/// 列几个机构。
const SHOW_AFFILIATIONS: usize = 5;

/// 文献信息给模型的几行（`decisions/0008`）：作者和机构、刊物、编号、PDF、关键词。摘要不重复（正文里有），
/// 发表日期和上面「日期」一样时也不重复（`shown_date`）。
fn paper_lines(p: &crate::Paper, shown_date: Option<&str>) -> Vec<String> {
    let mut lines = vec!["文献：".to_string()];
    if !p.authors.is_empty() {
        let names: Vec<&str> = p
            .authors
            .iter()
            .take(SHOW_AUTHORS)
            .map(|a| a.name.as_str())
            .collect();
        let more = p.authors.len().saturating_sub(SHOW_AUTHORS);
        let tail = if more > 0 {
            format!(" 等 {} 位", p.authors.len())
        } else {
            String::new()
        };
        lines.push(format!("- 作者：{}{tail}", names.join("; ")));
        let mut affiliations: Vec<&str> = Vec::new();
        for a in p.authors.iter().flat_map(|a| &a.affiliations) {
            if !affiliations.contains(&a.as_str()) {
                affiliations.push(a);
            }
        }
        if !affiliations.is_empty() {
            let more = affiliations.len().saturating_sub(SHOW_AFFILIATIONS);
            let tail = if more > 0 {
                format!(" 等 {} 个", affiliations.len())
            } else {
                String::new()
            };
            let shown: Vec<&str> = affiliations.into_iter().take(SHOW_AFFILIATIONS).collect();
            lines.push(format!("- 机构：{}{tail}", shown.join("; ")));
        }
    }
    let mut source: Vec<String> = Vec::new();
    if let Some(j) = &p.journal {
        source.push(j.clone());
    }
    for (label, value) in [
        ("卷", &p.volume),
        ("期", &p.issue),
        ("页", &p.pages),
        ("编号", &p.number),
    ] {
        if let Some(v) = value {
            source.push(format!("{label} {v}"));
        }
    }
    if let Some(publisher) = p
        .publisher
        .as_ref()
        .filter(|x| Some(*x) != p.journal.as_ref())
    {
        source.push(format!("出版 {publisher}"));
    }
    if let Some(d) = p.published.as_deref().filter(|d| Some(*d) != shown_date) {
        source.push(format!("发表 {d}"));
    }
    if !source.is_empty() {
        lines.push(format!("- 出处：{}", source.join("，")));
    }
    let mut ids: Vec<String> = p.doi.iter().map(|d| format!("DOI {d}")).collect();
    ids.extend(
        p.ids
            .iter()
            .map(|i| format!("{} {}", id_label(i.scheme), i.value)),
    );
    if !ids.is_empty() {
        lines.push(format!("- 编号：{}", ids.join(" · ")));
    }
    if let Some(pdf) = &p.pdf_url {
        lines.push(format!("- PDF：{pdf}"));
    }
    if !p.keywords.is_empty() {
        lines.push(format!("- 关键词：{}", p.keywords.join("; ")));
    }
    if lines.len() == 1 {
        return Vec::new();
    }
    lines
}

/// 编号种类给人看的写法。
fn id_label(scheme: &str) -> &str {
    match scheme {
        "arxiv" => "arXiv",
        "pmid" => "PMID",
        "pmcid" => "PMCID",
        "issn" => "ISSN",
        "isbn" => "ISBN",
        other => other,
    }
}

/// 从第 `offset` 个字起最多取 `max_chars` 个字；没到结尾时尽量断在段落（空行）或行尾。交回这一段和它的结尾（第几个字，不含）。
fn segment(md: &str, offset: usize, max_chars: usize) -> (&str, usize) {
    let byte_at = |chars: usize| md.char_indices().nth(chars).map_or(md.len(), |(i, _)| i);
    let start = byte_at(offset);
    let hard_end = byte_at(offset + max_chars);
    if hard_end >= md.len() {
        return (&md[start..], md.chars().count());
    }
    let window = &md[start..hard_end];
    let half = window.len() / 2;
    let cut = window
        .rfind("\n\n")
        .filter(|&i| i >= half)
        .map(|i| i + 2)
        .or_else(|| window.rfind('\n').filter(|&i| i >= half).map(|i| i + 1))
        .unwrap_or(window.len());
    let piece = &md[start..start + cut];
    (piece, offset + piece.chars().count())
}

/// `web_find`：给了 `file` 读文件；只给了 `url` 就现抓（本机抓，免费）。
pub(super) fn web_find(
    web: &Web,
    args: &Value,
    ctx: &Ctx<'_>,
    _: Option<&Quote>,
) -> Result<Output, ToolError> {
    // 多页的说明（只给网址时）
    let mut notes: Vec<String> = Vec::new();
    let (article, _, _) = if args["file"].as_str().is_some_and(|f| !f.trim().is_empty()) {
        load_file(args, ctx)?
    } else {
        let Some(url) = url_arg(args)? else {
            return Err(ToolError::new(
                "bad_args",
                "要给 file 或 url。",
                "找存好的网页给 file；没存就给网页的 url，会现抓一次。",
                false,
            ));
        };
        seen_check(web, &url)?;
        let mode = mode_of(args);
        let opts = fetch_opts(web, args);
        let got = fetch(&url, &opts, web.transport.as_ref(), ctx.cancel).map_err(tool_error)?;
        ctx.cancel.check()?;
        let (article, rendering) = fetched_article(web, &opts, &got, mode, ctx)?;
        let pages = follow_pages(web, &opts, article, &got.url, mode, args, ctx)?;
        notes = page_lines(&pages.article, pages.stopped.as_ref());
        if got.truncated {
            notes.push(format!(
                "网页超过 {}，只在前面那部分里找。",
                super::fetch::size(web.fetch.max_bytes.min(crate::LIMITS.max_bytes) as usize)
            ));
        }
        if let Some(at) = got.cached_at {
            notes.push(cache_line(at));
        }
        if let Some(r) = &rendering {
            notes.push(render_line(r).0);
        }
        (pages.article, Some(got.url), mode)
    };
    let query: Query =
        serde_json::from_value(args.clone()).map_err(|_| ToolError::of("bad_args"))?;
    let under: Option<Vec<String>> = args["under"].as_array().map(|a| {
        a.iter()
            .filter_map(|v| v.as_str().map(str::to_string))
            .collect()
    });
    // 命中处连着那一段的稳定编号（只进 data，不进给模型的文字；和 engine-txt 的 txt_find 一样放在每处命中上）
    let keyed: Found<(crate::Loc, String)> =
        crate::find::find_by(&article, &query, under.as_deref(), |b| {
            (crate::Loc::from(b), b.key.clone())
        })
        .map_err(tool_error)?;
    let keys: Vec<String> = keyed.hits.iter().map(|h| h.location.1.clone()).collect();
    let found = Found {
        hits: keyed
            .hits
            .into_iter()
            .map(|h| engine_core::find::Hit {
                location: h.location.0,
                before: h.before,
                matched: h.matched,
                after: h.after,
                how: h.how,
                source: h.source,
            })
            .collect(),
        total: keyed.total,
        truncated: keyed.truncated,
    };
    ctx.cancel.check()?;
    let mut text = match (found.total, found.hits.first().map(|h| h.how)) {
        (0, _) => "没有找到。换个说法、少几个词，或去掉 under 再试。".to_string(),
        (total, Some(Match::Words)) => {
            format!("整句没有找到，按词找到 {total} 处（几个词在同一段）：")
        }
        (total, _) => format!("找到 {total} 处："),
    };
    let flat = |s: &str| s.replace(['\n', '\t'], " ");
    for hit in &found.hits {
        text += &format!(
            "\n- {}：{}**{}**{}",
            hit.location.label(),
            flat(&hit.before),
            flat(&hit.matched),
            flat(&hit.after)
        );
    }
    if found.truncated {
        text += &format!(
            "\n\n一共 {} 处，只列了前 {} 处。",
            found.total,
            found.hits.len()
        );
    }
    if !notes.is_empty() {
        text += &format!("\n\n{}", notes.join("\n"));
    }
    if found.total > 0 {
        text += &format!("\n\n{DATA_NOTE}");
    }
    let mut data = serde_json::to_value(&found).map_err(|_| ToolError::of("internal"))?;
    if let Some(hits) = data["hits"].as_array_mut() {
        for (h, k) in hits.iter_mut().zip(keys) {
            h["key"] = json!(k);
        }
    }
    Ok(Output {
        text,
        data,
        ..Output::default()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Author, Paper, PaperId};

    #[test]
    fn paper_lines_are_short() {
        let author = |n: usize| Author {
            name: format!("Author {n}"),
            affiliations: vec![format!("Lab {}", n % 7)],
            orcid: None,
        };
        let p = Paper {
            title: Some("T".into()),
            authors: (1..=12).map(author).collect(),
            journal: Some("Journal of Examples".into()),
            publisher: Some("Journal of Examples".into()),
            volume: Some("12".into()),
            issue: Some("3".into()),
            pages: Some("45–67".into()),
            published: Some("2024/05".into()),
            doi: Some("10.5555/x".into()),
            ids: vec![PaperId {
                scheme: "arxiv",
                value: "2401.00001".into(),
            }],
            pdf_url: Some("https://journal.example.org/x.pdf".into()),
            keywords: vec!["a".into(), "b".into()],
            ..Paper::default()
        };
        let lines = paper_lines(&p, None);
        assert_eq!(lines[0], "文献：");
        assert!(
            lines[1].starts_with("- 作者：Author 1; Author 2;")
                && lines[1].ends_with("Author 10 等 12 位")
        );
        assert!(lines[2].ends_with("等 7 个"), "{}", lines[2]);
        assert_eq!(
            lines[3], "- 出处：Journal of Examples，卷 12，期 3，页 45–67，发表 2024/05",
            "出版者和刊名一样就不重复"
        );
        assert_eq!(lines[4], "- 编号：DOI 10.5555/x · arXiv 2401.00001");
        assert_eq!(lines[5], "- PDF：https://journal.example.org/x.pdf");
        assert_eq!(lines[6], "- 关键词：a; b");
        assert!(paper_lines(&Paper::default(), None).is_empty());
        let dated = Paper {
            published: Some("2017/06/12".into()),
            ..Paper::default()
        };
        assert!(
            paper_lines(&dated, Some("2017/06/12")).is_empty(),
            "日期和上面一样就不再列"
        );
        assert_eq!(paper_lines(&dated, None)[1], "- 出处：发表 2017/06/12");
    }

    #[test]
    fn segments_break_at_paragraphs() {
        let md = "第一段第一段\n\n第二段第二段\n第二段第三行\n\n第三段";
        let (piece, end) = segment(md, 0, 18);
        assert_eq!((piece, end), ("第一段第一段\n\n第二段第二段\n", 15));
        let (piece, end) = segment(md, end, 100);
        assert_eq!((piece, end), ("第二段第三行\n\n第三段", md.chars().count()));
        assert_eq!(
            segment("一二三四五六", 0, 4),
            ("一二三四", 4),
            "没有换行就硬断"
        );
    }
}
