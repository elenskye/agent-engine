//! 算域的结果：`SEQ`（按文档顺序数，`\s` 遇标题重新数）、题注里的 `STYLEREF`（章号）、`REF`（书签里的字或所在段的
//! 编号）、`NOTEREF`（脚注尾注的显示号）。要排版才知道的（`PAGEREF`、`PAGE`、`TOC`……）不算，记成「没算的」。
//!
//! 规矩（细则见 `docs/decisions.md`「脚注和域」）：
//! - `SEQ 名字`：名字不分大小写各数各的；`\r n` 设成 n、`\c` 重复上一个、`\n`（默认）下一个、`\s n` 遇到 1–n 级标题从 1
//!   数、`\h` 不显示（带 `\*` 数字格式时照显示）；`\*` 格式 ARABIC、roman、ROMAN、alphabetic、ALPHABETIC、
//!   CHINESENUM2（壹贰）、CHINESENUM3（一二）、Ordinal，加 Upper、Lower、FirstCap、Caps；`\#` 只认全是 0 和 # 的。
//! - `STYLEREF n`（或样式名）：正文里往前找最近的 n 级标题（找不到往后找）；带 `\s`、`\t` 取编号去掉前后的字
//!   （「第3章」→「3」），带 `\n`、`\r`、`\w` 取整个编号，都不带取标题的字。页眉页脚、脚注里的要排版才知道。
//! - `REF 书签`：书签里的字（里面的域先算好）；`\n` 取所在段的编号，`\r`、`\w` 只算编号写着全部上级的（「%1.%2」），
//!   `\t` 去掉编号前后的字，都去掉末尾的点；`\p` 加「上方 / 下方」（单用时中文写「见上方 / 见下方」，英文的段 above / below）。书签不在写 Word 的
//!   「错误!未定义书签。」并提醒。
//! - `NOTEREF 书签`：书签里第一个脚注、尾注引用的显示号（照 `footnotePr`、`endnotePr` 的格式、起始、每节重编；
//!   每页重编的要排版才知道）。

use std::collections::{BTreeMap, HashMap};

use super::scan::{Ev, Model, NBH, OBJ, PARA, StoryKind};
use crate::wordcount::Number;

/// 一个域算出来的
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum Calc {
    /// 不归这里管的域（超链接、引文……）
    Ignore,
    /// 要排版才知道（页码、目录……）
    Layout,
    /// 归这里管，可没算（原因）
    Pending(String),
    /// 新的结果；另带一句提醒
    Value(String, Option<String>),
}

/// 一个域的第一个词（大写）
pub(crate) fn word_of(instr: &str) -> String {
    tokens(instr)
        .into_iter()
        .next()
        .map(|t| t.text.to_uppercase())
        .unwrap_or_default()
}

/// 域代码的一个词：引号里的算一个（去掉引号），反斜杠开头的是开关
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct Token {
    pub(crate) text: String,
    pub(crate) switch: bool,
}

pub(crate) fn tokens(instr: &str) -> Vec<Token> {
    let mut out = Vec::new();
    let mut it = instr.chars().peekable();
    while let Some(&c) = it.peek() {
        if c.is_whitespace() {
            it.next();
            continue;
        }
        if c == '"' {
            it.next();
            let mut t = String::new();
            for d in it.by_ref() {
                if d == '"' {
                    break;
                }
                t.push(d);
            }
            out.push(Token {
                text: t,
                switch: false,
            });
            continue;
        }
        let mut t = String::new();
        while let Some(&d) = it.peek() {
            if d.is_whitespace() || (d == '"' && !t.is_empty()) {
                break;
            }
            t.push(d);
            it.next();
        }
        let switch = t.starts_with('\\') && t.len() > 1;
        out.push(Token { text: t, switch });
    }
    out
}

/// 开关和它后面的参数：`\* ARABIC`、`\r 3`、`\h`
#[derive(Clone, Debug, Default)]
struct Switches {
    /// 不带开关的词（第一个之后）
    args: Vec<String>,
    /// 开关（小写，不带反斜杠）→ 参数
    list: Vec<(String, Option<String>)>,
}

