//! 给 Word、Excel、PPT 引擎的插图前处理（`docs/design.md` §9）：交进来一张图，交回能直接写进文档的位图，
//! 原图是干净的 SVG 时另带一份矢量。部件、关系、内容类型和摆在哪由各家自己管。
//!
//! 交回的位图保证：是 PNG、JPEG 或 GIF；像素已经是正的、方向标记是 1 或没写，**文档里不许再照 EXIF 转第二次**；
//! 字节和像素都在给的上限以内。

use engine_core::Cancel;

use crate::Error;
use crate::bitmap::ColorSpace;
use crate::limits::{
    MAX_DECODE_PIXELS, MAX_EDGE, MAX_FILE_BYTES, MAX_OUTPUT_PIXELS, OFFICE_BYTES, OFFICE_EDGE,
    OFFICE_SVG_DPI, OFFICE_SVG_MIN_EDGE,
};
use crate::meta::aigc::Mark;
use crate::meta::write::{self, Plan, Policy, Target};
use crate::meta::{self, Extracted, xmp};
use crate::pipeline::{Out, encode_within};
use crate::sniff::{self, Format, Kind, Structure};
use crate::{decode, svg, transform};

/// 重新编码成 JPEG 时的质量：文档要打印，比给模型看的高一点。
const QUALITY: u8 = 90;
/// 没写 DPI、写得离谱时用的。
const DEFAULT_DPI: f64 = 96.0;
const CM_PER_INCH: f64 = 2.54;
const EMU_PER_INCH: f64 = 914_400.0;

/// 上限，由各家给；默认是 §3 的 `office` 档。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OfficeLimits {
    /// 交进来的文件最多多少字节，超了报 `TooLarge`（默认 200 MB；SVG 另有 10 MB 的上限）。
    pub max_input_bytes: u64,
    /// 写进文档的每一份（位图、SVG 各算各的）最多多少字节，默认 20 MB。
    pub max_bytes: usize,
    /// 写进文档的位图最多多少像素，默认 5000 万；要重新编码的另受 4000 万的总上限管。
    pub max_pixels: u64,
    /// 要重新编码的图缩到长边不超过多少像素，默认 2400。原样写进去的不受它管。
    pub max_edge: u32,
}

impl Default for OfficeLimits {
    fn default() -> Self {
        Self {
            max_input_bytes: MAX_FILE_BYTES,
            max_bytes: OFFICE_BYTES,
            max_pixels: MAX_DECODE_PIXELS,
            max_edge: OFFICE_EDGE,
        }
    }
}

/// 处理好、能写进文档的图。
#[derive(Debug, Clone, PartialEq)]
pub struct Prepared {
    /// 位图；`svg` 有值时它是给不认 SVG 的软件看的后备。
    pub raster: Raster,
    /// 原图是 SVG 且过了矢量关时的矢量，照 `svgBlip` 写进文档；没有就只插 `raster`。
    pub svg: Option<SafeSvg>,
    /// 显示用的自然宽高（英寸，已按转正后的算）。SVG 按它自己的宽高（缺了用 `viewBox`）、96 DPI；位图按原图的像素 ÷
    /// 原图写的 DPI，没写、不在 10–2400 之间、
    /// 横竖不一样的（TIFF 除外）按 96。为上限缩过像素的，自然宽高不变。
    pub natural_inches: (f64, f64),
    /// 给模型的短句：转了什么、为什么没留矢量、什么没带过来。原样交回的是空的。
    pub notes: Vec<String>,
}

/// 写进文档的位图。
#[derive(Debug, Clone, PartialEq)]
pub struct Raster {
    /// 只会是 `Png`、`Jpeg`、`Gif`。
    pub format: Format,
    pub bytes: Vec<u8>,
    /// 像素宽高（已转正）。
    pub width: u32,
    pub height: u32,
    /// 横、竖 DPI：像素 ÷ 自然宽高。重新编码的也写进文件的 `pHYs` / JFIF（只能存整数，差不到一）；
    /// EXIF 里的分辨率照原图。
    pub dpi: (f64, f64),
    /// 是不是原文件的字节，一个没动。
    pub unchanged: bool,
}

