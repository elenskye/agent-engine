//! 「读」：按段落编号把文档给模型看（设计稿 §4）。
//!
//! - **编号**和 `outline` 一样：正文里每个 `w:p` 按文档顺序从 1 编，表格、文本框里的也编；
//!   段落的纯文字也和 `outline` 的一样（域代码、删除的文字、公式不算）。
//! - **格式标记**照 Pomelo `read_docx`：`# ` 标题、`- ` / `1. ` 列表、`**粗**`、`*斜*`、`<u>下划线</u>`
//!   （只看 run 上直接设的格式），字面的 `*` 写成 `\*`，会被当成标记的开头前面加 `\`。
//!   不能改的段只给纯文字，标出原因。
//! - 表格整块列出，每格的段落各有编号；脚注、尾注、页眉页脚、批注各自从 1 编，单独列。

use std::collections::{BTreeMap, HashMap};
use std::fmt::Write as _;

use engine_core::{Cancel, stable_id};
use roxmltree::{Document as Tree, Node, NodeId};
use serde::Serialize;

use crate::dom::{child, is, on, wval};
use crate::outline::{self, Outline, StyleDef, TableInfo};
use crate::package::{Package, relationships};
use crate::revisions::{self, RevKind, Revision, Scan};
use crate::{Error, NS_M, NS_R, NS_W, Result};

use crate::dom::NS_MC;

/// 给模型看的写法
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum View {
    /// 带格式标记（默认）
    Marked,
    /// 纯文字
    Plain,
}

/// 读哪些部分
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Parts {
    pub body: bool,
    /// 脚注和尾注
    pub notes: bool,
    /// 页眉和页脚
    pub headers: bool,
    pub comments: bool,
    /// 修订一节：跟着正文列，和脚注、批注一样
    pub revisions: bool,
}

impl Parts {
    pub const BODY: Parts = Parts {
        body: true,
        notes: false,
        headers: false,
        comments: false,
        revisions: false,
    };
    pub const ALL: Parts = Parts {
        body: true,
        notes: true,
        headers: true,
        comments: true,
        revisions: true,
    };
}

/// 一次读多少、读哪些。正文到 `limit` 段或 `max_chars` 字就停（不拆段）；停在表格中间时把表格读完，
/// 剩下的表格太长（超过又一份 `limit` 段或 `max_chars` 字）就停在一行的末尾。
///
/// 脚注、尾注、批注跟着正文走：只列这次读到的正文里引用的（正文里没引用的在第 1 段起的那次列）；
/// 页眉页脚在第 1 段起的那次列。不读正文（`parts.body` 为假）时全部列出。
#[derive(Clone, Copy, Debug)]
pub struct ReadOptions {
    /// 从正文第几段起（从 1 起）
    pub from: usize,
    /// 最多几段
    pub limit: usize,
    /// 正文最多多少字（按给模型的文字算）
    pub max_chars: usize,
    pub parts: Parts,
    pub view: View,
}

impl Default for ReadOptions {
    fn default() -> Self {
        ReadOptions {
            from: 1,
            limit: 200,
            max_chars: 20_000,
            parts: Parts::BODY,
            view: View::Marked,
        }
    }
}

impl ReadOptions {
    /// 整份读完（find、结构摘要用）
    pub const ALL: ReadOptions = ReadOptions {
        from: 1,
        limit: usize::MAX,
        max_chars: usize::MAX,
        parts: Parts::ALL,
        view: View::Plain,
    };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ListKind {
    Bullet,
    Number,
}

/// 页眉页脚的种类（`w:headerReference` 的 `w:type`）
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum HeaderKind {
    #[default]
    Default,
    First,
    Even,
}

/// 段落在哪（设计稿 §4 的 `container`）。表格的行、格从 1 起；脚注、尾注、批注用 Word 里的 `w:id`。
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
#[serde(tag = "in", rename_all = "snake_case")]
pub enum Container {
    Body,
    Table {
        table: usize,
        row: usize,
        col: usize,
    },
    TextBox,
    Footnote {
        id: i64,
    },
    Endnote {
        id: i64,
    },
    Header {
        section: usize,
        kind: HeaderKind,
    },
    Footer {
        section: usize,
        kind: HeaderKind,
    },
    Comment {
        id: i64,
    },
}

/// 批注批在正文以外时的位置：容器和里面第几段
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Anchor {
    #[serde(flatten)]
    pub container: Container,
    pub para: usize,
}

/// 在第几个表格的第几行第几格（表格按全文编号，正文以外的接着往后数）
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct Cell {
    pub table: usize,
    pub row: usize,
    pub col: usize,
}

#[derive(Clone, Debug, Serialize)]
pub struct Para {
    pub container: Container,
    /// 文本框、脚注、尾注、页眉页脚里的表格的格子（正文的格子写在 `container` 里）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub cell: Option<Cell>,
    /// 脚注、尾注、页眉页脚里的文本框
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub boxed: bool,
    /// 段落编号：正文（含表格、文本框）用全文的编号，和 `outline` 一样；脚注、页眉、批注里从 1 编
    pub para: usize,
    /// 段落的稳定编号（engine-core `stable_id`，按 `plain` 算）：文件别处改了这一段的编号不变，这一段的字改了就变。
    /// 正文（含表格、文本框）在一份文件里不重；脚注、尾注、批注、每个页眉页脚部件各算各的
    pub key: String,
    /// 给人看的位置：「第 37 段」「表格 2 第 3 行第 1 格（第 52 段）」「脚注 4」「第 1–2 节页眉」
    pub label: String,
    /// 样式名
    pub style: String,
    /// 标题级别（1 起；0 = 不是标题）
    pub heading: u8,
    pub list: Option<ListKind>,
    /// 给模型看的文字：`View::Marked` 时可改的段带格式标记，不能改的段只给纯文字
    pub text: String,
    /// 纯文字（find、改的时候核对开头用）
    pub plain: String,
    /// 不能改的原因（整段不能改）
    pub fixed: Option<&'static str>,
    /// 段里不能动的几处：引文、交叉引用、题注编号这类段内的域和内容控件，里面的字要原样留着，
    /// 别的字能改。整段不能改（`fixed`）时不列
    pub locked: Vec<Locked>,
    /// 不能整段删掉的原因
    pub keep: Option<&'static str>,
    /// 段里还有的东西：图片、公式、文本框、「脚注 1」「批注 2」……
    pub has: Vec<String>,
    /// 兼容副本（`mc:Fallback` 里，Word 给旧版本留的同一份内容）：编号照算，列的时候跳过
    pub copy: bool,
    /// 段里的公式读成的 LaTeX（按先后；嵌入对象的公式不在这里，在 `has` 里写「公式（MathType 对象）」）
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub math: Vec<String>,
    /// 批注的第一段：谁批的、批在哪一段哪几个字；有线程信息（`commentsExtended.xml`）的文档再带日期、已解决、
    /// 回复哪一条
    pub about: Option<String>,
    /// 脚注、尾注、批注：在正文第几段（第一次引用、批注开头所在的段）；正文里没引用的是 None
    pub at: Option<usize>,
    /// 批注批在脚注、尾注里时的位置（这时 `at` 是 None）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub anchor: Option<Anchor>,
    /// 批注：标了已解决（`commentsExtended.xml` 的 `w15:done="1"`）
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub resolved: bool,
    /// 批注：是一条回复，回的是「批注 K」的 K（`w15:paraIdParent`）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub reply_to: Option<usize>,
    /// 碰到这一段的修订（「修订 N」的 N）
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub revisions: Vec<usize>,
    /// 段里插入（含移来）的字在哪：`word_find` 标注用
    #[serde(skip)]
    pub inserted: Vec<Inserted>,
}

/// 段里插入的一截字
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Inserted {
    /// 段内第几个字到第几个字（不含后一个）
    pub chars: [usize; 2],
    pub revision: usize,
    pub author: String,
    /// 移来的（`w:moveTo`）
    pub moved: bool,
}

/// 段里不能动的一处
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Locked {
    /// 引文、交叉引用、题注编号、超链接、日期、插件的域、域、内容控件、公式（行内公式）
    pub kind: &'static str,
    /// 显示的字；公式是它的 LaTeX（`$…$`）
    pub text: String,
    /// 公式在段里第几个字处（前面有几个字，按 `plain` 数）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub at: Option<usize>,
}

#[derive(Clone, Debug, Default, Serialize)]
pub struct Counts {
    pub footnotes: usize,
    pub endnotes: usize,
    pub comments: usize,
    /// 页眉页脚部件的个数
    pub headers: usize,
    /// 修订几条（全文）
    #[serde(skip_serializing_if = "is_zero")]
    pub revisions: usize,
}

fn is_zero(n: &usize) -> bool {
    *n == 0
}

#[derive(Clone, Debug, Serialize)]
pub struct Reading {
    pub view: View,
    /// 正文一共几段
    pub total: usize,
    /// 这次列的正文段落
    pub paras: Vec<Para>,
    /// 接着读从第几段起；读完了是 None
    pub next: Option<usize>,
    /// 这次列到的表格
    pub tables: Vec<TableInfo>,
    /// 脚注和尾注（`parts.notes`）
    pub notes: Vec<Para>,
    /// 页眉和页脚（`parts.headers`）
    pub headers: Vec<Para>,
    /// 批注（`parts.comments`）
    pub comments: Vec<Para>,
    /// 修订（`parts.revisions`）：只列这次读到的段里的
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub revisions: Vec<Revision>,
    pub counts: Counts,
    #[serde(skip)]
    parts: Parts,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Flags {
    b: bool,
    i: bool,
    u: bool,
}

fn run_flags(r: Node) -> Flags {
    let mut f = Flags::default();
    if let Some(rpr) = child(r, "rPr") {
        f.b = child(rpr, "b").is_some_and(on);
        f.i = child(rpr, "i").is_some_and(on);
        f.u = child(rpr, "u").is_some_and(on);
    }
    f
}

/// 段落的字和每个字的格式，取字的规则和 `outline::para_text` 一样；第二个数是 `w:t` 里的字数
fn chars(n: Node, flags: Flags, out: &mut Vec<(char, Flags)>, text: &mut usize) {
    let mut owners = Vec::new();
    chars_in(n, flags, None, out, &mut owners, text);
}

/// 同上，另记每个字外面最近的插入（`w:ins`、`w:moveTo`）在原文里的开头
fn chars_in(
    n: Node,
    flags: Flags,
    ins: Option<usize>,
    out: &mut Vec<(char, Flags)>,
    owners: &mut Vec<Option<usize>>,
    text: &mut usize,
) {
    for c in n.children().filter(|c| c.is_element()) {
        let name = c.tag_name().name();
        if c.tag_name().namespace() == Some(NS_W) {
            let mut push = |ch: char| {
                out.push((ch, flags));
                owners.push(ins);
            };
            match name {
                "t" => {
                    for ch in c.text().unwrap_or("").chars() {
                        push(ch);
                        *text += 1;
                    }
                }
                "tab" => push('\t'),
                "br" | "cr" => push('\n'),
                "noBreakHyphen" => push('-'),
                "del" | "moveFrom" | "pPr" | "rPr" | "drawing" | "pict" | "object"
                | "txbxContent" => {}
                "r" => chars_in(c, run_flags(c), ins, out, owners, text),
                "ins" | "moveTo" => chars_in(c, flags, Some(c.range().start), out, owners, text),
                _ => chars_in(c, flags, ins, out, owners, text),
            }
        } else if c.tag_name().namespace() == Some(NS_M) {
        } else if name != "AlternateContent" {
            chars_in(c, flags, ins, out, owners, text);
        }
    }
}

/// 开头像手写的编号（「1. 」「1) 」）
pub(crate) fn is_numbered(s: &str) -> bool {
    let digits = s.chars().take_while(|c| c.is_ascii_digit()).count();
    digits > 0 && (s[digits..].starts_with(". ") || s[digits..].starts_with(") "))
}

/// 格式变了的地方加标记：`**` 粗、`*` 斜、`<u>` 下划线；字面的 `*` 写成 `\*`（照 Pomelo）
fn marked(chars: &[(char, Flags)]) -> String {
    let mut out = String::new();
    let mut now = Flags::default();
    let switch = |out: &mut String, now: &mut Flags, to: Flags| {
        if now.u && !to.u {
            out.push_str("</u>");
        }
        if now.i && !to.i {
            out.push('*');
        }
        if now.b && !to.b {
            out.push_str("**");
        }
        if !now.b && to.b {
            out.push_str("**");
        }
        if !now.i && to.i {
            out.push('*');
        }
        if !now.u && to.u {
            out.push_str("<u>");
        }
        *now = to;
    };
    for (c, f) in chars {
        // 制表符、换行跟着前后的格式
        let f = if *c == '\t' || *c == '\n' { now } else { *f };
        if f != now {
            switch(&mut out, &mut now, f);
        }
        if *c == '*' {
            out.push('\\');
        }
        out.push(*c);
    }
    switch(&mut out, &mut now, Flags::default());
    out
}

fn render(heading: u8, list: Option<ListKind>, chars: &[(char, Flags)]) -> String {
    let body = marked(chars);
    let prefix = if heading > 0 {
        format!("{} ", "#".repeat(heading as usize))
    } else {
        match list {
            Some(ListKind::Bullet) => "- ".into(),
            Some(ListKind::Number) => "1. ".into(),
            // 正文里本来就像标记的字
            None if body.starts_with('#') || body.starts_with("- ") || is_numbered(&body) => {
                "\\".into()
            }
            None => String::new(),
        }
    };
    format!("{prefix}{body}")
}

/// 样式、编号定义：判断标题级别和列表
struct Styles {
    defs: BTreeMap<String, StyleDef>,
    default_id: Option<String>,
    lists: HashMap<String, ListKind>,
    /// 样式自己写的大纲级别（原值，9 = 正文）
    levels: HashMap<String, u8>,
}

impl Styles {
    fn load(pkg: &Package) -> Result<Styles> {
        let (defs, default_id) = outline::read_styles(pkg)?;
        let mut levels = HashMap::new();
        if let Ok(xml) = pkg.get_str("word/styles.xml") {
            let doc = outline::parse(&xml)?;
            for st in doc.descendants().filter(|n| is(n, "style")) {
                let lvl = child(st, "pPr")
                    .and_then(|p| child(p, "outlineLvl"))
                    .and_then(wval)
                    .and_then(|v| v.parse::<u8>().ok());
                if let (Some(id), Some(l)) = (st.attribute((NS_W, "styleId")), lvl) {
                    levels.insert(id.to_string(), l);
                }
            }
        }
        let mut lists = HashMap::new();
        if let Ok(xml) = pkg.get_str("word/numbering.xml") {
            let doc = outline::parse(&xml)?;
            let bullets: Vec<&str> = doc
                .descendants()
                .filter(|n| is(n, "abstractNum"))
                .filter(|a| {
                    a.children().any(|l| {
                        is(&l, "lvl")
                            && l.attribute((NS_W, "ilvl")) == Some("0")
                            && child(l, "numFmt").and_then(wval) == Some("bullet")
                    })
                })
                .filter_map(|a| a.attribute((NS_W, "abstractNumId")))
                .collect();
            for num in doc.descendants().filter(|n| is(n, "num")) {
                let (Some(id), Some(abs)) = (
                    num.attribute((NS_W, "numId")),
                    child(num, "abstractNumId").and_then(wval),
                ) else {
                    continue;
                };
                lists.insert(
                    id.to_string(),
                    if bullets.contains(&abs) {
                        ListKind::Bullet
                    } else {
                        ListKind::Number
                    },
                );
            }
        }
        Ok(Styles {
            defs,
            default_id,
            lists,
            levels,
        })
    }

