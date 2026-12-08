//! 公式的树（设计稿 §12.2）：读（OMML → 树 → LaTeX）和写（LaTeX → 树 → OMML）共用。
//!
//! 一个公式是一串元素（`Row`）；每种元素对应 OMML 的一种对象，字段名照 OMML 的意思起。

use super::symbols::Font;

/// 一串元素（OMML 的 `m:e`、`m:num`……）
pub type Row = Vec<Node>;

/// 普通字的粗、斜（OMML `m:sty`）
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Weight {
    /// 默认：字母斜体，数字、符号正体（`m:sty` 不写或 `i`）
    #[default]
    Italic,
    /// 正体（`p`）
    Plain,
    /// 粗体（`b`）
    Bold,
    /// 粗斜体（`bi`）
    BoldItalic,
}

/// 普通字的样式
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Style {
    pub font: Font,
    pub weight: Weight,
}

/// 正文字的粗、斜（`\textbf`、`\textit`；Word 写在 `w:rPr` 的 `w:b`、`w:i`）
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Prose {
    pub bold: bool,
    pub italic: bool,
}

/// 矩阵一列的对齐（OMML `m:mcJc`；`array` 的列格式 `l c r`）
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ColJc {
    Left,
    #[default]
    Center,
    Right,
}

/// 分数的样子（OMML `m:type`）
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FracKind {
    /// 上下、带分数线（`bar`）
    #[default]
    Bar,
    /// 斜分数（`skw`）
    Skewed,
    /// 线性 a/b（`lin`）
    Linear,
    /// 上下、没有分数线（`noBar`，二项式系数这类）
    NoBar,
}

/// 公式里的一个元素
#[derive(Clone, Debug, PartialEq)]
pub enum Node {
    /// 一串普通字（数字、字母、符号），同一种样式（`m:r`）
    Run { text: String, style: Style },
    /// 正文字（`m:nor`，或公式里的 `w:r`）：LaTeX 的 `\text`、`\textbf`、`\textit`
    Text(String, Prose),
    /// 分数（`m:f`）
    Frac { kind: FracKind, num: Row, den: Row },
    /// 上标、下标、上下标（`m:sSup`、`m:sSub`、`m:sSubSup`）
    Scripts {
        base: Row,
        sub: Option<Row>,
        sup: Option<Row>,
    },
    /// 左上下标（`m:sPre`）
    Pre { sub: Row, sup: Row, base: Row },
    /// 根号（`m:rad`）；不显示次数时 `degree` 是 None
    Root { degree: Option<Row>, body: Row },
    /// 大型运算符：求和、积分……（`m:nary`）；`under_over`：上下限在符号上下（不然在右边）
    Nary {
        op: char,
        sub: Option<Row>,
        sup: Option<Row>,
        under_over: bool,
        body: Row,
    },
    /// 括号（`m:d`）：`open`、`close` 是 None 时那一边不画；几项之间是 `sep`
    Delim {
        open: Option<char>,
        close: Option<char>,
        sep: char,
        items: Vec<Row>,
    },
    /// 矩阵（`m:m`）：每行每格；`cols` 是每列的对齐，空的是全居中（`matrix` 这类），不然是 `array` 的列格式
    Matrix {
        rows: Vec<Vec<Row>>,
        cols: Vec<ColJc>,
    },
    /// 方程组、对齐的几行（`m:eqArr`）；行里的 `&` 是对齐点
    Lines { rows: Vec<Row> },
    /// 函数（`m:func`）：函数名、自变量
    Func { name: Row, body: Row },
    /// 重音（`m:acc`）：帽、波浪、点、箭头……（`chr` 是组合附加符号）
    Accent { chr: char, body: Row },
    /// 上划线、下划线（`m:bar`）
    Bar { top: bool, body: Row },
    /// 上下括号、箭头（`m:groupChr`）
    Group { chr: char, top: bool, body: Row },
    /// 下限（`m:limLow`）：`\lim_{x \to 0}`
    Under { body: Row, lim: Row },
    /// 上限（`m:limUpp`）
    Over { body: Row, lim: Row },
    /// 方框（`m:borderBox`）
    Boxed(Row),
    /// 箭头上写字（`m:box` 带 `m:opEmu`、里面是箭头在下的 `m:groupChr`）：`\xrightarrow{…}`、`\xleftarrow{…}`
    Arrow { chr: char, body: Row },
    /// 不画框的组（`m:box`）：只是把几样东西当一个
    Bundle(Row),
    /// 占位、不显示（`m:phant`）
    Phantom(Row),
    /// 换行（公式里的 `w:br`）
    Break,
    /// 认不出的元素（元素名）：写成 `\text{?}`，记进 unsure
    Unknown(String),
}
