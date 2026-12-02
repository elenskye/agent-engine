//! 读出来的文档：格式、元数据、目录、按原文顺序的单元。读完就是普通数据，可以跨线程。

use std::ops::Range;

use serde::Serialize;

use crate::loc::{self, Loc};
use crate::{Cancel, Source};

/// 文件大小的默认上限：200 MB。
pub const DEFAULT_MAX_BYTES: u64 = 200 * 1024 * 1024;

/// 文件格式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum Format {
    Text,
    Markdown,
    Subtitles,
    Rtf,
    Epub,
}

impl Format {
    /// 给人看的名字。
    pub fn label(self) -> &'static str {
        match self {
            Format::Text => "纯文本",
            Format::Markdown => "Markdown",
            Format::Subtitles => "字幕",
            Format::Rtf => "RTF",
            Format::Epub => "EPUB",
        }
    }
}

/// 读的选项。
#[derive(Debug, Clone)]
pub struct Options {
    /// 强制按这个编码读（WHATWG 的编码名，如 `gbk`、`big5`、`utf-16le`）；`None` 就自己认。
    pub encoding: Option<String>,
    /// 文件大小上限（字节），超了报 `TooLarge`。
    pub max_bytes: u64,
    /// 读的时候逐单元查。
    pub cancel: Cancel,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            encoding: None,
            max_bytes: DEFAULT_MAX_BYTES,
            cancel: Cancel::default(),
        }
    }
}

/// 一份读完的文档。
#[derive(Debug, Clone, Serialize)]
pub struct Document {
    pub format: Format,
    pub meta: Meta,
    /// 目录树（Markdown 的标题、EPUB 的目录、txt 认出来的章回）；别的 txt 和字幕是空的。
    pub outline: Vec<OutlineItem>,
    /// 按原文顺序的单元；读和 find 都用它。
    pub units: Vec<Unit>,
}

impl Document {
    /// 字数：所有单元里不算空白的字。
    pub fn chars(&self) -> usize {
        self.units.iter().map(Unit::chars).sum()
    }

    /// 注释引用指的是哪个单元（EPUB，v0.4.0）：`target` 里那份正文、带那个 id 的单元；它没有字（id 记在空块上）就取同一份正文里
    /// 后面第一个有字的。没有指向、找不到是 `None`。
    pub fn note_target(&self, r: &NoteRef) -> Option<usize> {
        let (file, id) = r.target.split_once('#')?;
        let in_file = |u: &Unit| matches!(&u.loc, Loc::Epub { file: f, .. } if f == file);
        let at = self
            .units
            .iter()
            .position(|u| in_file(u) && u.ids.iter().any(|a| a.id == id))?;
        self.units[at..]
            .iter()
            .take_while(|u| in_file(u))
            .position(|u| u.chars() > 0)
            .map(|p| at + p)
    }
}

/// 元数据。没有的项是 `None` 或空。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Meta {
    pub title: Option<String>,
    pub creators: Vec<String>,
    pub language: Option<String>,
    pub publisher: Option<String>,
    pub date: Option<String>,
    pub identifier: Option<String>,
    /// 书的全部标识（EPUB：OPF 里每个 `dc:identifier` 原样、按出现的顺序，ISBN、UUID、豆瓣号都在这里，v0.4.0）。
    /// `identifier` 是 `unique-identifier` 指的那一个。别的格式是空的。
    pub identifiers: Vec<String>,
    /// 文字的编码；EPUB、RTF 是 `None`（容器或系统自己管）。
    pub encoding: Option<Encoding>,
    /// 原文用的换行；没有换行是 `None`。读出来的文字一律统一成 `\n`。
    pub newline: Option<Newline>,
    /// Markdown 开头的 front matter（不进单元）。
    pub front_matter: Option<FrontMatter>,
    /// EPUB 的页码从哪来；没有页码表是 `None`。
    pub page_source: Option<PageSource>,
    /// 文件大小（字节）。
    pub bytes: u64,
    /// 行数（统一换行后；文末的换行不另算一行）。EPUB 是 0。
    pub lines: u32,
    /// Markdown 正文里的 `#标签`（照 Pomelo 的规则，代码里的不算），去重、按出现顺序。
    pub tags: Vec<String>,
    /// 目录是按章回标题认出来的（txt：单独一行的「第X回」「Chapter N」……），不是文件自己写的。
    pub outline_guessed: bool,
    /// 读的时候跳过或没对上的东西（EPUB：读不到的正文、指向找不到的文件的页码），一条一句中文。
    pub warnings: Vec<String>,
}

/// 编码（`Encoding`、`DetectedBy`、`Newline`）v0.3 起是 engine-core 的（feature `encoding`），JSON 和 v0.2 一样。
pub use engine_core::encoding::{DetectedBy, Encoding, Newline};

