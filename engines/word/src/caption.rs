//! 题注（1.2.0 第 11 期，`docs/decisions/0020`）：新表格、新图片的表题、图题段，`word_table`、`word_image` 共用。
//!
//! - **认题注**（`scan`）：照 v0.4 `checks` 的规矩按文字认「图 3-2」「表 1.1」「Figure 2」这类短段（编号后面是空白、
//!   冒号或结尾，段里没有「，。；」），再认带 `SEQ` 域的段（标签就是域的名字，如 `SEQ 表`、`SEQ Figure`）。
//! - **写题注**（`build`）：照文档里已有的同类题注（先找前面最近的，再找后面的，都没有再看别类的）写：标签和编号之间、
//!   编号和题目之间的字，章号和序号之间的「-」「.」，有 `SEQ` 的照抄它的域代码开关，有 `STYLEREF` 的照抄；都是普通字的
//!   写普通字。文档里一个题注都没有时写「表 1 题目」，编号是 `SEQ 表 \* ARABIC` 域，样式用「题注」（caption）。
//! - **编号**按前面的题注数：不按章的接着前一个同类的编号；按章的章号取这一章里已有的题注、所在一级标题的自动编号或
//!   标题里的「第 3 章」「3」，序号在这一章里接着数。域的结果就是算好的编号，Word 更新域时自己重排。
//! - 插在中间时后面的题注编号不改，`warnings` 里提醒（域：在 Word 里全选 F9 更新；普通字：没顺延）。

use regex::Regex;
use roxmltree::Node;
use serde::Serialize;

use crate::document::Document;
use crate::outline;
use crate::patch::{self, child, is, wval};
use crate::read::{Container, Reading};
use crate::{Error, NS_W, Result};

/// 要写的题注
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Caption {
    /// 标签：「表」「图」，或文档里用的 Table、Figure。给「表」「图」「Table」「Figure」这类时照文档里同类题注的标签写
    /// （文档里的表题是「Table 1」就写 Table）；别的照给的写
    pub label: String,
    /// 题目（编号后面的字）；可以空
    pub title: String,
    /// 段落样式（名字或 ID）；不给就照已有的题注，再不行用「题注」（caption）
    pub style: Option<String>,
}

/// 写好的题注段
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Built {
    /// 一整个 `<w:p>…</w:p>`（前缀照正文部件的）
    pub xml: String,
    /// 填上的编号，如「3-2」「5」
    pub number: String,
    /// 这一段读出来的字（`word_read` 的 `plain`）
    pub plain: String,
    pub warnings: Vec<String>,
}

/// 题注的种类：表、图按标签认（中英文算同一种），别的按标签本身
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Table,
    Figure,
    Other,
}

/// 标签是哪一种
pub fn kind_of(label: &str) -> Kind {
    let l = label.trim().trim_end_matches('.').to_lowercase();
    match l.as_str() {
        "表" | "table" | "tab" | "续表" => Kind::Table,
        "图" | "figure" | "fig" => Kind::Figure,
        _ => Kind::Other,
    }
}

/// 文档里认出来的一个题注
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Seen {
    /// 段落编号（和 `word_read` 一样）
    pub para: usize,
    pub kind: Kind,
    /// 标签原样（「表」「Figure」「Fig.」）
    pub label: String,
    /// 章号（按章编号的才有，如「3」「A」）
    pub chapter: Option<String>,
    /// 序号（按章的是章里第几个）
    pub seq: u32,
    /// 编号原样：「3-2」「1.1」「5」
    pub number: String,
    /// 这一段的字
    pub plain: String,
    /// `SEQ` 域的代码（有的话，原样）
    pub seq_field: Option<String>,
    /// `STYLEREF` 域的代码（章号是域的）
    pub styleref: Option<String>,
    /// 标签和编号之间的字（「」「 」）
    #[serde(skip)]
    gap: String,
    /// 章号和序号之间（「-」「.」）
    #[serde(skip)]
    sep: String,
    /// 编号后面到题目之前的字（「 」「　」「：」）
    #[serde(skip)]
    after: String,
    /// 段落属性的原文（`w:pPr`，去掉了修订、分节符）
    #[serde(skip)]
    ppr: String,
    /// 段落样式 ID
    #[serde(skip)]
    pstyle: Option<String>,
    /// 第一个有字的 run 的格式（`w:rPr` 原文，去掉了修订）
    #[serde(skip)]
    rpr: String,
}

