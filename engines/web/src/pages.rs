//! 多页的文章（v0.4 Phase 4，`docs/decisions/0008`）：第一页里认出「下一页」就接着抓，合成一篇。
//!
//! - 只跟同一网站、网址像这一页下一页的（`Article::next_page`）；抓过的网址、和上一页一样的正文就停；每页之前查取消。
//! - 列表页（正文大半是链接的字：首页、目录、搜索结果）不跟：那里的「下一页」是更多条目，不是同一篇。
//! - 中途哪一页没取到（出错、挡程序的验证页、没有正文），交回前面几页，[`Stopped::Failed`] 写明哪一页为什么。
//! - 合成：正文每页之间隔一行「第 N 页：网址」；分段、图都记第几页（段号每页各自从 1 数，和单独抓那一页时一样，能逐页核对）；
//!   链接去重；标题、作者这些用第一页的；`next_page` 是最后一页里的下一页（停在上限时有）；段落编号整篇重新编（v0.5）。
//! - 每一页都照 [`read_page`]：太薄先换网站的 Markdown 版，还薄再渲染（v0.5）。

use crate::render::RenderMode;
use crate::{Article, Error, ExtractOptions, FetchOptions, Fetched, Transport, extract, fetch};
use engine_core::Cancel;
use std::collections::HashSet;
use std::time::SystemTime;

/// 默认最多合几页。
pub const DEFAULT_MAX_PAGES: usize = 10;
/// 最多能合几页（工具参数的上限）。
pub const MAX_PAGES: usize = 20;

/// 没接着抓完的原因。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Stopped {
    /// 到了最多几页的上限，后面还有（`next`）。
    Limit { next: String },
    /// 这一页没取到：网址和错误；交回的是它前面几页。
    Failed { url: String, error: Error },
}

/// 合好的文章。
#[derive(Debug, Clone)]
pub struct Pages {
    pub article: Article,
    pub stopped: Option<Stopped>,
}

/// 抓到的一篇文章：第一页的抓取结果（原件是第一页的，没渲染的）、合好的正文。
#[derive(Debug, Clone)]
pub struct FetchedArticle {
    pub first: Fetched,
    pub article: Article,
    pub stopped: Option<Stopped>,
    /// 第一页渲染了没有（v0.5 Phase 5）：没试过渲染是 `None`。
    pub rendering: Option<Rendering>,
}

/// 一页渲染了没有（v0.5 Phase 5，`docs/decisions/0009`）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Rendering {
    /// 谁渲染的（渲染器的名字，`WebKit`）。
    pub by: String,
    /// 是要求渲染的（`RenderMode::Always`、工具的 `render: true`）；不然是网页太薄自动渲染的。
    pub asked: bool,
    /// 没成的原因：交回的是没渲染的网页。成了是 `None`，正文是渲染后的。
    pub failed: Option<Error>,
    /// 渲染完的网址（成了才有）。
    pub url: Option<String>,
    /// 渲染过的页从缓存里拿的：原来是什么时候渲染的。
    pub cached_at: Option<SystemTime>,
}

/// 抓到的一页 → 正文（`fetch_article`、多页接着抓、工具包共用）：
///
/// - 挡程序的验证页、不是网页的照原样交（不渲染：不绕网站的防护）。
/// - `RenderMode::Always`：先渲染；没成照 `Auto` 走，`Rendering::failed` 写原因。
/// - 网页太薄（要开 JavaScript、没读到正文）时先要网站的 Markdown 版（v0.5 Phase 4），还薄、App 交了渲染器就渲染
///   （`Auto`）；渲染后字没多出来就留原来的。
///
/// 只有取消算错（第一页的 `extract` 错照原样交）；正文为空时由调用方报 `no_article` 或 `render_failed`。
pub(crate) fn read_page(
    got: &Fetched,
    opts: &FetchOptions,
    transport: &dyn Transport,
    cancel: &Cancel,
    eopts: &ExtractOptions,
) -> Result<(Article, Option<Rendering>), Error> {
    let article = extract(&got.bytes, got.content_type.as_deref(), &got.url, eopts)?;
    if article.bot_check.is_some() || article.kind != crate::Kind::Html {
        return Ok((article, None));
    }
    let by = || {
        opts.renderer
            .as_ref()
            .map_or_else(|| "WebKit".to_string(), |r| r.name().to_string())
    };
    let mut tried = None;
    if opts.render == RenderMode::Always {
        match render_page(&got.url, opts, transport, cancel, eopts) {
            Ok((a, mut r)) => {
                r.asked = true;
                return Ok((a, Some(r)));
            }
            Err(Error::Cancelled) => return Err(Error::Cancelled),
            Err(e) => {
                tried = Some(Rendering {
                    by: by(),
                    asked: true,
                    failed: Some(e),
                    url: None,
                    cached_at: None,
                });
            }
        }
    }
    let article = rescue(article, &got.url, opts, transport, cancel, eopts)?;
    let thin = article.needs_js || article.markdown.trim().is_empty();
    if tried.is_some() || !thin || opts.render != RenderMode::Auto || opts.renderer.is_none() {
        return Ok((article, tried));
    }
    match render_page(&got.url, opts, transport, cancel, eopts) {
        Ok((a, r)) if chars(&a) > chars(&article) => Ok((a, Some(r))),
        Ok(_) => Ok((
            article,
            Some(Rendering {
                by: by(),
                asked: false,
                failed: Some(Error::RenderFailed {
                    why: "渲染后的正文没有多出字来。".into(),
                }),
                url: None,
                cached_at: None,
            }),
        )),
        Err(Error::Cancelled) => Err(Error::Cancelled),
        Err(e) => Ok((
            article,
            Some(Rendering {
                by: by(),
                asked: false,
                failed: Some(e),
                url: None,
                cached_at: None,
            }),
        )),
    }
}

