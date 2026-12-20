//! 段和字的有效格式。样式链及字体槽位沿用 verify，另留直接属性和继承值供归因。

use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use engine_core::Cancel;
use roxmltree::{Document as Tree, Node};
use serde::Serialize;

use crate::NS_W;
use crate::dom::{child, is, wval};
use crate::verify::{self, Attrs, Styles};

pub(super) const DEFAULTS: &str = "文档默认";
mod table;
pub(super) use table::{Grid, Position, TableVariant};

const PARAGRAPH: &[&str] = &[
    "jc",
    "spacing",
    "ind",
    "pageBreakBefore",
    "numPr",
    "shd",
    "pBdr",
];
const RUN: &[&str] = &[
    "sz",
    "b",
    "i",
    "u",
    "strike",
    "dstrike",
    "vanish",
    "color",
    "highlight",
    "vertAlign",
    "spacing",
    "w",
    "position",
    "shd",
    "bdr",
];
/// 开关属性：同类样式沿 basedOn 就近取值；表格、段落、字符三类样式里和文档默认不同的声明各反转一次
/// （Word 实测，见 `docs/decisions.md`「读回」）；直接格式按绝对值。
const TOGGLES: [&str; 5] = ["b", "i", "strike", "dstrike", "vanish"];
type Toggles = [Option<bool>; TOGGLES.len()];

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct Value {
    pub key: String,
    pub shown: String,
    pub raw: String,
}

impl Value {
    pub(super) fn new(
        key: impl Into<String>,
        shown: impl Into<String>,
        raw: impl Into<String>,
    ) -> Self {
        Self {
            key: key.into(),
            shown: shown.into(),
            raw: raw.into(),
        }
    }

    pub(super) fn literal(raw: &str) -> Self {
        Self::new(raw, raw, raw)
    }
}

pub(super) type Values = BTreeMap<&'static str, Value>;
type Layer = BTreeMap<String, Attrs>;

#[derive(Clone, Debug, Serialize)]
pub struct Change {
    pub prop: &'static str,
    pub name: &'static str,
    pub before: String,
    pub after: String,
    pub raw: Raw,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub chars: Option<[usize; 2]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub quote: Option<String>,
    #[serde(skip)]
    pub(super) key: [Option<String>; 2],
    // 字底纹和段底纹同名，样式归因时仍要区分。
    #[serde(skip)]
    pub(super) scope_prop: &'static str,
}

#[derive(Clone, Debug, Serialize)]
pub struct Raw {
    pub before: String,
    pub after: String,
}

impl Change {
    pub(super) fn new(prop: &'static str, before: Option<&Value>, after: Option<&Value>) -> Self {
        let shown = |v: Option<&Value>| {
            v.map(|v| v.shown.clone())
                .unwrap_or_else(|| "未设置".into())
        };
        let raw = |v: Option<&Value>| v.map(|v| v.raw.clone()).unwrap_or_default();
        Self {
            prop: if prop == "paragraph_shading" {
                "shading"
            } else {
                prop
            },
            name: name(prop),
            scope_prop: prop,
            before: shown(before),
            after: shown(after),
            raw: Raw {
                before: raw(before),
                after: raw(after),
            },
            chars: None,
            quote: None,
            key: [before.map(|v| v.key.clone()), after.map(|v| v.key.clone())],
        }
    }
}

pub(super) fn equal(a: Option<&Value>, b: Option<&Value>) -> bool {
    a.map(|v| &v.key) == b.map(|v| &v.key)
}

pub(super) fn changes(before: &Values, after: &Values) -> Vec<Change> {
    before
        .keys()
        .chain(after.keys())
        .copied()
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter_map(|prop| {
            let (a, b) = (before.get(prop), after.get(prop));
            (!equal(a, b)).then(|| Change::new(prop, a, b))
        })
        .collect()
}

fn name(prop: &str) -> &'static str {
    match prop {
        "style" => "样式",
        "name" => "名称",
        "based_on" => "基于",
        "align" => "对齐",
        "line_spacing" => "行距",
        "space_before" => "段前",
        "space_after" => "段后",
        "indent_left" => "左缩进",
        "indent_right" => "右缩进",
        "indent_first" => "首行或悬挂缩进",
        "page_break_before" => "段前分页",
        "font_east_asia" => "中文字体",
        "font_latin" => "西文字体",
        "size" => "字号",
        "bold" => "加粗",
        "italic" => "斜体",
        "underline" => "下划线",
        "strike" => "删除线",
        "color" => "颜色",
        "highlight" => "突出显示",
        "vert_align" => "上下标",
        "hidden" => "隐藏",
        "list" => "列表",
        "char_spacing" => "字间距",
        "char_scale" => "字符缩放",
        "char_position" => "字符位置",
        "shading" => "字符底纹",
        "paragraph_shading" => "段落底纹",
        "char_border" => "字符边框",
        "border_top" => "段落上边框",
        "border_bottom" => "段落下边框",
        "border_left" => "段落左边框",
        "border_right" => "段落右边框",
        "border_between" => "段落间边框",
        "cell_shading" => "格子底纹",
        "cell_border_top" => "格子上边框",
        "cell_border_bottom" => "格子下边框",
        "cell_border_left" => "格子左边框",
        "cell_border_right" => "格子右边框",
        "table_look" => "表格条件格式",
        "table_columns" => "表格列宽",
        "cell_span" => "横向合并",
        "cell_merge" => "纵向合并",
        "paper_size" => "纸张",
        "orientation" => "方向",
        "margin_top" => "上边距",
        "margin_bottom" => "下边距",
        "margin_left" => "左边距",
        "margin_right" => "右边距",
        "gutter" => "装订线",
        "header_distance" => "页眉距离",
        "footer_distance" => "页脚距离",
        "columns" => "分栏",
        "page_number_format" => "页码格式",
        "page_number_start" => "页码起始",
        "different_first_page" => "首页不同",
        "different_odd_even" => "奇偶页不同",
        _ => unreachable!("读回属性 {prop}"),
    }
}