/// Markdown 开头的 front matter。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct FrontMatter {
    /// 原样的内容（不含上下的 `---`）。
    pub raw: String,
    /// 顶层的 `键: 值`（只取单行的标量，顺序照原文）；读不懂的不列，看 `raw`。
    pub fields: Vec<Field>,
    /// 原文的起止行（含上下的 `---`）。
    pub first: u32,
    pub last: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Field {
    pub key: String,
    pub value: String,
}

/// EPUB 的页码从哪来（`docs/design.md` §3.3 第 4 步的顺序）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum PageSource {
    /// EPUB 3 nav 的 `page-list`。
    Nav,
    /// EPUB 2 的 `page-map.xml`。
    PageMap,
    /// ncx 的 `pageList`。
    Ncx,
    /// 正文里的分页锚点。
    Anchors,
}

impl PageSource {
    /// 给人看的名字。
    pub fn label(self) -> &'static str {
        match self {
            PageSource::Nav => "EPUB 3 的 page-list",
            PageSource::PageMap => "page-map.xml",
            PageSource::Ncx => "ncx 的 pageList",
            PageSource::Anchors => "正文里的分页锚点",
        }
    }
}

/// 目录的一项。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct OutlineItem {
    pub title: String,
    /// 层级，从 1 起。
    pub level: u8,
    pub loc: Loc,
    pub children: Vec<OutlineItem>,
}

/// 一个单元：一段、一个标题、一个代码块、一条字幕……按原文顺序排。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Unit {
    pub loc: Loc,
    pub kind: UnitKind,
    /// 原样的文字（只统一了换行）。
    pub text: String,
    pub source: Source,
    /// EPUB 段内的分页点。
    pub breaks: Vec<PageBreak>,
    /// 原文里的标识：EPUB 的 id（回跳、注释用）、vtt 字幕的 cue id。
    pub ids: Vec<Anchor>,
    /// EPUB 的注释引用（标记不进 `text`）。
    pub noterefs: Vec<NoteRef>,
    /// Markdown 里的链接：柚子链接、嵌入、普通链接、图片和附件。
    pub links: Vec<Link>,
    /// EPUB 的 HTML 线索（App 判断正文、旁注、注释用）；别的格式是 `None`。
    pub html: Option<HtmlHints>,
    /// 段落的稳定编号：按这个单元自己的字算的 8 个字母数字（engine-core 的 `stable_id`），
    /// 文件别处改了、重读以后不变；一份文件里同样的字照先后加 `-2`、`-3`。`open`、`from_bytes` 读完填上。
    pub key: String,
    /// EPUB 的图（`<img>`，v0.4.0）：在 `text` 里的位置、压缩包里的路径、`alt`。只有图、没有字的块，图记在下一个单元的开头
    /// （常是图注）；一份正文末尾的记在最后一个单元的末尾。取图的字节用 [`crate::epub_entry`]。别的格式是空的
    /// （Markdown 的图在 `links` 里）。
    pub images: Vec<ImageRef>,
}

/// 单元里的一张图（v0.4.0）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ImageRef {
    /// 在 `text` 里的字节位置。
    pub at: usize,
    /// 压缩包里的完整路径（照正文文件补全了相对路径）。
    pub src: String,
    /// `alt` 原样（去掉首尾空白），没写是空的。
    pub alt: String,
}

impl Unit {
    /// 只有位置、种类和文字的单元，其余为空。
    pub fn new(loc: Loc, kind: UnitKind, text: impl Into<String>) -> Self {
        Self {
            loc,
            kind,
            text: text.into(),
            source: Source::Text,
            breaks: vec![],
            ids: vec![],
            noterefs: vec![],
            links: vec![],
            html: None,
            key: String::new(),
            images: vec![],
        }
    }

    /// 不算空白的字数。
    pub fn chars(&self) -> usize {
        self.text.chars().filter(|c| !c.is_whitespace()).count()
    }

    /// 这个单元占了哪几页（EPUB 的页码表，v0.4.0）：开头所在的页到段内最后一个分页点，「110」「110–111」；没有页码是 `None`。
    pub fn page_span(&self) -> Option<String> {
        let start = match &self.loc {
            Loc::Epub { page, .. } => page.clone(),
            _ => None,
        }
        .or_else(|| {
            self.breaks
                .first()
                .filter(|b| b.at == 0)
                .map(|b| b.page.clone())
        });
        let end = self.breaks.last().map(|b| b.page.clone());
        match (start, end) {
            (Some(a), Some(b)) if a != b => Some(format!("{a}–{b}")),
            (Some(a), _) => Some(a),
            (None, Some(b)) => Some(b),
            (None, None) => None,
        }
    }

    /// 单元文字里一个字节区间的位置（txt 精确到行，EPUB 的页码按区间前最近的分页点）。
    pub fn locate(&self, range: Range<usize>) -> Loc {
        loc::narrow(&self.loc, &self.text, &self.breaks, range)
    }
}

