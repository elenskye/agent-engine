//! engine-word：Peck、Pith、Pomelo 共用的 Word 引擎。
//!
//! v0.2.0「底子与读」；v0.3.0「生成与润色」；v0.4.0「排版与样式」；v0.5.0「批注、表格、图片、公式、页图」在做。设计见 `docs/design.md`，版本见 `ROADMAP.md`，工具包的接线见 `docs/toolkit.md`。
//!
//! - `tools`：给 Agent 的工具包（`word_read`、`word_outline`、`word_find`、`word_create`，engine-core 的格式）；命令行 `engine-word`
//! - `compare`（1.2.0）：两份 .docx 对比，新稿为底、不同写成修订，另交改动清单（`word_compare`）
//! - `edit`（v0.3）：润色写回，只改不同的字，别的原样；写出前读回核对。1.2.0 起能写成 Word 的修订（`apply_with`），
//!   `verify_track` 是它的独立核对
//! - `neutral`、`create`（v0.3）：中性文档（`neutral::from_markdown` 从 Markdown 来），和把它写成 .docx（样子：素净、App 交的字体颜色、模板）
//! - `document`：`Document::open`（不是 docx、损坏、加了密码分开报）、`sniff`（认格式）
//! - `read`：按段落编号读给模型，带格式标记；脚注、页眉页脚、批注分开列
//! - `find`：统一的 find（engine-core 的 `Finder`），位置是 `WordLoc`
//! - `outline`：结构摘要（段落、样式用量、分节、表格）、`doc_text`、排版计划的预览
//! - `verify`：用另一个解析器抽取各部件的文字和结构，比对前后；核对规范是否生效、受保护分节的外观、段前分页、自带缩进（v0.4）；`verify_all` 是排版结果的全部核对，结构类的在 `verify_structure`
//! - `legacy`：.doc、.rtf、.odt、Pages 只读文字（借 macOS 的 textutil 和 Pages）；`legacy::open` 认格式后打开
//! - `spec`、`plan`（v0.4）：排版规范（学校要求，可序列化）和这一份文档的排版计划（样式映射、按文字认的题注、受保护的分节、分区）
//! - `format`（v0.4）：按规范和计划排版，只改格式不改文字；`structure`：结构类排版（页眉、页码、三线表……，Phase 3 搬）
//! - `style`（v0.4）：改样式和页面（`word_style`），冲突的直接格式照 `format` 的规矩清掉，写出前核对
//! - `caption`（1.2.0 第 11 期）：题注：认文档里的表题、图题，照它们的写法写新的（`SEQ` 域或普通字），`word_table`、`word_image` 共用
//! - `fields`（1.2.0 第 12 期）：引擎重算 `SEQ`、`STYLEREF`、`REF`、`NOTEREF` 的结果（`refresh`）；插域、包书签、列书签的零件
//! - `checks`（v0.4）：只检查不改的项（摘要字数、关键词个数、参考文献条数、图表按章编号、全文字数）；`report`：排版报告（中文 Markdown）
//! - `math`（v0.5）：公式读成 LaTeX（OMML → 树 → LaTeX），列出全文的公式（`math::list`），嵌入对象的公式列出来
//!   （1.2.0）LaTeX 写成公式（LaTeX → 树 → OMML，`math::compile` 写完读回自查），`math::edit` 插入、换、删、改编号
//! - `clean`（1.2.0 第 10 期）：清稿（`word_clean`）：接受或拒绝全部修订、删批注、去掉隐藏文字、清作者和元数据，`verify_clean` 是它的独立核对
//! - `package`：.docx 的 OPC 压缩包，没改的部件按原压缩字节复制
//! - `patch`（v0.5）：改文件的新工具共用的局部改动：按段落编号定位、段内按字切 run、几处改动一起写、部件和关系、不重的新 id、写出前核对
//! - `xml`：可编辑的 XML 树，没改的标签和文字按原字节写回
//! - `preview`（1.2.0 第 10 期）：逐段前后对照（改前、改后按容器对齐段落），写文件的工具共用的收尾和 `check_only`
//! - `images`（1.2.0 第 11 期）：图片：列出（`word_outline` 的 `images`）、换、插、删（`word_image`），`images::check` 是它的独立核对
//! - `notes`（1.2.0 第 12 期）：脚注、尾注的加、改、删（`word_note`），显示号照 Word 的编号格式，`notes::check` 是独立核对
//! - `fill`（1.2.0 第 12 期）：照模板填（`word_fill`）：`{{key}}` 占位、区块、内容控件，或照第 N 段的样子写一串行
//! - `refs`（1.2.0 第 12 期）：题注、书签、交叉引用、超链接（`word_ref`），列在 `word_outline`，`refs::check` 是独立核对
//! - `pages`（1.2.0 第 13 期）：页图（`word_pages`）：借本机 Word 在槽位里导出 PDF，交 engine-pdf 画；没装 Word 用快速查看的第一页缩略图
//! - `update`（1.2.0 第 13 期）：借本机 Word 更新目录、页码和域，只把结果搬回原件（`word_update`）；.doc 这类转成 .docx
//! - `samples`（feature `samples`）：代码生成的样本文档

pub mod caption;
pub mod checks;
pub mod clean;
pub mod comments;
pub mod compare;
pub mod create;
pub mod document;
pub mod edit;
pub mod equations;
pub mod error;
pub mod fields;
pub mod fill;
pub mod find;
pub mod format;
pub mod images;
pub mod legacy;
pub mod math;
pub mod neutral;
pub mod notes;
pub(crate) mod numbering;
pub(crate) mod op_fields;
pub(crate) mod origin;
pub mod outline;
pub mod package;
pub mod pages;
pub mod patch;
pub mod plan;
pub mod preview;
pub mod read;
pub mod refs;
pub mod report;
pub mod revise;
pub mod revisions;
#[cfg(feature = "samples")]
pub mod samples;
pub mod spec;
pub mod structure;
pub mod style;
pub mod table_edit;
pub mod table_notes;
pub mod toc;
mod tool_clean;
mod tool_compare;
mod tool_fill;
mod tool_image;
mod tool_note;
mod tool_pages;
mod tool_ref;
mod tool_table;
mod tool_update;
pub mod tools;
pub mod update;
pub mod verify;
pub(crate) mod verify_clean;
pub mod verify_extras;
pub(crate) mod verify_revisions;
pub mod verify_structure;
pub(crate) mod verify_track;
pub mod wordcount;
pub mod xml;

pub use document::{Document, sniff};
pub use edit::{Edit, Edited};
pub use engine_core::{Cancel, Cancelled};
pub use error::{Error, Format, Result};
pub use find::{Scope, WordLoc};
pub use read::{ReadOptions, Reading, View};

/// 引擎版本，和 `Cargo.toml` 一致。
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

pub const NS_W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
pub const NS_M: &str = "http://schemas.openxmlformats.org/officeDocument/2006/math";
pub const NS_R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
pub const NS_A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
pub const NS_V: &str = "urn:schemas-microsoft-com:vml";

#[cfg(test)]
mod tests {
    #[test]
    fn version_matches_manifest() {
        assert_eq!(super::VERSION, "1.1.1");
    }
}
