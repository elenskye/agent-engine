//! 调用方默认开关（engine-core 的设计 §14.2），后面的规则优先。

use engine_core::callers::{Rule, Target};

const EXTERNAL: &[&str] = &["claude", "chatgpt", "gemini", "agy", "muse", "other"];

pub const RULES: &[Rule<'static>] = &[
    Rule {
        callers: &["pith"],
        target: Target::Engine("web"),
        on: false,
    },
    Rule {
        callers: &["pomelo"],
        target: Target::Writes,
        on: false,
    },
    Rule {
        callers: &["pomelo"],
        target: Target::Engine("excel"),
        on: true,
    },
    Rule {
        callers: &["pomelo"],
        target: Target::Tools(&[
            "word_edit",
            "word_create",
            "word_table",
            "word_comment",
            "word_revise",
            "word_fill",
            "word_image",
            "word_update",
        ]),
        on: true,
    },
    // 读回只给 Pith 排出的报告用（站主 2026-12-14 定：Pomelo 默认不给）；
    // 新搜索 Pomelo 默认不用，它用 web_tavily（站主 2026-12-12 定）
    Rule {
        callers: &["pomelo"],
        target: Target::Tools(&["word_readback", "web_search"]),
        on: false,
    },
    Rule {
        callers: EXTERNAL,
        target: Target::Metered,
        on: false,
    },
    Rule {
        callers: EXTERNAL,
        target: Target::Tools(&["web_fetch"]),
        on: true,
    },
];