    fn name(&self, id: Option<&str>) -> String {
        match id.or(self.default_id.as_deref()) {
            Some(id) => self
                .defs
                .get(id)
                .map(|s| s.name.clone())
                .unwrap_or_else(|| id.to_string()),
            None => "Normal".into(),
        }
    }

    /// 标题级别：样式名是「heading N」（Pomelo 的规则，没有这个样式时看样式 ID），否则看大纲级别
    fn heading(&self, ppr: Option<Node>) -> u8 {
        let id = ppr.and_then(|p| child(p, "pStyle")).and_then(wval);
        let by_name = |name: &str| {
            name.to_lowercase()
                .strip_prefix("heading")
                .and_then(|n| n.trim().parse::<u8>().ok())
                .filter(|n| (1..=9).contains(n))
        };
        if let Some(id) = id {
            match self.defs.get(id) {
                Some(def) => {
                    if let Some(n) = by_name(&def.name) {
                        return n;
                    }
                }
                None => {
                    if let Some(n) = by_name(id) {
                        return n;
                    }
                }
            }
        }
        let level = |raw: u8| if raw < 9 { raw + 1 } else { 0 };
        if let Some(raw) = ppr
            .and_then(|p| child(p, "outlineLvl"))
            .and_then(wval)
            .and_then(|v| v.parse::<u8>().ok())
        {
            return level(raw);
        }
        // 顺着样式往上找；写了 9（正文）就停，不再继承它基于的标题样式
        let mut cur = id.or(self.default_id.as_deref());
        for _ in 0..20 {
            let Some(c) = cur else { break };
            if let Some(raw) = self.levels.get(c) {
                return level(*raw);
            }
            cur = self.defs.get(c).and_then(|d| d.based_on.as_deref());
        }
        0
    }

