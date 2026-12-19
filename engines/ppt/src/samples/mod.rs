//! 代码生成的演示文稿样本。所有部件和 ZIP 时间固定。
mod base;
mod objects;
mod report;
mod shows;
mod variants;

pub use report::report;
pub use shows::shows;
pub use variants::{alternate, groups, legacy_comments, long, masters, strict, template, wide43};

/// 全部样本，文件名相对于 samples/out。
pub fn all() -> Vec<(&'static str, Vec<u8>)> {
    vec![
        ("report.pptx", report()),
        ("shows.pptx", shows()),
        ("groups.pptx", groups()),
        ("masters.pptx", masters()),
        ("legacy-comments.pptx", legacy_comments()),
        ("alternate.pptx", alternate()),
        ("strict.pptx", strict()),
        ("long.pptx", long()),
        ("wide43.pptx", wide43()),
        ("template.potx", template()),
        ("default.pptx", crate::template::builtin().to_vec()),
    ]
}
