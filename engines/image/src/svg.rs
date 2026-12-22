//! SVG 的解析检查、矢量检查和 PNG 栅格化（设计 §7）。
use std::fmt;
use std::sync::Mutex;

use resvg::{tiny_skia, usvg};
use usvg::roxmltree::{self, Document};

use crate::{Cancel, Error, limits::*};

#[cfg(feature = "codecs")]
mod clean;
mod fonts;
mod inspect;

#[cfg(feature = "codecs")]
pub(crate) use clean::{embedded_images, metadata_marks, vector};

/// 每一类要报告的地方最多列几处（另记一共几处）。
pub const LIST_CAP: usize = 200;

/// 已通过解析关的 UTF-8 XML（SVGZ 已解压）。
#[derive(Debug)]
pub struct Checked {
    xml: String,
    blocked: Found,
    unsupported: Found,
    vector_only: Found,
    /// 画的时候忽略、重写矢量时能安全丢掉的：外部 DTD、链接。
    dropped: Found,
}

/// 一类要报告的地方：最多留 `LIST_CAP` 处，`total` 是一共几处。
#[derive(Debug, Clone, Default)]
pub(crate) struct Found {
    items: Vec<Blocked>,
    total: usize,
}

impl Found {
    fn push(&mut self, b: Blocked) {
        self.total += 1;
        if self.items.len() < LIST_CAP {
            self.items.push(b);
        }
    }

    fn append(&mut self, other: &mut Found) {
        self.total += other.total;
        self.items.append(&mut other.items);
        self.items.truncate(LIST_CAP);
    }
}

impl Checked {
    pub fn as_str(&self) -> &str {
        &self.xml
    }

    /// 重写成矢量时丢掉的外链有几处。
    #[cfg(feature = "codecs")]
    pub(crate) fn dropped_links(&self) -> usize {
        self.dropped.total - self.dropped.items.iter().filter(|b| b.element == 0).count()
    }
}

/// 矢量关拦下的一处内容，元素编号从 1 起。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Blocked {
    pub element: usize,
    pub reason: String,
}

impl fmt::Display for Blocked {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if self.element == 0 {
            write!(f, "文件头：{}", self.reason)
        } else {
            write!(f, "第 {} 个元素：{}", self.element, self.reason)
        }
    }
}

/// 输出的尺寸参数三选一，默认透明背景、96 DPI。
#[derive(Debug, Clone, Default)]
pub struct RenderOptions {
    pub width: Option<u32>,
    pub height: Option<u32>,
    pub dpi: Option<f64>,
    pub background: Option<String>,
}

/// 栅格化的 PNG 以及转换报告。
#[derive(Debug)]
pub struct Rendered {
    pub png: Vec<u8>,
    pub width: u32,
    pub height: u32,
    /// SVG 自己的宽高（96 DPI 的像素，可以有小数）。
    pub natural: (f64, f64),
    pub fonts: Vec<String>,
    pub missing_fonts: Vec<String>,
    /// 画的时候忽略的（外链、脚本、事件属性、外部 DTD……），最多 `LIST_CAP` 处，元素编号 0 是文件头。
    pub blocked: Vec<Blocked>,
    /// 一共忽略了几处。
    pub blocked_total: usize,
    pub unsupported_features: Vec<String>,
    /// 一共几处不支持的特性。
    pub unsupported_total: usize,
}

fn parse_xml(xml: &str) -> Result<Document<'_>, Error> {
    Document::parse_with_options(
        xml,
        roxmltree::ParsingOptions {
            allow_dtd: true,
            nodes_limit: 3 * SVG_MAX_ELEMENTS as u32 + 1,
            entity_resolver: Some(&|_, _| Err("外部实体".into())),
        },
    )
    .map_err(|e| match e {
        roxmltree::Error::NodesLimitReached => Error::TooLarge("XML 节点过多".into()),
        roxmltree::Error::EntityResolver(..) => Error::UnsafeSvg("DTD 外部实体".into()),
        roxmltree::Error::EntityReferenceLoop(..) => Error::UnsafeSvg("实体展开超过上限".into()),
        _ => Error::UnsafeSvg("XML 格式错误".into()),
    })
}

/// SVGZ 边解边数：解开的字节超过 10 MB 就停，不信 gzip 尾部自报的大小。
fn gunzip(bytes: &[u8]) -> Result<Vec<u8>, Error> {
    use std::io::Read;
    let mut out = Vec::new();
    flate2::read::GzDecoder::new(bytes)
        .take(SVG_MAX_BYTES as u64 + 1)
        .read_to_end(&mut out)
        .map_err(|_| Error::UnsafeSvg("SVGZ 解压失败".into()))?;
    if out.len() > SVG_MAX_BYTES {
        return Err(Error::TooLarge("SVGZ 解压后超过 10 MB".into()));
    }
    Ok(out)
}

