//! 照模板填 Word（`word_fill`，1.2.0 第 12 期，`decisions/0022`）。两种填法，一次给一种：
//!
//! - **占位和内容控件**（`values`，`values.rs`）：`{{key}}`、`{{a.b}}` 换成值；区块 `{{#key}}…{{/key}}` 按数组重复、
//!   真的出一次、空的去掉，`{{^key}}…{{/key}}` 反过来；区块在一段里、跨几段、在表格行里都行，能套。内容控件按
//!   `w:tag` 或标题对上 key（`controls.rs`）。正文、表格、页眉页脚、脚注尾注、文本框（连兼容副本）都填。
//! - **照第 N 段的样子**（`lines`，`lines.rs`）：把正文一段范围换成一串行，每行照模板第 N 段的段落属性、每列的字格式、
//!   粗体、开头的项目符号写（Pomelo `resume_from_template` 的写法）。
//!
//! 写出前另一条路核对（`check.rs`，roxmltree）：没剩下该填的标记、值读得回来、模板以外的段一字不差、部件都解析得了。

mod controls;
mod lines;
mod tokens;
mod values;

pub(crate) mod check;

#[cfg(test)]
thread_local! {
    /// 测试用：写出前改坏新包，看核对拦不拦得住
    pub(crate) static TAMPER: std::cell::Cell<Option<fn(&mut crate::package::Package)>> =
        const { std::cell::Cell::new(None) };
}

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};

use crate::document::Document;
use crate::patch::Shift;
use crate::{Cancel, Error, Result};

/// 没给值的占位怎么办
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Missing {
    /// 原样留着，列在 `unfilled`
    #[default]
    Keep,
    /// 填成空的（区块当作空的去掉）
    Empty,
}

/// 照第 N 段写的一行
#[derive(Clone, Debug, Default, Deserialize)]
pub struct Line {
    /// 模板里第几段（`word_read` 的段落编号）
    pub like: usize,
    /// 这一行的字：`\t` 分列、`\n` 换行、`**粗**`；空的照那段出一个空段
    #[serde(default)]
    pub text: String,
}

/// 要被换掉的段（含两头）
#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Span {
    pub from: usize,
    pub to: usize,
}

/// `word_fill` 的输入
#[derive(Clone, Debug, Default, Deserialize)]
pub struct FillArgs {
    #[serde(default)]
    pub values: Option<Map<String, Value>>,
    #[serde(default)]
    pub missing: Missing,
    #[serde(default)]
    pub lines: Option<Vec<Line>>,
    #[serde(default)]
    pub replace: Option<Span>,
}

/// 填了（或没填）的一个 key
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Hit {
    /// 区块里的写成「区块.key」
    pub key: String,
    /// `placeholder`（`{{key}}`）、`control`（内容控件）、`block`（区块的标记，没填时）
    pub kind: &'static str,
    /// 几处
    pub count: usize,
    /// 在哪：正文、页眉、页脚、脚注、尾注
    #[serde(rename = "in")]
    pub places: Vec<&'static str>,
}

/// 一个区块
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Block {
    pub key: String,
    /// `{{^key}}` 这种
    pub inverted: bool,
    /// 在模板里出现（算了）几次
    pub times: usize,
    /// 一共出了几份（重复的、出一次的；去掉的是 0）
    pub copies: usize,
}

/// 没做的一处
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Rejected {
    pub key: String,
    pub kind: &'static str,
    pub why: String,
}

/// 填的结果
#[derive(Clone, Debug, Default, Serialize)]
pub struct Filled {
    #[serde(skip)]
    pub bytes: Vec<u8>,
    /// `values` 或 `lines`
    pub mode: &'static str,
    pub filled: Vec<Hit>,
    pub unfilled: Vec<Hit>,
    pub unused: Vec<String>,
    pub blocks: Vec<Block>,
    /// 没给值、按 `missing: empty` 填成空的 key
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub blanked: Vec<String>,
    pub rejected: Vec<Rejected>,
    /// 照第 N 段：写了几行、换掉的段
    #[serde(skip_serializing_if = "Option::is_none")]
    pub lines: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub replaced: Option<Span>,
    /// 段落编号的变化（按改之前的编号）
    pub shifts: Vec<Shift>,
    pub parts: Vec<String>,
    pub warnings: Vec<String>,
    /// 重算改了的域结果（区块复制出来的题注编号、交叉引用这类；没改不写）
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<crate::fields::Change>,
}