impl Seen {
    fn same_kind(&self, kind: Kind, label: &str) -> bool {
        match kind {
            Kind::Other => self.label == label.trim(),
            k => self.kind == k,
        }
    }

    fn english(&self) -> bool {
        self.label.is_ascii()
    }
}

/// 段里最外层的域（简单域、复杂域）的代码，按先后
fn fields(p: Node) -> Vec<String> {
    let mut out = Vec::new();
    // 复杂域：(代码, 到了 separate 没有)；只收最外层的
    let mut stack: Vec<(String, bool)> = Vec::new();
    for n in p.descendants().filter(|n| n.is_element()) {
        if n.tag_name().namespace() != Some(NS_W) {
            continue;
        }
        match n.tag_name().name() {
            "fldSimple" if stack.is_empty() => {
                out.push(n.attribute((NS_W, "instr")).unwrap_or("").to_string());
            }
            "fldChar" => match n.attribute((NS_W, "fldCharType")) {
                Some("begin") => stack.push((String::new(), false)),
                Some("separate") => {
                    if let Some(top) = stack.last_mut() {
                        top.1 = true;
                    }
                }
                Some("end") => {
                    if let Some((instr, _)) = stack.pop()
                        && stack.is_empty()
                    {
                        out.push(instr);
                    }
                }
                _ => {}
            },
            "instrText" => {
                if let [top] = stack.as_mut_slice()
                    && !top.1
                {
                    top.0.push_str(n.text().unwrap_or(""));
                }
            }
            _ => {}
        }
    }
    out
}

/// 域代码的第一个词（大写）
fn field_word(instr: &str) -> String {
    instr.split_whitespace().next().unwrap_or("").to_uppercase()
}

/// `SEQ` 域的名字（`SEQ 表 \* ARABIC` 的「表」）
fn seq_name(instr: &str) -> Option<&str> {
    let mut it = instr.split_whitespace();
    (it.next()?.eq_ignore_ascii_case("SEQ"))
        .then(|| it.next())
        .flatten()
        .filter(|n| !n.starts_with('\\'))
}

fn caption_re() -> &'static Regex {
    static RE: std::sync::OnceLock<Regex> = std::sync::OnceLock::new();
    RE.get_or_init(|| {
        Regex::new(r"^(表|图|续表|Table|Figure|Fig\.|Tab\.)(\s*)([A-Z]?\d+)(?:([.\-－–])(\d+))?")
            .expect("固定的正则")
    })
}

/// 按文字认题注：（标签，标签后的字，章号，章号后的分隔，序号，编号后面剩下的字）。认题注的规矩同 v0.4 `checks`：
/// 编号后面是空白、冒号或结尾，段不长（60 个字以内）、没有「，。；」；英文标签编号后面还可以是「. 」
type Parts = (String, String, Option<String>, String, u32, String);

fn parse_with(re: &Regex, plain: &str) -> Option<Parts> {
    let t = plain.trim();
    if t.chars().count() > 60 || t.contains(['，', '。', '；']) {
        return None;
    }
    let c = re.captures(t)?;
    let label = c.get(1)?.as_str().to_string();
    let gap = c.get(2)?.as_str().to_string();
    let first = c.get(3)?.as_str().to_string();
    let (chapter, sep, seq) = match (c.get(4), c.get(5)) {
        (Some(s), Some(n)) => (Some(first), s.as_str().to_string(), n.as_str()),
        _ => (None, String::new(), first.as_str()),
    };
    let seq: u32 = seq.parse().ok()?;
    let rest = &t[c.get(0)?.end()..];
    let english = label.is_ascii();
    let ok = rest.is_empty()
        || rest.starts_with(char::is_whitespace)
        || rest.starts_with(['：', ':', '　'])
        || (english && (rest == "." || rest.starts_with(". ")));
    if !ok {
        return None;
    }
    Some((label, gap, chapter, sep, seq, rest.to_string()))
}

