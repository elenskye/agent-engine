//! Word「字数」的算法（v0.4.0 Phase 7，`docs/decisions/0010`）：和 Word「字数统计」不勾「包括文本框、脚注和尾注」
//! 时的数一字不差。规矩都是 2026-12-01 在本机 Word 里一格格试出来的：
//!
//! - **东亚字**一个算一个词：U+2E80 以上（私用区除外）和谚文字母。中西文共用的字（弯引号、省略号、间隔号、
//!   带重音的拉丁字母、希腊和西里尔字母、U+2000–27BF 的标点和符号、私用区）只有所在的 run **直接**写了
//!   `w:hint="eastAsia"` 才算东亚字（字符样式里写的不算），范围照 ECMA-376 第 1 部分 17.3.2.26（rFonts）。
//! - **别的字**连着的算一个词。
//! - **当空白**（隔开词、自己不算）：ASCII 空白、不间断空格、全角空格、长短破折号（— –）、项目符号（•）。
//!   en、em、细空格不当空白。
//! - **自动编号**算进去：编号按格式写出来（「第十二章」4 个词、「1.1」1 个），后面跟制表符、空格时隔开，
//!   什么都不跟时和正文连着。• 和 Symbol 字体的项目符号（U+F0B7）不算，别的符号算一个。
//! - **东亚字体是 Times New Roman** 的 run（run、字符样式、段落样式、文档默认里最近写了的；主题字体照主题取）：
//!   里面的中文也当西文连着算（「中文测试，好的。」1 个词）。别的字体（Arial、Calibri、没装的……）都不这样。
//! - **公式**里的字照显示的连着算（单独一个公式算一个词，「设𝑥为」3 个），结构不隔开；空格只在两个字母、
//!   数字中间才隔开（`a b` 2 个、`w, d` 1 个），不间断空格照样隔开。
//! - 两个以上连着的 `-` 后面跟着字，那个字另起一个词（`--config` 2 个）。
//! - 编号段里只有分页符、或是空的分节段（只显示分节符）时编号不算。
//! - **域**算显示的结果，和前后连着；MACROBUTTON 算代码里宏名后面那段（模板里「单击此处输入……」这类），
//!   和前面连着、后面另起一个词。
//! - 别的和 `outline::para_text` 一样：域代码、删除的字、文本框里的不算。

use std::collections::{BTreeMap, HashMap};

use roxmltree::{Document, Node};

use crate::package::Package;
use crate::{NS_M, NS_W, Result};

/// 当空白：隔开词，自己不算
fn separates(c: char) -> bool {
    c.is_ascii_whitespace()
        || matches!(
            c,
            '\u{a0}' | '\u{3000}' | '\u{2013}' | '\u{2014}' | '\u{2022}' | '\u{2028}' | '\u{2029}'
        )
}

/// 这个字算不算东亚字（一个字算一个词）。`hint`：所在 run 直接写了 `w:hint="eastAsia"`
pub fn east_asian(c: char, hint: bool) -> bool {
    let u = c as u32;
    let always = (0x1100..=0x11FF).contains(&u)
        || (u >= 0x2E80 && !(0xE000..=0xF8FF).contains(&u) && !(0x1D400..=0x1D7FF).contains(&u));
    always
        || hint
            && matches!(
                u,
                0xA1 | 0xA4
                    | 0xA7
                    | 0xA8
                    | 0xAA
                    | 0xAD
                    | 0xAF
                    | 0xB0..=0xB4
                    | 0xB6..=0xBA
                    | 0xBC..=0xBF
                    | 0xD7
                    | 0xF7
                    | 0xE0
                    | 0xE1
                    | 0xE8..=0xEA
                    | 0xEC
                    | 0xED
                    | 0xF2
                    | 0xF3
                    | 0xF9
                    | 0xFA
                    | 0xFC
                    | 0x100..=0x2FF
                    | 0x370..=0x4FF
                    | 0x1E00..=0x1EFF
                    | 0x2000..=0x27BF
                    | 0xE000..=0xF8FF
            )
}

/// 数一串字（每个字带 hint）。两个以上连着的 `-` 后面跟着字时，那个字另起一个词（`--config` 2 个、`ab--` 1 个）
pub fn count(chars: impl IntoIterator<Item = (char, bool)>) -> usize {
    let (mut n, mut in_word, mut hyphens) = (0, false, 0);
    for (c, hint) in chars {
        if separates(c) {
            in_word = false;
        } else if east_asian(c, hint) {
            n += 1;
            in_word = false;
        } else {
            if !in_word || (c != '-' && hyphens >= 2) {
                n += 1;
            }
            in_word = true;
        }
        hyphens = if c == '-' && in_word { hyphens + 1 } else { 0 };
    }
    n
}

fn is(n: &Node, name: &str) -> bool {
    n.is_element() && n.tag_name().name() == name && n.tag_name().namespace() == Some(NS_W)
}

