//! 页图（`word_pages`，`docs/decisions.md`「借本机 Word 和 Pages」，设计稿 §12.6）：借本机 Word 在 core 的槽位里打开一份副本、
//! 导出 PDF（只读，不存 .docx），交给 engine-pdf 画成页图（只在 Mac 上）。没装 Word 时用系统的快速查看拿第一页缩略图。
//!
//! - 收 .docx（也收 .docm、.dotx、.dotm）、.doc、.rtf、.odt：Word 都能开。交给 Word 的副本见 [`prepared`]。
//! - 导出这一步是 [`Export`]：本机的是 [`Local`]（`word.rs`），测试换成假的（`fake.rs`，feature `samples`）。
//! - **缓存**：同一份字节（SHA-256 前 16 位）导出的 PDF 放 `Export::cache_dir`（默认系统临时目录）里的
//!   `engine-word-pages-<前 16 位>.pdf`，命中就不借 Word；用到时把修改时间改成现在（`clean.sh --round` 清一天没动的 `engine-*`）。
//! - 一次最多交 [`MAX_PAGES`] 张，没交完的给 `next`。

use std::path::PathBuf;

use engine_core::Cancel;
use serde::Serialize;

use crate::package::Package;
use crate::{Error, Format, Result};

#[cfg(feature = "samples")]
mod fake;
mod word;

#[cfg(feature = "samples")]
pub use fake::{Fake, fake_pdf};
pub use word::Local;

/// 一次最多交几张页图。
pub const MAX_PAGES: usize = 5;

/// `word_pages` 的问法。
#[derive(Debug, Clone)]
pub struct PagesAsk {
    /// 「1」「2-4」「3-」「1,3」；`None` 是第 1 页。
    pub pages: Option<String>,
    /// 页图最长边几像素。
    pub max_side: u32,
    pub png: bool,
}

impl Default for PagesAsk {
    fn default() -> Self {
        Self {
            pages: None,
            max_side: 1568,
            png: false,
        }
    }
}

/// 页图从哪来。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Via {
    /// 借 Word 导出的 PDF 画的
    Word,
    /// 没装 Word：系统快速查看的第一页缩略图
    Quicklook,
}

/// 一张页图。
#[derive(Debug, Clone, Serialize)]
pub struct PageImage {
    pub page: u32,
    pub format: &'static str,
    pub width: u32,
    pub height: u32,
    /// 附件名：「文件名-页码.jpg」。
    pub attachment: String,
    #[serde(skip)]
    pub bytes: Vec<u8>,
}

/// 接着看要换上的参数。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Next {
    pub pages: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct Printed {
    /// 一共几页；快速查看不知道（`None`，JSON 里没有这一项）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub pages_total: Option<u32>,
    /// 这次交了哪几页。
    pub pages: Vec<u32>,
    pub via: Via,
    /// 用的是缓存里上次导出的 PDF（这次没借 Word）。
    pub cached: bool,
    pub images: Vec<PageImage>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub next: Option<Next>,
}

/// 导出这一步：借 Word 出 PDF、没装 Word 时出缩略图。测试换成假的。
pub trait Export {
    /// 借得到 Word（装了）。
    fn word(&self) -> bool;
    /// 把副本（扩展名 `ext`，字节已照 [`prepared`] 处理过）导出成 PDF。
    fn pdf(&self, ext: &str, copy: &[u8], cancel: &Cancel) -> Result<Vec<u8>>;
    /// 第一页的缩略图（PNG，最长边不超过 `max_side`）；系统给不出报 `AppMissing`。
    fn thumbnail(&self, ext: &str, bytes: &[u8], max_side: u32, cancel: &Cancel)
    -> Result<Vec<u8>>;
    /// 导出的 PDF 缓存在哪；`None` 不缓存。
    fn cache_dir(&self) -> Option<PathBuf> {
        Some(std::env::temp_dir())
    }
}

/// 工具用的导出（默认本机；测试可以换一次，`use_for_tools`）。
static TOOL_EXPORT: std::sync::OnceLock<Box<dyn Export + Send + Sync>> = std::sync::OnceLock::new();

pub(crate) fn tool_export() -> &'static dyn Export {
    match TOOL_EXPORT.get() {
        Some(e) => e.as_ref(),
        None => &Local,
    }
}