fn layer(acc: &mut Layer, properties: Option<Node>, keys: &[&str], style: bool) {
    let Some(properties) = properties else { return };
    for el in properties
        .children()
        .filter(|n| n.tag_name().namespace() == Some(NS_W))
    {
        let name = el.tag_name().name();
        if !keys.contains(&name) {
            continue;
        }
        if style && TOGGLES.contains(&name) {
            // 样式里的开关由 settle_toggles 按类叠加。
            continue;
        }
        if matches!(name, "pBdr" | "tcBorders" | "tblBorders") {
            for edge in el
                .children()
                .filter(|n| n.tag_name().namespace() == Some(NS_W))
            {
                let side = match edge.tag_name().name() {
                    "start" => "left",
                    "end" => "right",
                    side => side,
                };
                acc.insert(format!("{name}:{side}"), attributes(edge));
            }
            continue;
        }
        let attrs: Attrs = if name == "numPr" {
            ["numId", "ilvl"]
                .into_iter()
                .filter_map(|k| {
                    child(el, k)
                        .and_then(wval)
                        .map(|v| (k.to_string(), v.to_string()))
                })
                .collect()
        } else {
            attributes(el)
        };
        if name == "numPr" {
            acc.entry(name.to_string()).or_default().extend(attrs);
        } else if name == "ind" || (name == "spacing" && is(&properties, "pPr")) {
            let slot = acc.entry(name.to_string()).or_default();
            // 缩进的字符数和 twips 各管各的：直接格式只写 twips 时，样式里的字符数照样有效
            // （Word 另存会照字符数重算 twips），所以写了 twips 的只清 twips、写了字符数的只清字符数。
            let groups: &[&[&str]] = if name == "spacing" {
                &[
                    &["before", "beforeLines", "beforeAutospacing"],
                    &["after", "afterLines", "afterAutospacing"],
                ]
            } else {
                &[
                    &["start", "left"],
                    &["startChars", "leftChars"],
                    &["end", "right"],
                    &["endChars", "rightChars"],
                    &["firstLine", "hanging"],
                    &["firstLineChars", "hangingChars"],
                ]
            };
            for group in groups {
                if group.iter().any(|a| attrs.contains_key(*a)) {
                    for attr in *group {
                        slot.remove(*attr);
                    }
                }
            }
            slot.extend(attrs);
        } else {
            acc.insert(name.to_string(), attrs);
        }
    }
    verify::layer(acc, Some(properties), &["rFonts"]);
}

fn attributes(el: Node) -> Attrs {
    el.attributes()
        .filter(|a| a.namespace() == Some(NS_W))
        .map(|a| (a.name().to_string(), a.value().to_string()))
        .collect()
}

/// 一类样式按优先级就近的开关声明。
fn declared_toggles(chain: &[Node]) -> Toggles {
    let mut out = [None; TOGGLES.len()];
    for &s in chain {
        if let Some(rpr) = child(s, "rPr") {
            for (slot, name) in out.iter_mut().zip(TOGGLES) {
                if let Some(el) = child(rpr, name) {
                    *slot = Some(crate::dom::on(el));
                }
            }
        }
    }
    out
}

/// `acc` 里只有文档默认的开关时调用：每类样式的声明和文档默认不同就反转一次，相同的不起作用。
fn settle_toggles(acc: &mut Layer, layers: &[Toggles]) {
    for (k, name) in TOGGLES.iter().enumerate() {
        let default = toggle(acc, name);
        let declared = layers.iter().filter_map(|l| l[k]).collect::<Vec<_>>();
        if declared.is_empty() {
            continue;
        }
        let on = declared
            .into_iter()
            .fold(default, |v, d| if d == default { v } else { !v });
        acc.insert(
            (*name).into(),
            Attrs::from([("val".into(), if on { "1" } else { "0" }.into())]),
        );
    }
}

fn attr<'a>(props: &'a Layer, el: &str, a: &str) -> Option<&'a str> {
    props.get(el)?.get(a).map(String::as_str)
}

fn toggle(props: &Layer, el: &str) -> bool {
    props.contains_key(el) && !matches!(attr(props, el, "val"), Some("false" | "0" | "off"))
}

pub(super) fn number(n: f64) -> String {
    format!("{n:.2}")
        .trim_end_matches('0')
        .trim_end_matches('.')
        .to_string()
}

pub(super) fn length(raw: &str, cm: bool) -> Value {
    let (n, factor) = [
        ("cm", 1440.0 / 2.54),
        ("mm", 144.0 / 2.54),
        ("in", 1440.0),
        ("pt", 20.0),
        ("pc", 240.0),
        ("pi", 240.0),
    ]
    .into_iter()
    .find_map(|(u, f)| raw.strip_suffix(u).map(|s| (s, f)))
    .unwrap_or((raw, 1.0));
    let Ok(n) = n.parse::<f64>() else {
        return Value::literal(raw);
    };
    let twips = (n * factor).round();
    let shown = if cm {
        format!("{} 厘米", number(twips * 2.54 / 1440.0))
    } else {
        format!("{} 磅", number(twips / 20.0))
    };
    Value::new(twips.to_string(), shown, raw)
}

fn label(key: &str, options: &[(&str, &str)], raw: impl Into<String>) -> Value {
    let shown = options
        .iter()
        .find(|(k, _)| *k == key)
        .map_or(key, |(_, v)| v);
    Value::new(key, shown, raw)
}

fn switch(on: bool, yes: &str, no: &str, raw: impl Into<String>) -> Value {
    Value::new(if on { "1" } else { "0" }, if on { yes } else { no }, raw)
}

/// 先解析抽象级别，再叠加编号实例的整级覆盖及起始值覆盖。
#[derive(Default)]
pub(super) struct Lists {
    levels: BTreeMap<(String, String), ListLevel>,
    /// 有整级覆盖或起始值覆盖的（编号实例，级别）：Word 从这里另起计数
    overrides: BTreeSet<(String, String)>,
}

struct ListLevel {
    start: String,
    format: String,
    text: String,
    suffix: String,
    legal: bool,
}

impl ListLevel {
    fn new(level: Option<Node>) -> Self {
        let value = |tag, default: &str| {
            level
                .and_then(|l| child(l, tag))
                .and_then(wval)
                .unwrap_or(default)
                .to_string()
        };
        Self {
            start: value("start", "1"),
            format: value("numFmt", "decimal"),
            text: value("lvlText", ""),
            suffix: value("suff", "tab"),
            legal: level
                .and_then(|l| child(l, "isLgl"))
                .is_some_and(crate::dom::on),
        }
    }
}