/// 检查大小、XML、实体展开、嵌套和元素数；不会读取外部资源。
pub fn check(bytes: &[u8]) -> Result<Checked, Error> {
    if bytes.len() > SVG_MAX_BYTES {
        return Err(Error::TooLarge("SVG 文件超过 10 MB".into()));
    }
    let decoded;
    let bytes = if bytes.starts_with(&[0x1f, 0x8b]) {
        decoded = gunzip(bytes)?;
        decoded.as_slice()
    } else {
        bytes
    };
    let xml = std::str::from_utf8(bytes).map_err(|_| Error::NotImage)?;
    let xml = xml.trim_start_matches('\u{feff}');
    if !xml.trim_start().starts_with('<') {
        return Err(Error::NotImage);
    }
    let head = inspect::check_dtd(xml)?;
    let doc = parse_xml(xml)?;
    let root = doc.root_element().tag_name();
    if root.name() != "svg"
        || !matches!(root.namespace(), None | Some("http://www.w3.org/2000/svg"))
    {
        return Err(Error::NotImage);
    }
    let mut inspection = inspect::inspect(&doc)?;
    let mut blocked = Found::default();
    let mut dropped = Found::default();
    for (reason, safe) in head {
        let list = if safe { &mut dropped } else { &mut blocked };
        list.push(Blocked { element: 0, reason });
    }
    blocked.append(&mut inspection.blocked);
    dropped.append(&mut inspection.links);
    Ok(Checked {
        xml: xml.to_string(),
        blocked,
        unsupported: inspection.unsupported,
        vector_only: inspection.vector_only,
        dropped,
    })
}

/// Office 留矢量前查白名单；交回不合的地方（每类最多 `LIST_CAP` 处）和一共几处。空表示能留矢量。
pub fn vector_check(checked: &Checked) -> (Vec<Blocked>, usize) {
    let lists = [&checked.blocked, &checked.unsupported, &checked.vector_only];
    let mut blocked: Vec<Blocked> = lists.iter().flat_map(|l| l.items.iter().cloned()).collect();
    blocked.sort_by_key(|b| b.element);
    (blocked, lists.iter().map(|l| l.total).sum())
}

fn background(value: &str) -> Result<tiny_skia::Color, Error> {
    let bad = || Error::BadArgs("背景色须为 #RGB、#RRGGBB 或 #RRGGBBAA".into());
    let hex = value.strip_prefix('#').ok_or_else(bad)?;
    if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(bad());
    }
    let mut rgba = [0, 0, 0, 255];
    match hex.len() {
        3 => {
            for (i, c) in rgba[..3].iter_mut().enumerate() {
                *c = u8::from_str_radix(&hex[i..i + 1], 16).map_err(|_| bad())? * 17;
            }
        }
        6 | 8 => {
            for (i, c) in rgba.iter_mut().take(hex.len() / 2).enumerate() {
                *c = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).map_err(|_| bad())?;
            }
        }
        _ => return Err(bad()),
    }
    Ok(tiny_skia::Color::from_rgba8(
        rgba[0], rgba[1], rgba[2], rgba[3],
    ))
}

/// 先过解析关，再用固定的资源解析器渲染为 PNG。
pub fn render(bytes: &[u8], options: &RenderOptions, cancel: &Cancel) -> Result<Rendered, Error> {
    cancel.check()?;
    checked_background(options)?;
    render_checked(&check(bytes)?, options, cancel)
}

/// 查尺寸参数，交回背景色。
fn checked_background(options: &RenderOptions) -> Result<Option<tiny_skia::Color>, Error> {
    if [
        options.width.is_some(),
        options.height.is_some(),
        options.dpi.is_some(),
    ]
    .into_iter()
    .filter(|given| *given)
    .count()
        > 1
    {
        return Err(Error::BadArgs("width、height、dpi 最多给一个".into()));
    }
    if options.width == Some(0)
        || options.height == Some(0)
        || options
            .dpi
            .is_some_and(|dpi| !dpi.is_finite() || !(1.0..=2400.0).contains(&dpi))
    {
        return Err(Error::BadArgs("尺寸或 DPI 不合法".into()));
    }
    options.background.as_deref().map(background).transpose()
}