impl Switches {
    fn of(instr: &str, with_arg: &[&str]) -> Switches {
        let toks = tokens(instr);
        let mut s = Switches::default();
        let mut i = 1;
        while i < toks.len() {
            let t = &toks[i];
            if t.switch {
                let name = t.text[1..].to_lowercase();
                let arg = if with_arg.contains(&name.as_str()) || name == "*" || name == "#" {
                    i += 1;
                    toks.get(i).map(|a| a.text.clone())
                } else {
                    None
                };
                s.list.push((name, arg));
            } else {
                s.args.push(t.text.clone());
            }
            i += 1;
        }
        s
    }

    fn has(&self, n: &str) -> bool {
        self.list.iter().any(|(k, _)| k == n)
    }

    fn arg(&self, n: &str) -> Option<&str> {
        self.list
            .iter()
            .find(|(k, _)| k == n)
            .and_then(|(_, a)| a.as_deref())
    }

    /// `\*` 后面的格式
    fn formats(&self) -> Vec<&str> {
        self.list
            .iter()
            .filter(|(k, _)| k == "*")
            .filter_map(|(_, a)| a.as_deref())
            .collect()
    }

    /// 除了这些都不认的开关
    fn unknown(&self, known: &[&str]) -> Option<String> {
        self.list
            .iter()
            .find(|(k, _)| !known.contains(&k.as_str()) && k != "*")
            .map(|(k, _)| format!("\\{k}"))
    }
}

// ---------- 数字的写法 ----------

const CN: [char; 10] = ['零', '一', '二', '三', '四', '五', '六', '七', '八', '九'];
const CN_LEGAL: [char; 10] = ['零', '壹', '贰', '叁', '肆', '伍', '陆', '柒', '捌', '玖'];

/// 中文的数：`legal` 是大写（壹拾贰），否则是计数（十二）；一万以下
fn chinese(n: i64, legal: bool) -> Option<String> {
    if !(0..10_000).contains(&n) {
        return None;
    }
    let d = if legal { CN_LEGAL } else { CN };
    let units: [&str; 4] = if legal {
        ["", "拾", "佰", "仟"]
    } else {
        ["", "十", "百", "千"]
    };
    if n == 0 {
        return Some(d[0].to_string());
    }
    let digits: Vec<usize> = format!("{n:04}")
        .chars()
        .map(|c| c.to_digit(10).unwrap_or(0) as usize)
        .collect();
    let mut out = String::new();
    let mut zero = false;
    let mut started = false;
    for (i, &x) in digits.iter().enumerate() {
        let unit = units[3 - i];
        if x == 0 {
            if started {
                zero = true;
            }
            continue;
        }
        if zero {
            out.push(d[0]);
            zero = false;
        }
        // 计数的十到十九写「十」「十一」
        if !(legal || started || x != 1 || i != 2) {
            out.push_str(unit);
        } else {
            out.push(d[x]);
            out.push_str(unit);
        }
        started = true;
    }
    Some(out)
}