/// 只给测试：这个进程里 `word_pages` 工具改用 `export`（清单的例子不装 Word 也能跑）。只能换一次，换成了交回 `true`。
#[cfg(feature = "samples")]
pub fn use_for_tools(export: Box<dyn Export + Send + Sync>) -> bool {
    TOOL_EXPORT.set(export).is_ok()
}

const DOC_MAIN: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml";
const DOT_MAIN: &str =
    "application/vnd.openxmlformats-officedocument.wordprocessingml.template.main+xml";
const DOCM_MAIN: &str = "application/vnd.ms-word.document.macroEnabled.main+xml";
const DOTM_MAIN: &str = "application/vnd.ms-word.template.macroEnabledTemplate.main+xml";

/// 交给 Word 的副本去掉域上的 `w:dirty`（打开时更新这个域）：和 `updateFields` 一样会弹框问，卡住导出和更新。
/// 交回改没改。
pub(crate) fn without_dirty(pkg: &mut Package) -> Result<bool> {
    let parts: Vec<String> = pkg
        .names()
        .into_iter()
        .filter(|n| n.starts_with("word/") && n.ends_with(".xml"))
        .map(str::to_owned)
        .collect();
    let mut changed = false;
    for name in parts {
        // 先按字节找：没有的部件不解码、不动
        if !pkg
            .get(&name)
            .is_some_and(|b| b.windows(6).any(|w| w == b":dirty"))
        {
            continue;
        }
        let xml = pkg.get_str(&name)?;
        let tree = roxmltree::Document::parse(&xml)
            .map_err(|_| Error::damaged("XML 部件无法解析").in_part(&name))?;
        let mut edits = Vec::new();
        let is_word = |ns| {
            matches!(
                ns,
                Some(crate::NS_W | "http://purl.oclc.org/ooxml/wordprocessingml/main")
            )
        };
        for node in tree.descendants().filter(|n| n.is_element()) {
            let tag = node.tag_name();
            if !is_word(tag.namespace()) || !matches!(tag.name(), "fldChar" | "fldSimple") {
                continue;
            }
            for attr in node
                .attributes()
                .filter(|a| a.name() == "dirty" && is_word(a.namespace()))
            {
                let range = attr.range();
                let start = xml[..range.start].trim_end().len();
                edits.push(start..range.end);
            }
        }
        if !edits.is_empty() {
            let mut quiet = xml;
            for range in edits.into_iter().rev() {
                quiet.replace_range(range, "");
            }
            pkg.set(&name, quiet.into_bytes());
            changed = true;
        }
    }
    Ok(changed)
}

/// 交给 Word 的副本不去取外面的东西（`engine_core::office::without_remote`）。交回改没改。
pub(crate) fn without_remote(pkg: &mut Package) -> Result<bool> {
    let rels: Vec<String> = pkg
        .names()
        .into_iter()
        .filter(|n| n.to_ascii_lowercase().ends_with(".rels"))
        .map(str::to_owned)
        .collect();
    let mut changed = false;
    for name in rels {
        let bytes = pkg.get(&name).ok_or_else(|| Error::Missing(name.clone()))?;
        if let Some(xml) = engine_core::office::without_remote_bytes(bytes)
            .map_err(|_| Error::damaged("关系部件编码无效").in_part(&name))?
        {
            pkg.set(&name, xml);
            changed = true;
        }
    }
    Ok(changed)
}

