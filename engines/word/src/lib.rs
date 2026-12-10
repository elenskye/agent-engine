//! engine-word：给 Agent 用的 Word 引擎（App 经 `engine` 命令调工具，也直接链这个包）。
//!
//! 设计见 `docs/design.md`，工具包的接线见 `docs/toolkit.md`。各模块：
//!
//! - `tools`：工具包（21 个 `word_*` 工具，engine-core 的格式）；外壳一部分在 `tool_*.rs`
//! - `document`：`Document::open`（不是 docx、损坏、加了密码分开报）、`sniff`（认格式）；`legacy`：.doc、.rtf、.odt、Pages 只读文字
//! - `read`：按段落编号读给模型，带格式标记；脚注、页眉页脚、批注分开列
//! - `find`：统一的 find（engine-core 的 `Finder`），位置是 `WordLoc`
//! - `outline`：结构摘要（段落、样式用量、分节、表格）、`doc_text`、排版计划的预览
//! - `neutral`、`create`：中性文档（`neutral::from_markdown` 从 Markdown 来）和把它写成 .docx
//! - `edit`：改几段的字，只改不同的字，别的原样；能写成修订（`edit_track`，核对在 `verify_track`）
//! - `comments`：批注；`revisions`、`revise`：列、接受、拒绝修订（核对在 `verify_revisions`）
//! - `compare`：两份 .docx 对比，新稿为底、不同写成修订，另交改动清单
//! - `clean`：清稿（修订、批注、隐藏文字、作者和元数据），`verify_clean` 是独立核对
//! - `spec`、`plan`：排版规范（可序列化）和这一份文档的排版计划；`format`：按规范和计划排版，只改格式不改字；
//!   `structure`：结构类排版（页眉、页码、三线表……）；`style`：改样式和页面；`toc`、`numbering`、`equation_numbers`、
//!   `table_note_style`：排版用的零件
//! - `verify`、`verify_structure`、`verify_extras`：用另一个解析器抽取文字和结构比对前后，核对排版是否生效
//! - `checks`、`wordcount`：只检查不改的项（字数、个数、按章编号）；`report`：排版报告（中文 Markdown）
//! - `math`：公式读成 LaTeX、LaTeX 写成公式，`math::edit` 插入、换、删、改编号
//! - `caption`：认题注、照文档的写法写新的；`fields`：重算 `SEQ`、`STYLEREF`、`REF`、`NOTEREF`，插域、包书签、列书签
//! - `table_edit`：改表格；`images`：图片；`notes`：脚注尾注；`refs`：题注、书签、交叉引用、超链接；`fill`：照模板填
//! - `pages`：页图（借本机 Word 导出 PDF，交 engine-pdf 画）；`update`：借本机 Word 更新目录、页码和域，只把结果搬回原件
//! - `package`：.docx 的 OPC 压缩包，没改的部件按原压缩字节复制；`xml`：可编辑的 XML 树，没改的按原字节写回；
//!   `patch`：改文件的工具共用的局部改动（定位、切 run、部件和关系、新 id）
//! - `preview`：逐段前后对照，写文件的工具共用的收尾和 `check_only`；`origin`：每条对照对回请求里的哪一项
//! - `samples`（feature `samples`）：代码生成的样本文档

pub mod caption;
pub mod checks;
pub mod clean;
pub mod comments;
pub mod compare;
pub mod create;
pub mod document;
pub(crate) mod dom;
pub mod edit;
pub mod equation_numbers;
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
pub mod table_note_style;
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
        assert_eq!(super::VERSION, "1.2.0");
    }
}