impl Filled {
    /// 一共填了几处
    pub fn filled_count(&self) -> usize {
        self.filled.iter().map(|h| h.count).sum()
    }
}

/// 照模板填：`values`、`lines` 给且只给一种（都不给、都给报 `bad_args`）。全都填不了报第一处的原因；
/// 写出前独立核对，不过报 `verify_failed`
pub fn apply(doc: &Document, args: &FillArgs, cancel: &Cancel) -> Result<Filled> {
    match (&args.values, &args.lines) {
        (Some(_), Some(_)) => Err(Error::BadArgs(
            "values 和 lines 一次只给一种：先填占位，再拿新文件照段落写".into(),
        )),
        (None, None) => Err(Error::BadArgs(
            "没给 values 也没给 lines：填占位和内容控件给 values，照第 N 段写一串行给 lines".into(),
        )),
        (Some(values), None) => {
            if args.replace.is_some() {
                return Err(Error::BadArgs("replace 只和 lines 一起用".into()));
            }
            renumber(values::apply(doc, values, args.missing, cancel)?, cancel)
        }
        (None, Some(lines)) => renumber(lines::apply(doc, lines, args.replace, cancel)?, cancel),
    }
}

/// 填好、核对过以后：新文件里有域（区块复制的 `SEQ` 题注、`REF` 这类）就重算全文（`fields::after_edit`）
fn renumber(mut out: Filled, cancel: &Cancel) -> Result<Filled> {
    if out.bytes.is_empty() {
        return Ok(out);
    }
    let doc = Document::open(&out.bytes)?;
    let has = crate::package::story_parts(doc.package())
        .iter()
        .any(|part| {
            doc.package()
                .get_str(part)
                .is_ok_and(|x| x.contains("instrText") || x.contains("fldSimple"))
        });
    if has {
        let bytes = std::mem::take(&mut out.bytes);
        let (bytes, fields) =
            crate::fields::after_edit(bytes, &mut out.parts, &mut out.warnings, cancel)?;
        out.bytes = bytes;
        out.fields = fields;
        out.parts.sort();
        out.parts.dedup();
    }
    Ok(out)
}

/// 值写成字：字符串原样，数字照 JSON，布尔 `true` / `false`，null 空的；对象、数组不行（None）
pub(crate) fn text_of(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Number(n) => Some(n.to_string()),
        Value::Bool(b) => Some(b.to_string()),
        Value::Null => Some(String::new()),
        _ => None,
    }
}

/// 部件 → 给人看的位置
pub(crate) fn place_of(part: &str, main: &str) -> &'static str {
    let base = part.rsplit('/').next().unwrap_or(part);
    if part == main {
        "正文"
    } else if base.starts_with("header") {
        "页眉"
    } else if base.starts_with("footer") {
        "页脚"
    } else if base.starts_with("footnotes") {
        "脚注"
    } else if base.starts_with("endnotes") {
        "尾注"
    } else {
        "别处"
    }
}

/// 收集 key 的次数和位置，最后排成 `Hit`
#[derive(Default)]
pub(crate) struct Tally {
    map: BTreeMap<(String, &'static str), (usize, Vec<&'static str>)>,
    order: Vec<(String, &'static str)>,
}

impl Tally {
    pub(crate) fn add(&mut self, key: &str, kind: &'static str, place: &'static str, n: usize) {
        let k = (key.to_string(), kind);
        if !self.map.contains_key(&k) {
            self.order.push(k.clone());
        }
        let e = self.map.entry(k).or_default();
        e.0 += n;
        if !e.1.contains(&place) {
            e.1.push(place);
        }
    }

    pub(crate) fn hits(&self) -> Vec<Hit> {
        self.order
            .iter()
            .map(|k| {
                let (count, places) = &self.map[k];
                Hit {
                    key: k.0.clone(),
                    kind: k.1,
                    count: *count,
                    places: places.clone(),
                }
            })
            .collect()
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.order.is_empty()
    }
}