/// 交给 Word 的扩展名和字节。.doc、.rtf、.odt 原样交；.docx 这一类：去掉「打开时更新域」（`w:updateFields` 和域上的
/// `w:dirty`，打开时会问、挡住导出），模板的主部件类型改成普通文档的（模板交给 Word 会新建一份文档，名字对不上）；
/// 带宏的存成 .docm（宏照槽位的规矩强制禁用）；外链图片、远程模板这类改指不存在的文件（不然 Word 打开就去取）。
/// 别的部件原样。加了密码的报 `locked`，认不出的报 `not_docx`。
pub fn prepared(bytes: &[u8]) -> Result<(&'static str, Vec<u8>)> {
    match crate::sniff(bytes) {
        Format::Docx => {}
        Format::Doc => return Ok(("doc", bytes.to_vec())),
        Format::Rtf => return Ok(("rtf", bytes.to_vec())),
        Format::Odt => return Ok(("odt", bytes.to_vec())),
        Format::Encrypted => return Err(Error::Locked),
        found => return Err(Error::NotDocx { found }),
    }
    let mut pkg = Package::read(bytes)?;
    let types = pkg.get_str("[Content_Types].xml")?;
    let (ext, types) = if types.contains(DOTM_MAIN) {
        ("docm", types.replace(DOTM_MAIN, DOCM_MAIN))
    } else if types.contains(DOCM_MAIN) {
        ("docm", types)
    } else if types.contains(DOT_MAIN) {
        ("docx", types.replace(DOT_MAIN, DOC_MAIN))
    } else {
        ("docx", types)
    };
    pkg.set("[Content_Types].xml", types.into_bytes());
    let settings: Vec<String> = pkg
        .names()
        .into_iter()
        .filter(|n| n.starts_with("word/") && n.ends_with("/settings.xml"))
        .map(str::to_owned)
        .collect();
    let update =
        regex::Regex::new(r"<(?:\w+:)?updateFields\b[^>]*?(?:/>|>\s*</(?:\w+:)?updateFields\s*>)")
            .map_err(|e| Error::Internal(e.to_string()))?;
    for name in settings {
        let xml = pkg.get_str(&name)?;
        if update.is_match(&xml) {
            pkg.set(
                &name,
                update.replace_all(&xml, "").into_owned().into_bytes(),
            );
        }
    }
    without_dirty(&mut pkg)?;
    without_remote(&mut pkg)?;
    if pkg.changed_parts().is_empty() {
        return Ok((ext, bytes.to_vec()));
    }
    Ok((ext, pkg.write()?))
}

/// 出页图。`stem` 是附件名的开头（文件名去掉扩展名）。
pub fn pages(
    bytes: &[u8],
    stem: &str,
    ask: &PagesAsk,
    export: &dyn Export,
    cancel: &Cancel,
) -> Result<Printed> {
    if !cfg!(target_os = "macos") {
        return Err(Error::Unsupported(
            "页图只有 Mac 上能出（借本机的 Word）".into(),
        ));
    }
    let spec = ask
        .pages
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("1");
    // 写法先看一遍（不知道一共几页也能看出写错了），免得白借一次 Word
    parse(spec, None)?;
    let (ext, copy) = prepared(bytes)?;
    cancel.check()?;
    let max_side = ask.max_side.clamp(16, 4096);
    let cached = cached_pdf(bytes, export);
    let (pdf, was_cached) = match cached {
        Some(pdf) => (pdf, true),
        None if export.word() => {
            let pdf = export.pdf(ext, &copy, cancel)?;
            keep_pdf(bytes, &pdf, export);
            (pdf, false)
        }
        None => return quicklook(ext, &copy, spec, stem, ask, max_side, export, cancel),
    };
    cancel.check()?;
    draw(&pdf, spec, stem, ask, max_side, was_cached, cancel)
}

/// 没装 Word：快速查看的第一页缩略图。要第 2 页以后的报 `app_missing`。
#[allow(clippy::too_many_arguments)]
fn quicklook(
    ext: &str,
    copy: &[u8],
    spec: &str,
    stem: &str,
    ask: &PagesAsk,
    max_side: u32,
    export: &dyn Export,
    cancel: &Cancel,
) -> Result<Printed> {
    if parse(spec, None)? != [1] {
        return Err(Error::AppMissing(
            "Microsoft Word（快速查看只有第一页，要看第 2 页以后得装 Word）",
        ));
    }
    let png = export.thumbnail(ext, copy, max_side, cancel)?;
    cancel.check()?;
    let (bytes, width, height) = image::convert(&png, ask.png, max_side)?;
    Ok(Printed {
        pages_total: None,
        pages: vec![1],
        via: Via::Quicklook,
        cached: false,
        images: vec![PageImage {
            page: 1,
            format: if ask.png { "png" } else { "jpeg" },
            width,
            height,
            attachment: format!(
                "{}-1.{}",
                file_safe(stem),
                if ask.png { "png" } else { "jpg" }
            ),
            bytes,
        }],
        next: None,
    })
}