fn roman(mut n: i64) -> Option<String> {
    if !(1..4000).contains(&n) {
        return None;
    }
    const R: [(i64, &str); 13] = [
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
    Some(s)
}

fn letters(n: i64, upper: bool) -> Option<String> {
    if n < 1 {
        return None;
    }
    let c = (b'a' + ((n - 1) % 26) as u8) as char;
    let s: String = std::iter::repeat_n(c, ((n - 1) / 26 + 1) as usize).collect();
    Some(if upper { s.to_uppercase() } else { s })
}

fn ordinal(n: i64) -> String {
    let suffix = match (n % 10, n % 100) {
        (_, 11..=13) => "th",
        (1, _) => "st",
        (2, _) => "nd",
        (3, _) => "rd",
        _ => "th",
    };
    format!("{n}{suffix}")
}

/// `\*` 的数字格式；不认的交 None。大小写照 Word：全小写的出小写，否则出大写
pub(crate) fn seq_format(n: i64, fmt: &str) -> Option<String> {
    let lower = fmt.chars().all(|c| !c.is_ascii_uppercase());
    match fmt.to_ascii_lowercase().as_str() {
        "arabic" => Some(n.to_string()),
        "roman" => roman(n).map(|s| if lower { s.to_lowercase() } else { s }),
        "alphabetic" => letters(n, !lower),
        "chinesenum3" => chinese(n, false),
        "chinesenum2" => chinese(n, true),
        "ordinal" => Some(ordinal(n)),
        _ => None,
    }
}

/// 格式开关里只改格式、不改字的
fn char_format(f: &str) -> bool {
    matches!(
        f.to_ascii_lowercase().as_str(),
        "mergeformat" | "charformat"
    )
}

/// 改大小写的格式开关；不是交 None
fn case_format(s: &str, f: &str) -> Option<String> {
    Some(match f.to_ascii_lowercase().as_str() {
        "upper" => s.to_uppercase(),
        "lower" => s.to_lowercase(),
        "firstcap" => {
            let mut c = s.chars();
            match c.next() {
                Some(f) => f.to_uppercase().chain(c).collect(),
                None => String::new(),
            }
        }
        "caps" => s
            .split(' ')
            .map(|w| {
                let mut c = w.chars();
                match c.next() {
                    Some(f) => f.to_uppercase().chain(c).collect(),
                    None => String::new(),
                }
            })
            .collect::<Vec<_>>()
            .join(" "),
        _ => return None,
    })
}

/// `\#` 的数字图片：只认全是 0 和 # 的（补零）
fn picture(n: i64, pic: &str) -> Option<String> {
    let pic = pic.trim_matches('\'');
    if pic.is_empty() || !pic.chars().all(|c| c == '0' || c == '#') {
        return None;
    }
    let zeros = pic.chars().filter(|c| *c == '0').count();
    Some(format!("{n:0zeros$}"))
}

/// 脚注、尾注编号格式（`w:numFmt`）
pub(crate) fn note_format(n: i64, fmt: &str) -> Option<String> {
    match fmt {
        "decimal" => Some(n.to_string()),
        "upperRoman" => roman(n),
        "lowerRoman" => roman(n).map(|s| s.to_lowercase()),
        "upperLetter" => letters(n, true),
        "lowerLetter" => letters(n, false),
        "decimalZero" => Some(format!("{n:02}")),
        "chicago" => {
            if n < 1 {
                return None;
            }
            let marks = ['*', '†', '‡', '§'];
            let c = marks[((n - 1) % 4) as usize];
            Some(std::iter::repeat_n(c, ((n - 1) / 4 + 1) as usize).collect())
        }
        "decimalEnclosedCircle" | "decimalEnclosedCircleChinese" if (1..=20).contains(&n) => {
            char::from_u32(0x245F + n as u32).map(String::from)
        }
        "chineseCounting" | "chineseCountingThousand" => chinese(n, false),
        "chineseLegalSimplified" => chinese(n, true),
        "ideographDigital" => Some(
            n.to_string()
                .chars()
                .map(|c| {
                    ['〇', '一', '二', '三', '四', '五', '六', '七', '八', '九']
                        [c.to_digit(10).unwrap_or(0) as usize]
                })
                .collect(),
        ),
        "decimalFullWidth" | "decimalFullWidth2" => Some(
            n.to_string()
                .chars()
                .map(|c| char::from_u32(c as u32 - '0' as u32 + 0xFF10).unwrap_or(c))
                .collect(),
        ),
        _ => None,
    }
}

// ---------- 算 ----------

/// 中文的段（有 CJK 字）：`\p` 写「上方 / 下方」、书签不在写中文的错误
fn cjk(s: &[char]) -> bool {
    s.iter()
        .any(|c| matches!(*c as u32, 0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF))
}

/// 编号去掉末尾的点和空白
fn no_period(s: &str) -> String {
    s.trim()
        .trim_end_matches(['.', '．', '。', ' ', '\t', '\u{3000}'])
        .trim()
        .to_string()
}

/// SEQ 的计数器
#[derive(Clone, Debug, Default)]
struct SeqState {
    /// 名字（小写）→（数到几，上次用时各级标题的计数）
    names: HashMap<String, (i64, [u64; 10])>,
    /// 1–9 级标题的计数：第 l 个是遇到 1–l 级标题的次数
    ticks: [u64; 10],
}

/// 交给 `calc::run` 的东西
pub(crate) struct Inputs<'a> {
    pub(crate) model: &'a Model,
    /// 正文每段的编号（段落编号 → 编号）
    pub(crate) numbers: &'a BTreeMap<usize, Number>,
    /// 正文每段：（标题级别，样式名，字）；下标是段号 - 1
    pub(crate) paras: &'a [(u8, String, String)],
}

