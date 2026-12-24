//! engine-ppt：演示文稿引擎。[`Document::open`] 读一份 .pptx（.pptm、.potx、Strict 也读），[`Deck`] 是求值后的
//! 语义模型。设计见 `docs/design.md`，决定见 `docs/decisions.md`。

mod build;
pub mod check;
mod document;
pub mod edit;
mod error;
pub mod find;
mod mce;
pub mod model;
pub mod office;
mod pkg;
pub mod read;
pub mod readback;
#[cfg(feature = "samples")]
pub mod samples;
mod sniff;
mod sys;
pub mod template;
pub mod tools;
pub mod verify;
mod xml;

pub use document::{Document, Limits, Open};
pub use error::{Error, Result};
pub use model::Deck;
pub use sniff::{Format, OldFormat};

/// 引擎的版本（整个仓库一个）。
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

#[cfg(test)]
mod tests {
    #[test]
    fn version() {
        assert_eq!(crate::VERSION, "1.7.1");
    }
}
