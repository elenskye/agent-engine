//! 自动编号（`docs/decisions.md`「排版」）：照 Word 的数法按文档顺序数，交回每段编号的字
//! 和后面跟的分隔（制表符、空格、什么都不跟）。字数（`wordcount`）、题注找章号（`caption`）、域重算（`fields`）、
//! 目录条目（`toc`）共用。数法是在本机 Word 里试出来的（`docs/decisions.md`「字数」）：
//!
//! - 编号实例（`num`）指向 `abstractNum`（跟着 `numStyleLink` 走一层），起始值覆盖第一次碰到时从覆盖的值数；
//! - 这一级加一，下面几级照 `lvlRestart` 重新数；`isLgl` 时上级都写成阿拉伯数字；
//! - 段落样式（连同基于的）上的 `numPr` 各取最近写了的那一层（标题 2 常常只写 `ilvl`，`numId` 在标题 1）；
//! - 中文计数、罗马数字、字母、全角数字、带圈数字照 Word 写；不常见的格式照真 Word 量过的写（[`number_text`]）；
//! - 只显示分节符的空段不编号、不往下数（`section_mark_only`）。

use std::collections::{BTreeMap, HashMap};

use roxmltree::{Document, Node};

pub(crate) use crate::dom::{child, is};
use crate::dom::{on, yes};
use crate::package::Package;
use crate::{NS_W, Result};

pub(crate) fn val<'a>(n: Node<'a, '_>) -> Option<&'a str> {
    n.attribute((NS_W, "val"))
}

pub(crate) fn hint_of(rpr: Option<Node>) -> bool {
    rpr.and_then(|r| child(r, "rFonts"))
        .and_then(|f| f.attribute((NS_W, "hint")))
        == Some("eastAsia")
}

// ---------- 编号自己的东亚字体（字数用） ----------

/// 字体设置：直接写的名字，或主题字体
#[derive(Clone, Debug)]
pub(crate) enum Font {
    Name(String),
    Theme(String),
}

pub(crate) fn ea_font(rpr: Option<Node>) -> Option<Font> {
    let f = child(rpr?, "rFonts")?;
    if let Some(t) = f.attribute((NS_W, "eastAsiaTheme")) {
        return Some(Font::Theme(t.to_string()));
    }
    f.attribute((NS_W, "eastAsia"))
        .map(|n| Font::Name(n.to_string()))
}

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
pub(crate) struct Numbering {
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
        legal: child(l, "isLgl").is_some_and(on),
        restart: get("lvlRestart").and_then(|v| v.parse().ok()),
        hint: hint_of(child(l, "rPr")),
        ea: ea_font(child(l, "rPr")),
        picture: child(l, "lvlPicBulletId").is_some(),
        style: get("pStyle"),
    }
}

