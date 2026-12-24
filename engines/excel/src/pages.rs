//! 表格打印出来的页图（设计稿 §10）：借 Excel 按表各导出一份 PDF（`office::print`），再交给 engine-pdf 画成页图
//! （只在 Mac 上）。页码按表各自从 1 数。

use crate::drawing::read_drawing;
use crate::office::{self, Office};
use crate::pkg::{Package, damaged};
use crate::{Book, Error, Fixed, Format, Open, Result, SheetKind, Visibility};
use serde::Serialize;

/// `excel_pages` 的问法。
#[derive(Debug, Clone)]
pub struct PagesAsk {
    /// 只排这张表；`None` 排所有没隐藏的表。
    pub sheet: Option<String>,
    /// 这张表里的第几页（要和 `sheet` 一起）。
    pub pages: Option<String>,
    pub limit: usize,
    pub max_side: u32,
    pub png: bool,
}

impl Default for PagesAsk {
    fn default() -> Self {
        Self {
            sheet: None,
            pages: None,
            limit: 4,
            max_side: 1568,
            png: false,
        }
    }
}

/// 一张表排出几页。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SheetPages {
    pub sheet: String,
    pub pages: u32,
}

/// 一张页图。
#[derive(Debug, Clone, Serialize)]
pub struct PageImage {
    pub sheet: String,
    pub page: u32,
    pub format: &'static str,
    pub width: u32,
    pub height: u32,
    /// 附件名：「表名-页码.jpg」。
    pub attachment: String,
    /// 页上有显示不下的 `##`。
    pub overflow: bool,
    #[serde(skip)]
    pub bytes: Vec<u8>,
}

/// 接着看要换上的参数。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Next {
    pub sheet: String,
    pub pages: String,
    /// 这之后还有页没交的别的表（没写 `pages` 时）：一张张写 `sheet` 再要。
    #[serde(skip)]
    pub later: Vec<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Printed {
    pub sheets: Vec<SheetPages>,
    pub images: Vec<PageImage>,
    /// 没导出来、又分不清是不是空表的（按 0 页算）。
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub unsure: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next: Option<Next>,
}

/// 排页、出图。
pub fn pages(bytes: &[u8], open: &Open<'_>, office: Office, ask: &PagesAsk) -> Result<Printed> {
    office::check_format(bytes, open, true)?;
    let book = Book::open(bytes, open)?;
    let sheet = ask
        .sheet
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    let spec = ask
        .pages
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty());
    if spec.is_some() && sheet.is_none() {
        return Err(Error::BadPages {
            text: "pages 要和 sheet 一起写（页码按表各自从 1 数）".into(),
        });
    }
    let names: Vec<String> = match sheet {
        Some(name) => vec![book.sheets[book.index(name)?].name.clone()],
        None => book
            .sheets
            .iter()
            .filter(|s| {
                s.visibility == Visibility::Visible
                    && matches!(s.kind, SheetKind::Worksheet | SheetKind::Chart)
            })
            .map(|s| s.name.clone())
            .collect(),
    };
    if names.is_empty() {
        return Ok(Printed {
            sheets: vec![],
            images: vec![],
            unsure: vec![],
            next: None,
        });
    }
    let pdfs = office::print(office, bytes, open, &names)?;
    // 没导出来的：表是空的就是 0 页；有东西的是 Excel 那边出了错。分不清的照 0 页交、写明，不挡别的表；
    // 点名要这张表的某几页时没有页可交，也报错
    let mut unsure = vec![];
    for (name, pdf) in names.iter().zip(&pdfs) {
        if pdf.is_some() {
            continue;
        }
        let why = match has_content(&book, bytes, open, name)? {
            Some(false) => continue,
            Some(true) => "",
            None if spec.is_none() => {
                unsure.push(name.clone());
                continue;
            }
            None => "（也可能是空表，分不清）",
        };
        return Err(Error::Excel(engine_core::office::Error::Script(format!(
            "Excel 没能把「{name}」导出成 PDF{why}。"
        ))));
    }
    let printed = draw(&names, pdfs, spec, ask, open)?;
    Ok(Printed { unsure, ..printed })
}