/// 一段字是不是题注（按文字认；带 `SEQ` 域的另认，见 [`scan`]）：交回标签和编号
pub fn recognize(plain: &str) -> Option<(String, String)> {
    let (label, _, chapter, sep, seq, _) = parse_with(caption_re(), plain)?;
    let number = match chapter {
        Some(c) => format!("{c}{sep}{seq}"),
        None => seq.to_string(),
    };
    Some((label, number))
}

/// 编号后面到题目之前的字：开头的空白、冒号、「.」
fn lead(rest: &str) -> String {
    rest.chars()
        .take_while(|c| c.is_whitespace() || matches!(c, '：' | ':' | '.' | '　'))
        .collect()
}

/// 段落属性原文，去掉修订、分节符、段落标记的格式
fn clean_ppr(src: &str, p: Node) -> String {
    let Some(ppr) = child(p, "pPr") else {
        return String::new();
    };
    let r = ppr.range();
    let mut out = src[r.clone()].to_string();
    for k in ppr.children().filter(|k| k.is_element()) {
        if ["sectPr", "pPrChange", "rPr", "numPr"]
            .iter()
            .any(|n| is(&k, n))
        {
            out = out.replacen(&src[k.range()], "", 1);
        }
    }
    out
}

/// 第一个有字的 run 的格式原文，去掉修订
fn first_rpr(src: &str, p: Node) -> String {
    let Some(r) = p
        .descendants()
        .find(|r| is(r, "r") && r.children().any(|t| is(&t, "t")))
    else {
        return String::new();
    };
    let Some(rpr) = child(r, "rPr") else {
        return String::new();
    };
    let mut out = src[rpr.range()].to_string();
    for k in rpr.children().filter(|k| k.is_element()) {
        if ["ins", "del", "moveFrom", "moveTo", "rPrChange"]
            .iter()
            .any(|n| is(&k, n))
        {
            out = out.replacen(&src[k.range()], "", 1);
        }
    }
    out
}

/// 全文的题注（正文和表格里的段；文本框、兼容副本不算），按段落编号
pub fn scan(doc: &Document) -> Result<Vec<Seen>> {
    let reading = patch::read_all(doc)?;
    let main = doc.main_part().to_string();
    let src = doc.package().get_str(&main)?;
    let tree = outline::parse(&src).map_err(|e| e.in_part(&main))?;
    Ok(scan_in(&reading, &src, &tree))
}

fn scan_in(reading: &Reading, src: &str, tree: &roxmltree::Document) -> Vec<Seen> {
    let ps = patch::body_paras(tree);
    let mut out = Vec::new();
    for info in &reading.paras {
        if info.copy || matches!(info.container, Container::TextBox) {
            continue;
        }
        let Some(p) = ps.get(info.para - 1) else {
            continue;
        };
        if let Some(s) = seen_of(src, *p, info.para, &info.plain) {
            out.push(s);
        }
    }
    out
}

/// 一段是不是题注（`p` 是 `src` 里的段，`plain` 是它读出来的字）
fn seen_of(src: &str, p: Node, para: usize, plain: &str) -> Option<Seen> {
    let flds = fields(p);
    let seq = flds.iter().find(|f| field_word(f) == "SEQ");
    let styleref = flds.iter().find(|f| field_word(f) == "STYLEREF");
    let parsed = parse_with(caption_re(), plain).or_else(|| {
        // 带 SEQ 域、标签不在常见的几种里：标签是域的名字
        let name = seq.and_then(|f| seq_name(f))?;
        let re = Regex::new(&format!(
            r"^({})(\s*)([A-Z]?\d+)(?:([.\-－–])(\d+))?",
            regex::escape(name)
        ))
        .ok()?;
        parse_with(&re, plain)
    });
    let (label, gap, chapter, sep, seq_no, rest) = parsed?;
    let pstyle = child(p, "pPr")
        .and_then(|pp| child(pp, "pStyle"))
        .and_then(wval)
        .map(String::from);
    let number = match &chapter {
        Some(c) => format!("{c}{sep}{seq_no}"),
        None => seq_no.to_string(),
    };
    Some(Seen {
        para,
        kind: kind_of(&label),
        label,
        chapter,
        seq: seq_no,
        number,
        plain: plain.to_string(),
        seq_field: seq.cloned(),
        styleref: styleref.cloned(),
        gap,
        sep,
        after: lead(&rest),
        ppr: clean_ppr(src, p),
        pstyle,
        rpr: first_rpr(src, p),
    })
}