/// 每个域算出来的（下标同 `model.fields`）
pub(crate) fn run(cx: &Inputs) -> Vec<Calc> {
    let m = cx.model;
    let mut out: Vec<Option<Calc>> = vec![None; m.fields.len()];
    // 先分种类，SEQ 按顺序数
    let mut state = SeqState::default();
    let mut alt: Vec<(SeqState, Option<SeqState>)> = Vec::new();
    for ev in &m.events {
        match *ev {
            Ev::Heading(h) => {
                for l in (h as usize)..10 {
                    state.ticks[l] += 1;
                }
            }
            Ev::AltOpen => alt.push((state.clone(), None)),
            Ev::Fallback => {
                if let Some(top) = alt.last_mut() {
                    top.1 = Some(std::mem::replace(&mut state, top.0.clone()));
                }
            }
            Ev::AltClose => {
                if let Some((_, Some(after))) = alt.pop() {
                    state = after;
                }
            }
            Ev::Field(fid) => {
                let f = &m.fields[fid];
                let word = word_of(&f.instr);
                if word == "SEQ" {
                    out[fid] = Some(seq(cx, fid, &mut state));
                }
            }
        }
    }
    let notes = note_numbers(m);
    let mut memo: Vec<Memo> = vec![Memo::No; m.fields.len()];
    for (fid, slot) in out.iter_mut().enumerate() {
        if slot.is_some() {
            continue;
        }
        let f = &m.fields[fid];
        let word = word_of(&f.instr);
        *slot = Some(match word.as_str() {
            "STYLEREF" => styleref(cx, fid),
            // 交叉引用要等别的都算好（书签里的域），下面再算
            "REF" | "NOTEREF" => Calc::Ignore,
            "PAGEREF" | "PAGE" | "NUMPAGES" | "SECTIONPAGES" | "SECTION" | "TOC" | "TOA"
            | "INDEX" => Calc::Layout,
            _ => Calc::Ignore,
        });
    }
    let mut done: Vec<Calc> = out.into_iter().map(|c| c.unwrap_or(Calc::Ignore)).collect();
    for fid in 0..m.fields.len() {
        let word = word_of(&m.fields[fid].instr);
        if word == "REF" || word == "NOTEREF" {
            let c = reference(cx, &notes, &done, &mut memo, fid);
            done[fid] = c;
        }
    }
    done
}

fn blocked(f: &super::scan::Fld) -> Option<Calc> {
    if f.in_code {
        return Some(Calc::Pending("套在别的域的代码里".into()));
    }
    if f.code_nested {
        return Some(Calc::Pending("域代码里套着别的域".into()));
    }
    None
}