    fn list(&self, ppr: Option<Node>) -> Option<ListKind> {
        let num = ppr
            .and_then(|p| child(p, "numPr"))
            .and_then(|n| child(n, "numId"))
            .and_then(wval)?;
        (num != "0").then(|| self.lists.get(num).copied().unwrap_or(ListKind::Number))
    }
}

/// 脚注、尾注、批注在正文里的显示编号（按第一次引用的先后）
#[derive(Default)]
struct Refs {
    footnotes: HashMap<String, usize>,
    endnotes: HashMap<String, usize>,
    comments: HashMap<String, usize>,
}

impl Refs {
    fn label(&self, n: Node) -> Option<String> {
        let id = n.attribute((NS_W, "id")).unwrap_or("");
        let name = n.tag_name().name();
        match name {
            "footnoteReference" => self.footnotes.get(id).map(|k| format!("脚注 {k}")),
            "endnoteReference" => self.endnotes.get(id).map(|k| format!("尾注 {k}")),
            "commentRangeStart" | "commentReference" => {
                self.comments.get(id).map(|k| format!("批注 {k}"))
            }
            _ => None,
        }
    }
}

fn number(map: &mut HashMap<String, usize>, id: &str) {
    let n = map.len() + 1;
    map.entry(id.to_string()).or_insert(n);
}

/// 域的种类（给模型看的不能改的原因），按要紧的先后排：一段碰到几种域时取最前面的
const FIELD_KINDS: &[&str] = &[
    "域（目录）",
    "域（参考文献表）",
    "域（引文）",
    "域（页码）",
    "域（交叉引用）",
    "域（题注编号）",
    "域（超链接）",
    "域（日期）",
    "域（插件）",
    "域",
];

/// 域代码 → 种类
pub(crate) fn field_kind(instr: &str) -> &'static str {
    let mut words = instr.split_whitespace();
    let first = words.next().unwrap_or("").to_ascii_uppercase();
    let second = words.next().unwrap_or("").to_ascii_uppercase();
    let at = |k: usize| FIELD_KINDS[k];
    match first.as_str() {
        "TOC" => at(0),
        "BIBLIOGRAPHY" => at(1),
        "CITATION" => at(2),
        "ADDIN" if second.contains("BIBL") || second.contains("REFLIST") => at(1),
        "ADDIN"
            if second.contains("ZOTERO") || second.contains("CITE") || second.contains("CSL") =>
        {
            at(2)
        }
        "ADDIN" if instr.to_ascii_uppercase().contains("CITATION") => at(2),
        "ADDIN" => at(8),
        "PAGE" | "NUMPAGES" | "SECTIONPAGES" | "SECTION" => at(3),
        "REF" | "PAGEREF" | "NOTEREF" | "STYLEREF" => at(4),
        "SEQ" => at(5),
        "HYPERLINK" => at(6),
        "DATE" | "TIME" | "CREATEDATE" | "SAVEDATE" | "PRINTDATE" => at(7),
        _ => at(9),
    }
}

/// 一段碰到的域：最要紧的那种，和是不是整段不能改
#[derive(Clone, Copy, Debug)]
struct FieldHere {
    kind: &'static str,
    /// 整段由 Word 或 Zotero 刷新的（目录、参考文献表、页码），或者域没在这一段里开始、收尾（跨段的）
    whole: bool,
}

/// 整段不能改的域：结果由 Word 或 Zotero 整段刷新（站主 2026-11-30 定，`docs/decisions.md`「润色写回」）
fn whole_kind(k: &str) -> bool {
    matches!(k, "域（目录）" | "域（参考文献表）" | "域（页码）")
}

/// 每段碰到的域：段里开始、结束的，和从前面的段开始、还没结束的（参考文献表、目录的结果常跨好几段）。
/// 只有到了结果部分（`separate` 之后）的域才带进下一段；域代码在段末还没完的（坏了的域）不往下带。
/// 段内的引文、交叉引用这类不再整段不能改，`whole` 为假；跨段的、目录、参考文献表、页码整段不能改。
/// `ps` 是同一个部件里按文档顺序的段落。
fn fields(ps: &[Node]) -> HashMap<NodeId, FieldHere> {
    let mut instr: Vec<String> = Vec::new();
    let mut separated: Vec<bool> = Vec::new();
    let mut open: Vec<usize> = Vec::new();
    let mut out = HashMap::new();
    for p in ps {
        let carried = open.clone();
        let mut touched = open.clone();
        let own = p.descendants().skip(1).filter(|d| {
            d.is_element()
                && d.tag_name().namespace() == Some(NS_W)
                && d.ancestors().skip(1).find(|a| is(a, "p")).map(|a| a.id()) == Some(p.id())
        });
        for d in own {
            match d.tag_name().name() {
                "fldSimple" => {
                    instr.push(d.attribute((NS_W, "instr")).unwrap_or("").to_string());
                    separated.push(true);
                    touched.push(instr.len() - 1);
                }
                "fldChar" => match d.attribute((NS_W, "fldCharType")) {
                    Some("begin") => {
                        instr.push(String::new());
                        separated.push(false);
                        open.push(instr.len() - 1);
                        touched.push(instr.len() - 1);
                    }
                    Some("separate") => {
                        if let Some(&i) = open.last() {
                            separated[i] = true;
                        }
                    }
                    Some("end") => {
                        open.pop();
                    }
                    _ => {}
                },
                "instrText" => {
                    if let Some(&i) = open.last() {
                        instr[i].push_str(d.text().unwrap_or(""));
                    }
                }
                _ => {}
            }
        }
        let rank = |k: &&'static str| FIELD_KINDS.iter().position(|x| x == k);
        let kind = touched
            .iter()
            .map(|&i| field_kind(&instr[i]))
            .min_by_key(rank);
        // 跨段的：从前面带进来的，或者到段末还没收尾的
        let crossing = |i: &usize| carried.contains(i) || open.contains(i);
        let whole = touched
            .iter()
            .filter(|i| crossing(i) || whole_kind(field_kind(&instr[**i])))
            .map(|&i| field_kind(&instr[i]))
            .min_by_key(rank);
        if let Some(k) = kind {
            out.insert(
                p.id(),
                FieldHere {
                    kind: whole.unwrap_or(k),
                    whole: whole.is_some(),
                },
            );
        }
        open.retain(|&i| separated[i]);
    }
    out
}

/// 一个段落：编号以外的部分。`field` 是这段碰到的域（`fields`）
/// 段落的纯文字（和 `outline` 的一样）
fn plain_text(p: Node) -> String {
    let (mut list, mut n) = (Vec::new(), 0);
    chars(p, Flags::default(), &mut list, &mut n);
    list.into_iter().map(|(c, _)| c).collect()
}

/// 段里每个公式（`m:oMath`、`m:oMathPara`）前面有几个字：和 `chars` 取一样的字（行内公式的位置）
pub(crate) fn math_spots(p: Node) -> Vec<usize> {
    fn walk(n: Node, count: &mut usize, out: &mut Vec<usize>) {
        for c in n.children().filter(|c| c.is_element()) {
            let name = c.tag_name().name();
            if c.tag_name().namespace() == Some(NS_W) {
                match name {
                    "t" => *count += c.text().unwrap_or("").chars().count(),
                    "tab" | "br" | "cr" | "noBreakHyphen" => *count += 1,
                    "del" | "moveFrom" | "pPr" | "rPr" | "drawing" | "pict" | "object"
                    | "txbxContent" => {}
                    _ => walk(c, count, out),
                }
            } else if c.tag_name().namespace() == Some(NS_M) {
                if matches!(name, "oMath" | "oMathPara") {
                    out.push(*count);
                }
            } else if name != "AlternateContent" {
                walk(c, count, out);
            }
        }
    }
    let mut out = Vec::new();
    walk(p, &mut 0, &mut out);
    out
}

/// 一串段落的稳定编号（按先后，重复的加 `-2`、`-3`）
fn keys_of(ps: &[Node]) -> HashMap<NodeId, String> {
    let texts: Vec<String> = ps.iter().map(|p| plain_text(*p)).collect();
    ps.iter()
        .map(|p| p.id())
        .zip(stable_id::assign(texts.iter().map(String::as_str)))
        .collect()
}

/// 修订：哪个部件、全文的修订
struct Marks<'s> {
    part: &'s str,
    scan: &'s Scan,
}

impl Marks<'_> {
    /// 碰到这一段的修订编号、插入的字在哪（`owners` 是每个字外面的插入）
    fn of(&self, p: Node, owners: &[Option<usize>]) -> (Vec<usize>, Vec<Inserted>) {
        let mut list = self
            .scan
            .by_para
            .get(&(self.part.to_string(), p.range().start))
            .cloned()
            .unwrap_or_default();
        list.sort();
        let mut spans: Vec<Inserted> = Vec::new();
        for (i, o) in owners.iter().enumerate() {
            let Some(n) = o.and_then(|at| self.scan.by_piece.get(&(self.part.to_string(), at)))
            else {
                continue;
            };
            match spans.last_mut() {
                Some(s) if s.revision == *n && s.chars[1] == i => s.chars[1] = i + 1,
                _ => {
                    let r = &self.scan.revs[n - 1];
                    spans.push(Inserted {
                        chars: [i, i + 1],
                        revision: *n,
                        author: r.author.clone(),
                        moved: r.kind == RevKind::MoveTo,
                    })
                }
            }
        }
        (list, spans)
    }
}

/// 「修订 3–5」「修订 2、7」
fn revision_label(list: &[usize]) -> String {
    if list.len() > 1 && list.windows(2).all(|w| w[1] == w[0] + 1) {
        format!("修订 {}–{}", list[0], list[list.len() - 1])
    } else {
        format!(
            "修订 {}",
            list.iter()
                .map(usize::to_string)
                .collect::<Vec<_>>()
                .join("、")
        )
    }
}