/// 同 [`render`]，解析关已经过了。
pub(crate) fn render_checked(
    checked: &Checked,
    options: &RenderOptions,
    cancel: &Cancel,
) -> Result<Rendered, Error> {
    let bg = checked_background(options)?;
    draw(
        checked,
        bg,
        |w, h| {
            if let Some(width) = options.width {
                f64::from(width) / w
            } else if let Some(height) = options.height {
                f64::from(height) / h
            } else {
                options.dpi.unwrap_or(96.0) / 96.0
            }
        },
        cancel,
    )
}

/// 画过了解析关的 SVG；`scale` 按它自己的宽高（96 DPI 的像素）定放大几倍。
pub(crate) fn draw(
    checked: &Checked,
    bg: Option<tiny_skia::Color>,
    scale: impl FnOnce(f64, f64) -> f64,
    cancel: &Cancel,
) -> Result<Rendered, Error> {
    cancel.check()?;
    let doc = parse_xml(checked.as_str())?;
    cancel.check()?;
    let fonts = fonts::Fonts::new();
    cancel.check()?;
    // (出的错, 内嵌数据字节合计, 内嵌图像素合计)：一张图被 use 引用多次时每次都算
    let problem = Mutex::new((None, 0usize, 0u64));
    let resolver = usvg::Resolvers {
        font: &fonts,
        image_href: usvg::ImageHrefResolver {
            resolve_string: Box::new(|_, _, _| None),
            resolve_data: Box::new(|mime, data, _, _| {
                let kind = inspect::raster_kind(mime, &data)?;
                let (width, height) = inspect::raster_size(kind, &data)?;
                let mut state = problem.lock().unwrap();
                state.1 += data.len();
                if state.1 > SVG_MAX_EMBEDDED_BYTES {
                    state.0 = Some(Error::TooLarge("SVG 内嵌数据合计超过 20 MB".into()));
                    return None;
                }
                state.2 += u64::from(width) * u64::from(height);
                if !inspect::size_allowed(width, height) || state.2 > SVG_MAX_EMBEDDED_PIXELS {
                    state.0 = Some(Error::TooLarge("内嵌图片像素超过上限".into()));
                    return None;
                }
                Some(match kind {
                    inspect::Raster::Png => usvg::ImageKind::PNG(data),
                    inspect::Raster::Jpeg => usvg::ImageKind::JPEG(data),
                    inspect::Raster::Gif => usvg::ImageKind::GIF(data),
                })
            }),
        },
    };
    let opt = usvg::Options {
        max_depth: SVG_MAX_DEPTH,
        font_family: fonts.sans().to_string(),
        languages: vec!["zh-CN".into(), "en".into()],
        ..Default::default()
    };
    let tree = usvg::Tree::from_xmltree(&doc, &opt, &resolver).map_err(|error| match error {
        usvg::Error::ParsingFailed(roxmltree::Error::NodesLimitReached) => {
            Error::TooLarge("SVG 节点过多".into())
        }
        usvg::Error::ElementsLimitReached => Error::TooLarge("SVG 绘图树元素过多".into()),
        _ => Error::UnsafeSvg("SVG 无法转换为绘图树".into()),
    })?;
    drop(resolver);
    if let Some(error) = problem.into_inner().unwrap().0 {
        return Err(error);
    }
    cancel.check()?;
    let w = f64::from(tree.size().width());
    let h = f64::from(tree.size().height());
    let scale = scale(w, h);
    let width = (w * scale).round().max(1.0) as u32;
    let height = (h * scale).round().max(1.0) as u32;
    if !inspect::size_allowed(width, height) {
        return Err(Error::TooLarge(format!(
            "出图 {width}×{height}，超过 4000 万像素或单边 65535"
        )));
    }
    let mut pixmap = tiny_skia::Pixmap::new(width, height)
        .ok_or_else(|| Error::TooLarge("无法分配出图像素".into()))?;
    if let Some(bg) = bg {
        pixmap.fill(bg);
    }
    cancel.check()?;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale as f32, scale as f32),
        &mut pixmap.as_mut(),
    );
    cancel.check()?;
    let png = pixmap
        .encode_png()
        .map_err(|_| Error::DecodeFailed("PNG 编码失败".into()))?;
    cancel.check()?;
    let (used, missing) = fonts.report(&tree);
    let mut blocked = checked.blocked.clone();
    blocked.append(&mut checked.dropped.clone());
    blocked.items.sort_by_key(|b| b.element);
    Ok(Rendered {
        png,
        width,
        height,
        natural: (w, h),
        fonts: used,
        missing_fonts: missing,
        blocked: blocked.items,
        blocked_total: blocked.total,
        unsupported_features: checked
            .unsupported
            .items
            .iter()
            .map(ToString::to_string)
            .collect(),
        unsupported_total: checked.unsupported.total,
    })
}