impl Lists {
    pub(super) fn new(tree: Option<&Tree>) -> Self {
        let mut out = Self::default();
        let Some(tree) = tree else { return out };
        let abstracts: BTreeMap<_, _> = tree
            .descendants()
            .filter(|n| is(n, "abstractNum"))
            .filter_map(|n| Some((n.attribute((NS_W, "abstractNumId"))?, n)))
            .collect();
        for num in tree.descendants().filter(|n| is(n, "num")) {
            let Some(id) = num.attribute((NS_W, "numId")) else {
                continue;
            };
            let mut levels = BTreeMap::new();
            if let Some(abs) = child(num, "abstractNumId")
                .and_then(wval)
                .and_then(|id| abstracts.get(id))
            {
                for l in abs.children().filter(|l| is(l, "lvl")) {
                    levels.insert(
                        l.attribute((NS_W, "ilvl")).unwrap_or("0"),
                        ListLevel::new(Some(l)),
                    );
                }
            }
            for o in num.children().filter(|l| is(l, "lvlOverride")) {
                let index = o.attribute((NS_W, "ilvl")).unwrap_or("0");
                if child(o, "lvl").is_some() || child(o, "startOverride").is_some() {
                    out.overrides.insert((id.into(), index.into()));
                }
                if let Some(l) = child(o, "lvl") {
                    levels.insert(index, ListLevel::new(Some(l)));
                }
                if let Some(start) = child(o, "startOverride").and_then(wval) {
                    levels
                        .entry(index)
                        .or_insert_with(|| ListLevel::new(None))
                        .start = start.into();
                }
            }
            out.levels.extend(
                levels
                    .into_iter()
                    .map(|(level, value)| ((id.into(), level.into()), value)),
            );
        }
        out
    }

    /// 这个编号实例在这一级有覆盖（整级或起始值）：用到它的第一段另起编号（Word 的「重新开始于 1」）。
    /// 认的是覆盖，不是 numId 的值（Word 另存会重编）。
    pub(super) fn restarts(&self, num: &str, level: &str) -> bool {
        self.overrides
            .contains(&(num.to_string(), level.to_string()))
    }

    /// 另起编号的那一段：比较键、显示值都带上
    pub(super) fn mark_restart(value: &mut Value) {
        value.key.push_str("+restart");
        value.shown.push_str("，重新编号");
    }

    fn value(&self, p: &Layer) -> Value {
        let num = attr(p, "numPr", "numId").unwrap_or("0");
        let level = attr(p, "numPr", "ilvl").unwrap_or("0");
        let raw = format!("numId={num}, ilvl={level}");
        if num == "0" {
            return Value::new("none", "无", raw);
        }
        let fallback = ListLevel::new(None);
        let l = self
            .levels
            .get(&(num.into(), level.into()))
            .unwrap_or(&fallback);
        let shown_level = level.parse::<usize>().map_or(1, |n| n.saturating_add(1));
        let name = if l.format == "bullet" {
            "项目符号"
        } else {
            "编号"
        };
        let mut shown = format!("{name} {shown_level} 级");
        if !matches!(l.format.as_str(), "decimal" | "bullet") {
            shown.push_str(&format!("，格式 {}", l.format));
        }
        if !l.text.is_empty() {
            shown.push_str(&format!("，显示「{}」", l.text));
        }
        if l.start != "1" {
            shown.push_str(&format!("，从 {} 开始", l.start));
        }
        if l.suffix != "tab" {
            shown.push_str(&format!("，编号后 {}", l.suffix));
        }
        if l.legal {
            shown.push_str("，各级用十进制");
        }
        let key = serde_json::json!([shown_level, l.format, l.start, l.text, l.suffix, l.legal])
            .to_string();
        Value::new(
            key,
            shown,
            format!(
                "{raw}, numFmt={}, start={}, lvlText={}, suff={}, isLgl={}",
                l.format, l.start, l.text, l.suffix, l.legal
            ),
        )
    }
}

