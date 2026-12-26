//! 语义模型的类型：求值后的一份稿。读、找、体检、读回、指纹都只看它，不看 XML。
//!
//! 每个属性分三样（`docs/design.md` §2）：求值后的值和它写在哪一层（[`Sourced`]）；自动排版的结果单独放
//! （[`AutoFit`] 的 `scale`、`line_cut`），不和设计值混。长度一律 EMU，字号是百分之一磅，角度是六万分之一度，
//! 百分比是十万分之一：都和文件里的单位一样，不换算、不丢精度。

use serde::Serialize;
use std::collections::BTreeMap;

/// 一个属性：求值后的值，和它写在哪一层。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Sourced<T> {
    pub value: T,
    pub from: Layer,
}

/// 属性写在哪一层，从近到远。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Layer {
    /// 直接写在这一段、这几个字、这个元素上（相对于当前这个元素）。
    Direct,
    /// 元素自己的 `a:lstStyle`。
    Shape,
    Layout,
    Master,
    /// 母版的标题、正文、其他文字样式（`p:txStyles`）。
    MasterText,
    /// 演示文稿的 `p:defaultTextStyle`。
    Presentation,
    /// 元素的 `p:style`（引用主题的字体、颜色）。
    ShapeStyle,
    TableStyle,
    Theme,
    /// 哪一层都没写，用规范的默认值。
    Default,
}