fn chars(a: &Article) -> usize {
    a.markdown.trim().chars().count()
}

/// 渲染一页、取正文：渲染后是验证页交 `bot_check`，还是没有正文交 `render_failed`。
fn render_page(
    url: &str,
    opts: &FetchOptions,
    transport: &dyn Transport,
    cancel: &Cancel,
    eopts: &ExtractOptions,
) -> Result<(Article, Rendering), Error> {
    let got = crate::render::render(url, opts, transport, cancel)?;
    let a = extract(&got.bytes, got.content_type.as_deref(), &got.url, eopts)?;
    if let Some(by) = a.bot_check {
        return Err(Error::BotCheck { by });
    }
    if a.markdown.trim().is_empty() {
        return Err(Error::RenderFailed {
            why: "渲染后还是没读到正文。".into(),
        });
    }
    let by = opts
        .renderer
        .as_ref()
        .map_or_else(|| "WebKit".to_string(), |r| r.name().to_string());
    Ok((
        a,
        Rendering {
            by,
            asked: false,
            failed: None,
            url: Some(got.url),
            cached_at: got.cached_at,
        },
    ))
}

/// 抓一篇文章：抓第一页、取正文（太薄先换 Markdown 版、还薄再渲染，见 [`FetchOptions::render`]），有下一页就接着抓、
/// 合成一篇。`max_pages` 是最多几页（1 就只抓这一页）。
/// 第一页的错照原样交（不是网页交 [`Error::NotWeb`]）；后面哪一页没成写在 `stopped` 里。
pub fn fetch_article(
    url: &str,
    fetch_opts: &FetchOptions,
    transport: &dyn Transport,
    cancel: &Cancel,
    extract_opts: &ExtractOptions,
    max_pages: usize,
) -> Result<FetchedArticle, Error> {
    let first = fetch(url, fetch_opts, transport, cancel)?;
    let (article, rendering) = read_page(&first, fetch_opts, transport, cancel, extract_opts)?;
    let pages = follow(article, &first.url, max_pages, cancel, |next| {
        let got = fetch(next, fetch_opts, transport, cancel)?;
        let (a, _) = read_page(&got, fetch_opts, transport, cancel, extract_opts)?;
        Ok((got.url, a))
    })?;
    Ok(FetchedArticle {
        first,
        article: pages.article,
        stopped: pages.stopped,
        rendering,
    })
}