fn paragraph(
    p: Node,
    styles: &Styles,
    refs: &Refs,
    view: View,
    field: Option<FieldHere>,
    marks: &Marks,
    cancel: Option<&Cancel>,
) -> Para {
    let ppr = child(p, "pPr");
    let mut list = Vec::new();
    let mut owners = Vec::new();
    let mut text_chars = 0;
    chars_in(
        p,
        Flags::default(),
        None,
        &mut list,
        &mut owners,
        &mut text_chars,
    );
    let (revs, inserted) = marks.of(p, &owners);
    let plain: String = list.iter().map(|(c, _)| c).collect();
    // 段落自己的东西（不算文本框里的段落）
    let own: Vec<Node> = p
        .descendants()
        .skip(1)
        .filter(|d| {
            d.is_element()
                && d.ancestors().skip(1).find(|a| is(a, "p")).map(|a| a.id()) == Some(p.id())
        })
        .collect();
    let has_w = |names: &[&str]| {
        own.iter()
            .any(|d| d.tag_name().namespace() == Some(NS_W) && names.contains(&d.tag_name().name()))
    };
    let math = own.iter().any(|d| {
        d.tag_name().namespace() == Some(NS_M)
            && matches!(d.tag_name().name(), "oMath" | "oMathPara")
    });
    let figure = has_w(&["drawing", "pict", "object"]);
    // 公式：Word 自己的读成 LaTeX；嵌入对象（MathType 这类）读不出，单独列出来、不算图片
    let formulas = crate::math::own(p);
    let mut math_latex: Vec<String> = Vec::new();
    let mut ole: Vec<&'static str> = Vec::new();
    for f in &formulas {
        match f {
            crate::math::Own::Omml { node, .. } => {
                math_latex.push(crate::math::latex_with(*node, cancel).0)
            }
            crate::math::Own::Ole { prog_id } => {
                if let Some(name) = crate::math::ole_program(prog_id) {
                    ole.push(name);
                }
            }
        }
    }
    let objects = own
        .iter()
        .filter(|d| {
            d.tag_name().namespace() == Some(NS_W)
                && matches!(d.tag_name().name(), "drawing" | "pict" | "object")
        })
        .count();
    let pictures = objects > ole.len();
    let textbox = has_w(&["txbxContent"]);
    // 段落在内容控件里（块级的）整段不能改；段里的内容控件（Pith 的引文这类）只锁里面的字
    let in_sdt = p.ancestors().skip(1).any(|a| is(&a, "sdt"));
    let mut has: Vec<String> = Vec::new();
    let mut push = |s: String| {
        if !has.contains(&s) {
            has.push(s);
        }
    };
    if pictures {
        push("图片".into());
    }
    if math {
        push("公式".into());
    }
    for name in &ole {
        push(format!("公式（{name} 对象，读不出）"));
    }
    if textbox {
        push("文本框".into());
    }
    for d in &own {
        if d.tag_name().namespace() == Some(NS_W)
            && let Some(l) = refs.label(*d)
        {
            push(l);
        }
    }
    if !revs.is_empty() {
        push(revision_label(&revs));
    }

    // 有字又有行内公式的段：公式当成段里不能动的一处，别的字能改。独立公式（`m:oMathPara`、单独成段、
    // 带编号的排法）、嵌入对象、公式不直接在段落下、段里本来就有 `$` 的，照旧整段不能改
    let spots = if math { math_spots(p) } else { Vec::new() };
    let inline_math = math
        && text_chars > 0
        && ole.is_empty()
        && !plain.contains('$')
        && !plain.chars().any(|c| c >= '\u{F0000}')
        && spots.len() == math_latex.len()
        && formulas.iter().all(|f| match f {
            crate::math::Own::Omml { node, display } => {
                !display && node.parent().map(|x| x.id()) == Some(p.id())
            }
            crate::math::Own::Ole { .. } => false,
        })
        && math_latex.iter().all(|l| crate::math::tag_of(l).is_none())
        && {
            let toks = crate::equation_numbers::tokens(p);
            !crate::equation_numbers::formula_only(&toks, true)
                && crate::equation_numbers::number_of(&toks).is_none()
        };
    // 文本框里的段：格子、嵌套只看框里面的
    let near = || p.ancestors().skip(1).take_while(|a| !is(a, "txbxContent"));
    let in_cell = near().any(|a| is(&a, "tc"));
    let merged = near()
        .find(|a| is(a, "tc"))
        .and_then(|tc| child(tc, "tcPr"))
        .and_then(|pr| child(pr, "vMerge"))
        .is_some_and(|v| wval(v) != Some("restart"));
    let nested = near().filter(|a| is(a, "tbl")).count() > 1;
    // 在插入、删除的行里：拒绝、接受这一行时字跟着整行没了
    let in_rev_row = p.ancestors().filter(|a| is(a, "tr")).any(|tr| {
        child(tr, "trPr").is_some_and(|pr| pr.children().any(|c| is(&c, "ins") || is(&c, "del")))
    });
    // 整个文本框是插入、删除的
    let in_rev_box = boxed(p)
        && p.ancestors().any(|a| {
            ["ins", "del", "moveFrom", "moveTo"]
                .iter()
                .any(|r| is(&a, r))
        });
    let fixed = if let Some(f) = field.filter(|f| f.whole) {
        Some(f.kind)
    } else if in_sdt {
        Some("内容控件")
    } else if math && !inline_math {
        Some("公式")
    } else if has_w(&["ins", "del", "moveFrom", "moveTo", "pPrChange", "rPrChange"])
        || in_rev_row
        || in_rev_box
    {
        Some("修订")
    } else if in_cell && merged {
        Some("和上面的格子合并了")
    } else if nested {
        Some("表格里的表格")
    } else if text_chars == 0 {
        Some(if textbox {
            "只有文本框"
        } else if pictures {
            "只有图片"
        } else if figure {
            "只有公式对象"
        } else {
            "空段"
        })
    } else {
        None
    };
    let keep = if ppr.and_then(|pp| child(pp, "sectPr")).is_some() {
        Some("分节符")
    } else if figure {
        Some("图片")
    } else if has_w(&["footnoteReference", "endnoteReference"]) {
        Some("脚注")
    } else if has_w(&[
        "bookmarkStart",
        "bookmarkEnd",
        "commentRangeStart",
        "commentRangeEnd",
        "commentReference",
    ]) {
        Some("书签或批注")
    } else {
        None
    };
    let mut locked: Vec<Locked> = if fixed.is_none() && (field.is_some() || has_w(&["sdt"])) {
        crate::patch::locked_of(p)
            .into_iter()
            .map(|(kind, text)| Locked {
                kind,
                text,
                at: None,
            })
            .collect()
    } else {
        Vec::new()
    };
    let inline_math = inline_math && fixed.is_none();
    if inline_math {
        for (at, l) in spots.iter().zip(&math_latex) {
            locked.push(Locked {
                kind: "公式",
                text: format!("${l}$"),
                at: Some(*at),
            });
        }
    }
    let heading = styles.heading(ppr);
    let kind = styles.list(ppr);
    let text = match view {
        View::Marked if inline_math => {
            // 公式写成 `$…$` 放在它的位置上（`plain` 里没有）
            let mut with: Vec<(char, Flags)> = Vec::new();
            let mut k = 0;
            for (i, c) in list.iter().enumerate() {
                while k < spots.len() && spots[k] == i {
                    with.extend(
                        format!("${}$", math_latex[k])
                            .chars()
                            .map(|c| (c, Flags::default())),
                    );
                    k += 1;
                }
                with.push(*c);
            }
            for l in &math_latex[k..] {
                with.extend(format!("${l}$").chars().map(|c| (c, Flags::default())));
            }
            render(heading, kind, &with)
        }
        View::Marked if fixed.is_none() => render(heading, kind, &list),
        _ => plain.clone(),
    };
    Para {
        container: Container::Body,
        para: 0,
        key: String::new(),
        label: String::new(),
        style: styles.name(ppr.and_then(|pp| child(pp, "pStyle")).and_then(wval)),
        heading,
        list: kind,
        text,
        plain,
        fixed,
        locked,
        keep,
        has,
        copy: p
            .ancestors()
            .any(|a| a.tag_name().name() == "Fallback" && a.tag_name().namespace() == Some(NS_MC)),
        math: math_latex,
        about: None,
        at: None,
        resolved: false,
        reply_to: None,
        anchor: None,
        cell: None,
        boxed: false,
        revisions: revs,
        inserted,
    }
}

impl Para {
    /// 段里锚着文本框（框里的段另外编号，不算这一段的）
    pub(crate) fn holds_box(&self) -> bool {
        self.has.iter().any(|h| h == "文本框")
    }

    /// 批注、脚注、公式、引用这些工具看的「整段不能动」：锚着文本框的段它们不动（`word_edit` 只改它自己的字）
    pub(crate) fn closed(&self) -> Option<&'static str> {
        match self.fixed {
            Some(f) if f.starts_with("域") => Some(f),
            _ if self.holds_box() => Some("文本框"),
            f => f,
        }
    }
}

/// 批注的线程（`commentsExtended.xml`）：每条批注（按在 comments.xml 里的先后）回的是哪一条、
/// 标没标已解决。几个部件靠批注最后一段的 `w14:paraId` 连上
struct Threads {
    parent: Vec<Option<usize>>,
    done: Vec<bool>,
}

const NS_W14: &str = "http://schemas.microsoft.com/office/word/2010/wordml";
const NS_W15: &str = "http://schemas.microsoft.com/office/word/2012/wordml";

/// 正文的关系里某一类批注部件（关系类型的最后一段）的名字；没有就用惯常的名字
fn comment_part(pkg: &Package, ty: &str, default: &str) -> String {
    relationships(pkg, "word/_rels/document.xml.rels")
        .iter()
        .find(|r| r.1.rsplit('/').next() == Some(ty) && r.3 != "External")
        .map(|r| crate::patch::resolve_target("word/document.xml", &r.2))
        .unwrap_or_else(|| default.to_string())
}

/// 在文本框里（最近的一层）
fn boxed(p: Node) -> bool {
    p.ancestors().skip(1).any(|a| is(&a, "txbxContent"))
}

/// 段落所在的格子；格子里又套着文本框的不算在格子里
fn own_cell(p: Node, cells: &HashMap<NodeId, Cell>) -> Option<Cell> {
    p.ancestors()
        .find(|a| is(a, "tc") || is(a, "txbxContent"))
        .and_then(|a| cells.get(&a.id()).copied())
}

/// 每个格子（`w:tc`）在哪；表格从 `base + 1` 编起，嵌套的也算
fn cells_of(root: Node, base: usize) -> HashMap<NodeId, Cell> {
    let mut out = HashMap::new();
    let near = |n: &Node, name: &str| n.ancestors().skip(1).find(|a| is(a, name)).map(|a| a.id());
    for (i, tbl) in root.descendants().filter(|n| is(n, "tbl")).enumerate() {
        let rows = tbl
            .descendants()
            .filter(|n| is(n, "tr") && near(n, "tbl") == Some(tbl.id()));
        for (r, tr) in rows.enumerate() {
            let cells = tr
                .descendants()
                .filter(|n| is(n, "tc") && near(n, "tr") == Some(tr.id()));
            for (c, tc) in cells.enumerate() {
                out.insert(
                    tc.id(),
                    Cell {
                        table: base + i + 1,
                        row: r + 1,
                        col: c + 1,
                    },
                );
            }
        }
    }
    out
}

/// 正文以外每个部件前面一共有几个表格（按 `revisions::story_order`，和 `word_table` 的编号一样）
fn table_bases(pkg: &Package, body: usize) -> Result<HashMap<String, usize>> {
    let main = "word/document.xml";
    let mut out = HashMap::new();
    let mut next = body;
    for part in revisions::story_order(pkg, main) {
        if part == main {
            continue;
        }
        let Ok(x) = pkg.get_str(&part) else { continue };
        out.insert(part.clone(), next);
        if x.contains("tbl") {
            let d = outline::parse(&x).map_err(|e| e.in_part(&part))?;
            next += d.descendants().filter(|n| is(n, "tbl")).count();
        }
    }
    Ok(out)
}