fn paragraph_values(p: &Layer, lists: &Lists, theme: &Theme, defaults: bool) -> Values {
    let mut out = Values::new();
    if defaults || p.contains_key("numPr") {
        out.insert("list", lists.value(p));
    }
    if defaults || p.contains_key("jc") {
        let raw = attr(p, "jc", "val").unwrap_or("left");
        let key = match raw {
            "start" => "left",
            "end" => "right",
            "distribute" => "distribute",
            _ => raw,
        };
        out.insert(
            "align",
            label(
                key,
                &[
                    ("left", "左对齐"),
                    ("right", "右对齐"),
                    ("center", "居中"),
                    ("both", "两端对齐"),
                    ("distribute", "分散对齐"),
                ],
                format!("jc={raw}"),
            ),
        );
    }
    let spacing = |a| attr(p, "spacing", a);
    if defaults || spacing("line").is_some() || spacing("lineRule").is_some() {
        let raw = spacing("line").unwrap_or("240");
        let rule = spacing("lineRule").unwrap_or("auto");
        let mut v = if rule == "auto" {
            raw.parse::<i64>().map_or_else(
                |_| Value::literal(raw),
                |n| {
                    Value::new(
                        n.to_string(),
                        format!("{} 倍", number(n as f64 / 240.0)),
                        raw,
                    )
                },
            )
        } else {
            let mut v = length(raw, false);
            let name = match rule {
                "exact" => "固定值",
                "atLeast" => "最小值",
                _ => rule,
            };
            v.shown = format!("{name} {}", v.shown);
            v
        };
        v.key = format!("{rule}:{}", v.key);
        v.raw = format!("line={raw}, lineRule={rule}");
        out.insert("line_spacing", v);
    }
    for (prop, absolute, lines, auto) in [
        ("space_before", "before", "beforeLines", "beforeAutospacing"),
        ("space_after", "after", "afterLines", "afterAutospacing"),
    ] {
        let val = if let Some(raw) = spacing(auto).filter(|v| is_on(v)) {
            Some(Value::new("auto", "自动", format!("{auto}={raw}")))
        } else if let Some(raw) = spacing(lines).filter(|v| raw_nonzero(v)) {
            Some(fraction(raw, lines, "行"))
        } else if let Some(raw) = spacing(absolute).or(defaults.then_some("0")) {
            let mut v = length(raw, false);
            v.raw = format!("{absolute}={raw}");
            Some(v)
        } else {
            spacing(auto)
                .or_else(|| spacing(lines))
                .map(|raw| Value::new("0", "0 磅", raw))
        };
        if let Some(val) = val {
            out.insert(prop, val);
        }
    }
    for (prop, names) in [
        (
            "indent_left",
            &["startChars", "leftChars", "start", "left"][..],
        ),
        (
            "indent_right",
            &["endChars", "rightChars", "end", "right"][..],
        ),
        (
            "indent_first",
            &["hangingChars", "firstLineChars", "hanging", "firstLine"][..],
        ),
    ] {
        // 有不为 0 的字符数就只看字符数（twips 是 Word 照它算的，另存会变），否则看 twips
        let present = |chars: bool| {
            names
                .iter()
                .filter(move |a| a.ends_with("Chars") == chars)
                .find_map(|a| attr(p, "ind", a).map(|raw| (*a, raw)))
        };
        let indent = present(true)
            .filter(|(_, raw)| raw_nonzero(raw))
            .or_else(|| present(false))
            .or_else(|| present(true));
        if let Some((a, raw)) = indent.or_else(|| defaults.then_some((names[names.len() - 1], "0")))
        {
            let mut v = if a.ends_with("Chars") {
                fraction(raw, a, "字符")
            } else {
                length(raw, true)
            };
            if a.starts_with("hanging") && v.key != "0" {
                v.key = format!("hanging:{}", v.key);
                v.shown = format!("悬挂 {}", v.shown);
            }
            // Word 实测：有悬挂字符数时左缩进 = 左缩进字符数 + 悬挂量，left 的 twips 不用（另存照这个重写）。
            // 比的是正文左基线：左缩进字符数，没有就是 0。
            if prop == "indent_left"
                && !a.ends_with("Chars")
                && let Some(chars) = attr(p, "ind", "hangingChars").filter(|v| raw_nonzero(v))
            {
                let mut zero = length("0", true);
                zero.raw = format!("{a}={raw}, hangingChars={chars}");
                out.insert(prop, zero);
                continue;
            }
            v.raw = format!("{a}={raw}");
            out.insert(prop, v);
        }
    }
    if defaults || p.contains_key("pageBreakBefore") {
        let on = toggle(p, "pageBreakBefore");
        out.insert(
            "page_break_before",
            switch(
                on,
                "段前分页",
                "不分页",
                format!("pageBreakBefore={}", u8::from(on)),
            ),
        );
    }
    if defaults || p.contains_key("shd") {
        out.insert("paragraph_shading", theme.shading(p.get("shd")));
    }
    for (side, prop) in [
        ("top", "border_top"),
        ("bottom", "border_bottom"),
        ("left", "border_left"),
        ("right", "border_right"),
        ("between", "border_between"),
    ] {
        let attrs = p.get(&format!("pBdr:{side}"));
        if defaults || attrs.is_some() {
            out.insert(prop, theme.border(attrs));
        }
    }
    out
}

fn is_on(v: &str) -> bool {
    matches!(v, "1" | "true" | "on")
}

fn raw_nonzero(v: &str) -> bool {
    v.parse::<i64>() != Ok(0)
}

fn fraction(raw: &str, attr: &str, unit: &str) -> Value {
    raw.parse::<i64>().map_or_else(
        |_| Value::literal(raw),
        |n| {
            let k = if n == 0 {
                "0".into()
            } else {
                format!("{unit}:{n}")
            };
            Value::new(
                k,
                format!("{} {unit}", number(n as f64 / 100.0)),
                format!("{attr}={raw}"),
            )
        },
    )
}

#[derive(Default)]
pub(super) struct Theme {
    fonts: BTreeMap<String, String>,
    colors: BTreeMap<String, u32>,
}

impl Theme {
    pub(super) fn new(tree: Option<&Tree>) -> Self {
        const A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
        let mut fonts = BTreeMap::new();
        if let Some(tree) = tree {
            for major in ["major", "minor"] {
                let name = format!("{major}Font");
                let Some(family) = tree
                    .descendants()
                    .find(|d| d.has_tag_name((A, name.as_str())))
                else {
                    continue;
                };
                let face = |tag| {
                    family
                        .children()
                        .find(|d| d.has_tag_name((A, tag)))
                        .and_then(|n| n.attribute("typeface"))
                        .filter(|v| !v.is_empty())
                };
                let latin = face("latin").unwrap_or("");
                let east = face("ea")
                    .or_else(|| {
                        ["Hans", "Hant", "Jpan", "Hang"]
                            .into_iter()
                            .find_map(|script| {
                                family
                                    .children()
                                    .find(|d| {
                                        d.has_tag_name((A, "font"))
                                            && d.attribute("script") == Some(script)
                                    })
                                    .and_then(|n| n.attribute("typeface"))
                                    .filter(|v| !v.is_empty())
                            })
                    })
                    .unwrap_or(latin);
                for (slot, value) in [("Ascii", latin), ("HAnsi", latin), ("EastAsia", east)] {
                    fonts.insert(format!("{major}{slot}"), value.to_string());
                }
            }
        }
        let colors = tree
            .and_then(|t| t.descendants().find(|n| n.has_tag_name((A, "clrScheme"))))
            .into_iter()
            .flat_map(|n| n.children().filter(Node::is_element))
            .filter_map(|n| {
                let c = n.first_element_child()?;
                let rgb = match c.tag_name().name() {
                    "srgbClr" => c.attribute("val"),
                    "sysClr" => c.attribute("lastClr"),
                    _ => None,
                }?;
                (rgb.len() == 6).then_some(())?;
                Some((
                    n.tag_name().name().to_string(),
                    u32::from_str_radix(rgb, 16).ok()?,
                ))
            })
            .collect();
        Self { fonts, colors }
    }

    fn color(&self, p: &Layer, raw: &str) -> Value {
        self.paint(
            p.get("color"),
            raw,
            "color",
            ["themeColor", "themeTint", "themeShade"],
        )
    }