/// 网页正文太薄（要开 JavaScript、没读到正文）时再要一次网站给的 Markdown 版（v0.5，`docs/decisions/0011`）：
/// 网页写了 Markdown 版的网址（同一网站的）就取它，不然同一个网址用 `Accept: text/markdown` 再要一次。
/// 拿到的是 Markdown、字比网页多才换；标题、作者、日期、站名、语言、文献信息 Markdown 里没有的照网页补。
/// 有站点规则的、验证页、App 关了（`markdown_rescue`）的不再要。再要没成就照原样交回网页的（只有取消算错）。
fn rescue(
    article: Article,
    url: &str,
    fetch_opts: &FetchOptions,
    transport: &dyn Transport,
    cancel: &Cancel,
    extract_opts: &ExtractOptions,
) -> Result<Article, Error> {
    let Ok(base) = url::Url::parse(url) else {
        return Ok(article);
    };
    let thin = article.needs_js || article.markdown.trim().is_empty();
    if !fetch_opts.markdown_rescue
        || !thin
        || article.kind != crate::Kind::Html
        || article.bot_check.is_some()
        || crate::html::has_rule(&base)
    {
        return Ok(article);
    }
    let target = article
        .markdown_link
        .as_deref()
        .and_then(|l| url::Url::parse(l).ok())
        .filter(|l| crate::same_site(&base, l))
        .map_or_else(|| url.to_string(), |l| l.to_string());
    let opts = FetchOptions {
        markdown: true,
        markdown_rescue: false,
        ..fetch_opts.clone()
    };
    let got = match fetch(&target, &opts, transport, cancel) {
        Ok(got) => got,
        Err(Error::Cancelled) => return Err(Error::Cancelled),
        Err(_) => return Ok(article),
    };
    let is_markdown = got
        .content_type
        .as_deref()
        .is_some_and(|c| c.to_ascii_lowercase().contains("markdown"))
        || target != url;
    let Ok(md) = extract(
        &got.bytes,
        got.content_type.as_deref(),
        &got.url,
        extract_opts,
    ) else {
        return Ok(article);
    };
    if !is_markdown
        || !matches!(md.kind, crate::Kind::Markdown | crate::Kind::Text)
        || md.markdown.trim().chars().count() <= article.markdown.trim().chars().count()
    {
        return Ok(article);
    }
    let mut out = md;
    for (to, from) in [
        (&mut out.title, article.title),
        (&mut out.byline, article.byline),
        (&mut out.published, article.published),
        (&mut out.site, article.site),
        (&mut out.lang, article.lang),
    ] {
        if to.is_none() {
            *to = from;
        }
    }
    if out.paper.is_none() {
        out.paper = article.paper;
    }
    out.markdown_link = article.markdown_link;
    out.markdown_source = Some(got.url);
    Ok(out)
}

/// 从取好的第一页（网址 `url`）起接着取：`load` 取一页，交回最后的网址和正文。只有取消算错，别的写进 `stopped`。
pub fn follow(
    first: Article,
    url: &str,
    max_pages: usize,
    cancel: &Cancel,
    mut load: impl FnMut(&str) -> Result<(String, Article), Error>,
) -> Result<Pages, Error> {
    if max_pages <= 1 || first.next_page.is_none() || first.listing {
        return Ok(Pages {
            article: first,
            stopped: None,
        });
    }
    let mut seen: HashSet<String> = HashSet::from([plain(url)]);
    let mut pages = vec![(url.to_string(), first)];
    let mut stopped = None;
    while let Some(next) = pages.last().and_then(|(_, a)| a.next_page.clone()) {
        if pages.len() >= max_pages {
            stopped = Some(Stopped::Limit { next });
            break;
        }
        if !seen.insert(plain(&next)) {
            break;
        }
        cancel.check().map_err(|_| Error::Cancelled)?;
        let failed = |error| {
            Some(Stopped::Failed {
                url: next.clone(),
                error,
            })
        };
        match load(&next) {
            Err(Error::Cancelled) => return Err(Error::Cancelled),
            Err(error) => {
                stopped = failed(error);
                break;
            }
            Ok((_, a)) if a.bot_check.is_some() => {
                stopped = failed(Error::BotCheck {
                    by: a.bot_check.unwrap_or("unknown"),
                });
                break;
            }
            Ok((_, a)) if a.markdown.trim().is_empty() => {
                stopped = failed(Error::NoArticle);
                break;
            }
            // 页号超了的网站常回同一页
            Ok((_, a)) if pages.last().is_some_and(|(_, p)| p.markdown == a.markdown) => break,
            Ok((final_url, a)) => {
                seen.insert(plain(&final_url));
                pages.push((final_url, a));
            }
        }
    }
    Ok(Pages {
        article: merge(pages),
        stopped,
    })
}

/// 去掉 `#…`，比网址用。
fn plain(url: &str) -> String {
    url.split('#').next().unwrap_or(url).to_string()
}

