//! 代码生成的演示文稿样本。所有部件和 ZIP 时间固定。
mod base;
mod objects;
mod readback;
mod report;
mod shows;
mod variants;

pub use report::report;
pub use shows::shows;
pub use variants::{alternate, groups, legacy_comments, long, masters, strict, template, wide43};

/// 全部样本，文件名相对于 samples/out。
/// 清单例子插的那张图（写成 `samples/out/tidal.png`）。
pub fn picture() -> Vec<u8> {
    objects::tide()
}

pub fn all() -> Vec<(&'static str, Vec<u8>)> {
    let mut samples = vec![
        ("report.pptx", report()),
        ("overflow.pptx", overflow()),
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
    ];
    samples.extend(readback::variants());
    samples
}

pub fn overflow() -> Vec<u8> {
    let mut deck = base::Deck::new(1, 1280);
    deck.slide(
        3,
        &objects::rectangle(3, "太小的框", [100, 100, 100, 40], &"字".repeat(200)),
        "",
        base::OVR,
        "",
    );
    deck.finish(false, false, false, "", "")
}
