//! 图片：交进来的先经图片引擎整理成能写进包的样子，再算放在哪、裁多少。
use super::{
    A, R,
    patch::declare,
    place::{Rect, turn},
};
use crate::model::Frame;
use engine_core::Cancel;
use engine_image::{
    Error,
    office::{OfficeLimits, Prepared},
    sniff,
};

/// 交进来的、写进包的（位图、SVG 各算各的）都不超过它。
pub(crate) const MAX_BYTES: usize = 20 * 1024 * 1024;

/// 矢量那一份挂在 `a:blip` 的这个扩展里。
const SVG_EXT: &str = "{96DAC541-7B7A-43D3-8B79-37D633B846F1}";
const ASVG: &str = "http://schemas.microsoft.com/office/drawing/2016/SVG/main";

const QUARTER: i64 = 5_400_000;

/// 摆放要的：没转之前的宽高（只看比例），对象要转几个直角（六万分之一度）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct Shape {
    pub width: f64,
    pub height: f64,
    pub rotation: i64,
}

/// 整理成能写进包的：位图已经转正，对象不用再转。不能用的交回一句原因，接在「图片「名」」后面。
pub(crate) fn prepare(bytes: &[u8], name: &str, cancel: &Cancel) -> Result<Prepared, String> {
    let limits = OfficeLimits {
        max_input_bytes: MAX_BYTES as u64,
        max_bytes: MAX_BYTES,
        // 像素不另设上限：能原样放的就原样放。
        max_pixels: u64::MAX,
        ..OfficeLimits::default()
    };
    engine_image::office::prepare(bytes, name, &limits, cancel).map_err(why)
}

fn why(e: Error) -> String {
    let with = |head: &str, detail: &str| {
        if detail.is_empty() {
            head.to_owned()
        } else {
            format!("{head}：{detail}")
        }
    };
    let text = match &e {
        Error::NotImage => "不是认得的图片".into(),
        Error::DecodeFailed(d) => with("坏了，解不开", d),
        Error::UnsafeSvg(d) => with("是 SVG，带外部实体或解析不了", d),
        Error::TooLarge(d) => with("太大", d),
        e => format!("用不了：{e}"),
    };
    text.trim_end_matches('。').into()
}

/// 已经在包里的图。以前放的照片和 PowerPoint 自己插的，字节是躺着的，靠对象转正。
pub(crate) fn stored(bytes: &[u8]) -> Result<Shape, String> {
    let probe = sniff::probe(bytes).map_err(why)?;
    let (width, height) = probe.raw_size.ok_or("读不出宽高")?;
    Ok(Shape {
        width: width.into(),
        height: height.into(),
        rotation: match probe.orientation {
            3 => 2 * QUARTER,
            6 => QUARTER,
            8 => 3 * QUARTER,
            _ => 0,
        },
    })
}

pub(crate) fn sideways(rotation: i64) -> bool {
    matches!(rotation, QUARTER | 16_200_000)
}

/// 换掉这样一张靠对象转正的图：去掉那一转，交回看到的框，新图才不会躺着。
pub(crate) fn upright(frame: Frame, old: &Shape) -> Frame {
    if old.rotation == 0 || frame.rotation != old.rotation || frame.flip_h || frame.flip_v {
        return frame;
    }
    let mut seen = Rect {
        x: frame.x,
        y: frame.y,
        w: frame.width,
        h: frame.height,
    };
    if sideways(old.rotation) {
        seen = turn(seen);
    }
    seen.frame(0)
}

/// 挂矢量的 `a:ext`；`id` 是它的关系编号，`at` 是要放进去的地方（自己没声明的前缀补上）。
pub(super) fn svg_ext(id: &str, at: Option<roxmltree::Node<'_, '_>>) -> String {
    let xml = format!(
        r#"<a:ext uri="{SVG_EXT}"><asvg:svgBlip xmlns:asvg="{ASVG}" r:embed="{}"/></a:ext>"#,
        super::esc(id)
    );
    match at {
        Some(at) => declare(at, &[("a", A), ("r", R)], &xml),
        None => xml,
    }
}

/// 摆好的图：没转之前的框、要转的角度（六万分之一度）、左上右下各裁多少（十万分之一）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Fitted {
    pub rect: Rect,
    pub rotation: i64,
    pub crop: [i64; 4],
}

pub(crate) fn fit(image: &Shape, area: Rect, cover: bool) -> Fitted {
    let rotation = image.rotation;
    let sideways = sideways(rotation);
    let (mut w, mut h) = (image.width, image.height);
    if sideways {
        (w, h) = (h, w);
    }
    let (aw, ah) = (area.w as f64, area.h as f64);
    // 图比框扁是大于 1。
    let ratio = (w / h) / (aw / ah);
    let mut crop = [0; 4];
    let mut rect = area;
    if cover {
        let cut = |keep: f64| ((1.0 - keep) * 50_000.0).round() as i64;
        let (across, along) = if ratio > 1.0 {
            (cut(1.0 / ratio), 0)
        } else {
            (0, cut(ratio))
        };
        // 裁切写的是图自己的左右，躺着的图左右是转正以后的上下。
        crop = if sideways {
            [along, across, along, across]
        } else {
            [across, along, across, along]
        };
    } else {
        let (fw, fh) = if ratio > 1.0 {
            (area.w, ((aw * h / w).round() as i64).max(1))
        } else {
            (((ah * w / h).round() as i64).max(1), area.h)
        };
        rect = Rect {
            x: area.x + (area.w - fw) / 2,
            y: area.y + (area.h - fh) / 2,
            w: fw,
            h: fh,
        };
    }
    if sideways {
        rect = turn(rect);
    }
    Fitted {
        rect,
        rotation,
        crop,
    }
}