fn seq(cx: &Inputs, fid: usize, st: &mut SeqState) -> Calc {
    let m = cx.model;
    let f = &m.fields[fid];
    if f.in_code {
        return Calc::Pending("套在别的域的代码里".into());
    }
    let kind = m.stories[f.story].kind;
    if kind == StoryKind::HeaderFooter {
        return Calc::Pending("页眉页脚里的 SEQ 要排版才知道".into());
    }
    let sw = Switches::of(&f.instr, &["r", "s"]);
    let Some(name) = sw.args.first() else {
        return Calc::Pending("SEQ 没写名字".into());
    };
    let key = name.to_lowercase();
    let entry = st.names.entry(key).or_insert((0, [0; 10]));
    // 遇到标题重新数
    if let Some(level) = sw.arg("s").and_then(|v| v.trim().parse::<usize>().ok()) {
        let l = level.clamp(1, 9);
        if entry.1[l] != st.ticks[l] {
            entry.0 = 0;
        }
    }
    let reset = sw.arg("r").and_then(|v| v.trim().parse::<i64>().ok());
    let value = if let Some(r) = reset {
        entry.0 = r;
        r
    } else if sw.has("c") {
        entry.0
    } else {
        entry.0 += 1;
        entry.0
    };
    entry.1 = st.ticks;
    if f.code_nested {
        return Calc::Pending("域代码里套着别的域".into());
    }
    if sw.args.len() > 1 {
        return Calc::Pending("SEQ 指着书签（取书签处的编号）没算".into());
    }
    if let Some(u) = sw.unknown(&["r", "s", "c", "h", "n", "#"]) {
        return Calc::Pending(format!("SEQ 的开关 {u} 没算"));
    }
    let formats = sw.formats();
    let shows = formats.iter().any(|f| !char_format(f));
    if sw.has("h") && !shows {
        return Calc::Value(String::new(), None);
    }
    let mut text = value.to_string();
    let mut numbered = false;
    for fm in &formats {
        if char_format(fm) {
            continue;
        }
        if let Some(t) = seq_format(value, fm) {
            if numbered {
                return Calc::Pending(format!("SEQ 有两个数字格式（{fm}）"));
            }
            text = t;
            numbered = true;
        } else if let Some(t) = case_format(&text, fm) {
            text = t;
        } else {
            return Calc::Pending(format!("SEQ 的格式 {fm} 没算"));
        }
    }
    if let Some(p) = sw.arg("#") {
        match picture(value, p) {
            Some(t) if !numbered => text = t,
            _ => return Calc::Pending(format!("SEQ 的数字格式 {p} 没算")),
        }
    }
    Calc::Value(text, None)
}

/// STYLEREF 的目标：「n」或「标题 n」「Heading n」是 n 级标题，别的按样式名
fn style_target(s: &str) -> Result<u8, String> {
    let t = s.trim();
    if let Ok(n) = t.parse::<u8>()
        && (1..=9).contains(&n)
    {
        return Ok(n);
    }
    let l = t.to_lowercase();
    for p in ["heading", "标题"] {
        if let Some(rest) = l.strip_prefix(p)
            && let Ok(n) = rest.trim().parse::<u8>()
            && (1..=9).contains(&n)
        {
            return Ok(n);
        }
    }
    Err(t.to_string())
}

fn styleref(cx: &Inputs, fid: usize) -> Calc {
    let m = cx.model;
    let f = &m.fields[fid];
    if let Some(b) = blocked(f) {
        return b;
    }
    if m.stories[f.story].kind != StoryKind::Body {
        return Calc::Layout;
    }
    let sw = Switches::of(&f.instr, &[]);
    if sw.has("l") || sw.has("p") {
        return Calc::Layout;
    }
    if let Some(u) = sw.unknown(&["n", "r", "w", "s", "t", "h"]) {
        return Calc::Pending(format!("STYLEREF 的开关 {u} 没算"));
    }
    let Some(target) = sw.args.first() else {
        return Calc::Pending("STYLEREF 没写样式".into());
    };
    let target = style_target(target);
    let hit = |i: usize| {
        let (h, style, _) = &cx.paras[i];
        match &target {
            Ok(n) => h == n,
            Err(name) => style.eq_ignore_ascii_case(name),
        }
    };
    let here = f.para.min(cx.paras.len());
    let found = (0..here)
        .rev()
        .find(|i| hit(*i))
        .or_else(|| (here..cx.paras.len()).find(|i| hit(*i)));
    let Some(i) = found else {
        return Calc::Pending("前后都找不到那一级标题".into());
    };
    let para = i + 1;
    let core = sw.has("s") || sw.has("t");
    let number = core || sw.has("n") || sw.has("r") || sw.has("w");
    let mut text = if number {
        let Some(n) = cx.numbers.get(&para) else {
            return Calc::Pending(format!("第 {para} 段（标题）没有自动编号，取不到章号"));
        };
        if core {
            no_period(&n.core)
        } else if n.full || sw.has("n") {
            no_period(&n.label)
        } else {
            return Calc::Pending("多级编号只写本级的，相对、完整的编号没算".into());
        }
    } else {
        cx.paras[i].2.trim().to_string()
    };
    for fm in sw.formats() {
        if char_format(fm) {
            continue;
        }
        match case_format(&text, fm) {
            Some(t) => text = t,
            None => return Calc::Pending(format!("STYLEREF 的格式 {fm} 没算")),
        }
    }
    Calc::Value(text, None)
}