fn child<'a, 'i>(n: Node<'a, 'i>, name: &str) -> Option<Node<'a, 'i>> {
    n.children().find(|c| is(c, name))
}

fn val<'a>(n: Node<'a, '_>) -> Option<&'a str> {
    n.attribute((NS_W, "val"))
}

fn hint_of(rpr: Option<Node>) -> bool {
    rpr.and_then(|r| child(r, "rFonts"))
        .and_then(|f| f.attribute((NS_W, "hint")))
        == Some("eastAsia")
}

// ---------- 东亚字体 ----------

/// 字体设置：直接写的名字，或主题字体
#[derive(Clone, Debug)]
enum Font {
    Name(String),
    Theme(String),
}

fn ea_font(rpr: Option<Node>) -> Option<Font> {
    let f = child(rpr?, "rFonts")?;
    if let Some(t) = f.attribute((NS_W, "eastAsiaTheme")) {
        return Some(Font::Theme(t.to_string()));
    }
    f.attribute((NS_W, "eastAsia"))
        .map(|n| Font::Name(n.to_string()))
}

/// 各层样式的东亚字体：哪个字是「西文字体里的中文」（Word 只对 Times New Roman 这样算，实测）
#[derive(Default)]
struct Fonts {
    defaults: Option<Font>,
    /// 样式 ID → (基于谁, 东亚字体)；段落样式和字符样式放一起（ID 不重）
    styles: HashMap<String, (Option<String>, Option<Font>)>,
    /// 主题：(majorFont latin, minorFont latin, majorFont ea, minorFont ea)
    theme: [String; 4],
}

impl Fonts {
    fn read(styles: Option<&Document>, theme: Option<&Document>) -> Fonts {
        let mut f = Fonts::default();
        if let Some(doc) = styles {
            f.defaults = doc
                .descendants()
                .find(|x| is(x, "rPrDefault"))
                .and_then(|d| ea_font(child(d, "rPr")));
            for st in doc.descendants().filter(|x| is(x, "style")) {
                if let Some(id) = st.attribute((NS_W, "styleId")) {
                    f.styles.insert(
                        id.to_string(),
                        (
                            child(st, "basedOn").and_then(val).map(String::from),
                            ea_font(child(st, "rPr")),
                        ),
                    );
                }
            }
        }
        if let Some(t) = theme {
            const A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
            let face = |scheme: &str, kind: &str| {
                t.descendants()
                    .find(|x| x.tag_name().name() == scheme && x.tag_name().namespace() == Some(A))
                    .and_then(|s| {
                        s.children().find(|x| {
                            x.tag_name().name() == kind && x.tag_name().namespace() == Some(A)
                        })
                    })
                    .and_then(|x| x.attribute("typeface"))
                    .unwrap_or("")
                    .to_string()
            };
            f.theme = [
                face("majorFont", "latin"),
                face("minorFont", "latin"),
                face("majorFont", "ea"),
                face("minorFont", "ea"),
            ];
        }
        f
    }

    fn name(&self, font: &Font) -> String {
        match font {
            Font::Name(n) => n.clone(),
            Font::Theme(t) => match t.as_str() {
                "majorHAnsi" | "majorAscii" => self.theme[0].clone(),
                "minorHAnsi" | "minorAscii" => self.theme[1].clone(),
                "majorEastAsia" => self.theme[2].clone(),
                "minorEastAsia" => self.theme[3].clone(),
                _ => String::new(),
            },
        }
    }

    /// 样式（连同基于的）上的东亚字体
    fn in_style(&self, id: Option<&str>) -> Option<Font> {
        let mut id = id.map(String::from);
        for _ in 0..20 {
            let (based, font) = self.styles.get(id.as_deref()?)?;
            if font.is_some() {
                return font.clone();
            }
            id = based.clone();
        }
        None
    }

    /// 这个 run 的东亚字体是不是 Times New Roman：run 自己、字符样式、段落样式、文档默认，取最近写了的
    fn western(&self, rpr: Option<Node>, pstyle: Option<&str>) -> bool {
        let rstyle = rpr.and_then(|r| child(r, "rStyle")).and_then(val);
        let font = ea_font(rpr)
            .or_else(|| self.in_style(rstyle))
            .or_else(|| self.in_style(pstyle))
            .or_else(|| self.defaults.clone());
        font.is_some_and(|f| self.name(&f).trim().eq_ignore_ascii_case("Times New Roman"))
    }
}

/// 东亚字体是 Times New Roman 的 run：Word 把里面的中文也当西文连着算（「中文测试，好的。」1 个词），
/// 这里换成一个西文字母再数
fn westernize(c: char) -> char {
    if separates(c) || c == '-' { c } else { 'x' }
}

/// 数一段时要的：字体、这一段的段落样式
struct Ctx<'a> {
    fonts: &'a Fonts,
    pstyle: Option<&'a str>,
}

/// 一层域：代码、到了结果没有、代码那几个字的 hint
struct Field {
    code: String,
    result: bool,
    hint: bool,
}