pub(crate) fn numbering(doc: Option<&Document>) -> Numbering {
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
pub(crate) struct PStyle {
    based_on: Option<String>,
    num: Option<(String, Option<u32>)>,
}

fn num_pr(ppr: Option<Node>) -> Option<(String, Option<u32>)> {
    let np = child(ppr?, "numPr")?;
    let id = child(np, "numId").and_then(val).unwrap_or("").to_string();
    let lvl = child(np, "ilvl").and_then(val).and_then(|v| v.parse().ok());
    Some((id, lvl))
}

pub(crate) fn styles(doc: Option<&Document>) -> (HashMap<String, PStyle>, Option<String>) {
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
        if yes(s.attribute((NS_W, "default"))) {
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

/// 数字、十百千万的写法
struct Cjk {
    digits: [char; 10],
    /// 十、百、千
    units: [char; 3],
    wan: char,
    /// 中间空着的位补的字（「一百零五」）；日韩不补
    gap: Option<char>,
    /// 单位前面的「一」：打头的十省掉（十二）、都写（壹拾贰）、都省掉（日韩的百十）
    one: One,
}

#[derive(Clone, Copy, PartialEq)]
enum One {
    SkipFirstTen,
    Always,
    Never,
}

const HAN: [char; 10] = ['零', '一', '二', '三', '四', '五', '六', '七', '八', '九'];
const HAN_UNITS: [char; 3] = ['十', '百', '千'];
const HANGUL: [char; 10] = ['영', '일', '이', '삼', '사', '오', '육', '칠', '팔', '구'];

const COUNTING: Cjk = Cjk {
    digits: HAN,
    units: HAN_UNITS,
    wan: '万',
    gap: Some('〇'),
    one: One::SkipFirstTen,
};

/// 按位写（一〇五）
fn by_digit(n: u32, digits: &[char; 10]) -> String {
    n.to_string()
        .chars()
        .map(|c| digits[c.to_digit(10).unwrap_or(0) as usize])
        .collect()
}

/// 带单位写（一百〇五）；`n` 到 [`MAX_NUMBER`] 为止，万以上只有一位数
fn by_unit(n: u32, k: &Cjk) -> String {
    let mut s = String::new();
    let mut gap = false;
    for (value, unit) in [
        (10_000, Some(k.wan)),
        (1000, Some(k.units[2])),
        (100, Some(k.units[1])),
        (10, Some(k.units[0])),
        (1, None),
    ] {
        let d = n / value % 10;
        if d == 0 {
            gap = !s.is_empty();
            continue;
        }
        if gap && let Some(g) = k.gap {
            s.push(g);
        }
        gap = false;
        let skip = d == 1
            && match (unit, k.one) {
                (None, _) | (_, One::Always) => false,
                (Some(_), One::SkipFirstTen) => value == 10 && s.is_empty(),
                // 日文的「一万」照写，韩文的「만」不写；万后面的「一千」两家都写
                (Some(_), One::Never) => match value {
                    10_000 => k.wan == '만',
                    1000 => s.is_empty(),
                    _ => true,
                },
            };
        if !skip {
            s.push(k.digits[d as usize]);
        }
        s.extend(unit);
    }
    s
}

/// 天干、地支（Word 把「戌」写成「戍」，照它）
const STEMS: [char; 10] = ['甲', '乙', '丙', '丁', '戊', '己', '庚', '辛', '壬', '癸'];
const BRANCHES: [char; 12] = [
    '子', '丑', '寅', '卯', '辰', '巳', '午', '未', '申', '酉', '戍', '亥',
];
const GANADA: &str = "가나다라마바사아자차카타파하";
const CHOSUNG: &str = "ㄱㄴㄷㄹㅁㅂㅅㅇㅈㅊㅋㅌㅍㅎ";
const AIUEO: &str =
    "アイウエオカキクケコサシスセソタチツテトナニヌネノハヒフヘホマミムメモヤユヨラリルレロワヲン";
const AIUEO_HALF: &str = "ｱｲｳｴｵｶｷｸｹｺｻｼｽｾｿﾀﾁﾂﾃﾄﾅﾆﾇﾈﾉﾊﾋﾌﾍﾎﾏﾐﾑﾒﾓﾔﾕﾖﾗﾘﾙﾚﾛﾜｦﾝ";
const IROHA: &str = "イロハニホヘトチリヌルヲワカヨタレソツネナラムウヰノオクヤマケフコエテアサキユメミシヱヒモセスン";
const IROHA_HALF: &str = "ｲﾛﾊﾆﾎﾍﾄﾁﾘﾇﾙｦﾜｶﾖﾀﾚｿﾂﾈﾅﾗﾑｳヰﾉｵｸﾔﾏｹﾌｺｴﾃｱｻｷﾕﾒﾐｼヱﾋﾓｾｽﾝ";

/// 用完从头来的一串字
fn cycle(n: u32, chars: &str) -> String {
    let len = chars.chars().count() as u32;
    chars
        .chars()
        .nth(((n - 1) % len) as usize)
        .map(String::from)
        .unwrap_or_default()
}

/// Word 的编号最大到这里；文件里写得更大的照阿拉伯数字写，不拼出几亿个字
pub(crate) const MAX_NUMBER: u64 = 32_767;

/// Word 的字母编号：A…Z，再 AA…ZZ（同一个字母重复）；`n` 从 1 起
pub(crate) fn letters(n: u64) -> String {
    if n > MAX_NUMBER {
        return n.to_string();
    }
    let c = (b'A' + ((n - 1) % 26) as u8) as char;
    c.to_string().repeat(((n - 1) / 26 + 1) as usize)
}

/// 罗马数字（大写）
pub(crate) fn roman(mut n: u64) -> String {
    if n > MAX_NUMBER {
        return n.to_string();
    }
    const R: [(u64, &str); 13] = [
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

/// 照 Word 显示的写一个编号；没量过的格式、写不准的数是 `None`。
/// 每种写法都照真 Word 量过（`tests/fixtures/number-formats.tsv`）
pub(crate) fn number_text(n: u32, fmt: &str) -> Option<String> {
    if n == 0 || u64::from(n) > MAX_NUMBER {
        return matches!(fmt, "decimal" | "decimalHalfWidth").then(|| n.to_string());
    }
    // 带圈、带括号的字只有前几个，后面写阿拉伯数字
    let few = |first: u32, last: u32| {
        (n <= last)
            .then(|| char::from_u32(first + n - 1))
            .flatten()
            .map_or_else(|| n.to_string(), String::from)
    };
    let circle: [char; 10] = {
        let mut d = HAN;
        d[0] = '○';
        d
    };
    Some(match fmt {
        "decimal" | "decimalHalfWidth" => n.to_string(),
        "none" => String::new(),
        "upperRoman" => roman(n.into()),
        "lowerRoman" => roman(n.into()).to_lowercase(),
        // 同一个字母最多重复 30 个，再从一个开始
        "upperLetter" | "lowerLetter" => {
            let s = letters(u64::from((n - 1) % (26 * 30) + 1));
            if fmt == "lowerLetter" {
                s.to_lowercase()
            } else {
                s
            }
        }
        "decimalZero" => format!("{n:02}"),
        "numberInDash" => format!("- {n} -"),
        "decimalFullWidth" | "decimalFullWidth2" => n
            .to_string()
            .chars()
            .map(|c| char::from_u32(c as u32 - '0' as u32 + 0xFF10).unwrap_or(c))
            .collect(),
        "chineseCounting" | "taiwaneseCounting" if n < 100 => by_unit(n, &COUNTING),
        "chineseCounting" | "taiwaneseCounting" | "taiwaneseDigital" => by_digit(n, &circle),
        "ideographDigital" => {
            let mut d = HAN;
            d[0] = '〇';
            by_digit(n, &d)
        }
        "koreanDigital2" => by_digit(n, &HAN),
        "koreanDigital" => by_digit(n, &HANGUL),
        "chineseCountingThousand" => by_unit(n, &COUNTING),
        "taiwaneseCountingThousand" => by_unit(
            n,
            &Cjk {
                wan: '萬',
                gap: Some('零'),
                ..COUNTING
            },
        ),
        "japaneseCounting" => by_unit(
            n,
            &Cjk {
                gap: None,
                one: One::Never,
                ..COUNTING
            },
        ),
        "koreanCounting" => by_unit(
            n,
            &Cjk {
                digits: HANGUL,
                units: ['십', '백', '천'],
                wan: '만',
                gap: None,
                one: One::Never,
            },
        ),
        "japaneseLegal" => by_unit(
            n,
            &Cjk {
                digits: ['零', '壱', '弐', '参', '四', '伍', '六', '七', '八', '九'],
                units: ['拾', '百', '阡'],
                wan: '萬',
                gap: None,
                one: One::Always,
            },
        ),
        "chineseLegalSimplified" | "ideographLegalTraditional" => by_unit(
            n,
            &Cjk {
                digits: if fmt == "chineseLegalSimplified" {
                    ['零', '壹', '贰', '叁', '肆', '伍', '陆', '柒', '捌', '玖']
                } else {
                    ['零', '壹', '貳', '參', '肆', '伍', '陸', '柒', '捌', '玖']
                },
                units: ['拾', '佰', '仟'],
                wan: '萬',
                gap: Some('零'),
                one: One::Always,
            },
        ),
        "ideographTraditional" if n <= 10 => STEMS[n as usize - 1].into(),
        "ideographZodiac" if n <= 12 => BRANCHES[n as usize - 1].into(),
        "ideographTraditional" | "ideographZodiac" => n.to_string(),
        "ideographZodiacTraditional" => [
            STEMS[(n as usize - 1) % 10],
            BRANCHES[(n as usize - 1) % 12],
        ]
        .iter()
        .collect(),
        "aiueo" => cycle(n, AIUEO_HALF),
        "aiueoFullWidth" => cycle(n, AIUEO),
        "iroha" => cycle(n, IROHA_HALF),
        "irohaFullWidth" => cycle(n, IROHA),
        "ganada" => cycle(n, GANADA),
        "chosung" => cycle(n, CHOSUNG),
        "decimalEnclosedCircle" => few(0x2460, 20),
        "decimalEnclosedCircleChinese" => few(0x2460, 10),
        "decimalEnclosedParen" => few(0x2474, 20),
        "decimalEnclosedFullstop" => few(0x2488, 20),
        "ideographEnclosedCircle" => few(0x3220, 10),
        _ => return None,
    })
}

/// 一级的编号按格式写出来；不认的格式写阿拉伯数字
fn format_number(n: u32, fmt: &str) -> String {
    match number_text(n, fmt) {
        Some(s) => s,
        None => n.to_string(),
    }
}

/// 这个数照这种格式写出来和 Word 显示的一字不差
fn exact(n: u32, fmt: &str) -> bool {
    fmt == "none" || number_text(n, fmt).is_some()
}

/// 一份文档里的编号：照文档顺序数，交回每段编号的字（带 hint）和后面跟的分隔
pub(crate) struct Counter<'n> {
    pub(crate) numbering: &'n Numbering,
    pub(crate) styles: &'n HashMap<String, PStyle>,
    /// abstractNumId → 各级现在数到几（0 = 还没用过）
    pub(crate) counts: HashMap<String, BTreeMap<u32, u32>>,
    /// 用过起始值覆盖的 numId、级别
    pub(crate) overridden: std::collections::HashSet<(String, u32)>,
    /// 上一次 `label` 的编号去掉 lvlText 前后的字（「第3章」→「3」）、lvlText 带不带全部上级（域重算用）
    pub(crate) last: Option<(String, bool)>,
    /// 上一次 `label` 用到了只写占位字、写不准的格式（[`exact`]）
    pub(crate) rough: bool,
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
    pub(crate) fn label(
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
        self.rough = false;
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
                self.rough |= !exact(v, &fmt);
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

/// 只显示分节符的空段（段落属性里有分节符，没有字、制表符、图、公式）：Word 不给它编号，后面的也不算它
/// （借 Word 更新公开样本的目录时看到：带编号的一级标题样式的空段只放了一个分节符）
pub(crate) fn section_mark_only(p: Node) -> bool {
    child(p, "pPr").and_then(|pp| child(pp, "sectPr")).is_some()
        && !p.descendants().any(|d| {
            (is(&d, "t") && d.text().is_some_and(|t| !t.is_empty()))
                || is(&d, "tab")
                || is(&d, "drawing")
                || is(&d, "pict")
                || is(&d, "object")
                || d.tag_name().namespace() == Some(crate::NS_M)
        })
}

/// 一段的自动编号（域重算 `fields` 用）
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct Number {
    /// 整个编号的字：「第3章」「1.2」「[1]」
    pub(crate) label: String,
    /// 去掉 lvlText 前后的字：「3」「1.2」「1」（Word 的 `\t`、`STYLEREF \s`）
    pub(crate) core: String,
    /// lvlText 带着本级和全部上级（「%1.%2」）：「相对」「完整」的编号就是 `label`
    pub(crate) full: bool,
    /// 编号后面跟的：制表符、空格，什么都不跟是 None（`lvl/suff`）
    pub(crate) suffix: Option<char>,
    /// 用到了写不准的格式（天干、日韩假名、大写中文数字……），字只有个数对
    pub(crate) rough: bool,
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
        rough: false,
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
        if !section_mark_only(p)
            && let Some((label, _, _, suffix)) = counter.label(p, pstyle.as_deref())
            && !label.is_empty()
        {
            let (core, full) = counter.last.take().unwrap_or_default();
            out.insert(
                i + 1,
                Number {
                    label,
                    core,
                    full,
                    suffix,
                    rough: counter.rough,
                },
            );
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_render_like_word() {
        assert_eq!(format_number(u32::MAX, "upperLetter"), "4294967295");
        assert_eq!(roman(u64::MAX), u64::MAX.to_string());
        assert_eq!(format_number(3, "没见过的"), "3");
        assert!(!exact(3, "没见过的") && !exact(0, "chineseCounting"));
        let chapter = format!("第{}章", format_number(12, "chineseCounting"));
        // 「第十二章」4 个词，「1.1」1 个
        assert_eq!(
            crate::wordcount::count(chapter.chars().map(|c| (c, false))),
            4
        );
    }

    #[test]
    fn number_formats_match_word() {
        let table = include_str!("../tests/fixtures/number-formats.tsv");
        for line in table.lines().filter(|l| !l.starts_with('#')) {
            let mut cells = line.split('\t');
            let fmt = cells.next().unwrap();
            if fmt == "ordinal" {
                continue;
            }
            for (n, word) in cells.map(|c| c.split_once('=').unwrap()) {
                let n: u32 = n.parse().unwrap();
                assert_eq!(number_text(n, fmt).as_deref(), Some(word), "{fmt} {n}");
            }
        }
    }
}