/// 一批里写了几个题注时：刚写好的这个记进 `seen`（当作在改之前第 `at` 段后面），后面的照它接着编号
pub(crate) fn push_built(seen: &mut Vec<Seen>, built: &Built, at: usize, w: &str) {
    let wrapped = format!(r#"<{w}:body xmlns:{w}="{NS_W}">{}</{w}:body>"#, built.xml);
    let Ok(tree) = outline::parse(&wrapped) else {
        return;
    };
    let Some(p) = tree.descendants().find(|n| is(n, "p")) else {
        return;
    };
    let Some(item) = seen_of(&wrapped, p, at, &built.plain) else {
        return;
    };
    let pos = seen.iter().position(|s| s.para > at).unwrap_or(seen.len());
    seen.insert(pos, item);
}

/// 中文数字（一到九十九、〇）→ 数
fn chinese_number(s: &str) -> Option<u32> {
    let digit = |c: char| "〇一二三四五六七八九".chars().position(|d| d == c);
    let cs: Vec<char> = s.chars().collect();
    match cs.as_slice() {
        [] => None,
        ['十'] => Some(10),
        ['十', b] => Some(10 + digit(*b)? as u32),
        [a, '十'] => Some(digit(*a)? as u32 * 10),
        [a, '十', b] => Some(digit(*a)? as u32 * 10 + digit(*b)? as u32),
        [a] => digit(*a).map(|d| d as u32),
        _ => None,
    }
}

/// 标题（或它的自动编号）里的章号：「第 3 章」「第三章」「3 绪论」「3.」「Chapter 3」
fn chapter_in(text: &str) -> Option<String> {
    static RE: std::sync::OnceLock<[Regex; 3]> = std::sync::OnceLock::new();
    let [a, b, c] = RE.get_or_init(|| {
        [
            Regex::new(r"第\s*([0-9０-９]+|[〇一二三四五六七八九十]+)\s*章").expect("固定的正则"),
            Regex::new(r"(?i)^\s*chapter\s+(\d+)").expect("固定的正则"),
            Regex::new(r"^\s*([A-Z]|\d+)(?:[\s.、．]|$)").expect("固定的正则"),
        ]
    });
    if let Some(m) = a.captures(text) {
        let n = m[1].to_string();
        let ascii: String = n
            .chars()
            .map(|c| match c {
                '０'..='９' => char::from_u32(c as u32 - 0xFF10 + '0' as u32).unwrap_or(c),
                c => c,
            })
            .collect();
        return ascii
            .parse::<u32>()
            .ok()
            .or_else(|| chinese_number(&ascii))
            .map(|n| n.to_string());
    }
    if let Some(m) = b.captures(text) {
        return Some(m[1].to_string());
    }
    // 「3.1 背景」这类二级的不算一章
    let m = c.captures(text)?;
    let rest = &text[m.get(0)?.end()..];
    if rest.starts_with(|c: char| c.is_ascii_digit()) {
        return None;
    }
    Some(m[1].to_string())
}

/// 标签名写成 SEQ 域的名字（去掉点和空白）
fn seq_label(label: &str) -> String {
    label
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '.')
        .collect()
}

/// 换掉 SEQ 域代码里的名字，开关原样
fn renamed_seq(instr: &str, name: &str) -> String {
    match seq_name(instr) {
        Some(old) if old != name => {
            let at = instr.find(old).unwrap_or(0);
            format!("{}{name}{}", &instr[..at], &instr[at + old.len()..])
        }
        _ => instr.to_string(),
    }
}

/// 样式：按名字（不分大小写）或 ID 找段落样式，交回 ID
fn style_id(doc: &Document, want: &[&str]) -> Option<String> {
    let xml = doc.package().get_str("word/styles.xml").ok()?;
    let tree = outline::parse(&xml).ok()?;
    let styles: Vec<(String, String)> = tree
        .descendants()
        .filter(|n| is(n, "style") && n.attribute((NS_W, "type")) == Some("paragraph"))
        .filter_map(|s| {
            let id = s.attribute((NS_W, "styleId"))?.to_string();
            let name = child(s, "name").and_then(wval).unwrap_or("").to_string();
            Some((id, name))
        })
        .collect();
    for w in want {
        let w = w.trim();
        if let Some((id, _)) = styles.iter().find(|(_, n)| n.eq_ignore_ascii_case(w)) {
            return Some(id.clone());
        }
        if let Some((id, _)) = styles.iter().find(|(id, _)| id == w) {
            return Some(id.clone());
        }
    }
    None
}