/// MACROBUTTON 显示的字：代码里宏名后面的那些（模板的「单击此处输入……」这类，Word 照显示的算字数）
fn macrobutton(code: &str) -> Option<&str> {
    let code = code.trim_start();
    let rest = code
        .get(..11)
        .filter(|h| h.eq_ignore_ascii_case("MACROBUTTON"))
        .map(|_| &code[11..])?;
    let rest = rest.trim_start();
    let name_end = rest.find(char::is_whitespace).unwrap_or(rest.len());
    Some(rest[name_end..].trim())
}

/// 一段的字和每个字的 hint，取字的规矩和 `outline::para_text` 一样（加上公式、MACROBUTTON、符号）
fn marked(
    n: Node,
    hint: bool,
    western: bool,
    cx: &Ctx,
    fields: &mut Vec<Field>,
    out: &mut Vec<(char, bool)>,
) {
    for c in n.children().filter(|c| c.is_element()) {
        let name = c.tag_name().name();
        if c.tag_name().namespace() == Some(NS_W) {
            match name {
                "t" if western => out.extend(
                    c.text()
                        .unwrap_or("")
                        .chars()
                        .map(|ch| (westernize(ch), false)),
                ),
                "t" => out.extend(c.text().unwrap_or("").chars().map(|ch| (ch, hint))),
                "tab" => out.push(('\t', hint)),
                // 分页符记成换页字（只有它的编号段不算编号）
                "br" if c.attribute((NS_W, "type")) == Some("page") => out.push(('\x0c', hint)),
                "br" | "cr" => out.push(('\n', hint)),
                "noBreakHyphen" => out.push(('-', hint)),
                // 符号字体的字（w:sym）：算一个字，和旁边的字连着
                "sym" => out.push(('x', hint)),
                "fldChar" => match c.attribute((NS_W, "fldCharType")) {
                    Some("begin") => fields.push(Field {
                        code: String::new(),
                        result: false,
                        hint,
                    }),
                    Some("separate") => {
                        if let Some(f) = fields.last_mut() {
                            f.result = true;
                        }
                    }
                    Some("end") => {
                        if let Some(f) = fields.pop()
                            && !f.result
                            && let Some(shown) = macrobutton(&f.code)
                        {
                            // 显示的字和前面连着，后面另起一个词（实测）
                            out.extend(shown.chars().map(|ch| (ch, f.hint)));
                            out.push((' ', false));
                        }
                    }
                    _ => {}
                },
                "instrText" => {
                    if let Some(f) = fields.last_mut().filter(|f| !f.result) {
                        f.code.push_str(c.text().unwrap_or(""));
                    }
                }
                "del" | "moveFrom" | "pPr" | "rPr" | "drawing" | "pict" | "object"
                | "txbxContent" => {}
                "r" => {
                    let rpr = child(c, "rPr");
                    let w = cx.fonts.western(rpr, cx.pstyle);
                    marked(c, hint_of(rpr), w, cx, fields, out)
                }
                _ => marked(c, hint, western, cx, fields, out),
            }
        } else if c.tag_name().namespace() == Some(NS_M) {
            if name == "oMath" {
                math(c, out);
            } else {
                marked(c, false, false, cx, fields, out);
            }
        } else if name != "AlternateContent" {
            marked(c, hint, western, cx, fields, out);
        }
    }
}

/// 公式里的字原样连着算（分式、上下标这些结构不隔开）；公式中间的半角空格只在两个字母、数字（或汉字）中间才隔开
/// （`a b` 2 个、`w, d` 1 个），头尾的半角空格、不间断空格这些和正文一样隔开（实测）
fn math(m: Node, out: &mut Vec<(char, bool)>) {
    let text: Vec<char> = m
        .descendants()
        .filter(|t| {
            t.is_element() && t.tag_name().name() == "t" && t.tag_name().namespace() == Some(NS_M)
        })
        .flat_map(|t| t.text().unwrap_or("").chars())
        .collect();
    for (i, &c) in text.iter().enumerate() {
        if c == ' ' {
            // 公式头尾的空格照样隔开；中间的只在两个字母、数字中间才隔开
            let prev = text[..i].iter().rev().find(|x| **x != ' ');
            let next = text[i + 1..].iter().find(|x| **x != ' ');
            if let (Some(a), Some(b)) = (prev, next)
                && !(a.is_alphanumeric() && b.is_alphanumeric())
            {
                continue;
            }
        }
        out.push((c, false));
    }
}

// ---------- 自动编号 ----------

#[derive(Clone, Debug, Default)]
struct Level {
    start: u32,
    fmt: String,
    text: String,
    suff: String,
    legal: bool,
    /// 这一级在哪一级用过以后重新数（`lvlRestart`；None = 上面任何一级）
    restart: Option<u32>,
    hint: bool,
    /// 编号自己的东亚字体（`lvl/rPr`）
    ea: Option<Font>,
    picture: bool,
    style: Option<String>,
}