/// 批在脚注、尾注里的批注：批注的 id →（位置，「脚注 2 第 1 段」，批的字）
fn note_anchors(pkg: &Package, refs: &Refs) -> Result<HashMap<String, (Anchor, String, String)>> {
    let mut out: HashMap<String, (Anchor, String, String)> = HashMap::new();
    for (part, tag, map) in [
        ("word/footnotes.xml", "footnote", &refs.footnotes),
        ("word/endnotes.xml", "endnote", &refs.endnotes),
    ] {
        let Ok(x) = pkg.get_str(part) else { continue };
        if !x.contains("comment") {
            continue;
        }
        let d = outline::parse(&x).map_err(|e| e.in_part(part))?;
        for note in d.descendants().filter(|n| is(n, tag)) {
            let id_s = note.attribute((NS_W, "id")).unwrap_or("");
            let id = id_s.parse().unwrap_or(0);
            let (name, container) = if tag == "footnote" {
                ("脚注", Container::Footnote { id })
            } else {
                ("尾注", Container::Endnote { id })
            };
            let base = map
                .get(id_s)
                .map_or(name.to_string(), |k| format!("{name} {k}"));
            let ps: Vec<NodeId> = note
                .descendants()
                .filter(|n| is(n, "p"))
                .map(|p| p.id())
                .collect();
            let mut open: Vec<String> = Vec::new();
            for n in note.descendants().filter(|n| !crate::dom::in_fallback(*n)) {
                let cid = n.attribute((NS_W, "id")).unwrap_or("").to_string();
                if is(&n, "commentRangeStart") || is(&n, "commentReference") {
                    let k = n
                        .ancestors()
                        .find(|a| is(a, "p"))
                        .or_else(|| n.next_siblings().find(|s| is(s, "p")))
                        .and_then(|p| ps.iter().position(|x| *x == p.id()))
                        .map_or(1, |i| i + 1);
                    let label = if ps.len() > 1 {
                        format!("{base} 第 {k} 段")
                    } else {
                        base.clone()
                    };
                    if is(&n, "commentRangeStart") {
                        open.push(cid.clone());
                    }
                    out.entry(cid).or_insert((
                        Anchor {
                            container: container.clone(),
                            para: k,
                        },
                        label,
                        String::new(),
                    ));
                } else if is(&n, "commentRangeEnd") {
                    open.retain(|o| *o != cid);
                } else if is(&n, "t") && !n.ancestors().any(|a| is(&a, "del")) {
                    for o in &open {
                        if let Some(a) = out.get_mut(o) {
                            a.2.extend(
                                n.text()
                                    .unwrap_or("")
                                    .chars()
                                    .take(40 - a.2.chars().count()),
                            );
                        }
                    }
                }
            }
        }
    }
    Ok(out)
}

/// 「批注 k」：正文里引用的照 `body`（按出现的先后），别的按在 comments.xml 里的先后接着最大编号往后编
fn comment_numbers(ids: &[&str], body: &HashMap<String, usize>) -> Vec<usize> {
    let mut next = body.values().copied().max().unwrap_or(0);
    ids.iter()
        .map(|id| {
            body.get(*id).copied().unwrap_or_else(|| {
                next += 1;
                next
            })
        })
        .collect()
}

/// 全部批注的「批注 k」（批注的 id → k）；批注部件读不出就只有正文里的
fn all_comment_numbers(pkg: &Package, body: &HashMap<String, usize>) -> HashMap<String, usize> {
    let mut out = body.clone();
    if let Ok(x) = pkg.get_str(&comment_part(pkg, "comments", "word/comments.xml"))
        && let Ok(d) = outline::parse(&x)
    {
        let ids: Vec<&str> = d
            .descendants()
            .filter(|n| is(n, "comment"))
            .map(|c| c.attribute((NS_W, "id")).unwrap_or(""))
            .collect();
        let numbers = comment_numbers(&ids, body);
        for (id, k) in ids.iter().zip(numbers) {
            out.entry(id.to_string()).or_insert(k);
        }
    }
    out
}

/// 没有 `commentsExtended.xml` 的（老式批注）交 None：读法和以前一样
fn threads_of(pkg: &Package, part: &str, list: &[Node]) -> Result<Option<Threads>> {
    let Ok(x) = pkg.get_str(part) else {
        return Ok(None);
    };
    let d = outline::parse(&x).map_err(|e| e.in_part(part))?;
    // 最后一段的 paraId → 第几条
    let mut by_para: HashMap<String, usize> = HashMap::new();
    for (i, c) in list.iter().enumerate() {
        if let Some(pid) = c
            .descendants()
            .rfind(|n| is(n, "p"))
            .and_then(|p| p.attribute((NS_W14, "paraId")))
        {
            by_para.entry(pid.to_ascii_uppercase()).or_insert(i);
        }
    }
    let mut t = Threads {
        parent: vec![None; list.len()],
        done: vec![false; list.len()],
    };
    for ex in d.descendants().filter(|n| {
        n.is_element()
            && n.tag_name().name() == "commentEx"
            && n.tag_name().namespace() == Some(NS_W15)
    }) {
        let get = |k: &str| ex.attribute((NS_W15, k)).map(str::to_ascii_uppercase);
        let Some(&i) = get("paraId").and_then(|p| by_para.get(&p)) else {
            continue;
        };
        t.done[i] = matches!(ex.attribute((NS_W15, "done")), Some("1" | "true"));
        t.parent[i] = get("paraIdParent")
            .and_then(|p| by_para.get(&p).copied())
            .filter(|p| *p != i);
    }
    Ok(Some(t))
}

/// `w:date` 的年月日（`2026-11-07T00:00:00Z` → `2026-11-07`）；认不出的交 None
fn day_of(date: &str) -> Option<String> {
    let d = date.trim().get(..10)?;
    let b = d.as_bytes();
    let ok = b.iter().enumerate().all(|(k, c)| {
        if k == 4 || k == 7 {
            *c == b'-'
        } else {
            c.is_ascii_digit()
        }
    });
    ok.then(|| d.to_string())
}

fn sections_label(sections: &[usize]) -> String {
    let mut s = sections.to_vec();
    s.sort();
    s.dedup();
    if s.len() > 1 && s.windows(2).all(|w| w[1] == w[0] + 1) {
        format!("第 {}–{} 节", s[0], s[s.len() - 1])
    } else {
        format!(
            "第 {} 节",
            s.iter()
                .map(|n| n.to_string())
                .collect::<Vec<_>>()
                .join("、")
        )
    }
}

fn snippet(s: &str, max: usize) -> String {
    outline::snippet(s, max)
}

/// 读一份文档（`Document::read` 用）。
pub fn read(pkg: &Package, opts: &ReadOptions) -> Result<Reading> {
    read_impl(pkg, opts, None, None)
}

#[derive(Default)]
pub(crate) struct ReadbackDetails<'a> {
    pub header_parts: BTreeMap<String, Tree<'a>>,
    pub places: BTreeMap<String, Vec<(usize, Para)>>,
    pub comments: Vec<CommentDetails>,
    pub scan: Scan,
    /// (是不是脚注, XML id) → 正文里引用的先后编号（「脚注 N」的 N）
    pub notes: HashMap<(bool, i64), usize>,
}

pub(crate) struct CommentDetails {
    pub number: usize,
    pub id: i64,
    pub author: String,
    pub date: Option<String>,
    pub para: Option<usize>,
    pub quote: String,
    pub text: String,
    pub reply_to: Option<usize>,
    pub resolved: bool,
}

impl ReadbackDetails<'_> {
    fn locate(&mut self, part: &str, node: Node, para: &Para) {
        self.places
            .entry(part.to_string())
            .or_default()
            .push((node.range().start, para.clone()));
    }
}

pub(crate) fn readback_details<'a>(
    pkg: &'a Package,
    cancel: &Cancel,
) -> Result<(Vec<Revision>, ReadbackDetails<'a>)> {
    let mut details = ReadbackDetails::default();
    let reading = read_impl(pkg, &ReadOptions::ALL, Some(&mut details), Some(cancel))?;
    Ok((reading.revisions, details))
}

pub(crate) fn read_for_math(pkg: &Package, opts: &ReadOptions, cancel: &Cancel) -> Result<Reading> {
    read_impl(pkg, opts, None, Some(cancel))
}