/// 脚注、尾注的显示号：（种类，id）→ 号或没算的原因
fn note_numbers(m: &Model) -> HashMap<(StoryKind, i64), Result<String, String>> {
    let mut out = HashMap::new();
    for kind in [StoryKind::Footnotes, StoryKind::Endnotes] {
        let foot = kind == StoryKind::Footnotes;
        let pick = |p: &(super::scan::NotePr, super::scan::NotePr)| {
            if foot { p.0.clone() } else { p.1.clone() }
        };
        let base = pick(&m.settings);
        let mut count = 0i64;
        let mut last_sect: Option<usize> = None;
        for n in m
            .notes
            .iter()
            .filter(|n| n.kind == kind && !n.copy && m.stories[n.story].kind == StoryKind::Body)
        {
            let sect = m.sections.get(n.sect).map(pick).unwrap_or_default();
            // Word 只认分节里写的编号格式：`settings.xml` 里的 `numFmt` 不管（借 Word 实测，`docs/decisions.md`「脚注和域」）
            let fmt = sect
                .fmt
                .clone()
                .unwrap_or_else(|| (if foot { "decimal" } else { "lowerRoman" }).into());
            let start = sect.start.or(base.start).unwrap_or(1);
            let restart = sect
                .restart
                .clone()
                .or(base.restart.clone())
                .unwrap_or_else(|| "continuous".into());
            if n.custom {
                out.insert((kind, n.id), Err("自定义标记的脚注没算".to_string()));
                continue;
            }
            if restart == "eachPage" {
                out.insert((kind, n.id), Err("每页重新编号的要排版才知道".to_string()));
                continue;
            }
            if last_sect.is_none() || (restart == "eachSect" && last_sect != Some(n.sect)) {
                count = start - 1;
            }
            last_sect = Some(n.sect);
            count += 1;
            out.insert(
                (kind, n.id),
                note_format(count, &fmt).ok_or_else(|| format!("编号格式 {fmt} 没算")),
            );
        }
    }
    out
}

#[derive(Clone, Debug)]
enum Memo {
    No,
    Busy,
    Done(Calc),
}

/// 书签找名字：先一模一样，再不分大小写
fn bookmark<'m>(m: &'m Model, name: &str) -> Option<&'m super::scan::Bm> {
    m.bookmarks.iter().find(|b| b.name == name).or_else(|| {
        m.bookmarks
            .iter()
            .find(|b| b.name.eq_ignore_ascii_case(name))
    })
}

/// 字串里第 `start` 到 `end` 个字，里面的域换成算好的新结果
fn render(
    cx: &Inputs,
    notes: &HashMap<(StoryKind, i64), Result<String, String>>,
    done: &[Calc],
    memo: &mut [Memo],
    story: usize,
    start: usize,
    end: usize,
) -> Vec<char> {
    let m = cx.model;
    // 这个部件里结果在范围里的域：按结果开头、外层在前
    let mut inside: Vec<usize> = (0..m.fields.len())
        .filter(|i| {
            let f = &m.fields[*i];
            f.story == story && f.res.0 >= start && f.res.1 <= end && f.res.0 <= f.res.1
        })
        .collect();
    inside.sort_by_key(|i| {
        let f = &m.fields[*i];
        (f.res.0, std::cmp::Reverse(f.res.1), f.begin)
    });
    let chars = &m.chars[story];
    let mut out = Vec::new();
    let mut i = start;
    let mut k = 0;
    while i < end || k < inside.len() {
        // 从这里开始的域
        let mut jumped = false;
        while k < inside.len() && m.fields[inside[k]].res.0 <= i {
            let fid = inside[k];
            k += 1;
            let f = &m.fields[fid];
            if f.res.0 < i {
                continue;
            }
            let value = match &done[fid] {
                Calc::Value(v, _) => Some(v.clone()),
                _ => {
                    let w = word_of(&f.instr);
                    if w == "REF" || w == "NOTEREF" {
                        match reference(cx, notes, done, memo, fid) {
                            Calc::Value(v, _) => Some(v),
                            _ => None,
                        }
                    } else {
                        None
                    }
                }
            };
            if let Some(v) = value {
                out.extend(v.chars());
                i = f.res.1;
                jumped = true;
                // 跳过里面套着的
                while k < inside.len() && m.fields[inside[k]].res.0 < i {
                    k += 1;
                }
                break;
            }
        }
        if jumped {
            continue;
        }
        if i < end {
            out.push(chars[i]);
            i += 1;
        } else if k >= inside.len() {
            break;
        }
    }
    out
}