/// 题注段的字写成 run
fn run(w: &str, rpr: &str, text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    patch::new_run(w, rpr, &chars)
}

/// 一个复杂域：开始、代码、分开、结果、结束（Word 的写法）
fn field_runs(w: &str, rpr: &str, instr: &str, result: &str) -> String {
    let instr = patch::esc(instr);
    format!(
        r#"<{w}:r>{rpr}<{w}:fldChar {w}:fldCharType="begin"/></{w}:r><{w}:r>{rpr}<{w}:instrText xml:space="preserve">{instr}</{w}:instrText></{w}:r><{w}:r>{rpr}<{w}:fldChar {w}:fldCharType="separate"/></{w}:r>{}<{w}:r>{rpr}<{w}:fldChar {w}:fldCharType="end"/></{w}:r>"#,
        run(w, rpr, result)
    )
}

/// 写一个题注段，将插在改之前文档第 `at` 段后面（0 = 最前）；`at` 用来数前面的同类题注、找所在的章。
/// 标签空、题目分段、`at` 超出报 `BadRange`
pub fn build(doc: &Document, at: usize, cap: &Caption) -> Result<Built> {
    let reading = patch::read_all(doc)?;
    let main = doc.main_part().to_string();
    let src = doc.package().get_str(&main)?;
    let tree = outline::parse(&src).map_err(|e| e.in_part(&main))?;
    let seen = scan_in(&reading, &src, &tree);
    let w = tree
        .root_element()
        .lookup_prefix(NS_W)
        .filter(|p| !p.is_empty())
        .unwrap_or("w")
        .to_string();
    build_in(doc, &reading, &seen, &w, at, cap)
}