/// 缓存文件：`engine-word-pages-<SHA-256 前 16 位>.pdf`。
pub fn cache_name(bytes: &[u8]) -> String {
    use sha2::{Digest, Sha256};
    let hash = Sha256::digest(bytes);
    let hex: String = hash.iter().take(8).map(|b| format!("{b:02x}")).collect();
    format!("engine-word-pages-{hex}.pdf")
}

fn cached_pdf(bytes: &[u8], export: &dyn Export) -> Option<Vec<u8>> {
    let path = export.cache_dir()?.join(cache_name(bytes));
    let pdf = std::fs::read(&path).ok()?;
    if !pdf_ok(&pdf) {
        let _ = std::fs::remove_file(&path);
        return None;
    }
    // 用到了：改成现在，一天内用过的不被清掉
    if let Ok(f) = std::fs::File::options().append(true).open(&path) {
        let _ = f.set_modified(std::time::SystemTime::now());
    }
    Some(pdf)
}

fn keep_pdf(bytes: &[u8], pdf: &[u8], export: &dyn Export) {
    let Some(dir) = export.cache_dir() else {
        return;
    };
    let path = dir.join(cache_name(bytes));
    // 先写临时名再改名：别的进程不会读到写了一半的
    let tmp = dir.join(format!("{}.{}.tmp", cache_name(bytes), std::process::id()));
    if std::fs::write(&tmp, pdf).is_ok() && std::fs::rename(&tmp, &path).is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
}

#[cfg(target_os = "macos")]
fn pdf_ok(pdf: &[u8]) -> bool {
    engine_pdf::Document::from_bytes(pdf).is_ok_and(|d| d.page_count() > 0)
}

#[cfg(not(target_os = "macos"))]
fn pdf_ok(_: &[u8]) -> bool {
    false
}

#[cfg(target_os = "macos")]
fn draw(
    pdf: &[u8],
    spec: &str,
    stem: &str,
    ask: &PagesAsk,
    max_side: u32,
    cached: bool,
    cancel: &Cancel,
) -> Result<Printed> {
    use engine_pdf::{Document, ImageFormat};
    let bad = || failed("Word 导出的 PDF 画不出页图");
    let doc = Document::from_bytes(pdf).map_err(|_| bad())?;
    let total = doc.page_count();
    let want = parse(spec, Some(total))?;
    let (format, ext) = if ask.png {
        (ImageFormat::Png, "png")
    } else {
        (ImageFormat::Jpeg, "jpg")
    };
    let mut images = vec![];
    for &page in want.iter().take(MAX_PAGES) {
        cancel.check()?;
        let image = doc.render(page, format, max_side).map_err(|_| bad())?;
        images.push(PageImage {
            page,
            format: if ask.png { "png" } else { "jpeg" },
            width: image.width,
            height: image.height,
            attachment: format!("{}-{page}.{ext}", file_safe(stem)),
            bytes: image.bytes,
        });
    }
    let next = (want.len() > MAX_PAGES).then(|| Next {
        pages: spec_of(&want[MAX_PAGES..]),
    });
    Ok(Printed {
        pages_total: Some(total),
        pages: want.into_iter().take(MAX_PAGES).collect(),
        via: Via::Word,
        cached,
        images,
        next,
    })
}

#[cfg(not(target_os = "macos"))]
fn draw(_: &[u8], _: &str, _: &str, _: &PagesAsk, _: u32, _: bool, _: &Cancel) -> Result<Printed> {
    Err(Error::Unsupported(
        "页图只有 Mac 上能出（借本机的 Word）".into(),
    ))
}