/// 表里有没有要打印的：图表页总有；工作表看有没有不空的格子（公式算）、画上去的东西。分不清的交 `None`。
fn has_content(book: &Book, bytes: &[u8], open: &Open<'_>, name: &str) -> Result<Option<bool>> {
    let i = book.index(name)?;
    if book.sheets[i].kind != SheetKind::Worksheet {
        return Ok(Some(true));
    }
    let sheet = book.sheet_at(i)?;
    if sheet.fixed.contains(&Fixed::FormControl)
        || (sheet.rows.iter()).any(|r| r.cells.iter().any(|c| !c.is_blank()))
    {
        return Ok(Some(true));
    }
    match drawn(book, bytes, open, name) {
        Err(e @ (Error::Cancelled | Error::TooLarge { .. })) => Err(e),
        // 图那部分读不懂：说不准
        found => Ok(found.unwrap_or_default()),
    }
}

/// 表上有没有画着东西。.xlsx、.xlsm 以外的格式分不清图在哪张表，整份里有就交 `None`。
fn drawn(book: &Book, bytes: &[u8], open: &Open<'_>, name: &str) -> Result<Option<bool>> {
    let has = |b: &[u8], what: &[u8]| memchr::memmem::find(b, what).is_some();
    let drawn = if book.format == Format::Xls {
        // 绘图记录（MSODRAWINGGROUP）开头的 OfficeArtDggContainer
        has(bytes, b"\x0f\0\0\xf0")
    } else {
        let pkg = Package::open(bytes, open.limits.max_part)?;
        match book.format {
            Format::Xlsx | Format::Xlsm => {
                let sheets = pkg.sheets(open.cancel)?;
                let part = sheets.iter().find(|s| s.name == name);
                let part = part.and_then(|s| s.part.as_ref()).ok_or_else(damaged)?;
                let mut objs = 0;
                for r in pkg.rels(part)?.iter().filter(|r| r.is("drawing")) {
                    objs += read_drawing(&pkg, &r.target)?.objs.len();
                }
                return Ok(Some(objs > 0));
            }
            Format::Xlsb => pkg.names.iter().any(|n| n.contains("/drawings/")),
            _ => has(&pkg.bytes("content.xml")?.ok_or_else(damaged)?, b"<draw:"),
        }
    };
    Ok((!drawn).then_some(false))
}

#[cfg(target_os = "macos")]
fn draw(
    names: &[String],
    pdfs: Vec<Option<Vec<u8>>>,
    spec: Option<&str>,
    ask: &PagesAsk,
    open: &Open<'_>,
) -> Result<Printed> {
    use engine_pdf::{Document, ImageFormat};
    let docs: Vec<Option<Document>> = pdfs
        .iter()
        .map(|p| p.as_deref().map(Document::from_bytes).transpose())
        .collect::<std::result::Result<_, _>>()
        .map_err(|_| Error::RenderFailed)?;
    let sheets: Vec<SheetPages> = names
        .iter()
        .zip(&docs)
        .map(|(n, d)| SheetPages {
            sheet: n.clone(),
            pages: d.as_ref().map_or(0, Document::page_count),
        })
        .collect();
    // 要画的：(第几张表, 页码)
    let mut want: Vec<(usize, u32)> = vec![];
    match spec {
        Some(spec) => {
            let total = sheets[0].pages;
            want.extend(
                parse(spec, total, &sheets[0].sheet)?
                    .into_iter()
                    .map(|p| (0, p)),
            );
        }
        None => {
            for (i, s) in sheets.iter().enumerate() {
                want.extend((1..=s.pages).map(|p| (i, p)));
            }
        }
    }
    let (format, ext) = if ask.png {
        (ImageFormat::Png, "png")
    } else {
        (ImageFormat::Jpeg, "jpg")
    };
    let mut images = vec![];
    for &(i, page) in want.iter().take(ask.limit) {
        if let Some(c) = open.cancel {
            c.check()?;
        }
        let Some(doc) = &docs[i] else { continue };
        let image = doc
            .render(page, format, ask.max_side)
            .map_err(|_| Error::RenderFailed)?;
        let text = doc.text(page).unwrap_or_default();
        images.push(PageImage {
            sheet: names[i].clone(),
            page,
            format: if ask.png { "png" } else { "jpeg" },
            width: image.width,
            height: image.height,
            attachment: format!("{}-{page}.{ext}", file_safe(&names[i])),
            overflow: text.contains("##"),
            bytes: image.bytes,
        });
    }
    // 接着看：这张表剩下的页（照原样一页页列，不把没要的页补进来），之后的表另列
    let next = want.get(ask.limit).map(|&(i, _)| {
        let rest: Vec<u32> = want[ask.limit..]
            .iter()
            .filter(|(j, _)| *j == i)
            .map(|(_, p)| *p)
            .collect();
        let mut later: Vec<String> = vec![];
        for &(j, _) in &want[ask.limit..] {
            if j != i && !later.contains(&names[j]) {
                later.push(names[j].clone());
            }
        }
        Next {
            sheet: names[i].clone(),
            pages: spec_of(&rest),
            later,
        }
    });
    Ok(Printed {
        sheets,
        images,
        unsure: vec![],
        next,
    })
}