/// 过了解析关和矢量关、重新写出来的 SVG（UTF-8）。只有 [`prepare`] 造得出。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SafeSvg(String);

impl SafeSvg {
    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn as_bytes(&self) -> &[u8] {
        self.0.as_bytes()
    }

    pub fn into_bytes(self) -> Vec<u8> {
        self.0.into_bytes()
    }
}

impl Raster {
    /// 部件的扩展名：`png`、`jpeg`、`gif`。
    pub fn extension(&self) -> &'static str {
        self.format.name()
    }

    /// 部件的内容类型。
    pub fn mime(&self) -> &'static str {
        self.format.mime()
    }
}

impl Prepared {
    /// 自然宽高，EMU（1 英寸 914400）。
    pub fn natural_emu(&self) -> (f64, f64) {
        let (w, h) = self.natural_inches;
        (w * EMU_PER_INCH, h * EMU_PER_INCH)
    }

    /// 自然宽高，厘米。
    pub fn natural_cm(&self) -> (f64, f64) {
        let (w, h) = self.natural_inches;
        (w * CM_PER_INCH, h * CM_PER_INCH)
    }
}

/// 把一张图处理成能写进 Office 文档的样子。`file_name` 只用来写说明和认没有文件头的 SVG，可以带路径。
///
/// - PNG、JPEG、GIF 方向是 1、在上限以内：原字节交回（动图、色彩空间、元数据都不动）。
/// - 方向不是 1 的、超了上限的，和 HEIC、AVIF、TIFF、WebP、BMP：转正、转 sRGB、缩到 `max_edge`，编成
///   PNG（原图是 PNG 的、有透明的、像截图的）或 JPEG；元数据照 `image_prep` 的 `keep` 搬，AIGC 标识一定带上。
///   多帧的只取第一帧；放不下的动图不缩（会丢动画），报 `TooLarge`。
/// - SVG：画一张 PNG 后备；过了矢量关的另交重新写出的矢量，没过的在 `notes` 里说原因。
///
/// 出错：认不出是图片 `NotImage`；EMF、WMF、WDP、PDF `Unsupported`；坏文件 `DecodeFailed`；SVG 过不了解析关
/// `UnsafeSvg`；超上限 `TooLarge`；标识保证不了完整 `MetadataUnsupported`；已取消 `Cancelled`。
pub fn prepare(
    bytes: &[u8],
    file_name: &str,
    limits: &OfficeLimits,
    cancel: &Cancel,
) -> Result<Prepared, Error> {
    cancel.check()?;
    if bytes.len() as u64 > limits.max_input_bytes {
        return Err(Error::TooLarge(format!(
            "文件 {}，超过 {}",
            mb(bytes.len() as u64),
            mb(limits.max_input_bytes)
        )));
    }
    let name = file_name.rsplit(['/', '\\']).next().unwrap_or("").trim();
    let lower = name.to_ascii_lowercase();
    let name: String = if name.is_empty() {
        "图片".into()
    } else {
        name.chars().take(80).collect()
    };
    match sniff::recognize(bytes) {
        Some(Kind::Image(Format::Svg)) => vector(bytes, &name, limits, cancel),
        Some(Kind::Image(_)) => bitmap(bytes, &name, limits, cancel),
        Some(Kind::Emf | Kind::Wmf | Kind::Wdp) => Err(Error::Unsupported(
            "EMF、WMF、WDP 图片不能转换，请先另存成 PNG。",
        )),
        Some(Kind::Pdf) => Err(Error::Unsupported(
            "这是 PDF，不是图片，请先把页面存成 PNG。",
        )),
        // SVGZ，和开头太长（注释、DTD）在文件头里看不到根元素的
        None if bytes.starts_with(&[0x1f, 0x8b]) || lower.ends_with(".svg") => {
            vector(bytes, &name, limits, cancel)
        }
        None => Err(Error::NotImage),
    }
}

