//! 图片（`excel_image`）：在工作表上插入本机的 PNG、JPEG、GIF，把已有的图换成新文件，删图（组合里的也能删）。
//! 列出每张表上的图片（`list`）给概况（`excel_outline`）。只改 .xlsx、.xlsm，只交回核对过的新文件。各部分：
//! `probe` 认格式和像素，`model` 读图片，`apply` 规划和写出；drawing、锚点、关系在 `crate::drawing`。
//! 图片文件的字节由调用方（工具层）读好放进请求的 `files`，这里和核对都不读盘。独立核对在
//! `verify::images`（不调用这里的函数）。做法见 `docs/design.md` §7.8、`docs/decisions/0016`。

mod apply;
pub(crate) mod model;
pub(crate) mod probe;

use crate::edit::EditResult;
use crate::{Cancel, Error, Format, Open, Result, sniff, verify};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

/// 一张图片文件最大多少字节。
pub const MAX_IMAGE: u64 = 20 * 1024 * 1024;

/// 显示的宽或高超过这么多像素进提醒。
pub const BIG_PX: u32 = 2000;

/// 列行数的锚点估 `a:xfrm` 时一列、一行算多少像素。
pub const COL_PX: u32 = 64;
pub const ROW_PX: u32 = 20;

/// 图铺满几列几行。
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Span {
    pub cols: u32,
    pub rows: u32,
}

/// 插一张新图。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AddImage {
    #[serde(default)]
    pub sheet: String,
    /// 本机图片文件的路径（字节在 `ImageRequest::files` 里）。
    pub path: String,
    /// 左上角的格子。
    pub at: String,
    #[serde(default)]
    pub width: Option<u32>,
    #[serde(default)]
    pub height: Option<u32>,
    #[serde(default)]
    pub size: Option<Span>,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub alt: Option<String>,
}

/// 把一张已有的图换成新文件。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ReplaceImage {
    #[serde(default)]
    pub sheet: String,
    /// 列出时的编号，从 1 数。
    pub image: u32,
    pub path: String,
    /// `box`（默认）或 `ratio`。
    #[serde(default)]
    pub fit: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct DeleteImage {
    #[serde(default)]
    pub sheet: String,
    pub image: u32,
}

/// 一批图片改动。编号都按改之前列出的（`excel_outline` 里的）。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct ImageRequest {
    pub add: Vec<AddImage>,
    pub replace: Vec<ReplaceImage>,
    pub delete: Vec<DeleteImage>,
    pub check_only: bool,
    /// `add`、`replace` 里每个 `path` 的字节，或读不了的原因（一句话；空的照「文件读不了。」）。调用方读好放进来，
    /// 写出和核对都只用这里的字节。
    #[serde(skip)]
    pub files: HashMap<String, std::result::Result<Vec<u8>, String>>,
}

impl ImageRequest {
    /// 一项改动都没给。
    pub fn is_empty(&self) -> bool {
        self.add.is_empty() && self.replace.is_empty() && self.delete.is_empty()
    }

    /// 要读的文件路径（去重，照先后）。
    pub fn paths(&self) -> Vec<String> {
        let mut out: Vec<String> = vec![];
        for p in self
            .add
            .iter()
            .map(|a| &a.path)
            .chain(self.replace.iter().map(|r| &r.path))
        {
            if !out.contains(p) {
                out.push(p.clone());
            }
        }
        out
    }
}

/// 列出时的一张图片。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct ImageInfo {
    pub sheet: String,
    /// 这张表上的编号，从 1 数（照 drawing 里的先后，组合里的也数）。
    pub image: u32,
    pub name: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub alt: Option<String>,
    /// `png`、`jpeg`、`gif`、`svg`、`linked`，认不出的 `other`（认得出、不收的写它的叫法，如 `tiff`）。
    pub format: String,
    /// 原始像素（文件头里的）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height: Option<u32>,
    /// 显示的大小（像素，96 DPI）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shown_width: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub shown_height: Option<u32>,
    /// 盖住的格子（`A15:C17`），只有左上角的写那一格（`H35`）；图表页上的、绝对位置的不给。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub grouped: bool,
    /// 只链接到外部文件（不在文件里）：只能删。
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub linked: bool,
    /// 只有左上角（`oneCellAnchor`）：文字写「从 … 起，显示 …」。
    #[serde(skip)]
    pub corner: bool,
}

/// 格式在文字里的写法。
fn format_label(f: &str) -> String {
    match f {
        "png" | "jpeg" | "gif" | "svg" | "tiff" | "bmp" | "pdf" | "emf" | "wmf" => f.to_uppercase(),
        "webp" => "WebP".into(),
        "heic" => "HEIC".into(),
        "linked" => String::new(),
        _ => "格式认不出".into(),
    }
}

