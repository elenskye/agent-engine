//! engine-web：Pith、Pomelo 共用的网页引擎（搜索、抓取、取正文）。设计见 `docs/design.md`。
//!
//! - 取正文（`extract`）：网页字节 → 标题、Markdown 正文、分段、链接、元数据；`find` 在里面找字，`focus` 按问题挑段。
//! - 抓取（`fetch`）：网址 → 字节，跳转、内网、大小、超时的规矩在这里；发请求经 `Transport`（默认 ureq）；
//!   App 持有的缓存 `PageCache`、站点间隔 `HostPacer`；`engine` 命令用磁盘上的，跨调用有效。
//! - Tavily（`tavily`）：搜索、取页、爬站、站内地图，本地报价、按回复记点数。
//! - OpenAlex（`openalex`）：查论文信息、搜索、查引用、取 PDF，交回每次的费用。
//! - 渲染（`render`）：要开 JavaScript 才有正文的页在本机离屏渲染（Mac 上 feature `render` 的 `WebKit`）。
//! - `tools` 是给 Agent 的工具包（`web_extract`、`web_find`、`web_fetch`、`web_search`、`web_tavily`、`web_crawl`、`web_map`）；
//!   另有四个 OpenAlex 工具。`web_fetch` 的 `via: auto` 最后交给 App 的后备（`Fallback`）。
//!
//! 网页内容只是资料：只取文字，不执行脚本（只有离屏渲染里跑网页自己的脚本、让字显示出来），夹带的指令不执行。

mod article;
mod blocks;
mod cache;
mod cookies;
mod decode;
mod deepseek;
mod doh;
mod error;
#[cfg(feature = "fake")]
mod fake;
mod fallback;
mod fetch;
mod find;
mod focus;
mod html;
pub mod openalex;
mod pacer;
mod pages;
mod parallel;
mod qianfan;
mod render;
mod robots;
mod search_service;
mod seen;
mod sniff;
mod store;
pub mod tavily;
pub mod tools;
pub mod transport;

pub use article::{
    Article, Author, Block, BlockKind, ExtractOptions, Image, Kind, Link, Mode, Paper, PaperId,
};
pub use cache::PageCache;
pub use decode::decode;
/// 钉的 engine-core（`Query`、`Found`、`Toolkit`、`Ctx`……），App 用同一份。
pub use engine_core;
pub use error::{Binary, Error};
#[cfg(feature = "fake")]
pub use fake::{Fake, Seen};
pub use fallback::{Fallback, Fallen};
pub use fetch::{
    FetchOptions, Fetched, LIMITS, Limits, Origin, UrlRules, check_url, fetch, is_public, same_site,
};
pub use find::{Loc, find};
pub use focus::{Focus, Picked, focus};
pub use html::blocked_text;
pub use pacer::HostPacer;
pub use pages::{
    DEFAULT_MAX_PAGES, FetchedArticle, MAX_PAGES, Pages, Rendering, Stopped, fetch_article, follow,
};
#[cfg(feature = "render")]
pub use render::WebKit;
pub use render::{RENDER_TIMEOUT, RenderJob, RenderMode, RenderedPage, Renderer, render, webkit};
pub use seen::SeenUrls;
pub use sniff::sniff;
pub use store::cache_dir;
pub use transport::{Transport, Ureq};

use url::Url;

/// 引擎版本，和 `Cargo.toml` 一致。
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// 取正文：字节 → [`Article`]。
///
/// - `content_type`：HTTP 头的 Content-Type（有就给，用来找声明的编码；类型按内容判断，看不出来才参考它）。
/// - `url`：网页的网址，把相对链接补成绝对网址用；本机文件没有网址就给空串。
///
/// 不是网页（PDF、图片、Office、压缩包、音视频）交 [`Error::NotWeb`]。正文为空不算错：交回空正文，`needs_js` 说明可能的原因。
pub fn extract(
    bytes: &[u8],
    content_type: Option<&str>,
    url: &str,
    opts: &ExtractOptions,
) -> Result<Article, Error> {
    let kind = sniff(bytes, content_type, url).map_err(Error::NotWeb)?;
    let base = Url::parse(url.trim())
        .ok()
        .filter(|u| matches!(u.scheme(), "http" | "https"));
    let tld = base
        .as_ref()
        .and_then(Url::domain)
        .and_then(|d| d.trim_end_matches('.').rsplit('.').next());
    let (text, encoding) = decode::decode_with(
        bytes,
        content_type,
        matches!(kind, Kind::Html | Kind::Xml),
        tld,
    );
    let plain = |title: Option<String>, raw: Vec<blocks::Raw>, links: Vec<Link>| Article {
        kind,
        encoding,
        blocks: blocks::number(raw, title.as_deref()),
        title,
        byline: None,
        published: None,
        site: None,
        lang: None,
        links,
        needs_js: false,
        markdown: text.clone(),
        rule: None,
        paper: None,
        bot_check: None,
        images: Vec::new(),
        next_page: None,
        listing: false,
        pages: Vec::new(),
        markdown_link: None,
        markdown_source: None,
        page_url: None,
    };
    Ok(match kind {
        Kind::Html => {
            let p = html::extract(&text, base.as_ref(), opts);
            Article {
                kind,
                encoding,
                title: p.title,
                byline: p.byline,
                published: p.published,
                site: p.site,
                lang: p.lang,
                markdown: p.markdown,
                blocks: p.blocks,
                links: p.links,
                needs_js: p.needs_js,
                rule: p.rule,
                paper: p.paper,
                bot_check: p.bot_check,
                images: p.images,
                next_page: p.next_page,
                listing: p.listing,
                pages: Vec::new(),
                markdown_link: p.markdown_link,
                markdown_source: None,
                page_url: p.page_url,
            }
        }
        // Markdown 原样交回；标题是 YAML 头里的 title，没有就是第一个一级标题；分段跳过 YAML 头
        Kind::Markdown => {
            let (front_title, body) = blocks::front_matter(&text);
            let raw = blocks::from_markdown(body);
            let title = front_title.or_else(|| {
                raw.iter()
                    .find(|r| r.kind == BlockKind::Heading && r.level == 1)
                    .map(|r| r.text.clone())
            });
            // 日期、作者也从 YAML 头里读（网站给的 Markdown）
            let meta = blocks::front_meta(&text);
            Article {
                published: meta.published,
                byline: meta.byline,
                ..plain(title, raw, blocks::links_in_markdown(body, base.as_ref()))
            }
        }
        Kind::Text | Kind::Json | Kind::Xml => plain(None, blocks::from_text(&text), Vec::new()),
    })
}

#[cfg(test)]
mod tests {
    #[test]
    fn version_matches_manifest() {
        assert_eq!(super::VERSION, "1.7.5");
    }
}