fn mb(n: u64) -> String {
    format!("{:.1} MB", n as f64 / (1024.0 * 1024.0))
}

/// 自然大小（英寸）：像素 ÷ DPI。
///
/// 写得不可信的按 96：不在 10–2400 之间，或横竖不一样（有的手机软件把原图的像素数写进 DPI，照它算会成
/// 一厘米大、还变形；传真的 TIFF 横竖本来就不同，照用）。
fn inches((w, h): (u32, u32), dpi: Option<(f64, f64)>, format: Format) -> (f64, f64) {
    let sane = |v: f64| (10.0..=2400.0).contains(&v);
    let (x, y) = dpi
        .filter(|(x, y)| {
            sane(*x) && sane(*y) && (format == Format::Tiff || (x / y - 1.0).abs() < 0.02)
        })
        .unwrap_or((DEFAULT_DPI, DEFAULT_DPI));
    (f64::from(w) / x, f64::from(h) / y)
}

fn dpi_of((w, h): (u32, u32), natural: (f64, f64)) -> (f64, f64) {
    (f64::from(w) / natural.0, f64::from(h) / natural.1)
}

fn bitmap(
    bytes: &[u8],
    name: &str,
    limits: &OfficeLimits,
    cancel: &Cancel,
) -> Result<Prepared, Error> {
    let probe = sniff::probe(bytes)?;
    let (raw_w, raw_h) = probe
        .raw_size
        .ok_or_else(|| Error::DecodeFailed("读不出宽高".into()))?;
    let structure = sniff::structure(bytes, &probe);
    if structure == Structure::Broken {
        return Err(Error::DecodeFailed("没有图像数据，文件不完整".into()));
    }
    let native = matches!(probe.format, Format::Png | Format::Jpeg | Format::Gif);
    let fits = bytes.len() <= limits.max_bytes
        && raw_w.max(raw_h) <= MAX_EDGE
        && u64::from(raw_w) * u64::from(raw_h) <= limits.max_pixels;
    if native && probe.orientation == 1 {
        // 没写完的不原样放进文档，解开重新编码
        if fits && structure == Structure::Whole {
            let natural = inches((raw_w, raw_h), probe.dpi, probe.format);
            return Ok(Prepared {
                raster: Raster {
                    format: probe.format,
                    bytes: bytes.to_vec(),
                    width: raw_w,
                    height: raw_h,
                    dpi: dpi_of((raw_w, raw_h), natural),
                    unchanged: true,
                },
                svg: None,
                natural_inches: natural,
                notes: Vec::new(),
            });
        }
        if !fits && (probe.frames > 1 || probe.blocks.apng_cover) {
            return Err(Error::TooLarge(format!(
                "动图 {raw_w}×{raw_h}、{}，超过能插入的上限；缩小会丢动画",
                mb(bytes.len() as u64)
            )));
        }
    }

    let original = meta::extract_with(bytes, &probe, cancel)?;
    let max_pixels = Some(limits.max_pixels.min(MAX_OUTPUT_PIXELS));
    let fit = |w, h| transform::fit(w, h, Some(limits.max_edge.max(1)), max_pixels);
    let (w, h) = probe.size().unwrap_or((raw_w, raw_h));
    let (tw, th) = fit(w, h);
    // 不超 5000 万像素的照常整张解；超了的 Mac 上边解边缩
    let scaled = cfg!(target_os = "macos") && probe.over_decode_limit();
    let decoded = decode::decode_scaled(bytes, tw.max(th), cancel)?;
    let probe = decoded.probe;
    let mut steps: Vec<String> = structure.note().map(String::from).into_iter().collect();
    if probe.frames > 1 || probe.blocks.apng_cover {
        steps.push(format!("只取第一帧（共 {} 帧）", probe.frames));
    }
    let color = &decoded.bitmap.color;
    let converted_srgb = matches!(color, ColorSpace::Converted(_))
        || cfg!(target_os = "macos")
            && color.is_srgb()
            && (scaled || matches!(probe.format, Format::Heic | Format::Avif));
    steps.extend(decode::color_step(&probe, color));
    let lost_cicp = decode::lost_cicp(&probe, color);
    let mut img = decoded.bitmap.image;
    if probe.orientation != 1 {
        img = transform::orient(img, probe.orientation);
        steps.push("转正".into());
        cancel.check()?;
    }
    let (w, h) = probe.size().unwrap_or(img.dimensions());
    let natural = inches(
        (w, h),
        probe.dpi.map(|(x, y)| {
            if probe.orientation >= 5 {
                (y, x)
            } else {
                (x, y)
            }
        }),
        probe.format,
    );
    // 像不像截图在缩之前判断：缩放的插值会多出颜色
    let out = match probe.format {
        Format::Png => Out::Png,
        Format::Jpeg => Out::Jpeg,
        _ if img.pixels().any(|p| p[3] != 255) || transform::looks_like_screenshot(&img) => {
            Out::Png
        }
        _ => Out::Jpeg,
    };
    if out == Out::Jpeg {
        steps.extend(lost_cicp.map(String::from));
    }
    let (fw, fh) = fit(img.width(), img.height());
    if (fw, fh) != img.dimensions() {
        img = transform::resize(&img, fw, fh);
        cancel.check()?;
    }
    let plan_for = |w, h| {
        planned(
            &original,
            probe.format,
            out,
            (w, h),
            dpi_of((w, h), natural),
            converted_srgb,
        )
    };
    let mut done = Vec::new();
    let (encoded, fw, fh, mut plan) = encode_within(
        &img,
        out,
        QUALITY,
        Some(limits.max_bytes),
        &mut done,
        cancel,
        plan_for,
    )?;
    drop(img);
    let raster = finish(
        encoded,
        out,
        (fw, fh),
        natural,
        &original,
        &mut plan,
        limits,
    )?;
    cancel.check()?;
    if (fw, fh) != (w, h) {
        steps.push(format!("缩到 {fw}×{fh}"));
    }
    let mut notes = vec![format!(
        "{name} 是 {} {w}×{h}，{}{}{}。",
        probe.format.label(),
        if probe.format == out.format() {
            "重新编码后插入"
        } else {
            "转成 "
        },
        if probe.format == out.format() {
            String::new()
        } else {
            format!("{} 插入", out.format().label())
        },
        if steps.is_empty() {
            String::new()
        } else {
            format!("：{}", steps.join("、"))
        }
    )];
    if w.max(h) >= 3 * w.min(h) && u64::from(fw) * 2 < u64::from(w) {
        notes.push("长图整张缩小后小字看不清，要看清字先用 image_prep 裁成几段再插。".into());
    }
    metadata_notes(&mut notes, &plan, &original);
    Ok(Prepared {
        raster,
        svg: None,
        natural_inches: natural,
        notes,
    })
}