impl ImageInfo {
    /// 概况里的一行：「图片 2.「logo」PNG 120×40，在 A15:C17」。
    pub fn line(&self) -> String {
        let mut line = format!("图片 {}.", self.image);
        if !self.name.is_empty() {
            line.push_str(&format!("「{}」", self.name));
        }
        line.push_str(&format_label(&self.format));
        if let (Some(w), Some(h)) = (self.width, self.height) {
            line.push_str(&format!(" {w}×{h}"));
        }
        let shown = match (self.shown_width, self.shown_height) {
            (Some(w), Some(h)) => Some(format!("显示 {w}×{h}")),
            _ => None,
        };
        match (&self.at, self.corner) {
            (Some(at), true) => {
                line.push_str(&format!("，从 {at} 起"));
                if let Some(s) = shown {
                    line.push_str(&format!("，{s}"));
                }
            }
            (Some(at), false) => line.push_str(&format!("，在 {at}")),
            (None, _) => {
                if let Some(s) = shown {
                    line.push_str(&format!("，{s}"));
                }
            }
        }
        if let Some(alt) = &self.alt {
            line.push_str(&format!("，替代文字「{alt}」"));
        }
        if self.grouped {
            line.push_str("（在组合里）");
        }
        if self.linked {
            line.push_str("（链接到外部文件，只能删）");
        }
        line
    }
}

fn check_size(bytes: &[u8], open: &Open<'_>) -> Result<()> {
    if let Some(cancel) = open.cancel {
        cancel.check()?;
    }
    if bytes.len() as u64 > open.limits.max_file {
        return Err(Error::TooLarge {
            limit_mb: open.limits.max_file / (1024 * 1024),
        });
    }
    Ok(())
}

/// 列出图片。`sheet` 不空时只列这张表（或图表页）。CSV 没有图片。
pub fn list(bytes: &[u8], open: &Open<'_>, sheet: &str) -> Result<Vec<ImageInfo>> {
    check_size(bytes, open)?;
    match sniff(bytes, open.name)? {
        Format::Csv => {
            if !sheet.trim().is_empty() {
                let book = crate::Book::open(bytes, open)?;
                book.sheet(sheet.trim())?;
            }
            Ok(vec![])
        }
        Format::Xlsx | Format::Xlsm => {
            let pkg = crate::pkg::Package::open(bytes, open.limits.max_part)?.cached();
            let all = model::read_all(&pkg, open.cancel)?;
            let want = sheet.trim();
            let only = if want.is_empty() {
                None
            } else {
                let names = all.iter().map(|s| s.sheet.name.as_str());
                Some(
                    crate::book::pick_sheet(names, want).ok_or_else(|| Error::NoSheet {
                        name: want.to_string(),
                        have: all.iter().map(|s| s.sheet.name.clone()).collect(),
                    })?,
                )
            };
            infos(&pkg, &all, only, open.cancel)
        }
        _ => Err(Error::ReadOnlyFormat),
    }
}

fn infos(
    pkg: &crate::pkg::Package<'_>,
    all: &[model::OnSheet],
    only: Option<usize>,
    cancel: Option<&Cancel>,
) -> Result<Vec<ImageInfo>> {
    let mut out = vec![];
    for (i, s) in all.iter().enumerate() {
        if only.is_some_and(|o| o != i) {
            continue;
        }
        for n in 0..s.pics.len() {
            if let Some(c) = cancel {
                c.check()?;
            }
            out.push(model::info(pkg, s, n)?);
        }
    }
    Ok(out)
}

/// 概况用：一份已经认出是 .xlsx、.xlsm 的包里的全部图片。
pub(crate) fn in_package(
    bytes: &[u8],
    max_part: u64,
    cancel: Option<&Cancel>,
) -> Result<Vec<ImageInfo>> {
    let pkg = crate::pkg::Package::open(bytes, max_part)?.cached();
    let all = model::read_all(&pkg, cancel)?;
    infos(&pkg, &all, None, cancel)
}

/// 插入、替换、删除图片：一批一起过，预览也生成、也核对。
pub fn image(bytes: &[u8], open: &Open<'_>, request: &ImageRequest) -> Result<EditResult> {
    check_size(bytes, open)?;
    if request.is_empty() {
        return Err(Error::InvalidEdit("没有指定图片改动"));
    }
    crate::edit::guarded(
        bytes,
        open,
        request.check_only,
        || {
            Ok(EditResult {
                rejected: vec![
                    "CSV、TSV 是纯文字，存不了图片：先用 excel_create 把内容建成 .xlsx，再对新文件插图"
                        .into(),
                ],
                ..EditResult::default()
            })
        },
        || apply::run(bytes, open, request),
        |before, out| verify::images(before, out, request, open),
    )
}
