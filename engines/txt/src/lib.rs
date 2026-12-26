//! engine-txt：Pith、Pomelo 共用的纯文本引擎。
//!
//! 读 txt（猜编码）、Markdown、EPUB、RTF、字幕 srt / vtt，交回带位置的文字、目录和元数据，
//! 并提供统一的 `txt_find`（也认正则）；[`edit`] 改纯文本、Markdown、字幕里的几处字，照原编码、BOM、换行交回新文件的字节。
//! 接口见 `docs/design.md`。
//!
//! ```no_run
//! let doc = engine_txt::open("小说.txt", &engine_txt::Options::default())?;
//! println!("{}，{} 段", doc.meta.encoding.as_ref().unwrap().label(), doc.units.len());
//! for unit in &doc.units {
//!     println!("{}：{}", unit.loc.label(), unit.text);
//! }
//! # Ok::<(), engine_txt::Error>(())
//! ```

mod chapters;
mod chunks;
mod detect;
mod edit;
mod encoding;
mod epub;
mod error;
mod find;
mod loc;
mod markdown;
mod markup;
mod obsidian;
mod pomelo;
mod read;
mod read_epub;
mod rtf;
mod subtitles;
mod text;
mod types;

pub mod tools;

#[cfg(feature = "samples")]
pub mod samples;

use std::path::Path;

pub use chunks::Chunk;
pub use detect::detect;
pub use edit::{
    Changed, EDIT_MAX, EditRequest, Edited, LineSpan, RejectKind, Rejected, TextEdit, edit,
};
pub use encoding::{Decoded, decode};
/// 取消和文字来源用 engine-core 的。
pub use engine_core::find::Source;
/// find 的问法和答法（engine-core 的）。
pub use engine_core::find::{Found, Hit, Match, Query};
pub use engine_core::{Cancel, Cancelled};
pub use epub::{Cover, epub_cover, epub_entry};
pub use error::{Error, OtherFormat};
pub use loc::Loc;
pub(crate) use loc::timestamp;
pub(crate) use read::{READ_CHARS, Span};
pub use subtitles::{SubtitleCue, Subtitles, Voice, subtitles};
pub use types::{
    Anchor, CalloutKind, DEFAULT_MAX_BYTES, DetectedBy, Document, Encoding, Field, Format,
    FrontMatter, HtmlHints, ImageRef, Link, LinkKind, Meta, Newline, NoteRef, Options, OutlineItem,
    PageBreak, PageSource, Unit, UnitKind,
};

/// 只给本仓库的测试用（feature `samples`，不是公共接口）：读一段、挑范围、find 这些 crate 内部的接口。
#[cfg(feature = "samples")]
#[doc(hidden)]
pub mod testing {
    use std::ops::Range;

    pub use crate::epub::ENTRY_MAX;
    pub use crate::find::find;
    pub use crate::loc::timestamp;
    pub use crate::read::{Excerpt, READ_CHARS, Span};
    use crate::{Document, Error};

    /// 一个 Markdown 单元去掉行内标记后、find 比的字。
    pub fn markdown_plain(raw: &str) -> String {
        crate::markdown::Plain::new(raw).text
    }

    /// `Document` 的 crate 内部方法。
    pub trait DocumentExt {
        fn read(&self, span: Option<&Span>, max_chars: usize) -> Result<Excerpt, Error>;
        fn select(&self, span: &Span) -> Result<Range<usize>, Error>;
    }

    impl DocumentExt for Document {
        fn read(&self, span: Option<&Span>, max_chars: usize) -> Result<Excerpt, Error> {
            self.read_span(span, max_chars, None)
        }
        fn select(&self, span: &Span) -> Result<Range<usize>, Error> {
            self.select_span(span)
        }
    }
}

/// 引擎版本，和 `Cargo.toml` 一致。
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// 读一个文件。格式按扩展名认，认不出再看开头（`detect`）。
///
/// Apple Books 把导入的 EPUB 存成文件夹（名字照旧以 `.epub` 结尾）：有 `META-INF/container.xml` 的文件夹按 EPUB 读，
/// 别的文件夹报 `NotText`。
pub fn open(path: impl AsRef<Path>, opts: &Options) -> Result<Document, Error> {
    let path = path.as_ref();
    let meta = std::fs::metadata(path)?;
    if meta.is_dir() {
        if epub::is_folder(path) {
            return epub::read_folder(path, opts).map(with_keys);
        }
        return Err(Error::NotText);
    }
    if meta.len() > opts.max_bytes {
        return Err(Error::TooLarge {
            limit: opts.max_bytes,
        });
    }
    opts.cancel.check()?;
    let bytes = std::fs::read(path)?;
    from_bytes(&bytes, path.file_name().and_then(|n| n.to_str()), opts)
}

/// 读内存里的字节。`name` 是文件名（带扩展名），用来认格式；没有就只看开头。
pub fn from_bytes(bytes: &[u8], name: Option<&str>, opts: &Options) -> Result<Document, Error> {
    if bytes.len() as u64 > opts.max_bytes {
        return Err(Error::TooLarge {
            limit: opts.max_bytes,
        });
    }
    let doc = match detect(name, bytes)? {
        Format::Text => text::read(bytes, opts),
        Format::Markdown => markdown::read(bytes, opts),
        Format::Subtitles => subtitles::read(bytes, opts),
        Format::Rtf => rtf::read(bytes, opts),
        Format::Epub => epub::read(bytes, opts),
    }?;
    Ok(with_keys(doc))
}

/// 每个单元填上段落的稳定编号（`Unit::key`）。
fn with_keys(mut doc: Document) -> Document {
    let keys = engine_core::stable_id::assign(doc.units.iter().map(|u| u.text.as_str()));
    for (u, k) in doc.units.iter_mut().zip(keys) {
        u.key = k;
    }
    doc
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn version_matches_manifest() {
        assert_eq!(VERSION, "1.7.1");
    }

    #[test]
    fn size_limit() {
        let opts = Options {
            max_bytes: 4,
            ..Options::default()
        };
        assert_eq!(
            from_bytes(b"12345", Some("a.txt"), &opts).unwrap_err(),
            Error::TooLarge { limit: 4 }
        );
    }

    #[test]
    fn cancelled_before_reading() {
        let opts = Options::default();
        opts.cancel.cancel();
        assert_eq!(
            from_bytes(b"abc", Some("a.txt"), &opts).unwrap_err(),
            Error::Cancelled
        );
    }
}
