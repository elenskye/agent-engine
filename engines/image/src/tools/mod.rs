//! 给 Agent 的工具包（engine-core 的格式）：清单在 `tools/*.json`，接线说明见 `docs/toolkit.md`。
//!
//! - [`toolkit`]：App 拿去应用覆盖（`with_overrides`）、接进自己的 Agent 循环。
//! - [`manifest`]、[`call`]：默认清单、按名字调。
//! - 每件工具一个子模块；这里只放共用的读文件、错误映射、附件。

use std::sync::OnceLock;

use engine_core::call::{Attachment, AttachmentContent, Ctx, Handler, Output, ToolError, Toolkit};
use engine_core::tool::ToolSpec;
use serde_json::Value;

use crate::Error;
use crate::limits::MAX_FILE_BYTES;

mod crop;
mod info;
mod ocr;
mod prep;
mod render_svg;

const MANIFEST: &[&str] = &[
    include_str!("../../tools/image_info.json"),
    include_str!("../../tools/image_prep.json"),
    include_str!("../../tools/image_crop.json"),
    include_str!("../../tools/image_render_svg.json"),
    include_str!("../../tools/image_ocr.json"),
    include_str!("../../tools/image_find.json"),
];

/// 新建一份工具包（默认清单）。App 要改说明、默认值、上限、确认方式或关掉某个工具，用 `with_overrides`。
pub fn toolkit() -> Toolkit<()> {
    let manifest = MANIFEST
        .iter()
        .map(|s| serde_json::from_str(s).expect("tools/*.json 是合法的清单"))
        .collect();
    Toolkit::new(
        (),
        manifest,
        [
            ("image_info", Handler::new(info::run)),
            ("image_prep", Handler::new(prep::run)),
            ("image_crop", Handler::new(crop::run)),
            ("image_render_svg", Handler::new(render_svg::run)),
            ("image_ocr", Handler::new(ocr::ocr)),
            ("image_find", Handler::new(ocr::find)),
        ],
    )
    .expect("清单和实现一一对应")
}

/// 默认的工具清单。
pub fn manifest() -> Vec<ToolSpec> {
    shared().manifest().to_vec()
}

/// 按名字调一个工具（默认清单）。
pub fn call(name: &str, args: &Value, ctx: &Ctx<'_>) -> Result<Output, ToolError> {
    shared().call(name, args, ctx)
}

fn shared() -> &'static Toolkit<()> {
    static TOOLKIT: OnceLock<Toolkit<()>> = OnceLock::new();
    TOOLKIT.get_or_init(toolkit)
}

/// 多帧的图只取第一帧时的说法；APNG 的封面不算帧。
pub(crate) fn first_frame_step(probe: &crate::sniff::Probe) -> Option<String> {
    let cover = if probe.blocks.apng_cover {
        "，封面图不算"
    } else {
        ""
    };
    (probe.frames > 1 || probe.blocks.apng_cover)
        .then(|| format!("只取第一帧（共 {} 帧{cover}）", probe.frames))
}

/// 引擎的错误 → 工具的错误：种类照清单，说明和建议用引擎自己的。
pub(crate) fn tool_error(e: Error) -> ToolError {
    ToolError::new(e.kind(), e.to_string(), e.hint(), e.retry())
}

/// 交进来的文件：字节和文件名（不带目录，可能没有）。
pub(crate) struct Input {
    pub bytes: Vec<u8>,
    pub name: Option<String>,
}

impl Input {
    /// 去掉扩展名的文件名，附件起名用；没有名字时是 `image`。
    pub fn stem(&self) -> &str {
        let name = self.name.as_deref().unwrap_or("image");
        match name.rsplit_once('.') {
            Some((stem, _)) if !stem.is_empty() => stem,
            _ => name,
        }
    }
}

/// 经 `ctx.files` 读 `file`，查 200 MB 上限。参数已照清单校验、补过默认值。
pub(crate) fn read_input(args: &Value, ctx: &Ctx<'_>) -> Result<Input, ToolError> {
    let file = args["file"].as_str().unwrap_or_default();
    // 能拿到本机路径的先看大小，超了不读进内存
    if let Some(len) = ctx
        .files
        .local_path(file)
        .and_then(|p| std::fs::metadata(p).ok())
        .map(|m| m.len())
        && len > MAX_FILE_BYTES
    {
        return Err(tool_error(Error::TooLarge(format!(
            "文件 {} MB，超过 200 MB",
            len / (1024 * 1024)
        ))));
    }
    let bytes = ctx.files.read(file)?;
    ctx.cancel.check()?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(tool_error(Error::TooLarge(format!(
            "文件 {} MB，超过 200 MB",
            bytes.len() / (1024 * 1024)
        ))));
    }
    let name = file
        .rsplit(['/', '\\'])
        .next()
        .filter(|n| !n.is_empty())
        .map(str::to_string);
    Ok(Input { bytes, name })
}

/// 一份放在内存里的附件。
pub(crate) fn attachment(filename: String, mime_type: &str, bytes: Vec<u8>) -> Attachment {
    Attachment {
        filename,
        mime_type: mime_type.into(),
        content: AttachmentContent::Bytes(bytes),
    }
}