fn reference(
    cx: &Inputs,
    notes: &HashMap<(StoryKind, i64), Result<String, String>>,
    done: &[Calc],
    memo: &mut [Memo],
    fid: usize,
) -> Calc {
    match &memo[fid] {
        Memo::Done(c) => return c.clone(),
        Memo::Busy => return Calc::Pending("交叉引用绕回了自己".into()),
        Memo::No => {}
    }
    memo[fid] = Memo::Busy;
    let c = reference_now(cx, notes, done, memo, fid);
    memo[fid] = Memo::Done(c.clone());
    c
}

fn reference_now(
    cx: &Inputs,
    notes: &HashMap<(StoryKind, i64), Result<String, String>>,
    done: &[Calc],
    memo: &mut [Memo],
    fid: usize,
) -> Calc {
    let m = cx.model;
    let f = &m.fields[fid];
    if let Some(b) = blocked(f) {
        return b;
    }
    let word = word_of(&f.instr);
    let note = word == "NOTEREF";
    let sw = Switches::of(&f.instr, &["d"]);
    let known: &[&str] = if note {
        &["h", "f", "p"]
    } else {
        &["h", "n", "r", "w", "t", "p"]
    };
    if let Some(u) = sw.unknown(known) {
        return Calc::Pending(format!("{word} 的开关 {u} 没算"));
    }
    let Some(name) = sw.args.first() else {
        return Calc::Pending(format!("{word} 没写书签"));
    };
    let here = m.paras[f.story]
        .get(f.para.wrapping_sub(1))
        .copied()
        .flatten()
        .map(|(a, b)| cjk(&m.chars[f.story][a..b]))
        .unwrap_or(false);
    let Some(bm) = bookmark(m, name) else {
        let text = if here {
            "错误!未定义书签。"
        } else {
            "Error! Bookmark not defined."
        };
        return Calc::Value(
            text.to_string(),
            Some(format!(
                "{word} 指的书签「{name}」不在了：用 word_edit 改掉或删掉"
            )),
        );
    };
    let Some(end) = bm.end else {
        return Calc::Pending(format!("书签「{name}」没有结尾"));
    };
    let mut text = if note {
        let Some(n) = m
            .notes
            .iter()
            .find(|n| n.story == bm.story && n.pos >= bm.start && n.pos < end && !n.copy)
        else {
            return Calc::Pending(format!("书签「{name}」里没有脚注、尾注引用"));
        };
        match notes.get(&(n.kind, n.id)) {
            Some(Ok(s)) => s.clone(),
            Some(Err(why)) => return Calc::Pending(why.clone()),
            None => return Calc::Pending("这个脚注不在正文里".into()),
        }
    } else if sw.has("n") || sw.has("r") || sw.has("w") || sw.has("t") {
        if m.stories[bm.story].kind != StoryKind::Body {
            return Calc::Pending("书签不在正文里，取不到段落编号".into());
        }
        let Some(n) = cx.numbers.get(&bm.para) else {
            return Calc::Pending(format!("书签「{name}」所在段没有自动编号"));
        };
        if sw.has("t") {
            no_period(&n.core)
        } else if sw.has("n") || n.full {
            no_period(&n.label)
        } else {
            return Calc::Pending("多级编号只写本级的，相对、完整的编号没算".into());
        }
    } else {
        let t = render(cx, notes, done, memo, bm.story, bm.start, end);
        if t.contains(&PARA) {
            return Calc::Pending(format!("书签「{name}」跨段"));
        }
        if t.contains(&OBJ) {
            return Calc::Pending(format!("书签「{name}」里有公式、图片或脚注引用"));
        }
        t.into_iter().collect()
    };
    if sw.has("p") {
        if bm.story != f.story || bm.note != f.note {
            return Calc::Pending("书签和引用不在同一处（正文、脚注），上方下方没算".into());
        }
        if bm.para == f.para {
            return Calc::Pending("书签和引用在同一段，上方下方没算".into());
        }
        let below = f.at < bm.start;
        let word = match (here, below) {
            (true, true) => "下方",
            (true, false) => "上方",
            (false, true) => "below",
            (false, false) => "above",
        };
        let numbered = note || sw.has("n") || sw.has("r") || sw.has("w") || sw.has("t");
        text = match (numbered, here) {
            // 单用时中文版 Word 写「见上方」「见下方」（借 Word 实测）
            (false, true) => format!("见{word}"),
            (false, false) => word.to_string(),
            (true, true) => format!("{text}{word}"),
            (true, false) => format!("{text} {word}"),
        };
    }
    for fm in sw.formats() {
        if char_format(fm) {
            continue;
        }
        match case_format(&text, fm) {
            Some(t) => text = t,
            None => return Calc::Pending(format!("{word} 的格式 {fm} 没算")),
        }
    }
    Calc::Value(text, None)
}