/// 一份演示文稿。
#[derive(Debug, Clone, Serialize)]
pub struct Deck {
    /// 页的宽、高。
    pub size: Size,
    pub masters: Vec<Master>,
    /// 照放映的先后；第几页就是下标加一，隐藏的也算。
    pub pages: Vec<Page>,
    pub sections: Vec<Section>,
    /// 自定义放映。
    pub shows: Vec<Show>,
    /// 用的是 Strict Open XML 的命名空间。
    pub strict: bool,
    /// 读的时候碰到的、要告诉用户的事（缺部件、读不懂的图表……），一句中文一条。
    pub warnings: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Size {
    pub width: i64,
    pub height: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Section {
    pub name: String,
    /// 第几页，照文件里的先后。
    pub pages: Vec<usize>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Show {
    pub name: String,
    pub pages: Vec<usize>,
}

/// 一套母版和它的版式、主题。
#[derive(Debug, Clone, Serialize)]
pub struct Master {
    /// `M1`：第几套母版。
    pub reference: String,
    /// 主题的名字。
    pub name: String,
    pub part: String,
    pub theme: Theme,
    pub background: Option<Sourced<Fill>>,
    pub styles: MasterStyles,
    pub elements: Vec<Element>,
    pub layouts: Vec<Layout>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Layout {
    /// `M1/L3`：第几套母版的第几个版式。
    pub reference: String,
    pub name: String,
    pub part: String,
    /// 文件里写的种类（`title`、`obj`、`twoObj`……）。
    pub kind: Option<String>,
    /// 是否画母版的背景图形。
    pub show_master_shapes: bool,
    /// 自己写的，没写就是母版的。
    pub background: Option<Sourced<Fill>>,
    pub elements: Vec<Element>,
}

/// 母版的 `p:txStyles`：每种一到九级，求值后的样子。哪一级没写也有一条（照 PowerPoint 的默认）。
#[derive(Debug, Clone, Default, Serialize)]
pub struct MasterStyles {
    pub title: Vec<LevelStyle>,
    pub body: Vec<LevelStyle>,
    pub other: Vec<LevelStyle>,
}

/// 一级文字的样式。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct LevelStyle {
    pub props: CharProps,
    pub align: Sourced<String>,
    pub margin_left: Sourced<i64>,
    pub indent: Sourced<i64>,
    pub line: Sourced<Spacing>,
    pub before: Sourced<Spacing>,
    pub after: Sourced<Spacing>,
    pub bullet: Sourced<Bullet>,
}

/// 填充，求值后的。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Fill {
    /// 写明不填。
    None,
    Solid(Color),
    /// 渐变：停点的位置（十万分之一）和颜色，照文件的先后。
    Gradient(Vec<(i64, Color)>),
    /// 图片：包里的部件；外链的是 `None`。
    Picture(Option<String>),
    /// 图案：样式名、前景、背景。
    Pattern {
        style: String,
        fore: Option<Color>,
        back: Option<Color>,
    },
    /// 写了，但颜色求不出来（未知的写法）。
    Unknown,
}

/// 主题：十二种颜色和两套字体。
#[derive(Debug, Clone, Serialize)]
pub struct Theme {
    pub part: String,
    pub name: String,
    /// `dk1`、`lt1`、`dk2`、`lt2`、`accent1`–`accent6`、`hlink`、`folHlink` → RGB。
    pub colors: Vec<(String, Rgb)>,
    pub major: ThemeFonts,
    pub minor: ThemeFonts,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct ThemeFonts {
    pub latin: String,
    pub ea: String,
    pub cs: String,
    /// 按文字配的字体（`Hans` → 某字体）。
    pub scripts: Vec<(String, String)>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Page {
    /// 第几页，从 1 起。
    pub number: usize,
    /// `p:sldId` 的 `id`。
    pub slide_id: u32,
    /// `p14:creationId`。
    pub creation_id: Option<u32>,
    pub part: String,
    /// 用的版式：`Deck::layout` 拿得到。
    pub layout: LayoutRef,
    pub hidden: bool,
    /// 是否画版式和母版的背景图形。
    pub show_master_shapes: bool,
    /// 看得见的背景：自己写的，没写就是版式的、母版的。
    pub background: Option<Sourced<Fill>>,
    /// 从底到上；组合的孩子在组合里面。
    pub elements: Vec<Element>,
    pub notes: Option<Notes>,
    pub comments: Vec<Comment>,
    /// 有动画（`p:timing` 里真有东西；空的不算）。
    pub animated: bool,
    /// 有切换效果。
    pub transition: bool,
}

/// `Deck::masters` 里的第几套、它的第几个版式（下标，从 0 起）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct LayoutRef {
    pub master: usize,
    pub layout: usize,
}

/// 元素的编号：组合里的是「组合编号/编号」（`6/4`），一层一个数。
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct ElementId(pub Vec<u32>);

#[derive(Debug, Clone, Serialize)]
pub struct Element {
    pub id: ElementId,
    pub name: String,
    /// 替代文字。
    pub alt: Option<String>,
    pub hidden: bool,
    /// `a16:creationId`，全 0 的当没有。
    pub creation_id: Option<String>,
    pub slot: Option<Slot>,
    /// 页面坐标里的位置。哪一层都没写的是 `None`（PowerPoint 当成 0×0，等于看不见）。
    pub frame: Option<Sourced<Frame>>,
    /// 组合里的元素：文件里写的、没换算的位置。
    pub own_frame: Option<Frame>,
    pub kind: Kind,
    /// 所继承的预设几何中的常数调整值；没有的由预设给默认值。
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub geometry_adjustments: BTreeMap<String, i64>,
    /// 形状、文本框、图片的填充。哪一层都没写的是 `None`（不填）；`a:grpFill` 已经换成组合的。
    pub fill: Option<Sourced<Fill>>,
    pub text: Option<TextBody>,
    /// 点整个元素的链接。
    pub link: Option<Link>,
    /// 自己、里面的字，或外面哪一层在 `mc:AlternateContent` 里：读的是 PowerPoint 会用的那一支，改不了。
    pub alternate: bool,
}

/// 占位符。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Slot {
    pub kind: SlotKind,
    pub idx: u32,
    /// 版式上同一个 `idx` 的占位符的名字；版式上没有就是 `None`（这个占位符什么都继承不到）。
    pub layout_name: Option<String>,
    /// 一到九级文字求值后的样子。只有母版、版式上的占位符有，页上的是空的。
    pub levels: Vec<LevelStyle>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SlotKind {
    Title,
    CenterTitle,
    Subtitle,
    Body,
    /// 没写种类的：什么内容都能放。
    Object,
    Chart,
    Table,
    Picture,
    ClipArt,
    Diagram,
    Media,
    Date,
    Footer,
    Number,
    Header,
    SlideImage,
}

/// 位置尺寸，EMU；角度是六万分之一度，顺时针，0 ≤ rotation < 21 600 000。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
pub struct Frame {
    pub x: i64,
    pub y: i64,
    pub width: i64,
    pub height: i64,
    pub rotation: i64,
    pub flip_h: bool,
    pub flip_v: bool,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    TextBox,
    Shape {
        /// `a:prstGeom` 的名字；自由路径是 `custom`。
        geometry: Sourced<String>,
    },
    Connector {
        geometry: Sourced<String>,
        start: Option<Joint>,
        end: Option<Joint>,
    },
    Picture(Picture),
    Table(Table),
    Chart(Chart),
    Group(Vec<Element>),
    /// 里面的字，一个节点一条。
    SmartArt(Vec<String>),
    /// 嵌入对象：程序的名字（`Excel.Sheet.12`）。
    Embedded(Option<String>),
    Audio,
    Video,
    Ink,
    Model3d,
    /// 认不出的。
    Unknown,
}

/// 连接线的一头接在哪个元素的第几个点。`id` 是 `cNvPr` 的编号（同一页里）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Joint {
    pub id: u32,
    pub site: u32,
}

#[derive(Debug, Clone, Serialize)]
pub struct Picture {
    /// 包里的部件；外链的、没有图的是 `None`。
    pub part: Option<String>,
    /// SVG 原图的部件（`part` 是它的位图替身）。
    pub svg: Option<String>,
    /// 外链的图：不去取。
    pub external: bool,
    /// 裁掉左、上、右、下各多少，十万分之一。
    pub crop: [i64; 4],
}

#[derive(Debug, Clone, Serialize)]
pub struct Table {
    /// 列宽。
    pub columns: Vec<i64>,
    /// `a16:colId`，和 `columns` 一样多。
    pub column_ids: Vec<Option<String>>,
    pub rows: Vec<Row>,
    pub style_id: Option<String>,
    /// 样式在文件里写着，或是引擎认识的内置样式；不是的话，从样式来的粗体、颜色求不准。
    pub style_known: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct Row {
    pub height: i64,
    /// `a16:rowId`。
    pub id: Option<String>,
    pub cells: Vec<Cell>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Cell {
    pub text: TextBody,
    /// 横跨几列、竖跨几行；不合并是 1。
    pub col_span: u32,
    pub row_span: u32,
    /// 被左边或上面的格子盖住了。
    pub covered: bool,
    /// 格子自己写的，没写就是表格样式的；样式不认识又没写的是 `None`。
    pub fill: Option<Sourced<Fill>>,
    /// 左、上、右、下边距。
    pub insets: [Sourced<i64>; 4],
    /// `t`、`ctr`、`b`。
    pub anchor: Sourced<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct Chart {
    /// 图表部件；读不出来的是 `None`。
    pub part: Option<String>,
    /// 用到的图型，照先后、不重复：`column`、`bar`、`line`、`area`、`pie`、`doughnut`、`scatter`、`bubble`、`radar`、
    /// `stock`、`surface`；新式图表（`cx:`）是 `cx:` 加它的 `layoutId`（`cx:waterfall`）。
    pub types: Vec<String>,
    pub three_d: bool,
    pub title: Option<String>,
    pub categories: Vec<String>,
    pub series: Vec<Series>,
    /// 普通图表的图例、坐标轴和数字格式。
    pub legend: Option<String>,
    pub axes: Vec<engine_excel::chart::part::AxisInfo>,
    /// 缓存与内嵌工作簿核对的提醒。
    pub data_warning: Option<String>,
    /// 内嵌的工作簿。
    pub workbook: Option<String>,
    /// 数据在别的文件里。
    pub external: bool,
    /// 缓存全读出来了；太长只存了前一截的是 `false`，不能拿来判断「内容一样」。
    pub complete: bool,
}

/// 一个系列：文件里存的数（缓存），不是工作簿里的。
#[derive(Debug, Clone, Serialize)]
pub struct Series {
    pub name: String,
    pub kind: String,
    /// 走次坐标轴。
    pub secondary: bool,
    pub color: Option<String>,
    pub shaded: bool,
    pub grouping: Option<String>,
    pub labels: Option<engine_excel::chart::part::LabelInfo>,
    pub value_format: Option<String>,
    /// 自己的分类，和图表的（`Chart::categories`）不一样时才有。
    pub categories: Option<Vec<String>>,
    /// 散点、气泡图的 x；别的图型是空的。
    pub x: Vec<Option<String>>,
    /// 缺的是 `None`；数照文件里的写法，不过一遍浮点数。
    pub values: Vec<Option<String>>,
}

#[derive(Debug, Clone, Serialize)]
pub struct TextBody {
    pub paras: Vec<Para>,
    /// 左、上、右、下的内边距。
    pub insets: [Sourced<i64>; 4],
    /// `t`、`ctr`、`b`。
    pub anchor: Sourced<String>,
    /// `horz`、`vert`、`eaVert`……
    pub vertical: Sourced<String>,
    pub wrap: Sourced<bool>,
    pub columns: Sourced<u32>,
    /// 栏间距，EMU。
    #[serde(skip)]
    pub column_gap: Sourced<i64>,
    pub autofit: Sourced<AutoFit>,
}

/// 装不下时怎么办。`scale`、`line_cut` 是 PowerPoint 上次排版的结果，不是设计值。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoFit {
    None,
    /// 缩字。`scale` 是字号的比例（100 000 是不缩），`line_cut` 是行距减掉多少。
    Shrink {
        scale: i64,
        line_cut: i64,
    },
    /// 框跟着字变高。
    Grow,
}

#[derive(Debug, Clone, Serialize)]
pub struct Para {
    /// 自定制表位（EMU、对齐）和默认步长。
    #[serde(skip)]
    pub tabs: Vec<(i64, String)>,
    #[serde(skip)]
    pub default_tab: i64,
    /// 第几级，从 0 起。
    pub level: u8,
    pub spans: Vec<Span>,
    /// `l`、`ctr`、`r`、`just`……
    pub align: Sourced<String>,
    pub margin_left: Sourced<i64>,
    pub indent: Sourced<i64>,
    pub line: Sourced<Spacing>,
    pub before: Sourced<Spacing>,
    pub after: Sourced<Spacing>,
    pub bullet: Sourced<Bullet>,
    /// 段末（`a:endParaRPr`）的字号：空段占多高看它。
    pub end_size: Sourced<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Spacing {
    /// 行高的百分比，十万分之一。
    Percent(i64),
    /// 百分之一磅。
    Points(i64),
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Bullet {
    None,
    Char(String),
    /// 自动编号：写法（`arabicPeriod`）和从几开始。
    Number {
        style: String,
        start: u32,
    },
    Picture,
}

/// 一段里格式相同的一截字。相邻、格式一样的已经并起来。
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Span {
    pub what: SpanKind,
    pub text: String,
    pub props: CharProps,
    pub link: Option<Link>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SpanKind {
    Text,
    /// 手动换行（`a:br`），`text` 是 `\n`。
    Break,
    /// 自动填的字：种类（`slidenum`、`datetime1`）；`text` 是文件里存的旧字。
    Field(String),
    /// 公式里线性的字。
    Math,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct CharProps {
    /// 百分之一磅。
    pub size: Sourced<u32>,
    pub bold: Sourced<bool>,
    pub italic: Sourced<bool>,
    /// `none`、`sng`、`dbl`……
    pub underline: Sourced<String>,
    /// `noStrike`、`sngStrike`、`dblStrike`。
    pub strike: Sourced<String>,
    /// 上标为正、下标为负，十万分之一。
    pub baseline: Sourced<i64>,
    /// `none`、`small`、`all`。
    pub caps: Sourced<String>,
    /// 字距，百分之一磅。
    pub spacing: Sourced<i64>,
    /// 纯色以外的填充（渐变、图片）是 `None`。
    pub color: Sourced<Option<Color>>,
    pub latin: Sourced<Font>,
    pub ea: Sourced<Font>,
    pub cs: Sourced<Font>,
    pub lang: Option<String>,
}

/// 一个字体：主题里的角色（`+mn-ea`，没用主题的是 `None`）和实际的名字（主题里没写的是空串）。
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize)]
pub struct Font {
    pub role: Option<String>,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Color {
    /// 主题角色，照文件写的（`tx1`、`accent1`）；直接写颜色的是 `None`。
    pub role: Option<String>,
    /// 变化，照文件的先后（`lumMod` 75 000）。
    pub changes: Vec<(String, i64)>,
    pub rgb: Rgb,
    /// 不透明度，十万分之一。
    pub alpha: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct Rgb(pub [u8; 3]);

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Link {
    /// 网址、邮箱、别的文件；不跟过去。
    Url(String),
    /// 跳到第几页。
    Page(usize),
    /// 上一页、下一页、第一页、最后一页、结束放映：`nextslide` 这样的名字。
    Jump(String),
    /// 自定义放映。
    Show(String),
    /// 指的页不在了，或是宏、程序这类不执行的。
    Dead,
}

#[derive(Debug, Clone, Serialize)]
pub struct Notes {
    pub part: String,
    /// 备注占位符里的字。
    pub text: TextBody,
}

#[derive(Debug, Clone, Serialize)]
pub struct Comment {
    /// 新式批注的 GUID；老式的是「作者编号:序号」。
    pub id: String,
    pub author: String,
    /// 照文件里写的（`2026-12-19T10:08:37.601`）。
    pub time: Option<String>,
    pub text: String,
    /// 已解决；老式批注没有这回事，是 `None`。
    pub resolved: Option<bool>,
    pub replies: Vec<Reply>,
    pub anchor: Anchor,
}

#[derive(Debug, Clone, Serialize)]
pub struct Reply {
    pub id: String,
    pub author: String,
    pub time: Option<String>,
    pub text: String,
}

/// 批注挂在哪。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Anchor {
    /// 整页。
    Page,
    /// 老式批注只有坐标（文件里的单位，1/576 英寸）。
    Point { x: i64, y: i64 },
    /// 整个元素。
    Element(ElementId),
    /// 元素里的几个字：从第几个 UTF-16 单元起、多长（段落之间算一个），和那几个字。没有文字标记的整格长度为零。
    Text {
        id: ElementId,
        /// 在表格的哪一格（`B2`）；起点从这一格的开头数。
        cell: Option<String>,
        start: usize,
        len: usize,
        quote: String,
    },
    /// 元素还在，挂着的那几个字已经对不上（长度越界或上下文的摘要不符）：不知道原来指哪里。
    Lost(ElementId),
    /// 挂着的元素已经不在了，或锚点写的是别的页。
    Gone,
}