fn read_impl<'a>(
    pkg: &'a Package,
    opts: &ReadOptions,
    mut special: Option<&mut ReadbackDetails<'a>>,
    cancel: Option<&Cancel>,
) -> Result<Reading> {
    if let Some(cancel) = cancel {
        cancel.check()?;
    }
    let outline: Outline = outline::read(pkg)?;
    let styles = Styles::load(pkg)?;
    let xml = pkg.get_str("word/document.xml")?;
    let doc = outline::parse(&xml)?;
    let body = doc
        .descendants()
        .find(|n| is(n, "body"))
        .ok_or_else(|| crate::Error::Missing("word/document.xml 的 body".into()))?;
    let ps: Vec<Node> = body.descendants().filter(|n| is(n, "p")).collect();
    let para_no: HashMap<NodeId, usize> = ps
        .iter()
        .enumerate()
        .map(|(i, p)| (p.id(), i + 1))
        .collect();

    // 脚注、尾注、批注的显示编号；批注批在哪、批的是哪几个字
    let mut refs = Refs::default();
    let mut anchors: HashMap<String, (usize, String)> = HashMap::new();
    let mut note_at: HashMap<(bool, String), usize> = HashMap::new();
    let mut open: Vec<String> = Vec::new();
    for d in body
        .descendants()
        .filter(|d| d.is_element() && d.tag_name().namespace() == Some(NS_W))
    {
        let id = d.attribute((NS_W, "id")).unwrap_or("");
        let at = || {
            d.ancestors()
                .find(|a| is(a, "p"))
                .or_else(|| d.next_siblings().find(|s| is(s, "p")))
                .and_then(|p| para_no.get(&p.id()).copied())
                .unwrap_or(0)
        };
        match d.tag_name().name() {
            "footnoteReference" | "endnoteReference" => {
                let foot = d.tag_name().name() == "footnoteReference";
                number(
                    if foot {
                        &mut refs.footnotes
                    } else {
                        &mut refs.endnotes
                    },
                    id,
                );
                let at = at();
                if at > 0 {
                    note_at.entry((foot, id.to_string())).or_insert(at);
                }
            }
            "commentRangeStart" => {
                number(&mut refs.comments, id);
                anchors
                    .entry(id.to_string())
                    .or_insert((at(), String::new()));
                open.push(id.to_string());
            }
            "commentRangeEnd" => open.retain(|o| o != id),
            "commentReference" => {
                number(&mut refs.comments, id);
                anchors
                    .entry(id.to_string())
                    .or_insert((at(), String::new()));
            }
            // 文本框的兼容副本是同一份字，不再记一遍
            "t" if !open.is_empty()
                && !d.ancestors().any(|a| is(&a, "del"))
                && !crate::dom::in_fallback(d) =>
            {
                for o in &open {
                    if let Some(a) = anchors.get_mut(o) {
                        let text = d.text().unwrap_or("");
                        if special.is_some() {
                            a.1.push_str(text);
                        } else {
                            a.1.extend(text.chars().take(40 - a.1.chars().count()));
                        }
                    }
                }
            }
            _ => {}
        }
    }

    // 表格：第几个表格（和 outline 一样按文档顺序，嵌套的也算）、第几行、第几格；正文以外的接着往后数
    let body_cells = cells_of(body, 0);
    let body_tables = body.descendants().filter(|n| is(n, "tbl")).count();
    let table_base = if opts.parts.notes || opts.parts.headers {
        table_bases(pkg, body_tables)?
    } else {
        HashMap::new()
    };
    let base_of = |part: &str| table_base.get(part).copied().unwrap_or(body_tables);

    let total = ps.len();
    let from = opts.from.max(1);
    if opts.parts.body && from > total && total > 0 {
        return Err(Error::BadRange(format!(
            "没有第 {from} 段：正文一共 {total} 段"
        )));
    }
    let field = fields(&ps);
    let keys = keys_of(&ps);
    let scan = revisions::scan(pkg, "word/document.xml")?;
    // 修订的位置：（部件，段在原文里的开头）→（容器，段落编号，给人看的位置，脚注、尾注在正文第几段）
    let mut places: Places = HashMap::new();
    let body_marks = Marks {
        part: "word/document.xml",
        scan: &scan,
    };
    // 正文段的位置：容器和给人看的标签
    let place_of = |p: Node, no: usize| -> (Container, String) {
        let cell = p
            .ancestors()
            .find(|a| is(a, "tc"))
            .and_then(|tc| body_cells.get(&tc.id()).copied());
        match cell {
            Some(Cell { table, row, col }) if !boxed(p) => (
                Container::Table { table, row, col },
                format!("表格 {table} 第 {row} 行第 {col} 格（第 {no} 段）"),
            ),
            _ if boxed(p) => (Container::TextBox, format!("文本框里（第 {no} 段）")),
            _ => (Container::Body, format!("第 {no} 段")),
        }
    };
    // 不读正文、只列修订时：正文段的位置也照样登记（修订一节照样全列）
    if !opts.parts.body && opts.parts.revisions && !scan.is_empty() {
        for (i, p) in ps.iter().enumerate() {
            let (container, label) = place_of(*p, i + 1);
            places.insert(
                ("word/document.xml".to_string(), p.range().start),
                (container, i + 1, label, Some(i + 1)),
            );
        }
    }
    let mut paras = Vec::new();
    let mut tables: Vec<TableInfo> = Vec::new();
    let mut next = None;
    // 这次读到正文第几段（含）
    let mut end = from - 1;
    if opts.parts.body && from <= total {
        // 最外层的表格、最外层表格的行
        let outer =
            |p: &Node, name: &str| p.ancestors().filter(|a| is(a, name)).last().map(|t| t.id());
        let limit = opts.limit.max(1);
        let (mut count, mut used, mut extra, mut extra_chars) = (0, 0, 0, 0);
        let mut stopping = false;
        for (i, p) in ps.iter().enumerate().skip(from - 1) {
            let no = i + 1;
            if let Some(c) = cancel {
                c.check()?;
            }
            let mut para = paragraph(
                *p,
                &styles,
                &refs,
                opts.view,
                field.get(&p.id()).copied(),
                &body_marks,
                cancel,
            );
            debug_assert_eq!(para.plain, outline.paragraphs[i].text);
            para.para = no;
            para.key = keys[&p.id()].clone();
            (para.container, para.label) = place_of(*p, no);
            if para.container == Container::TextBox {
                para.cell = own_cell(*p, &body_cells);
            }
            if let Container::Table { table: t, .. } = para.container
                && let Some(info) = outline.table_list.get(t.wrapping_sub(1))
                && !tables.iter().any(|x| x.index == t)
            {
                tables.push(info.clone());
            }
            if !scan.is_empty() {
                places.insert(
                    ("word/document.xml".to_string(), p.range().start),
                    (para.container.clone(), no, para.label.clone(), Some(no)),
                );
            }
            let n = if para.copy {
                0
            } else {
                para.text.chars().count()
            };
            if stopping {
                extra += 1;
                extra_chars += n;
            } else {
                count += 1;
                used += n;
            }
            if let Some(details) = &mut special {
                details.locate("word/document.xml", *p, &para);
            }
            paras.push(para);
            end = no;
            if !stopping && (count >= limit || used >= opts.max_chars) {
                stopping = true;
            }
            if stopping {
                // 停在表格中间：读完这个表格；剩下的太长就停在一行的末尾
                let Some(t) = outer(p, "tbl") else { break };
                let Some(q) = ps.get(no) else { break };
                if outer(q, "tbl") != Some(t) {
                    break;
                }
                if (extra >= limit || extra_chars >= opts.max_chars)
                    && outer(q, "tr") != outer(p, "tr")
                {
                    break;
                }
            }
        }
        next = (end < total).then_some(end + 1);
    }
    // 脚注、尾注、批注跟着正文走（`ReadOptions` 的说明）
    let listed = |at: Option<usize>| {
        !opts.parts.body
            || match at {
                Some(a) => a >= from && a <= end,
                None => from == 1,
            }
    };

    // 脚注、尾注、批注、页眉页脚
    let mut counts = Counts {
        revisions: scan.len(),
        ..Counts::default()
    };
    // 不列脚注、页眉页脚但要列修订时，也照样走一遍（只记修订的位置）
    let revs_too = opts.parts.revisions && !scan.is_empty();
    // 批在脚注、尾注里的批注：那几段也写上「批注 k」。读回（`special`）的指纹照原来的算
    let note_refs = Refs {
        footnotes: refs.footnotes.clone(),
        endnotes: refs.endnotes.clone(),
        comments: if special.is_some() {
            refs.comments.clone()
        } else {
            all_comment_numbers(pkg, &refs.comments)
        },
    };
    let mut notes = Vec::new();
    for (part, tag, map, foot) in [
        ("word/footnotes.xml", "footnote", &refs.footnotes, true),
        ("word/endnotes.xml", "endnote", &refs.endnotes, false),
    ] {
        let Ok(x) = pkg.get_str(part) else { continue };
        let d = outline::parse(&x).map_err(|e| e.in_part(part))?;
        let list: Vec<Node> = d
            .descendants()
            .filter(|n| is(n, tag) && n.attribute((NS_W, "type")).is_none_or(|t| t == "normal"))
            .collect();
        if foot {
            counts.footnotes = list.len();
        } else {
            counts.endnotes = list.len();
        }
        if !opts.parts.notes && !revs_too {
            continue;
        }
        let marks = Marks { part, scan: &scan };
        let cells = cells_of(d.root_element(), base_of(part));
        let name = if foot { "脚注" } else { "尾注" };
        let all: Vec<Node> = d.descendants().filter(|n| is(n, "p")).collect();
        let field = fields(&all);
        let in_notes: Vec<Node> = list
            .iter()
            .flat_map(|n| n.descendants().filter(|d| is(d, "p")))
            .collect();
        let keys = keys_of(&in_notes);
        for note in list {
            let id_s = note.attribute((NS_W, "id")).unwrap_or("");
            let id: i64 = id_s.parse().unwrap_or(0);
            if let Some(details) = &mut special
                && let Some(&number) = map.get(id_s)
            {
                details.notes.insert((foot, id), number);
            }
            let at = note_at.get(&(foot, id_s.to_string())).copied();
            if !listed(at) {
                continue;
            }
            let base = match map.get(id_s) {
                Some(k) => format!("{name} {k}"),
                None => format!("{name}（正文里没有引用，id {id}）"),
            };
            let nps: Vec<Node> = note.descendants().filter(|n| is(n, "p")).collect();
            let many = nps.len() > 1;
            for (k, p) in nps.into_iter().enumerate() {
                if let Some(c) = cancel {
                    c.check()?;
                }
                let mut para = paragraph(
                    p,
                    &styles,
                    &note_refs,
                    opts.view,
                    field.get(&p.id()).copied(),
                    &marks,
                    cancel,
                );
                para.para = k + 1;
                para.key = keys[&p.id()].clone();
                para.at = at;
                para.cell = own_cell(p, &cells);
                para.boxed = boxed(p);
                para.container = if foot {
                    Container::Footnote { id }
                } else {
                    Container::Endnote { id }
                };
                para.label = if many {
                    format!("{base} 第 {} 段", k + 1)
                } else {
                    base.clone()
                };
                if revs_too {
                    places.insert(
                        (part.to_string(), p.range().start),
                        (para.container.clone(), para.para, para.label.clone(), at),
                    );
                }
                if let Some(details) = &mut special {
                    details.locate(part, p, &para);
                }
                if opts.parts.notes {
                    notes.push(para);
                }
            }
        }
    }

    let mut comments = Vec::new();
    // 批注部件按正文的关系找（和 word_comment 一样），关系里没有就用惯常的名字
    let (c_part, ex_part) = (
        comment_part(pkg, "comments", "word/comments.xml"),
        comment_part(pkg, "commentsExtended", "word/commentsExtended.xml"),
    );
    if let Ok(x) = pkg.get_str(&c_part) {
        let d = outline::parse(&x).map_err(|e| e.in_part(&c_part))?;
        let list: Vec<Node> = d.descendants().filter(|n| is(n, "comment")).collect();
        counts.comments = list.len();
        if opts.parts.comments {
            let all: Vec<Node> = d.descendants().filter(|n| is(n, "p")).collect();
            let field = fields(&all);
            let in_comments: Vec<Node> = list
                .iter()
                .flat_map(|c| c.descendants().filter(|d| is(d, "p")))
                .collect();
            let keys = keys_of(&in_comments);
            let ids: Vec<&str> = list
                .iter()
                .map(|c| c.attribute((NS_W, "id")).unwrap_or(""))
                .collect();
            // 「批注 k」：按正文里出现的先后；正文里没有的（只在脚注、页眉里，或没有引用）按在 comments.xml 里的
            // 先后接着正文的最大编号往后编，不和正文里的重
            let number = comment_numbers(&ids, &refs.comments);
            let threads = threads_of(pkg, &ex_part, &list)?;
            let elsewhere = if ids.iter().all(|id| anchors.contains_key(*id)) {
                HashMap::new()
            } else {
                note_anchors(pkg, &refs)?
            };
            let mut order: Vec<usize> = (0..list.len()).collect();
            order.sort_by_key(|&i| number[i]);
            for i in order {
                let c = list[i];
                let id_s = ids[i];
                let id: i64 = id_s.parse().unwrap_or(0);
                let at = anchors.get(id_s).map(|a| a.0).filter(|a| *a > 0);
                if !listed(at) {
                    continue;
                }
                let k = number[i];
                let author = c.attribute((NS_W, "author")).unwrap_or("");
                let mut about = String::new();
                if !author.is_empty() {
                    about.push_str(author);
                }
                if let Some((at, text)) = anchors.get(id_s) {
                    if !about.is_empty() {
                        about.push('，');
                    }
                    let _ = write!(about, "批在第 {at} 段");
                    if !text.trim().is_empty() {
                        let _ = write!(about, "「{}」", snippet(text, 30));
                    }
                }
                let mut anchor = None;
                if !anchors.contains_key(id_s)
                    && let Some((a, label, text)) = elsewhere.get(id_s)
                {
                    if !about.is_empty() {
                        about.push('，');
                    }
                    let _ = write!(about, "批在{label}");
                    if !text.trim().is_empty() {
                        let _ = write!(about, "「{}」", snippet(text, 30));
                    }
                    anchor = Some(a.clone());
                }
                // 线程信息（有 commentsExtended.xml 的文档）：日期、已解决、回复哪一条
                let (mut resolved, mut reply_to) = (false, None);
                if let Some(t) = &threads {
                    let mut extra: Vec<String> = Vec::new();
                    if let Some(day) = c.attribute((NS_W, "date")).and_then(day_of) {
                        extra.push(day);
                    }
                    resolved = t.done[i];
                    if resolved {
                        extra.push("已解决".into());
                    }
                    reply_to = t.parent[i].map(|p| number[p]);
                    if let Some(r) = reply_to {
                        extra.push(format!("回复批注 {r}"));
                    }
                    for e in extra {
                        if !about.is_empty() {
                            about.push('，');
                        }
                        about.push_str(&e);
                    }
                }
                let marks = Marks {
                    part: &c_part,
                    scan: &scan,
                };
                if let Some(details) = &mut special {
                    details.comments.push(CommentDetails {
                        number: k,
                        id,
                        author: author.to_string(),
                        date: c.attribute((NS_W, "date")).map(str::to_string),
                        para: at,
                        quote: anchors.get(id_s).map(|a| a.1.clone()).unwrap_or_default(),
                        text: c
                            .descendants()
                            .filter(|n| is(n, "p"))
                            .map(plain_text)
                            .collect::<Vec<_>>()
                            .join("\n"),
                        reply_to,
                        resolved,
                    });
                }
                for (j, p) in c.descendants().filter(|n| is(n, "p")).enumerate() {
                    if let Some(c) = cancel {
                        c.check()?;
                    }
                    let mut para = paragraph(
                        p,
                        &styles,
                        &refs,
                        opts.view,
                        field.get(&p.id()).copied(),
                        &marks,
                        cancel,
                    );
                    para.para = j + 1;
                    para.key = keys[&p.id()].clone();
                    para.at = at;
                    para.anchor = anchor.clone();
                    para.container = Container::Comment { id };
                    para.label = if j == 0 {
                        format!("批注 {k}")
                    } else {
                        format!("批注 {k} 第 {} 段", j + 1)
                    };
                    if j == 0 {
                        if !about.is_empty() {
                            para.about = Some(about.clone());
                        }
                        para.resolved = resolved;
                        para.reply_to = reply_to;
                    }
                    comments.push(para);
                }
            }
        }
    }

    // 页眉页脚：按分节找引用的部件，一个部件只列一次（写上用它的那几节）
    let rels = relationships(pkg, "word/_rels/document.xml.rels");
    let target = |rid: &str| {
        rels.iter()
            .find(|r| r.0 == rid && r.3 != "External")
            .map(|r| {
                if special.is_some() {
                    return crate::patch::resolve_target("word/document.xml", &r.2);
                }
                if let Some(p) = r.2.strip_prefix('/') {
                    p.to_string()
                } else {
                    format!("word/{}", r.2)
                }
            })
    };
    let sects: Vec<Node> = if special.is_some() {
        body.descendants()
            .filter(|n| {
                is(n, "sectPr")
                    && n.parent().is_some_and(|p| {
                        is(&p, "body") || (is(&p, "pPr") && p.parent().is_some_and(|p| is(&p, "p")))
                    })
            })
            .collect()
    } else {
        body.children()
            .filter(|c| is(c, "p"))
            .filter_map(|p| child(p, "pPr").and_then(|pp| child(pp, "sectPr")))
            .chain(child(body, "sectPr"))
            .collect()
    };
    let mut used: Vec<(String, bool, HeaderKind, Vec<usize>)> = Vec::new();
    for (i, s) in sects.iter().enumerate() {
        for r in s
            .children()
            .filter(|c| is(c, "headerReference") || is(c, "footerReference"))
        {
            let footer = r.tag_name().name() == "footerReference";
            let kind = match r.attribute((NS_W, "type")) {
                Some("first") => HeaderKind::First,
                Some("even") => HeaderKind::Even,
                _ => HeaderKind::Default,
            };
            let Some(part) = r.attribute((NS_R, "id")).and_then(target) else {
                continue;
            };
            match used
                .iter_mut()
                .find(|u| u.0 == part && u.1 == footer && u.2 == kind)
            {
                Some(u) => u.3.push(i + 1),
                None => used.push((part, footer, kind, vec![i + 1])),
            }
        }
    }
    let mut parts_seen: Vec<&str> = used.iter().map(|u| u.0.as_str()).collect();
    parts_seen.sort();
    parts_seen.dedup();
    counts.headers = parts_seen.len();
    let mut headers = Vec::new();
    if (opts.parts.headers || revs_too) && (!opts.parts.body || from == 1) {
        let mut readback_parts = std::collections::HashSet::new();
        for (part, footer, kind, secs) in &used {
            if special.is_some() && !readback_parts.insert(part) {
                continue;
            }
            let Some(bytes) = pkg.get(part) else { continue };
            let Ok(xml) = std::str::from_utf8(bytes) else {
                continue;
            };
            let d = outline::parse(xml).map_err(|e| e.in_part(part))?;
            let all: Vec<Node> = d.descendants().filter(|n| is(n, "p")).collect();
            let field = fields(&all);
            let what = match (footer, kind) {
                (false, HeaderKind::Default) => "页眉",
                (false, HeaderKind::First) => "首页页眉",
                (false, HeaderKind::Even) => "偶数页页眉",
                (true, HeaderKind::Default) => "页脚",
                (true, HeaderKind::First) => "首页页脚",
                (true, HeaderKind::Even) => "偶数页页脚",
            };
            let base = format!("{}{what}", sections_label(secs));
            let hps: Vec<Node> = d.descendants().filter(|n| is(n, "p")).collect();
            let keys = keys_of(&hps);
            let many = hps.len() > 1;
            let marks = Marks { part, scan: &scan };
            let cells = cells_of(d.root_element(), base_of(part));
            for (k, p) in hps.into_iter().enumerate() {
                if let Some(c) = cancel {
                    c.check()?;
                }
                let mut para = paragraph(
                    p,
                    &styles,
                    &refs,
                    opts.view,
                    field.get(&p.id()).copied(),
                    &marks,
                    cancel,
                );
                para.para = k + 1;
                para.key = keys[&p.id()].clone();
                let section = secs[0];
                para.cell = own_cell(p, &cells);
                para.boxed = boxed(p);
                para.container = if *footer {
                    Container::Footer {
                        section,
                        kind: *kind,
                    }
                } else {
                    Container::Header {
                        section,
                        kind: *kind,
                    }
                };
                para.label = if many {
                    format!("{base} 第 {} 段", k + 1)
                } else {
                    base.clone()
                };
                if revs_too {
                    places
                        .entry((part.to_string(), p.range().start))
                        .or_insert((para.container.clone(), para.para, para.label.clone(), None));
                }
                if let Some(details) = &mut special {
                    details.locate(part, p, &para);
                }
                if opts.parts.headers {
                    headers.push(para);
                }
            }
            if let Some(details) = &mut special {
                details.header_parts.insert(part.clone(), d);
            }
        }
    }

    let revisions = if opts.parts.revisions {
        listed_revisions(&scan, &places)
    } else {
        Vec::new()
    };
    if let Some(details) = special {
        details.scan = scan;
    }
    Ok(Reading {
        view: opts.view,
        total,
        paras,
        next,
        tables,
        notes,
        headers,
        comments,
        revisions,
        counts,
        parts: opts.parts,
    })
}