/// 给人看、比较用：不间断连字符写成「-」
pub(crate) fn shown(s: &str) -> String {
    s.chars().map(|c| if c == NBH { '-' } else { c }).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn number_formats() {
        assert_eq!(seq_format(4, "ARABIC").as_deref(), Some("4"));
        assert_eq!(seq_format(4, "roman").as_deref(), Some("iv"));
        assert_eq!(seq_format(14, "ROMAN").as_deref(), Some("XIV"));
        assert_eq!(seq_format(28, "alphabetic").as_deref(), Some("bb"));
        assert_eq!(seq_format(3, "ALPHABETIC").as_deref(), Some("C"));
        assert_eq!(seq_format(11, "CHINESENUM3").as_deref(), Some("十一"));
        assert_eq!(seq_format(20, "CHINESENUM3").as_deref(), Some("二十"));
        assert_eq!(seq_format(105, "CHINESENUM3").as_deref(), Some("一百零五"));
        assert_eq!(seq_format(110, "CHINESENUM3").as_deref(), Some("一百一十"));
        assert_eq!(
            seq_format(1010, "CHINESENUM3").as_deref(),
            Some("一千零一十")
        );
        assert_eq!(seq_format(11, "CHINESENUM2").as_deref(), Some("壹拾壹"));
        assert_eq!(seq_format(3, "CHINESENUM2").as_deref(), Some("叁"));
        assert_eq!(seq_format(12, "Ordinal").as_deref(), Some("12th"));
        assert_eq!(seq_format(22, "Ordinal").as_deref(), Some("22nd"));
        assert_eq!(seq_format(3, "GB3"), None);
        assert_eq!(note_format(3, "chicago").as_deref(), Some("‡"));
        assert_eq!(note_format(6, "chicago").as_deref(), Some("††"));
        assert_eq!(
            note_format(2, "decimalEnclosedCircle").as_deref(),
            Some("②")
        );
        assert_eq!(note_format(4, "lowerRoman").as_deref(), Some("iv"));
        assert_eq!(picture(7, "00").as_deref(), Some("07"));
        assert_eq!(picture(7, "0.0"), None);
    }

    #[test]
    fn tokens_and_switches() {
        let t = tokens(r#" STYLEREF "Heading 1" \s "#);
        assert_eq!(t.len(), 3);
        assert_eq!(t[1].text, "Heading 1");
        let s = Switches::of(r" SEQ 图 \* ARABIC \s 1 \r 3 \h", &["r", "s"]);
        assert_eq!(s.args, vec!["图".to_string()]);
        assert_eq!(s.arg("s"), Some("1"));
        assert_eq!(s.arg("r"), Some("3"));
        assert!(s.has("h"));
        assert_eq!(s.formats(), vec!["ARABIC"]);
        assert_eq!(word_of(" ref _Ref1 \\h"), "REF");
        assert_eq!(style_target("标题 2"), Ok(2));
        assert_eq!(style_target("Heading 1"), Ok(1));
        assert_eq!(style_target("题注"), Err("题注".to_string()));
    }
}