/// 几页合成一篇。
fn merge(pages: Vec<(String, Article)>) -> Article {
    let mut pages = pages.into_iter();
    let Some((first_url, mut out)) = pages.next() else {
        unreachable!("至少有第一页");
    };
    let rest: Vec<(String, Article)> = pages.collect();
    if rest.is_empty() {
        return out;
    }
    let mut urls = vec![first_url];
    for b in &mut out.blocks {
        b.page = Some(1);
    }
    for i in &mut out.images {
        i.page = Some(1);
    }
    let mut links: HashSet<String> = out.links.iter().map(|l| l.url.clone()).collect();
    let mut seen_images: HashSet<String> = out.images.iter().map(|i| i.url.clone()).collect();
    for (i, (url, a)) in rest.into_iter().enumerate() {
        let page = i as u32 + 2;
        out.markdown += &format!("\n\n---\n\n第 {page} 页：{url}\n\n");
        out.markdown += &a.markdown;
        out.blocks.extend(a.blocks.into_iter().map(|mut b| {
            b.page = Some(page);
            b
        }));
        // 每页都有的图（栏目图、作者头像）只记第一次
        out.images.extend(
            a.images
                .into_iter()
                .filter(|img| seen_images.insert(img.url.clone()))
                .map(|mut img| {
                    img.page = Some(page);
                    img
                }),
        );
        out.links
            .extend(a.links.into_iter().filter(|l| links.insert(l.url.clone())));
        out.needs_js |= a.needs_js;
        out.next_page = a.next_page;
        urls.push(url);
    }
    // 段落编号整篇重新编：几页里同样的字（每页都有的一句）也不重
    crate::blocks::with_keys(&mut out.blocks);
    out.pages = urls;
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ExtractOptions, extract};

    fn page(n: u32, next: Option<u32>) -> String {
        let link = next
            .map(|m| format!(r#"<a href="/a/story_{m}.html">下一页</a>"#))
            .unwrap_or_default();
        format!(
            "<html><head><title>故事</title></head><body><article><h1>故事</h1><h2>第 {n} 节</h2><p>{}</p><p><img src=\"/img/{n}.jpg\" width=\"600\" height=\"400\"></p><p>第 {n} 页的结尾。</p>{link}</article></body></html>",
            format!("第 {n} 页的正文，写得够长才像一篇文章的样子。").repeat(8)
        )
    }

    fn url(n: u32) -> String {
        if n == 1 {
            "https://news.example.com/a/story.html".into()
        } else {
            format!("https://news.example.com/a/story_{n}.html")
        }
    }

    fn article(n: u32, next: Option<u32>) -> Article {
        extract(
            page(n, next).as_bytes(),
            None,
            &url(n),
            &ExtractOptions::default(),
        )
        .unwrap()
    }

    #[test]
    fn pages_are_followed_and_merged() {
        let first = article(1, Some(2));
        assert_eq!(first.next_page.as_deref(), Some(url(2).as_str()));
        let mut asked = Vec::new();
        let got = follow(first, &url(1), 10, &Cancel::new(), |u| {
            asked.push(u.to_string());
            let n: u32 = u
                .trim_end_matches(".html")
                .rsplit('_')
                .next()
                .unwrap()
                .parse()
                .unwrap();
            Ok((u.to_string(), article(n, (n < 3).then_some(n + 1))))
        })
        .unwrap();
        assert_eq!(asked, [url(2), url(3)]);
        assert_eq!(got.stopped, None);
        let a = got.article;
        assert_eq!(a.pages, [url(1), url(2), url(3)]);
        assert!(a.markdown.contains(&format!("第 2 页：{}", url(2))));
        assert_eq!(a.next_page, None);
        let second: Vec<_> = a.blocks.iter().filter(|b| b.page == Some(2)).collect();
        assert_eq!(second[0].paragraph, 1, "每页的段号各自从 1 数");
        assert!(
            second
                .iter()
                .any(|b| b.label() == "第 2 页〈第 2 节〉第 2 段")
        );
        assert_eq!(a.images.len(), 3);
        assert_eq!(a.images[2].page, Some(3));
    }

    #[test]
    fn stops_at_the_limit_on_errors_and_on_repeats() {
        let limit = follow(article(1, Some(2)), &url(1), 2, &Cancel::new(), |u| {
            Ok((u.to_string(), article(2, Some(3))))
        })
        .unwrap();
        assert_eq!(limit.article.pages.len(), 2);
        assert_eq!(limit.stopped, Some(Stopped::Limit { next: url(3) }));

        let failed = follow(article(1, Some(2)), &url(1), 10, &Cancel::new(), |_| {
            Err(Error::HttpStatus { status: 500 })
        })
        .unwrap();
        assert!(failed.article.pages.is_empty(), "只有第一页");
        assert_eq!(
            failed.stopped,
            Some(Stopped::Failed {
                url: url(2),
                error: Error::HttpStatus { status: 500 }
            })
        );

        // 第 2 页又指回第 2 页（自己）：抓过的就停
        let looped = follow(article(1, Some(2)), &url(1), 10, &Cancel::new(), |u| {
            let mut a = article(2, None);
            a.next_page = Some(u.to_string());
            Ok((u.to_string(), a))
        })
        .unwrap();
        assert_eq!(looped.article.pages.len(), 2);
        assert_eq!(looped.stopped, None);

        let cancel = Cancel::new();
        cancel.cancel();
        assert_eq!(
            follow(
                article(1, Some(2)),
                &url(1),
                10,
                &cancel,
                |_| unreachable!()
            )
            .unwrap_err(),
            Error::Cancelled
        );
        let one = follow(
            article(1, Some(2)),
            &url(1),
            1,
            &Cancel::new(),
            |_| unreachable!(),
        )
        .unwrap();
        assert_eq!(
            one.article.next_page.as_deref(),
            Some(url(2).as_str()),
            "max_pages 1 只交回下一页的网址"
        );
    }
}
