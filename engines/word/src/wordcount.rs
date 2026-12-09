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

use std::collections::HashMap;

use roxmltree::{Document, Node};

use crate::numbering::{Counter, Font, child, ea_font, hint_of, is, numbering, styles, val};
pub(crate) use crate::numbering::{Number, numbers};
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
        rough: false,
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
        // 只显示分节符的空段 Word 不给编号，也不往下数（`numbering::section_mark_only`）
        if !(sect && own.is_empty())
            && let Some((label, hint, ea, after)) = counter.label(p, pstyle.as_deref())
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
}