    fn paint(&self, attrs: Option<&Attrs>, raw: &str, name: &str, tags: [&str; 3]) -> Value {
        let get = |tag| attrs.and_then(|a| a.get(tag)).map(String::as_str);
        let [theme_tag, tint_tag, shade_tag] = tags;
        let mut original = format!("{name}={raw}");
        let hex = |s: &str| {
            (s.len() == 6)
                .then(|| u32::from_str_radix(s, 16).ok())
                .flatten()
        };
        let mut fallback = None;
        let rgb = if let Some(name) =
            get(theme_tag).filter(|s| !matches!(*s, "none" | "auto" | "nil"))
        {
            let tint = get(tint_tag);
            let shade = get(shade_tag);
            original.push_str(&format!(", {theme_tag}={name}"));
            for (tag, value) in [(tint_tag, tint), (shade_tag, shade)] {
                if let Some(value) = value {
                    original.push_str(&format!(", {tag}={value}"));
                }
            }
            let slot = match name {
                "dark1" | "text1" => "dk1",
                "dark2" | "text2" => "dk2",
                "light1" | "background1" => "lt1",
                "light2" | "background2" => "lt2",
                "hyperlink" => "hlink",
                "followedHyperlink" => "folHlink",
                s => s,
            };
            self.colors
                .get(slot)
                .and_then(|&rgb| {
                    let mut parts = [16, 8, 0].map(|shift| f64::from((rgb >> shift) & 255) / 255.0);
                    let lo = parts.into_iter().fold(1.0, f64::min);
                    let hi = parts.into_iter().fold(0.0, f64::max);
                    let light = (hi + lo) / 2.0;
                    let factor =
                        |v: &str| u8::from_str_radix(v, 16).ok().map(|n| f64::from(n) / 255.0);
                    // 两者同时有值时用 tint。保留色相、饱和度，只改 HSL 的亮度。
                    let adjusted = if let Some(value) = tint {
                        1.0 - (1.0 - light) * factor(value)?
                    } else if let Some(value) = shade {
                        light * factor(value)?
                    } else {
                        return Some(rgb);
                    };
                    let chroma = light.min(1.0 - light);
                    let scale = if chroma == 0.0 {
                        0.0
                    } else {
                        adjusted.min(1.0 - adjusted) / chroma
                    };
                    for part in &mut parts {
                        *part = ((*part - light) * scale + adjusted).clamp(0.0, 1.0);
                    }
                    Some(
                        parts
                            .into_iter()
                            .fold(0, |rgb, part| (rgb << 8) | (part * 255.0).round() as u32),
                    )
                })
                .or_else(|| {
                    fallback = Some(name);
                    hex(raw)
                })
        } else {
            hex(raw)
        };
        let mut value = rgb.map_or_else(
            || label(raw, &[("auto", "自动")], &original),
            |rgb| Value::new(format!("{rgb:06X}"), format!("#{rgb:06X}"), &original),
        );
        if let Some(name) = fallback {
            value.key = format!(
                "{}:{name}:{:?}:{:?}",
                value.key,
                get(tint_tag),
                get(shade_tag)
            );
            value.shown = format!("{}（主题 {name}）", value.shown);
        }
        value
    }

    fn shading(&self, attrs: Option<&Attrs>) -> Value {
        let get = |tag| attrs.and_then(|a| a.get(tag)).map(String::as_str);
        let none = |s: &str| matches!(s, "auto" | "none" | "nil" | "");
        let fill = get("fill").filter(|s| !none(s)).unwrap_or("auto");
        let fill = self.paint(
            attrs,
            fill,
            "fill",
            ["themeFill", "themeFillTint", "themeFillShade"],
        );
        let pattern = get("val").unwrap_or("clear");
        if matches!(pattern, "nil" | "none" | "clear" | "auto") {
            if fill.key == "auto" {
                return Value::new("none", "无", "fill=auto");
            }
            return fill;
        }
        let color = get("color").filter(|s| !none(s)).unwrap_or("auto");
        let color = self.paint(
            attrs,
            color,
            "color",
            ["themeColor", "themeTint", "themeShade"],
        );
        Value::new(
            serde_json::json!([fill.key, pattern, color.key]).to_string(),
            format!("{}，图案 {pattern}，前景色 {}", fill.shown, color.shown),
            format!("{}, val={pattern}, {}", fill.raw, color.raw),
        )
    }

    fn border(&self, attrs: Option<&Attrs>) -> Value {
        let get = |tag| attrs.and_then(|a| a.get(tag)).map(String::as_str);
        let line = get("val").unwrap_or("none");
        if matches!(line, "none" | "nil") {
            return Value::new("none", "无", "val=none");
        }
        let sz = get("sz").and_then(|s| s.parse::<i64>().ok()).unwrap_or(0);
        let space = get("space")
            .and_then(|s| s.parse::<i64>().ok())
            .unwrap_or(0);
        let color = get("color")
            .filter(|s| !matches!(*s, "none" | "nil" | ""))
            .unwrap_or("auto");
        let color = self.paint(
            attrs,
            color,
            "color",
            ["themeColor", "themeTint", "themeShade"],
        );
        let shadow = get("shadow").is_some_and(is_on);
        let frame = get("frame").is_some_and(is_on);
        let line_name = match line {
            "single" => "单线",
            "double" => "双线",
            "dotted" => "点线",
            "dashed" => "虚线",
            "thick" => "粗线",
            "wave" => "波浪线",
            _ => line,
        };
        let mut shown = format!(
            "{line_name}，{} 磅，{}",
            number(sz as f64 / 8.0),
            color.shown
        );
        if space != 0 {
            shown.push_str(&format!("，距正文 {space} 磅"));
        }
        if shadow {
            shown.push_str("，阴影");
        }
        if frame {
            shown.push_str("，框线");
        }
        Value::new(
            serde_json::json!([line, sz, color.key, space, shadow, frame]).to_string(),
            shown,
            format!(
                "val={line}, sz={sz}, {}, space={space}, shadow={shadow}, frame={frame}",
                color.raw
            ),
        )
    }

