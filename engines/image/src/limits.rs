//! 上限（`docs/design.md` §3）：一处定义，工具和库共用。

/// 交进来的文件最多多少字节。
pub const MAX_FILE_BYTES: u64 = 200 * 1024 * 1024;
/// 解码前按文件头算的像素上限。
pub const MAX_DECODE_PIXELS: u64 = 50_000_000;
/// 要缩小时 Mac 上经系统边解边缩，原图最多多少像素（站主 2026-12-21 定）。
pub const MAX_SCALED_DECODE_PIXELS: u64 = 200_000_000;
/// 裁切时 Mac 上经系统只画框里那块，原图最多多少像素（站主 2026-12-21 定）。
pub const MAX_CROP_DECODE_PIXELS: u64 = 100_000_000;
/// 单边最多多少像素。
pub const MAX_EDGE: u32 = 65_535;
/// 交回的图最多多少像素。
pub const MAX_OUTPUT_PIXELS: u64 = 40_000_000;
/// EXIF、XMP、ICC 各自最多多少字节（压缩的块解开后也算）。
pub const MAX_METADATA_BYTES: usize = 16 * 1024 * 1024;
/// 交给模型看的附件：长边。
pub const MODEL_EDGE: u32 = 1568;
/// 交给模型看的附件：字节。
pub const MODEL_BYTES: usize = 5 * 1024 * 1024;
/// `fit: model` 的总像素。
pub const MODEL_PIXELS: u64 = 1_150_000;
/// `fit: office` 的长边。
pub const OFFICE_EDGE: u32 = 2400;
/// 插进 Office 文档的图默认最多多少字节（PPT、Excel 照它；Word 按入口另给，更大）。
pub const OFFICE_BYTES: usize = 20 * 1024 * 1024;
/// SVG 的位图后备照这个分辨率画，够打印。
pub const OFFICE_SVG_DPI: f64 = 300.0;
/// SVG 的位图后备长边至少多少像素：图标常按几十像素画，插进文档会放大。
pub const OFFICE_SVG_MIN_EDGE: u32 = 1200;
/// SVG：文件字节。
pub const SVG_MAX_BYTES: usize = 10 * 1024 * 1024;
/// SVG：嵌套层数。
pub const SVG_MAX_DEPTH: u32 = 64;
/// SVG：元素个数。
pub const SVG_MAX_ELEMENTS: usize = 200_000;
/// SVG：内嵌图片合计像素（画的时候每用一次都算）。
pub const SVG_MAX_EMBEDDED_PIXELS: u64 = 80_000_000;
/// SVG：内嵌数据合计字节。
pub const SVG_MAX_EMBEDDED_BYTES: usize = 20 * 1024 * 1024;

/// HEIF 元数据的累计 extent 和引用数。
pub const MAX_HEIF_REFERENCES: usize = 4096;
/// XMP 元素数。
pub const MAX_XMP_ELEMENTS: usize = 20_000;