/// 一个编号实例：abstractNumId、各级的起始值覆盖、整级覆盖
type Num = (String, BTreeMap<u32, u32>, BTreeMap<u32, Level>);

#[derive(Default)]
struct Numbering {
    /// abstractNumId → 各级
    abs: HashMap<String, BTreeMap<u32, Level>>,
    /// numId → (abstractNumId, 各级的起始值覆盖, 整级覆盖)
    nums: HashMap<String, Num>,
    /// abstractNum 的 numStyleLink → 编号样式 ID
    links: HashMap<String, String>,
}

fn level(l: Node) -> Level {
    let get = |k: &str| child(l, k).and_then(val).map(String::from);
    Level {
        start: get("start").and_then(|v| v.parse().ok()).unwrap_or(1),
        fmt: get("numFmt").unwrap_or_else(|| "decimal".into()),
        text: get("lvlText").unwrap_or_default(),
        suff: get("suff").unwrap_or_else(|| "tab".into()),
        legal: child(l, "isLgl").is_some_and(|x| !matches!(val(x), Some("0" | "false"))),
        restart: get("lvlRestart").and_then(|v| v.parse().ok()),
        hint: hint_of(child(l, "rPr")),
        ea: ea_font(child(l, "rPr")),
        picture: child(l, "lvlPicBulletId").is_some(),
        style: get("pStyle"),
    }
}

fn numbering(doc: Option<&Document>) -> Numbering {
    let mut n = Numbering::default();
    let Some(doc) = doc else { return n };
    let ilvl = |l: Node| {
        l.attribute((NS_W, "ilvl"))
            .and_then(|v| v.parse::<u32>().ok())
            .unwrap_or(0)
    };
    for a in doc.descendants().filter(|x| is(x, "abstractNum")) {
        let Some(id) = a.attribute((NS_W, "abstractNumId")) else {
            continue;
        };
        let levels = a
            .children()
            .filter(|l| is(l, "lvl"))
            .map(|l| (ilvl(l), level(l)))
            .collect();
        n.abs.insert(id.to_string(), levels);
        if let Some(s) = child(a, "numStyleLink").and_then(val) {
            n.links.insert(id.to_string(), s.to_string());
        }
    }
    for num in doc.descendants().filter(|x| is(x, "num")) {
        let (Some(id), Some(abs)) = (
            num.attribute((NS_W, "numId")),
            child(num, "abstractNumId").and_then(val),
        ) else {
            continue;
        };
        let (mut starts, mut whole) = (BTreeMap::new(), BTreeMap::new());
        for o in num.children().filter(|x| is(x, "lvlOverride")) {
            let i = ilvl(o);
            if let Some(s) = child(o, "startOverride")
                .and_then(val)
                .and_then(|v| v.parse().ok())
            {
                starts.insert(i, s);
            }
            if let Some(l) = child(o, "lvl") {
                whole.insert(i, level(l));
            }
        }
        n.nums
            .insert(id.to_string(), (abs.to_string(), starts, whole));
    }
    n
}

/// 段落样式：基于谁、编号（numId、ilvl）
struct PStyle {
    based_on: Option<String>,
    num: Option<(String, Option<u32>)>,
}

fn num_pr(ppr: Option<Node>) -> Option<(String, Option<u32>)> {
    let np = child(ppr?, "numPr")?;
    let id = child(np, "numId").and_then(val).unwrap_or("").to_string();
    let lvl = child(np, "ilvl").and_then(val).and_then(|v| v.parse().ok());
    Some((id, lvl))
}

fn styles(doc: Option<&Document>) -> (HashMap<String, PStyle>, Option<String>) {
    let mut map = HashMap::new();
    let mut default = None;
    let Some(doc) = doc else {
        return (map, default);
    };
    for s in doc
        .descendants()
        .filter(|x| is(x, "style") && x.attribute((NS_W, "type")) == Some("paragraph"))
    {
        let Some(id) = s.attribute((NS_W, "styleId")) else {
            continue;
        };
        if matches!(s.attribute((NS_W, "default")), Some("1" | "true")) {
            default = Some(id.to_string());
        }
        map.insert(
            id.to_string(),
            PStyle {
                based_on: child(s, "basedOn").and_then(val).map(String::from),
                num: num_pr(child(s, "pPr")),
            },
        );
    }
    // 编号样式（type="numbering"）也带 numPr：numStyleLink 指过去
    for s in doc
        .descendants()
        .filter(|x| is(x, "style") && x.attribute((NS_W, "type")) == Some("numbering"))
    {
        if let Some(id) = s.attribute((NS_W, "styleId")) {
            map.insert(
                id.to_string(),
                PStyle {
                    based_on: None,
                    num: num_pr(child(s, "pPr")),
                },
            );
        }
    }
    (map, default)
}