/// 单元的种类。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
#[non_exhaustive]
pub enum UnitKind {
    Paragraph,
    Heading {
        level: u8,
    },
    Code,
    Table,
    ListItem,
    Quote,
    Cue,
    /// 提示框：Markdown 的 `> [!NOTE]` 等五种。
    Callout {
        callout: CalloutKind,
    },
}

/// 提示框的种类（GFM 和 Bear 的五种）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum CalloutKind {
    Note,
    Tip,
    Important,
    Warning,
    Caution,
}

impl CalloutKind {
    /// 原文的写法：`NOTE`、`TIP`……（不分大小写）。
    pub fn parse(s: &str) -> Option<CalloutKind> {
        Some(match s.to_ascii_uppercase().as_str() {
            "NOTE" => CalloutKind::Note,
            "TIP" => CalloutKind::Tip,
            "IMPORTANT" => CalloutKind::Important,
            "WARNING" => CalloutKind::Warning,
            "CAUTION" => CalloutKind::Caution,
            _ => return None,
        })
    }

    /// 给人看的名字（照 Pomelo `bear.ts` 的 `CALLOUTS`）。
    pub fn label(self) -> &'static str {
        match self {
            CalloutKind::Note => "备注",
            CalloutKind::Tip => "提示",
            CalloutKind::Important => "重要",
            CalloutKind::Warning => "注意",
            CalloutKind::Caution => "小心",
        }
    }
}

/// 段内分页点：`at` 是 `text` 里的字节位置。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct PageBreak {
    pub at: usize,
    pub page: String,
}

/// 原文里的标识和它在 `text` 里的字节位置。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Anchor {
    pub id: String,
    pub at: usize,
}

/// 注释引用：标记（如「1」「*」）、在 `text` 里的字节位置、指向（压缩包里的文件名#id；没有链接时是空的）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct NoteRef {
    pub at: usize,
    pub marker: String,
    pub target: String,
}

/// 单元里的一个链接（Markdown）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Link {
    /// 在 `text` 里的字节位置（链接记号的开头）。
    pub at: usize,
    pub kind: LinkKind,
    /// 指向，原样（转义去掉）：柚子链接是 `模块名/名字` 或文章标题，Markdown 链接、图片是地址或相对路径。
    pub target: String,
    /// 显示的字：柚子链接 `|` 后面的字（没有就是名字），Markdown 链接的字，图片的说明。
    pub text: String,
}

/// 链接的种类。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum LinkKind {
    /// 柚子链接 / 双链：`[[目标]]`、`[[目标|字]]`。
    Wiki,
    /// 嵌入：`![[目标]]`。
    Embed,
    /// Markdown 链接：`[字](地址)`、`<地址>`。
    Link,
    /// 图片或附件：`![说明](路径)`。
    Image,
}

/// EPUB 一块的 HTML 线索（照 Pith concept-engine 的 `Block`）：哪块是正文、旁注、注释、导读由 App 判断。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct HtmlHints {
    /// 块元素的名字：`p`、`h2`、`blockquote`、`li`、`td`、`table`……；只有分页点、没有字的块是 `#page`。
    pub tag: String,
    /// 外层的元素（由外到里，不含自己）。
    pub ancestors: Vec<String>,
    /// 自己和外层元素的 `epub:type` / `role`（小写，由外到里）。
    pub semantics: Vec<String>,
    /// 整块是粗体或链接（中文书的章名常是这种 `<p>`）。
    pub emphatic: bool,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn assert_send_sync<T: Send + Sync>() {}

    #[test]
    fn document_crosses_threads() {
        assert_send_sync::<Document>();
        assert_send_sync::<Options>();
    }

    #[test]
    fn chars_skip_whitespace() {
        let u = Unit::new(
            Loc::Lines { first: 1, last: 2 },
            UnitKind::Paragraph,
            "　　你好，\nworld ",
        );
        assert_eq!(u.chars(), 8);
    }

    #[test]
    fn unit_serializes_flat() {
        let u = Unit::new(
            Loc::Lines { first: 3, last: 3 },
            UnitKind::Heading { level: 2 },
            "标题",
        );
        let v = serde_json::to_value(&u).unwrap();
        assert_eq!(
            v["loc"],
            serde_json::json!({ "kind": "lines", "first": 3, "last": 3 })
        );
        assert_eq!(
            v["kind"],
            serde_json::json!({ "kind": "heading", "level": 2 })
        );
        assert_eq!(v["source"], "text");
    }

    #[test]
    fn encoding_labels() {
        let e = Encoding {
            name: "GBK".into(),
            by: DetectedBy::Guess,
            bom: false,
            replaced: 0,
        };
        assert!(e.guessed());
        assert_eq!(e.label(), "GBK（猜的）");
        let e = Encoding {
            name: "UTF-8".into(),
            by: DetectedBy::Valid,
            bom: false,
            replaced: 0,
        };
        assert!(!e.guessed());
        assert_eq!(e.label(), "UTF-8");
    }
}