type Places = HashMap<(String, usize), (Container, usize, String, Option<usize>)>;

/// 修订一节：段在这次列的范围里的那几条，配上位置；移动写上另一头在哪
fn listed_revisions(scan: &Scan, places: &Places) -> Vec<Revision> {
    let place = |r: &revisions::Raw| r.para_at.and_then(|at| places.get(&(r.part.clone(), at)));
    let mut out = Vec::new();
    for r in &scan.revs {
        let Some((container, para, label, _)) = place(r) else {
            continue;
        };
        let mut detail = r.detail.clone();
        if let Some(n) = r.partner {
            let other = scan
                .revs
                .get(n - 1)
                .and_then(place)
                .map(|x| format!("，{}", x.2))
                .unwrap_or_default();
            detail = match r.kind {
                RevKind::MoveFrom => format!("移到修订 {n}{other}"),
                _ => format!("从修订 {n}{other}移来"),
            };
        } else if matches!(r.kind, RevKind::MoveFrom | RevKind::MoveTo) {
            detail = if r.kind == RevKind::MoveFrom {
                "移走的一头，另一头没找到".into()
            } else {
                "移来的一头，另一头没找到".into()
            };
        }
        out.push(Revision {
            index: r.index,
            kind: r.kind,
            author: r.author.clone(),
            date: r.date.clone(),
            para: *para,
            container: container.clone(),
            label: label.clone(),
            text: revisions::clip(&r.text, 60),
            context: r.context.clone(),
            detail,
        });
    }
    out
}

