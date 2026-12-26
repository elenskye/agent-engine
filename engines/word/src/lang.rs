//! 引擎自己写进文档的几个字用什么语言（目录标题、没有标题时目录里的一句、图片在选择窗格里的名字、文末「出处」）。
//! 只管文档里的字：给用户看的报告、提醒照旧中文，样式名不变。

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Lang {
    /// 中文
    #[default]
    Zh,
    /// 英文
    En,
}

impl Lang {
    fn pick(self, zh: &'static str, en: &'static str) -> &'static str {
        match self {
            Lang::Zh => zh,
            Lang::En => en,
        }
    }

    /// 新建文档的目录标题
    pub fn contents(self) -> &'static str {
        self.pick("目录", "Contents")
    }

    /// 目录里一条都没有时写的一句
    pub(crate) fn no_headings(self) -> &'static str {
        self.pick(
            "（没有标题；在 Word 里更新域后显示目录）",
            "(No headings; update the field in Word to display the contents.)",
        )
    }

    /// 图片的名字，后面接「 1」
    pub(crate) fn picture(self) -> &'static str {
        self.pick("图片", "Picture")
    }

    /// 文末列来源的一节
    pub(crate) fn sources(self) -> &'static str {
        self.pick("出处", "Sources")
    }

    /// Markdown 里的图片留成的字
    pub(crate) fn image_note(self, alt: &str) -> String {
        match (self, alt.is_empty()) {
            (Lang::Zh, true) => "[图]".into(),
            (Lang::Zh, false) => format!("[图：{alt}]"),
            (Lang::En, true) => "[Image]".into(),
            (Lang::En, false) => format!("[Image: {alt}]"),
        }
    }
}
