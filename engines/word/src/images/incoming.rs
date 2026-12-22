//! 交来的图变成能写进文档的样子：一律经 engine-image 的 `office::prepare`（它的 `docs/design.md` §9），转格式、转正、
//! SVG 出一张 PNG 后备加一份干净的矢量。这里只管上限、出错的话和 `a:blip` 怎么写。

use engine_core::Cancel;
use engine_image::office::{self, OfficeLimits, Prepared};
use engine_image::sniff::{self, Kind};

use super::{NS_ASVG, SVG_EXT};
use crate::{Error, Result};

/// 处理一张交来的图。`max` 是它最多多少字节，转出来的、矢量也各照它查。像素不另设上限：PNG、JPEG、GIF 多大都照
/// 原字节插（只去掉拍摄位置）。转不了的报 `BadImage`（一句中文，点名是哪张、是什么）
pub(crate) fn prepare(src: &str, bytes: &[u8], max: usize, cancel: &Cancel) -> Result<Prepared> {
    let name = crate::tools::file_label(src);
    let limits = OfficeLimits {
        max_input_bytes: max as u64,
        max_bytes: max,
        max_pixels: u64::MAX,
        ..OfficeLimits::default()
    };
    office::prepare(bytes, name, &limits, cancel).map_err(|e| match e {
        engine_image::Error::Cancelled => Error::Cancelled,
        e => Error::BadImage(match sniff::recognize(bytes) {
            Some(k @ (Kind::Emf | Kind::Wmf | Kind::Wdp | Kind::Pdf)) => {
                format!("图片「{name}」是 {}，转不了：请先另存成 PNG", k.label())
            }
            _ => format!(
                "图片「{name}」用不了：{}",
                e.to_string().trim_end_matches('。')
            ),
        }),
    })
}

/// 一个 `a:blip`：`r:embed` 指位图；有矢量时照 Office 的写法在 `a:extLst` 里带 `asvg:svgBlip`，认不得它的软件看位图。
/// `a`、`r` 是两个命名空间在那里的前缀（`a` 可以是空的），`decl` 是要在这个元素上补的声明
pub(crate) fn blip(a: &str, r: &str, decl: &str, raster: &str, svg: Option<&str>) -> String {
    let q = |name: &str| {
        if a.is_empty() {
            name.to_string()
        } else {
            format!("{a}:{name}")
        }
    };
    let (blip, list, ext) = (q("blip"), q("extLst"), q("ext"));
    match svg {
        None => format!(r#"<{blip}{decl} {r}:embed="{raster}"/>"#),
        Some(svg) => format!(
            r#"<{blip}{decl} {r}:embed="{raster}"><{list}><{ext} uri="{SVG_EXT}"><asvg:svgBlip xmlns:asvg="{NS_ASVG}" {r}:embed="{svg}"/></{ext}></{list}></{blip}>"#
        ),
    }
}