    fn font(&self, p: &Layer, slots: &[&str]) -> Option<Value> {
        let (slot, raw) = slots.iter().find_map(|slot| {
            attr(p, "rFonts", slot)
                .filter(|v| !v.is_empty())
                .map(|v| (*slot, v))
        })?;
        if let Some(key) = raw.strip_prefix("theme:") {
            let name = self
                .fonts
                .get(key)
                .map(String::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or(key);
            let name = crate::spec::font_zh(name).unwrap_or(name);
            Some(Value::new(name, name, format!("{slot}Theme={key}")))
        } else {
            // Word 另存会把中文字体名写成英文（宋体 → SimSun）：比值、指纹都用中文名
            let name = crate::spec::font_zh(raw).unwrap_or(raw);
            Some(Value::new(name, name, format!("{slot}={raw}")))
        }
    }
}

fn run_values(p: &Layer, theme: &Theme, defaults: bool) -> Values {
    let mut out = Values::new();
    for (prop, slots) in [
        ("font_latin", &["ascii", "hAnsi"][..]),
        ("font_east_asia", &["eastAsia"][..]),
    ] {
        if let Some(v) = theme.font(p, slots) {
            out.insert(prop, v);
        }
    }
    if let Some(raw) = attr(p, "sz", "val").or(defaults.then_some("20")) {
        let shown = raw
            .parse::<f64>()
            .map_or_else(|_| raw.to_string(), |n| format!("{} 磅", number(n / 2.0)));
        out.insert("size", Value::new(raw, shown, format!("sz={raw}")));
    }
    for (prop, elements, yes, no) in [
        ("bold", &["b"][..], "加粗", "不加粗"),
        ("italic", &["i"][..], "斜体", "不斜体"),
        ("strike", &["strike", "dstrike"][..], "删除线", "无删除线"),
        ("hidden", &["vanish"][..], "隐藏", "不隐藏"),
    ] {
        if defaults || elements.iter().any(|el| p.contains_key(*el)) {
            let enabled = elements.iter().any(|el| toggle(p, el));
            let raw = elements
                .iter()
                .filter(|el| p.contains_key(**el))
                .map(|el| format!("{el}={}", u8::from(toggle(p, el))))
                .collect::<Vec<_>>()
                .join(", ");
            let v = if prop == "strike" && toggle(p, "dstrike") {
                Value::new("double", "双删除线", raw)
            } else {
                switch(enabled, yes, no, raw)
            };
            out.insert(prop, v);
        }
    }
    for (prop, el, auto, present, labels) in [
        (
            "underline",
            "u",
            "none",
            "single",
            &[
                ("none", "无下划线"),
                ("single", "单下划线"),
                ("double", "双下划线"),
                ("words", "仅字词加下划线"),
                ("dotted", "点状下划线"),
                ("dash", "虚线下划线"),
                ("wave", "波浪下划线"),
            ][..],
        ),
        ("color", "color", "auto", "auto", &[("auto", "自动")][..]),
        (
            "highlight",
            "highlight",
            "none",
            "none",
            &[
                ("none", "无"),
                ("yellow", "黄色"),
                ("green", "绿色"),
                ("red", "红色"),
                ("cyan", "青色"),
                ("blue", "蓝色"),
            ][..],
        ),
        (
            "vert_align",
            "vertAlign",
            "baseline",
            "baseline",
            &[
                ("baseline", "常规"),
                ("superscript", "上标"),
                ("subscript", "下标"),
            ][..],
        ),
    ] {
        if defaults || p.contains_key(el) {
            let raw = attr(p, el, "val").unwrap_or(if p.contains_key(el) { present } else { auto });
            let v = if prop == "color" {
                theme.color(p, raw)
            } else {
                label(raw, labels, format!("{el}={raw}"))
            };
            out.insert(prop, v);
        }
    }
    for (prop, el, default, divisor, unit) in [
        ("char_spacing", "spacing", 0, 20.0, " 磅"),
        ("char_scale", "w", 100, 1.0, "%"),
        ("char_position", "position", 0, 2.0, " 磅"),
    ] {
        if defaults || p.contains_key(el) {
            let n = attr(p, el, "val")
                .and_then(|s| s.parse::<i64>().ok())
                .unwrap_or(default);
            out.insert(
                prop,
                Value::new(
                    n.to_string(),
                    format!("{}{unit}", number(n as f64 / divisor)),
                    format!("{el}={n}"),
                ),
            );
        }
    }
    if defaults || p.contains_key("shd") {
        out.insert("shading", theme.shading(p.get("shd")));
    }
    if defaults || p.contains_key("bdr") {
        out.insert("char_border", theme.border(p.get("bdr")));
    }
    out
}

#[derive(Clone, Default)]
pub(super) struct Format {
    pub values: Values,
    pub inherited: Values,
    pub direct: Values,
    pub chain: Vec<String>,
    pub selected_style: Option<String>,
    /// 所在段的段落样式 id：段落样式换了的不归给样式定义的改动
    pub para_style: String,
    pub table_style: Option<String>,
    pub table_variant: Option<TableVariant>,
}

pub(super) struct Cascade<'a> {
    styles: Option<Styles<'a>>,
    theme: Theme,
    pub lists: Lists,
    default_para: Option<&'a str>,
    default_table: Option<&'a str>,
}

pub(super) struct Paragraph<'a> {
    pub style_id: String,
    pub format: Format,
    /// 有效的编号实例和级别（`numId`、`ilvl`），没有编号是 `None`
    pub list: Option<(String, String)>,
    pub cell: Option<(Value, Format)>,
    run_base: Layer,
    /// 表格样式、段落样式两类的开关声明，字符样式那类在 `characters` 里加
    toggles: [Toggles; 2],
    para_chain: Vec<String>,
    mark: Option<Node<'a, 'a>>,
}

fn style_name<'a>(s: Node<'a, '_>) -> &'a str {
    child(s, "name")
        .and_then(wval)
        .or_else(|| s.attribute((NS_W, "styleId")))
        .unwrap_or("")
}

impl<'a> Cascade<'a> {
    pub(super) fn new(
        styles: Option<&'a Tree<'a>>,
        theme: Option<&Tree>,
        numbering: Option<&Tree>,
    ) -> Self {
        let default = |kind| {
            styles
                .and_then(|s| {
                    s.descendants().find(|d| {
                        is(d, "style")
                            && d.attribute((NS_W, "type")) == Some(kind)
                            && d.attribute((NS_W, "default")).is_some_and(is_on)
                    })
                })
                .and_then(|s| s.attribute((NS_W, "styleId")))
        };
        Self {
            styles: styles.map(Styles::new),
            theme: Theme::new(theme),
            lists: Lists::new(numbering),
            default_para: default("paragraph"),
            default_table: default("table"),
        }
    }

    fn chain(&self, id: Option<&str>) -> Vec<Node<'a, 'a>> {
        let Some(styles) = &self.styles else {
            return Vec::new();
        };
        let mut chain = Vec::new();
        let mut seen = BTreeSet::new();
        let mut id = id;
        while let Some((key, info)) = id.and_then(|id| styles.by_id.get_key_value(id)) {
            if !seen.insert(key) {
                break;
            }
            chain.push(info.node);
            id = child(info.node, "basedOn").and_then(wval);
        }
        chain.reverse();
        chain
    }