/// 中文计数（一、十一、二十三、一百零五）
fn chinese(n: u32) -> String {
    const D: [&str; 10] = ["零", "一", "二", "三", "四", "五", "六", "七", "八", "九"];
    if n < 10 {
        return D[n as usize].into();
    }
    if n < 20 {
        return format!(
            "十{}",
            if n.is_multiple_of(10) {
                ""
            } else {
                D[(n % 10) as usize]
            }
        );
    }
    if n < 100 {
        return format!(
            "{}十{}",
            D[(n / 10) as usize],
            if n.is_multiple_of(10) {
                ""
            } else {
                D[(n % 10) as usize]
            }
        );
    }
    if n < 1000 {
        let rest = n % 100;
        let tail = match rest {
            0 => String::new(),
            1..=9 => format!("零{}", D[rest as usize]),
            10..=19 => format!("一{}", chinese(rest)),
            _ => chinese(rest),
        };
        return format!("{}百{tail}", D[(n / 100) as usize]);
    }
    n.to_string()
        .chars()
        .map(|c| D[c.to_digit(10).unwrap_or(0) as usize])
        .collect()
}

fn letters(n: u32, upper: bool) -> String {
    let n = n.max(1);
    let c = (b'a' + ((n - 1) % 26) as u8) as char;
    let s: String = std::iter::repeat_n(c, ((n - 1) / 26 + 1) as usize).collect();
    if upper { s.to_uppercase() } else { s }
}

fn roman(mut n: u32) -> String {
    const R: [(u32, &str); 13] = [
        (1000, "M"),
        (900, "CM"),
        (500, "D"),
        (400, "CD"),
        (100, "C"),
        (90, "XC"),
        (50, "L"),
        (40, "XL"),
        (10, "X"),
        (9, "IX"),
        (5, "V"),
        (4, "IV"),
        (1, "I"),
    ];
    let mut s = String::new();
    for (v, r) in R {
        while n >= v {
            s.push_str(r);
            n -= v;
        }
    }
    s
}

/// 一级的编号按格式写出来（数字词只要个数对：中文计数、全角数字每个字都算词）
fn format_number(n: u32, fmt: &str) -> String {
    match fmt {
        "none" => String::new(),
        "upperRoman" => roman(n),
        "lowerRoman" => roman(n).to_lowercase(),
        "upperLetter" => letters(n, true),
        "lowerLetter" => letters(n, false),
        "decimalZero" => format!("{n:02}"),
        "chineseCounting"
        | "chineseCountingThousand"
        | "japaneseCounting"
        | "taiwaneseCounting"
        | "koreanCounting"
        | "chineseLegalSimplified"
        | "japaneseLegal"
        | "taiwaneseCountingThousand"
        | "koreanDigital2" => chinese(n),
        "ideographDigital" | "taiwaneseDigital" | "japaneseDigitalTenThousand" => n
            .to_string()
            .chars()
            .map(|c| {
                ['〇', '一', '二', '三', '四', '五', '六', '七', '八', '九']
                    [c.to_digit(10).unwrap_or(0) as usize]
            })
            .collect(),
        "decimalFullWidth" | "decimalFullWidth2" => n
            .to_string()
            .chars()
            .map(|c| char::from_u32(c as u32 - '0' as u32 + 0xFF10).unwrap_or(c))
            .collect(),
        "ideographTraditional"
        | "ideographZodiac"
        | "ideographZodiacTraditional"
        | "aiueo"
        | "aiueoFullWidth"
        | "iroha"
        | "irohaFullWidth"
        | "ganada"
        | "chosung" => "甲".into(),
        "decimalEnclosedCircle"
        | "decimalEnclosedCircleChinese"
        | "decimalEnclosedFullstop"
        | "decimalEnclosedParen"
        | "ideographEnclosedCircle"
            if (1..=20).contains(&n) =>
        {
            char::from_u32(0x245F + n)
                .map(String::from)
                .unwrap_or_default()
        }
        _ => n.to_string(),
    }
}

/// 一份文档里的编号：照文档顺序数，交回每段编号的字（带 hint）和后面跟的分隔
struct Counter<'n> {
    numbering: &'n Numbering,
    styles: &'n HashMap<String, PStyle>,
    /// abstractNumId → 各级现在数到几（0 = 还没用过）
    counts: HashMap<String, BTreeMap<u32, u32>>,
    /// 用过起始值覆盖的 numId、级别
    overridden: std::collections::HashSet<(String, u32)>,
    /// 上一次 `label` 的编号去掉 lvlText 前后的字（「第3章」→「3」）、lvlText 带不带全部上级（域重算用）
    last: Option<(String, bool)>,
}