#[cfg(not(target_os = "macos"))]
fn draw(
    _: &[String],
    _: Vec<Option<Vec<u8>>>,
    _: Option<&str>,
    _: &PagesAsk,
    _: &Open<'_>,
) -> Result<Printed> {
    Err(Error::Excel(engine_core::office::Error::Unsupported))
}

/// 页码写回「1-3,5」。
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn spec_of(pages: &[u32]) -> String {
    let mut parts: Vec<String> = vec![];
    let mut i = 0;
    while i < pages.len() {
        let mut j = i;
        while j + 1 < pages.len() && pages[j + 1] == pages[j] + 1 {
            j += 1;
        }
        parts.push(if i == j {
            pages[i].to_string()
        } else {
            format!("{}-{}", pages[i], pages[j])
        });
        i = j + 1;
    }
    parts.join(",")
}

/// 附件名里不能有的字换成 `_`。
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn file_safe(name: &str) -> String {
    name.chars()
        .map(|c| {
            if matches!(c, '/' | '\\' | ':') || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect()
}

/// 「1」「2-4」「3-」「1,3」→ 排好去重的页码；超出 `total` 报错。
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn parse(spec: &str, total: u32, sheet: &str) -> Result<Vec<u32>> {
    let bad = |why: &str| Error::BadPages {
        text: format!("「{sheet}」{why}（这张表一共 {total} 页；写 1、2-4、3-）"),
    };
    let mut out = vec![];
    for part in spec
        .split([',', '，'])
        .map(str::trim)
        .filter(|p| !p.is_empty())
    {
        let (a, b) = part.split_once('-').unwrap_or((part, part));
        let a: u32 = a.trim().parse().map_err(|_| bad("的页码看不懂"))?;
        let b: u32 = match b.trim() {
            "" => total,
            b => b.parse().map_err(|_| bad("的页码看不懂"))?,
        };
        if a > total && a > 0 {
            return Err(bad(&format!("没有第 {a} 页")));
        }
        if a == 0 || a > b {
            return Err(bad("的页码从 1 起，起始页不能大于结束页"));
        }
        out.extend(a..=b.min(total));
    }
    if out.is_empty() {
        return Err(bad("的页码看不懂"));
    }
    out.sort_unstable();
    out.dedup();
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_specs() {
        assert_eq!(parse("2-", 4, "表").unwrap(), [2, 3, 4]);
        assert_eq!(parse("1,3-3", 4, "表").unwrap(), [1, 3]);
        assert_eq!(parse("2-9", 3, "表").unwrap(), [2, 3]);
        let e = parse("5", 1, "预算").unwrap_err();
        assert_eq!(e.kind(), "bad_pages");
        assert!(e.to_string().contains("一共 1 页"), "{e}");
        assert!(parse("二", 1, "表").is_err());
        let e = parse("3-", 0, "空表").unwrap_err();
        assert!(e.to_string().contains("没有第 3 页"), "{e}");
        assert_eq!(spec_of(&[1, 2, 3, 5, 7, 8]), "1-3,5,7-8");
    }

    #[test]
    fn attachment_names_are_safe() {
        assert_eq!(file_safe("a/b:c"), "a_b_c");
    }
}
