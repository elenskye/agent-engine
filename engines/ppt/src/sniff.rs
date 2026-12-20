use crate::{Error, Result};
use serde::Serialize;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Format {
    Pptx,
    Pptm,
    Potx,
    Potm,
    Ppsx,
    Ppsm,
    Ppt,
    Keynote,
}
impl Format {
    pub fn label(self) -> &'static str {
        match self {
            Self::Pptx => ".pptx",
            Self::Pptm => ".pptm",
            Self::Potx => ".potx",
            Self::Potm => ".potm",
            Self::Ppsx => ".ppsx",
            Self::Ppsm => ".ppsm",
            Self::Ppt => ".ppt",
            Self::Keynote => ".key",
        }
    }
    pub(crate) fn content_type(ty: &str) -> Option<Self> {
        Some(match ty {
            "application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml" => {
                Self::Pptx
            }
            "application/vnd.ms-powerpoint.presentation.macroEnabled.main+xml" => Self::Pptm,
            "application/vnd.openxmlformats-officedocument.presentationml.template.main+xml" => {
                Self::Potx
            }
            "application/vnd.ms-powerpoint.template.macroEnabled.main+xml" => Self::Potm,
            "application/vnd.openxmlformats-officedocument.presentationml.slideshow.main+xml" => {
                Self::Ppsx
            }
            "application/vnd.ms-powerpoint.slideshow.macroEnabled.main+xml" => Self::Ppsm,
            _ => return None,
        })
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub enum OldFormat {
    Ppt,
    Keynote,
}
impl OldFormat {
    pub fn label(self) -> &'static str {
        match self {
            Self::Ppt => ".ppt",
            Self::Keynote => ".key",
        }
    }
}
pub(crate) fn zip_header(bytes: &[u8]) -> Result<()> {
    if bytes.starts_with(b"PK") {
        return Ok(());
    }
    if bytes.starts_with(&[0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1]) {
        // 和 Excel 一样，识别 OLE 目录中的 UTF-16 名称。
        for (name, error) in [
            ("EncryptedPackage", Error::Locked),
            ("PowerPoint Document", Error::OldFormat(OldFormat::Ppt)),
        ] {
            let needle: Vec<_> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
            if bytes.windows(needle.len()).any(|w| w == needle) {
                return Err(error);
            }
        }
    }
    Err(Error::NotPptx)
}