impl Counter<'_> {
    /// 段落样式（连同基于的）上的编号
    /// 段落样式（连同基于的）上的编号：numId、ilvl 各取最近写了的那一层（标题 2 常常只写 ilvl，numId 在标题 1）
    fn style_num(&self, id: Option<&str>) -> Option<(String, Option<u32>, String)> {
        let first = id?.to_string();
        let mut id = Some(first.clone());
        let (mut num, mut lvl) = (None::<String>, None);
        for _ in 0..20 {
            let Some(s) = id.as_deref().and_then(|i| self.styles.get(i)) else {
                break;
            };
            if let Some((n, l)) = &s.num {
                if num.is_none() && !n.is_empty() {
                    num = Some(n.clone());
                }
                lvl = lvl.or(*l);
            }
            id = s.based_on.clone();
        }
        Some((num?, lvl, first))
    }

    /// abstractNum 的 ID（跟着 numStyleLink 走一层）
    fn abstract_of(&self, num: &str) -> Option<String> {
        let (abs, ..) = self.numbering.nums.get(num)?;
        if let Some(style) = self.numbering.links.get(abs)
            && let Some((linked, ..)) = self.style_num(Some(style))
            && let Some((a, ..)) = self.numbering.nums.get(&linked)
        {
            return Some(a.clone());
        }
        Some(abs.clone())
    }

    fn level(&self, num: &str, abs: &str, ilvl: u32) -> Option<Level> {
        let (_, _, whole) = self.numbering.nums.get(num)?;
        whole
            .get(&ilvl)
            .or_else(|| self.numbering.abs.get(abs)?.get(&ilvl))
            .cloned()
    }

    /// 这一段的编号（字、hint、后面跟的分隔字）；没有编号交回 None
    fn label(
        &mut self,
        p: Node,
        pstyle: Option<&str>,
    ) -> Option<(String, bool, Option<Font>, Option<char>)> {
        let ppr = child(p, "pPr");
        let direct = num_pr(ppr);
        let from_style = self.style_num(pstyle);
        let (num, mut lvl) = match (&direct, &from_style) {
            (Some((n, l)), _) if !n.is_empty() => (n.clone(), *l),
            (Some((_, l)), Some((n, sl, _))) => (n.clone(), l.or(*sl)),
            (None, Some((n, l, _))) => (n.clone(), *l),
            _ => return None,
        };
        if num == "0" {
            return None;
        }
        let abs = self.abstract_of(&num)?;
        if lvl.is_none()
            && let Some(sid) = pstyle
        {
            lvl = self
                .numbering
                .abs
                .get(&abs)
                .and_then(|ls| ls.iter().find(|(_, l)| l.style.as_deref() == Some(sid)))
                .map(|(i, _)| *i);
        }
        let ilvl = lvl.unwrap_or(0).min(8);
        let this = self.level(&num, &abs, ilvl)?;
        // 数：这一级加一，下面几级重新数；第一次碰到起始值覆盖时从覆盖的值数
        let start_of = |c: &Self, i: u32| {
            c.numbering
                .nums
                .get(&num)
                .and_then(|(_, s, _)| s.get(&i).copied())
                .or_else(|| c.level(&num, &abs, i).map(|l| l.start))
                .unwrap_or(1)
        };
        let fresh = !self.overridden.contains(&(num.clone(), ilvl))
            && self
                .numbering
                .nums
                .get(&num)
                .is_some_and(|(_, s, _)| s.contains_key(&ilvl));
        if fresh {
            self.overridden.insert((num.clone(), ilvl));
        }
        let starts: Vec<u32> = (0..9).map(|i| start_of(self, i)).collect();
        let restart: Vec<Option<u32>> = (0..9)
            .map(|i| self.level(&num, &abs, i).and_then(|l| l.restart))
            .collect();
        let counts = self.counts.entry(abs.clone()).or_default();
        let cur = counts.get(&ilvl).copied().unwrap_or(0);
        let next = if fresh || cur == 0 {
            starts[ilvl as usize]
        } else {
            cur + 1
        };
        counts.insert(ilvl, next);
        for deeper in ilvl + 1..9 {
            // lvlRestart：0 = 不重新数；n = 第 n 级（从 1 起）及以上用过时重新数
            let resets = match restart[deeper as usize] {
                Some(0) => false,
                Some(r) => ilvl < r,
                None => true,
            };
            if resets {
                counts.remove(&deeper);
            }
        }
        let counts = counts.clone();
        if this.picture {
            return Some((String::new(), false, None, None));
        }
        let mut text = String::new();
        // 编号的第一个、最后一个 %n 写出来的位置（字节），和用到了哪几级
        let (mut first, mut last_end, mut used) = (None::<usize>, 0usize, 0u32);
        let mut chars = this.text.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '%'
                && let Some(d) = chars.peek().and_then(|d| d.to_digit(10))
            {
                chars.next();
                let i = d.saturating_sub(1);
                first.get_or_insert(text.len());
                used |= 1 << i.min(8);
                let v = counts
                    .get(&i)
                    .copied()
                    .unwrap_or_else(|| starts[i as usize]);
                let fmt = if this.legal && i != ilvl {
                    "decimal".to_string()
                } else if i == ilvl {
                    this.fmt.clone()
                } else {
                    self.level(&num, &abs, i)
                        .map(|l| l.fmt)
                        .unwrap_or_else(|| "decimal".into())
                };
                text.push_str(&format_number(v, &fmt));
                last_end = text.len();
            } else if c == '\u{F0B7}' {
                // Symbol 字体的项目符号：Word 当 • 看
                text.push('\u{2022}');
            } else {
                text.push(c);
            }
        }
        let core = first.map_or(String::new(), |f| text[f..last_end].to_string());
        let full = (0..=ilvl.min(8)).all(|i| used & (1 << i) != 0);
        self.last = Some((core, full));
        let after = match this.suff.as_str() {
            "nothing" => None,
            "space" => Some(' '),
            _ => Some('\t'),
        };
        Some((text, this.hint, this.ea, after))
    }
}