/// 同 [`build`]，给已经读过、认过题注的（一批里写几个题注时只读一遍）
pub(crate) fn build_in(
    doc: &Document,
    reading: &Reading,
    seen: &[Seen],
    w: &str,
    at: usize,
    cap: &Caption,
) -> Result<Built> {
    let label_in = cap.label.trim();
    if label_in.is_empty() {
        return Err(Error::BadRange("题注的标签（表、图）不能空".into()));
    }
    if cap.title.contains(['\n', '\r']) {
        return Err(Error::BadRange("题注的题目不能分段".into()));
    }
    if at > reading.total {
        return Err(Error::BadRange(format!(
            "没有第 {at} 段：正文一共 {} 段",
            reading.total
        )));
    }
    let kind = kind_of(label_in);
    let title = cap.title.trim();
    let mut warnings = Vec::new();

    // 照哪一个写：前面最近的同类、后面最近的同类、前面最近的别类、后面最近的别类
    let same: Vec<&Seen> = seen
        .iter()
        .filter(|s| s.same_kind(kind, label_in))
        .collect();
    let model_same = same
        .iter()
        .rev()
        .find(|s| s.para <= at)
        .or_else(|| same.iter().find(|s| s.para > at))
        .copied();
    let model = model_same.or_else(|| {
        seen.iter()
            .rev()
            .find(|s| s.para <= at)
            .or_else(|| seen.iter().find(|s| s.para > at))
    });

    // 标签：表、图照同类的写；没有同类而别类是英文的，写英文
    let label = match (kind, model_same, model) {
        (Kind::Other, ..) => label_in.to_string(),
        (_, Some(m), _) => m.label.clone(),
        (Kind::Table, None, Some(m)) if m.english() => "Table".to_string(),
        (Kind::Figure, None, Some(m)) if m.english() => "Figure".to_string(),
        _ => label_in.to_string(),
    };
    let what = match kind {
        Kind::Table => "表题",
        Kind::Figure => "图题",
        Kind::Other => "题注",
    };

    // 所在的章：改之前第 at 段及以前最后一个一级标题
    let heads: Vec<usize> = reading
        .paras
        .iter()
        .filter(|p| p.heading == 1 && !p.copy && matches!(p.container, Container::Body))
        .map(|p| p.para)
        .collect();
    let head = heads.iter().rev().find(|h| **h <= at).copied();
    let next_head = heads.iter().find(|h| **h > at).copied();
    let in_chapter = |p: usize| p > head.unwrap_or(0) && next_head.is_none_or(|n| p < n);

    let by_chapter = model.is_some_and(|m| m.chapter.is_some());
    let mut chapter: Option<String> = None;
    if by_chapter {
        if head.is_none() && !heads.is_empty() {
            warnings.push(format!("前面没有一级标题，{what}没按章编号"));
        } else {
            // 这一章里已有的题注的章号 → 一级标题的自动编号 → 标题里的章号 → 第几个一级标题
            chapter = seen
                .iter()
                .filter(|s| in_chapter(s.para))
                .find_map(|s| s.chapter.clone());
            if chapter.is_none()
                && let Some(h) = head
            {
                let numbers = crate::wordcount::labels(doc.package()).unwrap_or_default();
                chapter = numbers
                    .get(&h)
                    .and_then(|l| chapter_in(l))
                    .or_else(|| chapter_in(&reading.paras[h - 1].plain));
                if chapter.is_none() {
                    let n = heads.iter().filter(|x| **x <= h).count();
                    warnings.push(format!(
                        "认不出所在一章（{}）的章号，按第 {n} 个一级标题编成了 {n}，请核对",
                        reading.paras[h - 1].label
                    ));
                    chapter = Some(n.to_string());
                }
            }
            if chapter.is_none() {
                // 文档里没有一级标题：照前面的题注
                chapter = model.and_then(|m| m.chapter.clone());
            }
        }
    }

    // 序号：同类里前一个（按章的只看这一章）接着数
    let scope = |s: &&&Seen| {
        if chapter.is_some() && head.is_some() {
            in_chapter(s.para)
        } else {
            true
        }
    };
    let seq = same
        .iter()
        .filter(scope)
        .rev()
        .find(|s| s.para <= at)
        .map_or(1, |s| s.seq + 1);
    let later = same.iter().filter(scope).filter(|s| s.para > at).count();

    let sep = model
        .filter(|m| m.chapter.is_some())
        .map_or("-".to_string(), |m| m.sep.clone());
    let number = match &chapter {
        Some(c) => format!("{c}{sep}{seq}"),
        None => seq.to_string(),
    };
    let gap = model.map_or(" ".to_string(), |m| m.gap.clone());
    let after = match model {
        Some(m) if !m.after.is_empty() => m.after.clone(),
        _ => " ".to_string(),
    };
    let tail = if title.is_empty() {
        String::new()
    } else {
        format!("{after}{title}")
    };

    // 域：照已有的；都是普通字的写普通字；一个都没有写 SEQ
    let seq_instr = match model {
        Some(m) => m
            .seq_field
            .as_deref()
            .map(|f| renamed_seq(f, &seq_label(&label))),
        None => Some(format!(" SEQ {} \\* ARABIC ", seq_label(&label))),
    };
    let styleref = model
        .and_then(|m| m.styleref.clone())
        .filter(|_| chapter.is_some());

    // 段落属性：同类的照抄；别的只要样式、居中（表题和表格连在一页）
    let style = match cap
        .style
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        Some(s) => {
            let id = style_id(doc, &[s]);
            if id.is_none() {
                warnings.push(format!(
                    "文档里没有样式「{s}」，{what}照已有的题注或「题注」样式写"
                ));
            }
            id
        }
        None => None,
    };
    let rpr = model.map_or(String::new(), |m| m.rpr.clone());
    let ppr = match (model_same, &style) {
        (Some(m), None) => m.ppr.clone(),
        _ => {
            let id = style
                .clone()
                .or_else(|| model.and_then(|m| m.pstyle.clone()))
                .or_else(|| style_id(doc, &["caption", "题注"]));
            if id.is_none() {
                warnings.push(format!("文档里没有「题注」样式，{what}段没套样式"));
            }
            let mut kids: Vec<(String, String)> = Vec::new();
            if let Some(id) = id {
                kids.push((
                    "pStyle".into(),
                    format!(r#"<{w}:pStyle {w}:val="{}"/>"#, patch::esc(&id)),
                ));
            }
            if kind == Kind::Table {
                kids.push(("keepNext".into(), format!("<{w}:keepNext/>")));
            }
            kids.push(("jc".into(), format!(r#"<{w}:jc {w}:val="center"/>"#)));
            patch::props(w, "pPr", kids, patch::PPR_ORDER)
        }
    };
    // 同类的照抄时样式换成给的
    let ppr = match (&style, model_same) {
        (Some(id), Some(m)) => {
            let tag = format!(r#"<{w}:pStyle {w}:val="{}"/>"#, patch::esc(id));
            match &m.pstyle {
                Some(old) => replace_pstyle(&m.ppr, w, old, &tag),
                None if m.ppr.is_empty() => format!("<{w}:pPr>{tag}</{w}:pPr>"),
                None => m.ppr.replacen('>', &format!(">{tag}"), 1),
            }
        }
        _ => ppr,
    };

    let mut body = run(w, &rpr, &format!("{label}{gap}"));
    let mut plain = format!("{label}{gap}");
    if let Some(c) = &chapter {
        match &styleref {
            Some(instr) => body.push_str(&field_runs(w, &rpr, instr, c)),
            None => body.push_str(&run(w, &rpr, c)),
        }
        body.push_str(&run(w, &rpr, &sep));
        plain.push_str(&format!("{c}{sep}"));
    }
    match &seq_instr {
        Some(instr) => body.push_str(&field_runs(w, &rpr, instr, &seq.to_string())),
        None => body.push_str(&run(w, &rpr, &seq.to_string())),
    }
    plain.push_str(&seq.to_string());
    if !tail.is_empty() {
        body.push_str(&run(w, &rpr, &tail));
        plain.push_str(&tail);
    }
    if later > 0 {
        warnings.push(if seq_instr.is_some() {
            format!("后面的 {later} 个{what}编号要在 Word 里更新域（全选 F9）")
        } else {
            format!("后面的 {later} 个{what}编号没顺延，要用 word_edit 逐个改")
        });
    }
    Ok(Built {
        xml: format!("<{w}:p>{ppr}{body}</{w}:p>"),
        number,
        plain,
        warnings,
    })
}

/// 段落属性原文里的 `pStyle` 换成 `tag`
fn replace_pstyle(ppr: &str, w: &str, old: &str, tag: &str) -> String {
    let re = Regex::new(&format!(
        r#"<{}:pStyle\s+{}:val="{}"\s*/>"#,
        regex::escape(w),
        regex::escape(w),
        regex::escape(&patch::esc(old))
    ))
    .expect("拼的正则");
    re.replacen(ppr, 1, regex::NoExpand(tag)).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_captions_like_checks() {
        assert_eq!(recognize("表 3-2 样本"), Some(("表".into(), "3-2".into())));
        assert_eq!(recognize("图1.1　流程"), Some(("图".into(), "1.1".into())));
        assert_eq!(
            recognize("Figure 2. Results"),
            Some(("Figure".into(), "2".into()))
        );
        assert_eq!(recognize("Table 4"), Some(("Table".into(), "4".into())));
        assert_eq!(recognize("表 1 中，均值较高。"), None);
        assert_eq!(recognize("图3说明"), None);
    }

    #[test]
    fn chapter_numbers_from_headings() {
        assert_eq!(chapter_in("第3章 方法").as_deref(), Some("3"));
        assert_eq!(chapter_in("第 三 章 方法").as_deref(), Some("3"));
        assert_eq!(chapter_in("第十二章").as_deref(), Some("12"));
        assert_eq!(chapter_in("2 文献综述").as_deref(), Some("2"));
        assert_eq!(chapter_in("4.").as_deref(), Some("4"));
        assert_eq!(chapter_in("Chapter 5 Results").as_deref(), Some("5"));
        assert_eq!(chapter_in("2.1 背景"), None);
        assert_eq!(chapter_in("绪论"), None);
    }

    #[test]
    fn seq_names() {
        assert_eq!(seq_name(" SEQ 表 \\* ARABIC \\s 1 "), Some("表"));
        assert_eq!(
            renamed_seq(" SEQ 图 \\* ARABIC \\s 1 ", "表"),
            " SEQ 表 \\* ARABIC \\s 1 "
        );
        assert_eq!(seq_label("Fig."), "Fig");
    }
}
