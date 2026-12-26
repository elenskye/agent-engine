//! 写：计划 → 写部件 → 核对 → 交字节。[`create`] 照模板生成整份；页内的东西（位置、字、表格、图片、形状）在
//! [`object`]，不管是哪个工具要写它。
mod anchors;
mod change;
mod chart;
mod create;
mod expect;
mod kept;
mod notes;
mod object;
mod package;
mod pages;
mod patch;
pub(crate) mod picture;
mod place;
mod readback;
pub(crate) mod retext;
mod revise;
mod session;
pub(crate) mod strict;
mod table;
mod text;

pub use change::{ObjectAction, ObjectEdit, ObjectEdits, change};
pub use chart::{ChartAction, ChartEdit, ChartEdits, chart};
pub use create::{Created, Item, PageSpec, SlotText, Spec, create};
pub use object::{Fit, Object, PictureSpec, ShapeKind, Stack};
pub(crate) use picture::MAX_BYTES as MAX_IMAGE;
pub use revise::{Action, Edit, EditSpec, edit};
pub use session::{EditItem, Edited};
pub use table::TableSpec;
pub use text::Align;

use crate::Error;
use sha2::{Digest, Sha256};
use std::borrow::Cow;

const P: &str = "http://schemas.openxmlformats.org/presentationml/2006/main";
const A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const CT: &str = "application/vnd.openxmlformats-officedocument";

/// 一次最多列几条原因。
const MAX_REASONS: usize = 20;

/// 做不了，一个字节都不交。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Refused {
    /// 第一条的种类：清单 `errors` 里的名字，或通用的（`bad_args`、`too_large`、`cancelled`……）。
    pub kind: &'static str,
    pub reasons: Vec<Reason>,
    /// 没列出来的还有几条。
    pub more: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Reason {
    pub kind: &'static str,
    /// 一句中文：第几页、哪个、该怎么改。
    pub detail: String,
}

impl Reason {
    fn new(kind: &'static str, detail: impl Into<String>) -> Self {
        Self {
            kind,
            detail: detail.into(),
        }
    }
}
/// 只剩第一条：一条改动里的一步做不了时用。
impl From<Refused> for Reason {
    fn from(e: Refused) -> Self {
        e.reasons
            .into_iter()
            .next()
            .unwrap_or_else(|| Self::new(e.kind, ""))
    }
}
impl From<Error> for Reason {
    fn from(e: Error) -> Self {
        Refused::from(e).into()
    }
}

impl Refused {
    fn one(kind: &'static str, detail: impl Into<String>) -> Self {
        Self {
            kind,
            reasons: vec![Reason {
                kind,
                detail: detail.into(),
            }],
            more: 0,
        }
    }
}

impl std::fmt::Display for Refused {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        for (i, reason) in self.reasons.iter().enumerate() {
            if i > 0 {
                f.write_str("\n")?;
            }
            f.write_str(&reason.detail)?;
        }
        if self.more > 0 {
            write!(f, "\n……另有 {} 处", self.more)?;
        }
        Ok(())
    }
}
impl std::error::Error for Refused {}

impl From<Error> for Refused {
    fn from(e: Error) -> Self {
        let kind = match e {
            Error::NotPptx => "not_pptx",
            Error::OldFormat(_) | Error::UnsupportedCompression => "unsupported",
            Error::Locked => "locked",
            Error::TooLarge => "too_large",
            Error::Cancelled => "cancelled",
            Error::BadArgs | Error::BadPage(_) | Error::StaleCursor => "bad_args",
            Error::Damaged(_) => "damaged",
            Error::Office(_) | Error::NoOffice(_) | Error::PageMismatch => "unsupported",
        };
        Self::one(kind, format!("{e}。"))
    }
}
impl From<engine_core::Cancelled> for Refused {
    fn from(e: engine_core::Cancelled) -> Self {
        Error::from(e).into()
    }
}

/// 一批里的毛病：查完再一起报。
#[derive(Default)]
pub(crate) struct Problems {
    list: Vec<Reason>,
    more: usize,
}
impl Problems {
    fn add(&mut self, kind: &'static str, detail: impl Into<String>) {
        if self.list.len() < MAX_REASONS {
            self.list.push(Reason {
                kind,
                detail: detail.into(),
            });
        } else {
            self.more += 1;
        }
    }
    fn finish(self) -> Result<(), Refused> {
        match self.list.first() {
            None => Ok(()),
            Some(first) => Err(Refused {
                kind: first.kind,
                reasons: self.list,
                more: self.more,
            }),
        }
    }
}

/// 编号的种子：同样的模板、文件名、页、元素推出同样的编号。
#[derive(Clone)]
pub(crate) struct Seed(Sha256);
impl Seed {
    fn new(source: &str) -> Self {
        Self(Sha256::new()).with(source)
    }
    fn with(&self, part: &str) -> Self {
        let mut hash = self.0.clone();
        // 带上长度，「甲」「乙丙」和「甲乙」「丙」才分得开。
        hash.update((part.len() as u64).to_le_bytes());
        hash.update(part.as_bytes());
        Self(hash)
    }
    fn number(&self) -> u32 {
        let h = self.0.clone().finalize();
        u32::from_le_bytes([h[0], h[1], h[2], h[3]]).max(1)
    }
    fn guid(&self) -> String {
        let h = self.0.clone().finalize();
        let hex = |r: std::ops::Range<usize>| -> String {
            h[r].iter().map(|b| format!("{b:02X}")).collect()
        };
        format!(
            "{{{}-{}-4{}-8{}-{}}}",
            hex(0..4),
            hex(4..6),
            &hex(6..8)[1..],
            &hex(8..10)[1..],
            hex(10..16)
        )
    }
}

/// XML 1.0 不许的字符。
fn allowed(c: char) -> bool {
    !matches!(c, '\0'..='\u{8}' | '\u{b}' | '\u{c}' | '\u{e}'..='\u{1f}' | '\u{fffe}' | '\u{ffff}')
}

/// 转义成属性值或元素里的字；不许的字符去掉。
fn esc(s: &str) -> Cow<'_, str> {
    if !s
        .chars()
        .any(|c| matches!(c, '&' | '<' | '>' | '"' | '\t' | '\n' | '\r') || !allowed(c))
    {
        return s.into();
    }
    let mut out = String::with_capacity(s.len() + 16);
    for c in s.chars().filter(|c| allowed(*c)) {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\t' => out.push_str("&#9;"),
            '\n' => out.push_str("&#10;"),
            '\r' => out.push_str("&#13;"),
            c => out.push(c),
        }
    }
    out.into()
}