/// 全文字数：正文和表格里的段落（不含文本框、脚注尾注、页眉页脚），连自动编号。交回字数和有字的段数。
pub fn document(pkg: &Package) -> Result<(usize, usize)> {
    let list = paragraphs(pkg)?;
    Ok((
        list.iter().map(|p| p.words).sum(),
        list.iter().filter(|p| p.text).count(),
    ))
}

/// 一段的字数
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ParaCount {
    /// 段落编号（和「读」的一样；文本框里的段不在这里）
    pub para: usize,
    pub words: usize,
    /// 有没有字（编号也算）
    pub text: bool,
}

/// 每段的字数（`document` 的明细），按段落编号
pub fn paragraphs(pkg: &Package) -> Result<Vec<ParaCount>> {
    let xml = pkg.get_str("word/document.xml")?;
    let doc = crate::outline::parse(&xml)?;
    let nx = pkg.get_str("word/numbering.xml").ok();
    let ndoc = nx.as_deref().map(crate::outline::parse).transpose()?;
    let sx = pkg.get_str("word/styles.xml").ok();
    let sdoc = sx.as_deref().map(crate::outline::parse).transpose()?;
    let tx = pkg.get_str("word/theme/theme1.xml").ok();
    let tdoc = tx.as_deref().map(crate::outline::parse).transpose()?;
    let numbering = numbering(ndoc.as_ref());
    let (styles, default) = styles(sdoc.as_ref());
    let fonts = Fonts::read(sdoc.as_ref(), tdoc.as_ref());
    let mut counter = Counter {
        numbering: &numbering,
        styles: &styles,
        counts: HashMap::new(),
        overridden: Default::default(),
        last: None,
    };
    let Some(body) = doc.descendants().find(|n| is(n, "body")) else {
        return Ok(Vec::new());
    };
    let mut list = Vec::new();
    for (i, p) in body.descendants().filter(|n| is(n, "p")).enumerate() {
        if p.ancestors().any(|a| is(&a, "txbxContent")) {
            continue;
        }
        let pstyle = child(p, "pPr")
            .and_then(|pp| child(pp, "pStyle"))
            .and_then(val)
            .map(String::from)
            .or_else(|| default.clone());
        let cx = Ctx {
            fonts: &fonts,
            pstyle: pstyle.as_deref(),
        };
        let mut own = Vec::new();
        marked(p, false, false, &cx, &mut Vec::new(), &mut own);
        let mut chars = Vec::new();
        // 编号照数（下面几级跟着重新数）；段里只有分页符、或是空的分节段时 Word 不算编号
        let sect = child(p, "pPr").and_then(|pp| child(pp, "sectPr")).is_some();
        let only_break = own.iter().all(|(c, _)| *c == '\x0c') && (sect || !own.is_empty());
        if let Some((label, hint, ea, after)) = counter.label(p, pstyle.as_deref())
            && !only_break
        {
            let western = ea
                .or_else(|| fonts.in_style(pstyle.as_deref()))
                .or_else(|| fonts.defaults.clone())
                .is_some_and(|f| {
                    fonts
                        .name(&f)
                        .trim()
                        .eq_ignore_ascii_case("Times New Roman")
                });
            chars.extend(label.chars().map(|c| {
                if western {
                    (westernize(c), false)
                } else {
                    (c, hint)
                }
            }));
            if let Some(a) = after {
                chars.push((a, false));
            }
        }
        chars.extend(own);
        list.push(ParaCount {
            para: i + 1,
            text: chars.iter().any(|(c, _)| !separates(*c)),
            words: count(chars),
        });
    }
    Ok(list)
}

/// 每段自动编号的字（段落编号 → 「第3章」「1.2」），照 Word 的数法；文本框里的段不在里面。题注找所在章的章号用
/// （1.2.0 第 11 期，`caption`）
pub(crate) fn labels(pkg: &Package) -> Result<std::collections::BTreeMap<usize, String>> {
    Ok(numbers(pkg)?
        .into_iter()
        .map(|(k, n)| (k, n.label))
        .collect())
}