/// 元数据计划，PNG 的分辨率块也算进去（JPEG 的写在编码器自己的 JFIF 段里，见 `finish`）。
fn planned(
    original: &Extracted,
    source: Format,
    out: Out,
    (width, height): (u32, u32),
    dpi: (f64, f64),
    converted_srgb: bool,
) -> Result<Plan, Error> {
    let mut plan = write::plan(
        original,
        source,
        Policy::Keep,
        &Target {
            format: out.format(),
            width,
            height,
            converted_srgb,
            pixels_changed: true,
        },
    )?;
    if out == Out::Png {
        let per_meter = |v: f64| ((v / 0.0254).round().clamp(1.0, f64::from(u32::MAX))) as u32;
        let mut data = Vec::with_capacity(9);
        data.extend_from_slice(&per_meter(dpi.0).to_be_bytes());
        data.extend_from_slice(&per_meter(dpi.1).to_be_bytes());
        data.push(1);
        write::png_chunk(&mut plan.blocks, b"pHYs", &data);
    }
    Ok(plan)
}

/// 写 JPEG 的分辨率、核对、查交回的上限。
fn finish(
    mut bytes: Vec<u8>,
    out: Out,
    (width, height): (u32, u32),
    natural: (f64, f64),
    original: &Extracted,
    plan: &mut Plan,
    limits: &OfficeLimits,
) -> Result<Raster, Error> {
    let dpi = dpi_of((width, height), natural);
    if out == Out::Jpeg && bytes.get(6..11) == Some(b"JFIF\0") && bytes.len() > 18 {
        let int = |v: f64| (v.round().clamp(1.0, f64::from(u16::MAX)) as u16).to_be_bytes();
        bytes[13] = 1;
        bytes[14..16].copy_from_slice(&int(dpi.0));
        bytes[16..18].copy_from_slice(&int(dpi.1));
    }
    plan.verify(&bytes, original, out.format(), width, height)?;
    if bytes.len() > limits.max_bytes
        || u64::from(width) * u64::from(height) > limits.max_pixels
        || width.max(height) > MAX_EDGE
    {
        return Err(Error::TooLarge(format!(
            "转出来的图 {width}×{height}、{}，仍超过能插入的上限",
            mb(bytes.len() as u64)
        )));
    }
    Ok(Raster {
        format: out.format(),
        bytes,
        width,
        height,
        dpi,
        unchanged: false,
    })
}