/// 只有纯文字的旧格式（.doc、.rtf、.odt 借 textutil 读出的，一行一段）照同样的编号和分段读：
/// 没有格式标记、样式、表格、脚注这些，`view` 总是 `Plain`。
pub fn from_text(text: &str, opts: &ReadOptions) -> Result<Reading> {
    let lines: Vec<String> = text.lines().map(|l| l.replace('\u{c}', "")).collect();
    let total = lines.len();
    let from = opts.from.max(1);
    if opts.parts.body && from > total && total > 0 {
        return Err(Error::BadRange(format!(
            "没有第 {from} 段：一共 {total} 段"
        )));
    }
    let keys = stable_id::assign(lines.iter().map(String::as_str));
    let mut paras = Vec::new();
    let mut end = from - 1;
    if opts.parts.body {
        let mut used = 0;
        for (i, line) in lines.iter().enumerate().skip(from - 1) {
            let no = i + 1;
            used += line.chars().count();
            paras.push(Para {
                container: Container::Body,
                para: no,
                key: keys[i].clone(),
                label: format!("第 {no} 段"),
                style: String::new(),
                heading: 0,
                list: None,
                text: line.clone(),
                plain: line.clone(),
                fixed: line.trim().is_empty().then_some("空段"),
                locked: Vec::new(),
                keep: None,
                has: Vec::new(),
                copy: false,
                math: Vec::new(),
                about: None,
                at: None,
                resolved: false,
                reply_to: None,
                anchor: None,
                cell: None,
                boxed: false,
                revisions: Vec::new(),
                inserted: Vec::new(),
            });
            end = no;
            if paras.len() >= opts.limit.max(1) || used >= opts.max_chars {
                break;
            }
        }
    }
    Ok(Reading {
        view: View::Plain,
        total,
        paras,
        next: (opts.parts.body && end < total).then_some(end + 1),
        tables: Vec::new(),
        notes: Vec::new(),
        headers: Vec::new(),
        comments: Vec::new(),
        revisions: Vec::new(),
        counts: Counts::default(),
        parts: Parts {
            body: opts.parts.body,
            ..Parts::ALL
        },
    })
}

fn meta(p: &Para, with_place: bool) -> Vec<String> {
    let mut m = Vec::new();
    if with_place && !matches!(p.container, Container::Body) {
        m.push(p.label.split('（').next().unwrap_or("").to_string());
    }
    if p.boxed {
        m.push("文本框里".into());
    }
    if let Some(c) = p.cell {
        m.push(format!("表格 {} 第 {} 行第 {} 格", c.table, c.row, c.col));
    }
    let same = |h: &str| {
        matches!(
            (p.fixed, h),
            (Some("公式"), "公式") | (Some("只有图片"), "图片") | (Some("只有文本框"), "文本框")
        ) || (p.fixed == Some("修订") && h.starts_with("修订 "))
    };
    for h in p
        .has
        .iter()
        .filter(|h| !same(h) || (*h == "公式" && !p.math.is_empty()))
    {
        if h == "公式" && !p.math.is_empty() {
            m.push(math_note(&p.math));
        } else {
            m.push(h.clone());
        }
    }
    if let (Container::Footnote { .. } | Container::Endnote { .. }, Some(at)) = (&p.container, p.at)
        && p.para == 1
    {
        m.push(format!("在第 {at} 段"));
    }
    if let Some(a) = &p.about {
        m.push(a.clone());
    }
    // 不能动的几处，按种类：「引文不能改：（Campbell 等，1954）、（Niemi 等，1991）」
    // 行内公式上面的「公式 `$…$`」已经列了，不再列一遍
    let mut kinds: Vec<&str> = Vec::new();
    for l in p.locked.iter().filter(|l| l.kind != "公式") {
        if !kinds.contains(&l.kind) {
            kinds.push(l.kind);
        }
    }
    for k in kinds {
        let texts: Vec<String> = p
            .locked
            .iter()
            .filter(|l| l.kind == k && !l.text.trim().is_empty())
            .map(|l| snippet(&l.text, 30))
            .collect();
        let shown: Vec<&String> = texts.iter().take(5).collect();
        let more = if texts.len() > 5 {
            format!(" 等 {} 处", texts.len())
        } else {
            String::new()
        };
        if shown.is_empty() {
            m.push(format!("{k}不能改"));
        } else {
            m.push(format!(
                "{k}不能改：{}{more}",
                shown
                    .iter()
                    .map(|s| s.as_str())
                    .collect::<Vec<_>>()
                    .join("、")
            ));
        }
    }
    match p.fixed {
        Some("空段") => m.push("空段".into()),
        Some("修订") if !p.revisions.is_empty() => m.push(format!(
            "不能改：修订（修订 {}，先用 word_revise 接受或拒绝）",
            p.revisions
                .iter()
                .map(usize::to_string)
                .collect::<Vec<_>>()
                .join("、")
        )),
        Some(why) => m.push(format!("不能改：{why}")),
        None => {}
    }
    m
}

/// 段说明里的公式：「公式 `$x^{2}$`」；长的截断，提示用 word_math
fn math_note(list: &[String]) -> String {
    const ONE: usize = 80;
    const ALL: usize = 200;
    let mut shown = Vec::new();
    let mut used = 0;
    let mut cut = false;
    for l in list {
        let n = l.chars().count();
        if used + n.min(ONE) > ALL && !shown.is_empty() {
            cut = true;
            break;
        }
        if n > ONE {
            shown.push(format!("`${}…$`", l.chars().take(ONE).collect::<String>()));
            cut = true;
        } else {
            shown.push(format!("`${l}$`"));
        }
        used += n.min(ONE);
    }
    let more = if shown.len() < list.len() {
        format!(" 等 {} 个", list.len())
    } else {
        String::new()
    };
    let tip = if cut {
        "（没写全，用 word_math 看）"
    } else {
        ""
    };
    format!("公式 {}{more}{tip}", shown.join("、"))
}

/// 空段里只有制表符、空格的，不把它们列出来
fn display_text(p: &Para) -> &str {
    if p.fixed == Some("空段") && p.text.trim().is_empty() {
        ""
    } else {
        &p.text
    }
}

fn line(out: &mut String, head: &str, m: &[String], text: &str) {
    out.push('[');
    out.push_str(head);
    out.push(']');
    if m.is_empty() {
        out.push(' ');
    } else {
        let _ = write!(out, "（{}）", m.join("；"));
    }
    out.push_str(text);
    out.push('\n');
}

impl Reading {
    /// 给模型看的文字：`content` 加上最后说还有什么没列、怎么接着读。
    pub fn to_text(&self) -> String {
        let mut out = self.content();
        if let Some(r) = self.rest() {
            let _ = writeln!(out, "\n{r}");
        }
        if let Some(n) = self.next {
            let _ = writeln!(out, "接着读：从第 {n} 段起。");
        }
        out
    }

    /// 读出来的内容：每段「[编号] 文字」，表格前写一行表头，脚注、页眉、批注各成一节。
    pub fn content(&self) -> String {
        let mut out = String::new();
        if self.parts.body {
            match (self.paras.first(), self.paras.last()) {
                (Some(a), Some(b)) => {
                    let _ = writeln!(
                        out,
                        "正文第 {}–{} 段（共 {} 段）。",
                        a.para, b.para, self.total
                    );
                }
                _ => {
                    let _ = writeln!(out, "这一段范围里没有正文（正文共 {} 段）。", self.total);
                }
            }
            let mut shown: Vec<usize> = Vec::new();
            for p in self.paras.iter().filter(|p| !p.copy) {
                if let Container::Table { table, .. } = p.container
                    && !shown.contains(&table)
                {
                    shown.push(table);
                    if let Some(t) = self.tables.iter().find(|t| t.index == table) {
                        let _ = writeln!(out, "表格 {table}：{} 行 {} 列", t.rows, t.cols);
                    }
                }
                line(
                    &mut out,
                    &p.para.to_string(),
                    &meta(p, true),
                    display_text(p),
                );
            }
        }
        for (title, list) in [
            ("脚注和尾注", &self.notes),
            ("页眉页脚", &self.headers),
            ("批注", &self.comments),
        ] {
            if list.is_empty() {
                continue;
            }
            let _ = writeln!(out, "\n{title}：");
            for p in list.iter().filter(|p| !p.copy) {
                line(&mut out, &p.label, &meta(p, false), display_text(p));
            }
        }
        if !self.revisions.is_empty() {
            let _ = writeln!(out, "\n修订：");
            for r in &self.revisions {
                let _ = writeln!(out, "{}", r.line());
            }
        }
        out
    }

    /// 没要的部分：「还有脚注 3 条、批注 2 条没列出来。」
    pub fn rest(&self) -> Option<String> {
        let mut rest = Vec::new();
        let c = &self.counts;
        if !self.parts.notes && c.footnotes > 0 {
            rest.push(format!("脚注 {} 条", c.footnotes));
        }
        if !self.parts.notes && c.endnotes > 0 {
            rest.push(format!("尾注 {} 条", c.endnotes));
        }
        if !self.parts.headers && c.headers > 0 {
            rest.push(format!("页眉页脚 {} 个", c.headers));
        }
        if !self.parts.comments && c.comments > 0 {
            rest.push(format!("批注 {} 条", c.comments));
        }
        if !self.parts.revisions && c.revisions > 0 {
            rest.push(format!("修订 {} 条", c.revisions));
        }
        (!rest.is_empty()).then(|| format!("还有{}没列出来。", rest.join("、")))
    }
}

#[cfg(test)]
#[test]
fn bounded_note_excerpt() {
    let mut p = Package::new();
    let xml = format!(
        r#"<w:footnotes xmlns:w="{NS_W}"><w:footnote w:id="1"><w:p><w:commentRangeStart w:id="1"/><w:r><w:t>{}</w:t></w:r></w:p></w:footnote></w:footnotes>"#,
        "字".repeat(5000)
    );
    p.set("word/footnotes.xml", xml.into_bytes());
    assert_eq!(
        note_anchors(&p, &Refs::default()).unwrap()["1"]
            .2
            .chars()
            .count(),
        40
    );
}