/// 一段的自动编号（域重算用，1.2.0 第 12 期 `fields`）
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Number {
    /// 整个编号的字：「第3章」「1.2」「[1]」
    pub(crate) label: String,
    /// 去掉 lvlText 前后的字：「3」「1.2」「1」（Word 的 `\t`、`STYLEREF \s`）
    pub(crate) core: String,
    /// lvlText 带着本级和全部上级（「%1.%2」）：「相对」「完整」的编号就是 `label`
    pub(crate) full: bool,
}

/// 每段自动编号（段落编号 → 编号），同 [`labels`]
pub(crate) fn numbers(pkg: &Package) -> Result<std::collections::BTreeMap<usize, Number>> {
    let xml = pkg.get_str(&crate::document::main_part(pkg)?)?;
    let doc = crate::outline::parse(&xml)?;
    let nx = pkg.get_str("word/numbering.xml").ok();
    let ndoc = nx.as_deref().map(crate::outline::parse).transpose()?;
    let sx = pkg.get_str("word/styles.xml").ok();
    let sdoc = sx.as_deref().map(crate::outline::parse).transpose()?;
    let numbering = numbering(ndoc.as_ref());
    let (styles, default) = styles(sdoc.as_ref());
    let mut counter = Counter {
        numbering: &numbering,
        styles: &styles,
        counts: HashMap::new(),
        overridden: Default::default(),
        last: None,
    };
    let mut out = std::collections::BTreeMap::new();
    let Some(body) = doc.descendants().find(|n| is(n, "body")) else {
        return Ok(out);
    };
    for (i, p) in body.descendants().filter(|n| is(n, "p")).enumerate() {
        if p.ancestors().any(|a| is(&a, "txbxContent")) {
            continue;
        }
        let pstyle = child(p, "pPr")
            .and_then(|pp| child(pp, "pStyle"))
            .and_then(val)
            .map(String::from)
            .or_else(|| default.clone());
        if let Some((label, ..)) = counter.label(p, pstyle.as_deref())
            && !label.is_empty()
        {
            let (core, full) = counter.last.take().unwrap_or_default();
            out.insert(i + 1, Number { label, core, full });
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plain(s: &str) -> usize {
        count(s.chars().map(|c| (c, false)))
    }

    #[test]
    fn rules_measured_in_word() {
        // 东亚字一个一个算，别的连着算一个；破折号、不间断空格、全角空格、• 当空白
        assert_eq!(plain("中文abc def"), 4);
        assert_eq!(plain("中—文"), 2);
        assert_eq!(plain("ab—cd"), 2);
        assert_eq!(plain("——"), 0);
        assert_eq!(plain("ab\u{a0}cd"), 2);
        assert_eq!(plain("中\u{3000}文"), 2);
        assert_eq!(plain("ab\u{2003}cd"), 1);
        assert_eq!(plain("1996–2016"), 2);
        // 弯引号、省略号：不带提示时跟着拉丁字母，带提示时一个算一个
        assert_eq!(plain("ab“cd"), 1);
        assert_eq!(count("ab“cd".chars().map(|c| (c, true))), 3);
        assert_eq!(count("ab……cd".chars().map(|c| (c, true))), 4);
        // ñ、ø、«不在提示的范围里
        assert_eq!(count("abñcd".chars().map(|c| (c, true))), 1);
        assert_eq!(count("abécd".chars().map(|c| (c, true))), 3);
        // 公式里的数学字母不算东亚字
        assert_eq!(plain("𝑥+𝑦=1"), 1);
        // 两个以上的 -
        assert_eq!(plain("--config"), 2);
        assert_eq!(plain("a---b"), 2);
        assert_eq!(plain("ab--"), 1);
        assert_eq!(plain("a -- b"), 3);
        assert_eq!(plain("-config a-b"), 2);
    }

    #[test]
    fn macrobutton_shows_the_text_after_the_macro_name() {
        assert_eq!(
            macrobutton(" MACROBUTTON NoMacro [单击输入题目] "),
            Some("[单击输入题目]")
        );
        assert_eq!(macrobutton("macrobutton  AcceptAllChangesShown"), Some(""));
        assert_eq!(macrobutton(" PAGEREF _Toc1 \\h "), None);
    }

    #[test]
    fn numbers_render_like_word() {
        assert_eq!(chinese(1), "一");
        assert_eq!(chinese(10), "十");
        assert_eq!(chinese(12), "十二");
        assert_eq!(chinese(20), "二十");
        assert_eq!(chinese(35), "三十五");
        assert_eq!(chinese(105), "一百零五");
        assert_eq!(chinese(110), "一百一十");
        assert_eq!(roman(14), "XIV");
        assert_eq!(letters(28, false), "bb");
        assert_eq!(format_number(12, "decimalFullWidth"), "１２");
        assert_eq!(format_number(3, "decimalEnclosedCircleChinese"), "③");
        // 「第十二章」4 个词，「1.1」1 个
        assert_eq!(plain(&format!("第{}章", chinese(12))), 4);
    }
}
