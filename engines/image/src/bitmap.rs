//! 解码好的位图：RGBA8（不预乘 alpha），加上它的色彩空间说明。只在内存里，交出去之前一定编码。

pub use image::RgbaImage;

/// 位图的色彩空间。像素一律是 RGBA8；这里说的是「这些数按什么色彩空间解释」。
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ColorSpace {
    /// 本来就是 sRGB，或没带 ICC（按 sRGB 看）。
    Srgb,
    /// 本来是灰度，展开成 RGBA（按 sRGB 看）。
    Gray,
    /// 从这个色彩空间（ICC 描述名、`CMYK`）转成了 sRGB（只在 macOS 上）。
    Converted(String),
    /// 带这个 ICC，但没转（非 macOS），像素照原样。
    Unconverted(String),
}

impl ColorSpace {
    /// 像素是不是已按 sRGB 解释（`Unconverted` 不是）。
    pub fn is_srgb(&self) -> bool {
        !matches!(self, ColorSpace::Unconverted(_))
    }
}

/// 一张位图。
#[derive(Debug, Clone)]
pub struct Bitmap {
    pub image: RgbaImage,
    pub color: ColorSpace,
    /// 原文件每个通道几位（16 位的已转成 8 位）。
    pub source_depth: u8,
}

impl Bitmap {
    pub fn width(&self) -> u32 {
        self.image.width()
    }

    pub fn height(&self) -> u32 {
        self.image.height()
    }

    /// 有没有实际透明（alpha 不是 255）的像素。
    pub fn has_transparency(&self) -> bool {
        self.image.pixels().any(|p| p[3] != 255)
    }
}