/// 「1」「2-4」「3-」「1,3」→ 排好去重的页码。`total` 是一共几页（不知道时只看写法，「3-」只记起始页）；
/// 起始页超出报 `bad_range`（写一共几页），结束页超出按最后一页算。
pub fn parse(spec: &str, total: Option<u32>) -> Result<Vec<u32>> {
    let of = match total {
        Some(n) => format!("这份文档一共 {n} 页；"),
        None => String::new(),
    };
    let bad = |why: &str| Error::BadRange(format!("{why}（{of}写 1、2-4、3-、1,3）"));
    let mut out = vec![];
    for part in spec
        .split([',', '，', '、'])
        .map(str::trim)
        .filter(|p| !p.is_empty())
    {
        let part = part.replace(['–', '—', '~'], "-");
        let (a, b) = part.split_once('-').unwrap_or((&part, &part));
        let a: u32 = a.trim().parse().map_err(|_| bad("页码看不懂"))?;
        let b: Option<u32> = match b.trim() {
            "" => None,
            b => Some(b.parse().map_err(|_| bad("页码看不懂"))?),
        };
        if a == 0 || b.is_some_and(|b| b < a) {
            return Err(bad("页码从 1 起，起始页不能大于结束页"));
        }
        match total {
            Some(n) if a > n => return Err(bad(&format!("没有第 {a} 页"))),
            Some(n) => out.extend(a..=b.unwrap_or(n).min(n)),
            // 不知道一共几页：开口的只记起始页和「后面还有」（记成 起始页 + 1），够判断要不要 Word
            None => match b {
                Some(b) => out.extend(a..=b.min(a.saturating_add(MAX_PAGES as u32 * 100))),
                None => out.extend([a, a.saturating_add(1)]),
            },
        }
    }
    if out.is_empty() {
        return Err(bad("页码看不懂"));
    }
    out.sort_unstable();
    out.dedup();
    Ok(out)
}