    pub(super) fn paragraph(&self, p: Node<'a, 'a>, position: Option<Position>) -> Paragraph<'a> {
        let ppr = child(p, "pPr");
        let id = ppr.and_then(|p| child(p, "pStyle")).and_then(wval);
        let style_id = id.or(self.default_para).unwrap_or("");
        let chain = self.chain(Some(style_id));
        let mut properties = Layer::new();
        let mut run_base = Layer::new();
        if let Some(styles) = &self.styles {
            layer(&mut properties, styles.defaults_ppr, PARAGRAPH, false);
            layer(&mut run_base, styles.defaults_rpr, RUN, false);
        }
        let cell = p.ancestors().find(|n| is(n, "tc"));
        let table_node = cell.and_then(|c| c.ancestors().find(|n| is(n, "tbl")));
        let table = table_node.and_then(|t| {
            child(t, "tblPr")
                .and_then(|pr| child(pr, "tblStyle"))
                .and_then(wval)
                .or(self.default_table)
        });
        let table_chain = self.chain(table);
        let table_format = table_node
            .zip(cell)
            .zip(position)
            .map(|((t, c), pos)| table::Table::new(self, t, c, pos, table, &table_chain));
        let table_layers = table_format
            .as_ref()
            .map_or(&[][..], |t| t.layers.as_slice());
        for &s in table_layers {
            layer(&mut properties, child(s, "pPr"), PARAGRAPH, false);
            layer(&mut run_base, child(s, "rPr"), RUN, true);
        }
        for &s in &chain {
            layer(&mut properties, child(s, "pPr"), PARAGRAPH, false);
            layer(&mut run_base, child(s, "rPr"), RUN, true);
        }
        let toggles = [declared_toggles(table_layers), declared_toggles(&chain)];
        let mut inherited = paragraph_values(&properties, &self.lists, &self.theme, true);
        let style = chain.last().map_or(style_id, |n| style_name(*n));
        // 比的是归一后的名字：Word 另存会把「普通」改成「Normal」、把 a1 这类 id 换成内置的
        inherited.insert("style", Value::new(style_key(style), style, style_id));
        let mut direct_layer = Layer::new();
        layer(&mut direct_layer, ppr, PARAGRAPH, false);
        let mut direct = paragraph_values(&direct_layer, &self.lists, &self.theme, false);
        if let Some(id) = id {
            direct.insert("style", Value::literal(id));
        }
        layer(&mut properties, ppr, PARAGRAPH, false);
        let list = attr(&properties, "numPr", "numId")
            .filter(|n| *n != "0")
            .map(|n| {
                let level = attr(&properties, "numPr", "ilvl").unwrap_or("0");
                (n.to_string(), level.to_string())
            });
        let mut values = paragraph_values(&properties, &self.lists, &self.theme, true);
        values.insert("style", inherited["style"].clone());
        let para_chain: Vec<_> = table_chain
            .iter()
            .chain(&chain)
            .filter_map(|s| s.attribute((NS_W, "styleId")))
            .map(str::to_string)
            .chain([DEFAULTS.into()])
            .collect();
        Paragraph {
            style_id: style_id.into(),
            format: Format {
                values,
                inherited,
                direct,
                chain: para_chain.clone(),
                selected_style: Some(style_id.into()),
                para_style: style_id.into(),
                table_style: table.map(str::to_string),
                table_variant: table_format.as_ref().map(|t| t.variant),
            },
            list,
            cell: table_format.map(|t| (t.look, t.format)),
            run_base,
            toggles,
            para_chain,
            mark: ppr.and_then(|p| child(p, "rPr")),
        }
    }

    pub(super) fn run(&self, para: &Paragraph<'a>, run: Option<Node<'a, 'a>>) -> Arc<Format> {
        let rpr = run.and_then(|r| child(r, "rPr"));
        self.characters(para, rpr)
    }

    pub(super) fn mark(&self, para: &Paragraph<'a>) -> Arc<Format> {
        self.characters(para, para.mark)
    }

    fn characters(&self, para: &Paragraph<'a>, rpr: Option<Node<'a, 'a>>) -> Arc<Format> {
        let mut properties = para.run_base.clone();
        let mut chain = para.para_chain.clone();
        let rstyle = rpr.and_then(|r| child(r, "rStyle")).and_then(wval);
        let characters = self.chain(rstyle);
        for &s in &characters {
            layer(&mut properties, child(s, "rPr"), RUN, true);
            if let Some(id) = s.attribute((NS_W, "styleId")) {
                chain.push(id.into());
            }
        }
        let [table, paragraph] = para.toggles;
        settle_toggles(
            &mut properties,
            &[table, paragraph, declared_toggles(&characters)],
        );
        let inherited = run_values(&properties, &self.theme, true);
        let mut direct = Layer::new();
        layer(&mut direct, rpr, RUN, false);
        layer(&mut properties, rpr, RUN, false);
        Arc::new(Format {
            values: run_values(&properties, &self.theme, true),
            inherited,
            direct: run_values(&direct, &self.theme, false),
            chain,
            selected_style: rstyle.map(str::to_string),
            para_style: para.style_id.clone(),
            table_style: para.format.table_style.clone(),
            table_variant: para.format.table_variant,
        })
    }

    /// 每个样式的有效值（沿 basedOn 链叠在文档默认上，开关按样式类型叠加），另留样式自己写的几项。
    pub(super) fn definitions(
        &self,
        used: &BTreeMap<String, BTreeSet<TableVariant>>,
        cancel: &Cancel,
    ) -> crate::Result<Vec<Definition>> {
        let mut out = Vec::new();
        let mut defaults = Values::new();
        let mut declared_defaults = Values::new();
        if let Some(styles) = &self.styles {
            for (id, info) in &styles.by_id {
                cancel.check()?;
                let s = info.node;
                let kind = s
                    .attribute((NS_W, "type"))
                    .unwrap_or("paragraph")
                    .to_string();
                let chain = self.chain(Some(id));
                let base = if kind == "table" {
                    table::style_layers(&chain, TableVariant::default())
                } else {
                    chain.clone()
                };
                let mut values = self.definition_values(styles, &base, &kind);
                if kind == "table" {
                    values.insert("table_look", table::Look::from_style(&base).value());
                }
                let mut variants = BTreeMap::new();
                if kind == "table" {
                    for &variant in used.get(id).into_iter().flatten() {
                        cancel.check()?;
                        let layers = table::style_layers(&chain, variant);
                        let mut values = self.definition_values(styles, &layers, &kind);
                        values.extend(table::style_cell_values(&self.theme, variant, &layers));
                        values.insert("table_look", table::Look::from_style(&base).value());
                        variants.insert(variant, values);
                    }
                }
                let parent = child(s, "basedOn")
                    .and_then(wval)
                    .filter(|p| styles.by_id.contains_key(*p));
                out.push(Definition {
                    id: id.clone(),
                    name: style_name(s).to_string(),
                    kind,
                    based_on: parent.map(str::to_string),
                    values,
                    variants,
                    declared: self.declared(child(s, "pPr"), child(s, "rPr")),
                });
            }
            let mut para = Layer::new();
            let mut run = Layer::new();
            layer(&mut para, styles.defaults_ppr, PARAGRAPH, false);
            layer(&mut run, styles.defaults_rpr, RUN, false);
            defaults = paragraph_values(&para, &self.lists, &self.theme, true);
            defaults.extend(run_values(&run, &self.theme, true));
            declared_defaults = self.declared(styles.defaults_ppr, styles.defaults_rpr);
        } else {
            defaults.extend(paragraph_values(
                &Layer::new(),
                &self.lists,
                &self.theme,
                true,
            ));
            defaults.extend(run_values(&Layer::new(), &self.theme, true));
        }
        out.push(Definition {
            id: DEFAULTS.into(),
            name: DEFAULTS.into(),
            kind: DEFAULTS.into(),
            based_on: None,
            values: defaults,
            variants: BTreeMap::new(),
            declared: declared_defaults,
        });
        Ok(out)
    }

    fn definition_values(&self, styles: &Styles, layers: &[Node], kind: &str) -> Values {
        let mut run = Layer::new();
        layer(&mut run, styles.defaults_rpr, RUN, false);
        for &s in layers {
            layer(&mut run, child(s, "rPr"), RUN, true);
        }
        settle_toggles(&mut run, &[declared_toggles(layers)]);
        let mut values = run_values(&run, &self.theme, true);
        if kind != "character" {
            let mut para = Layer::new();
            layer(&mut para, styles.defaults_ppr, PARAGRAPH, false);
            for &s in layers {
                layer(&mut para, child(s, "pPr"), PARAGRAPH, false);
            }
            values.extend(paragraph_values(&para, &self.lists, &self.theme, true));
        }
        values
    }

    fn declared(&self, ppr: Option<Node>, rpr: Option<Node>) -> Values {
        let mut p = Layer::new();
        let mut r = Layer::new();
        layer(&mut p, ppr, PARAGRAPH, false);
        layer(&mut r, rpr, RUN, false);
        let mut values = paragraph_values(&p, &self.lists, &self.theme, false);
        values.extend(run_values(&r, &self.theme, false));
        values
    }
}