fn metadata_notes(notes: &mut Vec<String>, plan: &Plan, original: &Extracted) {
    if !original.aigc.is_empty() {
        notes.push(
            if plan.report["aigc"]["consistent"] == false {
                "AI 生成标识已带到新图里；原图几处标识不一致，都留着。"
            } else {
                "AI 生成标识已带到新图里。"
            }
            .into(),
        );
    }
    if let Some(note) = plan.report["c2pa"]["note"].as_str() {
        notes.push(format!("内容凭证（C2PA）：{note}。"));
    }
    let dropped: Vec<_> = plan.report["dropped"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|v| v.as_str())
        .filter(|v| !matches!(*v, "ICC" | "C2PA"))
        .collect();
    if !dropped.is_empty() {
        notes.push(format!("没带过来的元数据：{}。", dropped.join("、")));
    }
}

fn vector(
    bytes: &[u8],
    name: &str,
    limits: &OfficeLimits,
    cancel: &Cancel,
) -> Result<Prepared, Error> {
    let checked = svg::check(bytes)?;
    cancel.check()?;
    let marks = svg_marks(&checked, cancel)?;
    // SVG 里只放 XMP 本身，不带前后的 xpacket 处理指令
    let packet = marks
        .xmp
        .first()
        .and_then(|x| x.get(x.find("<x:xmpmeta")?..x.rfind("<?xpacket end")?));
    let max_pixels = limits.max_pixels.min(MAX_OUTPUT_PIXELS);
    let drawn = svg::draw(
        &checked,
        None,
        |w, h| {
            let long = w.max(h);
            let edge = (long * OFFICE_SVG_DPI / DEFAULT_DPI)
                .max(f64::from(OFFICE_SVG_MIN_EDGE))
                .min(f64::from(limits.max_edge.max(1)));
            (edge / long).min((max_pixels as f64 / (w * h)).sqrt())
        },
        cancel,
    )?;
    let (w, h) = drawn.natural;
    let natural = (w / DEFAULT_DPI, h / DEFAULT_DPI);
    let plan_for = |w, h| {
        planned(
            &marks,
            Format::Svg,
            Out::Png,
            (w, h),
            dpi_of((w, h), natural),
            false,
        )
    };
    let mut plan = plan_for(drawn.width, drawn.height)?;
    let (encoded, pw, ph) = if drawn.png.len() + plan.blocks.len() <= limits.max_bytes {
        let encoded = plan.replace(&drawn.png, Format::Png)?;
        (encoded, drawn.width, drawn.height)
    } else {
        let img = image::load_from_memory_with_format(&drawn.png, image::ImageFormat::Png)
            .map_err(|_| Error::Internal)?
            .into_rgba8();
        let (encoded, w, h, smaller) = encode_within(
            &img,
            Out::Png,
            QUALITY,
            Some(limits.max_bytes),
            &mut Vec::new(),
            cancel,
            plan_for,
        )?;
        plan = smaller;
        (encoded, w, h)
    };
    let raster = finish(
        encoded,
        Out::Png,
        (pw, ph),
        natural,
        &marks,
        &mut plan,
        limits,
    )?;
    cancel.check()?;

    let mut notes = Vec::new();
    let (blocked, total) = svg::vector_check(&checked);
    let svg = if total == 0 {
        match svg::vector(&checked, drawn.natural, packet) {
            Ok(xml) if xml.len() <= limits.max_bytes => {
                match checked.dropped_links() {
                    0 => {}
                    n => notes.push(format!("{name} 里的链接没带（共 {n} 处），别的照留矢量。")),
                }
                Some(SafeSvg(xml))
            }
            Ok(_) | Err(Error::TooLarge(_)) => {
                notes.push(format!("{name} 的矢量超过能插入的上限，只插画好的 PNG。"));
                None
            }
            Err(_) => {
                notes.push(format!("{name} 的矢量重新写出后没过检查，只插画好的 PNG。"));
                None
            }
        }
    } else {
        let mut reasons: Vec<&str> = Vec::new();
        for b in &blocked {
            if !reasons.contains(&b.reason.as_str()) {
                reasons.push(&b.reason);
            }
        }
        let more = reasons.len() > 3 || blocked.len() < total;
        reasons.truncate(3);
        notes.push(format!(
            "{name} 没留矢量，只插画好的 PNG：里面有 {}{}（共 {total} 处），Office 里不留这些。",
            reasons.join("、"),
            if more { " 等" } else { "" }
        ));
        None
    };
    if !drawn.missing_fonts.is_empty() {
        let shown: Vec<_> = drawn.missing_fonts.iter().take(5).cloned().collect();
        notes.push(format!(
            "本机没有字体 {}，PNG 里用别的字体画的。",
            shown.join("、")
        ));
    }
    metadata_notes(&mut notes, &plan, &marks);
    cancel.check()?;
    Ok(Prepared {
        raster,
        svg,
        natural_inches: natural,
        notes,
    })
}

/// SVG 自己的和内嵌图里的 AIGC 标识，收成一份要带走的元数据（一样的只留一处）。
pub(crate) fn svg_marks(checked: &svg::Checked, cancel: &Cancel) -> Result<Extracted, Error> {
    let mut raws = svg::metadata_marks(checked)?;
    let mut out = Extracted::default();
    for bytes in svg::embedded_images(checked)? {
        // 读不出文件头的画的时候也会跳过
        let Ok(probe) = sniff::probe(&bytes) else {
            continue;
        };
        let inner = meta::extract_with(&bytes, &probe, cancel)?;
        raws.extend(inner.aigc.into_iter().map(|m| m.raw));
        out.unreadable_marker |= inner.unreadable_marker;
    }
    let mut seen: Vec<String> = Vec::new();
    for raw in raws {
        if !seen.contains(&raw) {
            seen.push(raw);
        }
    }
    if !seen.is_empty() {
        out.xmp.push(xmp::minimal(&seen));
        let mut ignored = Vec::new();
        out.aigc = seen
            .into_iter()
            .map(|raw| Mark::explicit("xmp", raw, &mut ignored))
            .collect();
    }
    Ok(out)
}