/// 页码写回「1-3,5」。
pub fn spec_of(pages: &[u32]) -> String {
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
fn file_safe(name: &str) -> String {
    let s: String = name
        .chars()
        .map(|c| {
            if matches!(c, '/' | '\\' | ':') || c.is_control() {
                '_'
            } else {
                c
            }
        })
        .collect();
    if s.trim().is_empty() {
        "page".into()
    } else {
        s
    }
}

/// 借 Word 没成功（`word_failed`）：一句中文。
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn failed(why: &str) -> Error {
    Error::Word(engine_core::office::Error::Script(why.into()))
}

/// 借 Word 出的错 → 本引擎的错误（种类见 `docs/decisions.md`「借本机 Word 和 Pages」）。
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn from_office(e: engine_core::office::Error) -> Error {
    use engine_core::office::Error as O;
    match e {
        O::Unsupported => Error::Unsupported("只有 Mac 上能借本机的 Word".into()),
        O::NotInstalled(_) => Error::AppMissing("Microsoft Word"),
        O::Cancelled => Error::Cancelled,
        // core 已把 -1743 写成「没有控制 Word 的权限：到「系统设置 → 隐私与安全性 → 自动化」里打开」
        O::Script(m) if m.contains("自动化") => Error::AutomationDenied("Microsoft Word"),
        e => Error::Word(e),
    }
}

/// 缩略图转格式、缩到 `max_side`、铺白底（系统的 JavaScript for Automation 调 AppKit，不引图像库）。
mod image {
    use crate::{Error, Result};

    /// 交回（字节, 宽, 高）。
    #[cfg(target_os = "macos")]
    pub(super) fn convert(png: &[u8], to_png: bool, max_side: u32) -> Result<(Vec<u8>, u32, u32)> {
        use engine_core::process::{self, Run};
        const SCRIPT: &str = r#"ObjC.import("AppKit");
function run(argv) {
  var img = $.NSImage.alloc.initWithContentsOfFile(argv[0]);
  if (img.isNil() || img.representations.count < 1) return "none";
  var rep = img.representations.objectAtIndex(0);
  var w = rep.pixelsWide, h = rep.pixelsHigh, max = parseInt(argv[3], 10);
  if (w < 1 || h < 1) return "none";
  var k = Math.min(1, max / Math.max(w, h));
  var W = Math.max(1, Math.round(w * k)), H = Math.max(1, Math.round(h * k));
  var out = $.NSBitmapImageRep.alloc.initWithBitmapDataPlanesPixelsWidePixelsHighBitsPerSampleSamplesPerPixelHasAlphaIsPlanarColorSpaceNameBytesPerRowBitsPerPixel(null, W, H, 8, 4, true, false, $.NSDeviceRGBColorSpace, 0, 0);
  $.NSGraphicsContext.saveGraphicsState;
  $.NSGraphicsContext.setCurrentContext($.NSGraphicsContext.graphicsContextWithBitmapImageRep(out));
  $.NSColor.whiteColor.setFill;
  $.NSRectFill($.NSMakeRect(0, 0, W, H));
  img.drawInRectFromRectOperationFraction($.NSMakeRect(0, 0, W, H), $.NSMakeRect(0, 0, img.size.width, img.size.height), 2, 1.0);
  $.NSGraphicsContext.restoreGraphicsState;
  var png = argv[2] === "png";
  var data = out.representationUsingTypeProperties(png ? $.NSBitmapImageFileTypePNG : $.NSBitmapImageFileTypeJPEG, png ? $({}) : $({ NSImageCompressionFactor: 0.85 }));
  if (data.isNil() || !data.writeToFileAtomically(argv[1], true)) return "none";
  return W + "x" + H;
}"#;
        let dir = crate::legacy::scratch("engine-word-pages-")?;
        let dir = dir.as_ref();
        let (src, dst) = (dir.join("in.png"), dir.join("out.img"));
        std::fs::write(&src, png).map_err(|e| Error::Internal(format!("临时文件：{e}")))?;
        let mut cmd = std::process::Command::new("/usr/bin/osascript");
        cmd.args(["-l", "JavaScript", "-e", SCRIPT])
            .arg(&src)
            .arg(&dst)
            .arg(if to_png { "png" } else { "jpeg" })
            .arg(max_side.to_string());
        let bad = || super::failed("快速查看的缩略图转不成页图");
        let done = process::run(
            &mut cmd,
            &Run {
                limit: Some(std::time::Duration::from_secs(60)),
                ..Run::default()
            },
        )
        .map_err(|_| bad())?;
        let said = String::from_utf8_lossy(&done.stdout).trim().to_owned();
        let (w, h) = said.split_once('x').ok_or_else(bad)?;
        let (w, h) = (w.parse().map_err(|_| bad())?, h.parse().map_err(|_| bad())?);
        let bytes = std::fs::read(&dst).map_err(|_| bad())?;
        Ok((bytes, w, h))
    }

    #[cfg(not(target_os = "macos"))]
    pub(super) fn convert(_: &[u8], _: bool, _: u32) -> Result<(Vec<u8>, u32, u32)> {
        Err(Error::Unsupported(
            "页图只有 Mac 上能出（借本机的 Word）".into(),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn page_specs() {
        assert_eq!(parse("2-", Some(4)).unwrap(), [2, 3, 4]);
        assert_eq!(parse("1,3-3", Some(4)).unwrap(), [1, 3]);
        assert_eq!(parse("2-9", Some(3)).unwrap(), [2, 3]);
        assert_eq!(parse("3，1", Some(4)).unwrap(), [1, 3]);
        assert_eq!(parse("2–3", Some(4)).unwrap(), [2, 3]);
        let e = parse("5", Some(1)).unwrap_err();
        assert_eq!(e.kind(), "bad_range");
        assert!(e.to_string().contains("一共 1 页"), "{e}");
        assert!(e.to_string().contains("没有第 5 页"), "{e}");
        assert!(parse("二", Some(1)).is_err());
        assert!(parse("0", Some(1)).is_err());
        assert!(parse("3-2", Some(9)).is_err());
        assert_eq!(parse("1", None).unwrap(), [1]);
        assert_ne!(parse("1-", None).unwrap(), [1]);
        assert_eq!(spec_of(&[1, 2, 3, 5, 7, 8]), "1-3,5,7-8");
    }

    #[test]
    fn office_errors_map_to_word_kinds() {
        use engine_core::office::{App, Error as O};
        assert_eq!(
            from_office(O::NotInstalled(App::Word)).kind(),
            "app_missing"
        );
        assert_eq!(from_office(O::Stuck(App::Word)).kind(), "word_stuck");
        assert_eq!(from_office(O::Busy(App::Word)).kind(), "word_busy");
        assert_eq!(from_office(O::Unsupported).kind(), "unsupported");
        assert_eq!(from_office(O::Cancelled).kind(), "cancelled");
        assert_eq!(
            from_office(O::Script(
                "没有控制 Word 的权限：到「系统设置 → 隐私与安全性 → 自动化」里打开。".into()
            ))
            .kind(),
            "automation_denied"
        );
        assert_eq!(
            from_office(O::Script("Word 打不开这份副本。".into())).kind(),
            "word_failed"
        );
    }

    #[test]
    fn attachment_names_are_safe() {
        assert_eq!(file_safe("a/b:c"), "a_b_c");
        assert_eq!(file_safe(" "), "page");
    }
}