pub(super) struct Definition {
    pub id: String,
    pub name: String,
    /// `w:type`（paragraph、character、table、numbering）；文档默认是 `DEFAULTS`
    pub kind: String,
    /// 存在的 basedOn 样式 id
    pub based_on: Option<String>,
    /// 有效值
    pub values: Values,
    pub variants: BTreeMap<TableVariant, Values>,
    /// 样式里自己写的几项（加了、删了的样式列这些）
    pub declared: Values,
}

/// 内置样式中英文名（Word 存英文名，WPS 等存中文名）归成一个键：「普通」「正文」「Normal」都是 `normal`，
/// 「标题 1」「heading 1」都是 `heading 1`，「X 字符」「X Char」照 X 归一再加 ` char`。
pub(super) fn style_key(name: &str) -> String {
    const BUILTIN: &[(&str, &[&str])] = &[
        ("normal", &["普通", "正文"]),
        ("default paragraph font", &["默认段落字体"]),
        ("normal table", &["普通表格"]),
        ("no list", &["无列表"]),
        ("header", &["页眉"]),
        ("footer", &["页脚"]),
        ("caption", &["题注"]),
        ("hyperlink", &["超链接"]),
        ("followedhyperlink", &["已访问的超链接"]),
        ("plain text", &["纯文本"]),
        ("table grid", &["网格型"]),
        ("footnote text", &["脚注文本"]),
        ("footnote reference", &["脚注引用"]),
        ("endnote text", &["尾注文本"]),
        ("endnote reference", &["尾注引用"]),
        ("annotation text", &["批注文字"]),
        ("annotation reference", &["批注引用"]),
        ("annotation subject", &["批注主题"]),
        ("balloon text", &["批注框文本"]),
        ("title", &["标题"]),
        ("subtitle", &["副标题"]),
        ("list paragraph", &["列出段落", "列表段落"]),
        ("normal (web)", &["普通(网站)", "普通（网站）"]),
        ("page number", &["页码"]),
        ("toc heading", &["toc 标题"]),
        ("placeholder text", &["占位符文本"]),
        ("strong", &["要点"]),
        ("emphasis", &["强调"]),
        ("body text", &["正文文本"]),
        ("table of figures", &["图表目录"]),
    ];
    let lower = name.trim().to_lowercase();
    let (base, char_style) = match lower
        .strip_suffix(" char")
        .or_else(|| lower.strip_suffix(" 字符"))
        .or_else(|| lower.strip_suffix("字符"))
    {
        Some(base) => (base.trim_end().to_string(), true),
        None => (lower, false),
    };
    let base = if let Some((_, rest)) = ["标题", "heading"]
        .iter()
        .find_map(|p| base.strip_prefix(p).map(|r| (p, r.trim())))
        .filter(|(_, r)| r.len() == 1 && r.chars().all(|c| c.is_ascii_digit()))
    {
        format!("heading {rest}")
    } else if let Some((_, rest)) = ["目录", "toc"]
        .iter()
        .find_map(|p| base.strip_prefix(p).map(|r| (p, r.trim())))
        .filter(|(_, r)| r.len() == 1 && r.chars().all(|c| c.is_ascii_digit()))
    {
        format!("toc {rest}")
    } else {
        BUILTIN
            .iter()
            .find(|(en, zh)| base == *en || zh.contains(&base.as_str()))
            .map_or(base, |(en, _)| en.to_string())
    };
    if char_style {
        format!("{base} char")
    } else {
        base
    }
}
