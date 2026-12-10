//! 脚注、尾注显示出来的号（照 Word）：按正文里引用的先后，跳过自定义标记的（`w:customMarkFollows`）和删除修订里的；
//! 起始号、重新编号照 `settings.xml` 的 `footnotePr` / `endnotePr`，分节的 `sectPr` 里写了的盖过它；编号格式只认分节里的
//! （Word 不管 `settings.xml` 里的 `numFmt`，借 Word 实测）。
//! 每页重新编号的（`eachPage`）要排版才知道，算不出（`None`）。

use std::collections::BTreeMap;

use roxmltree::Node;

use super::{NoteKind, RefSpot, is_w, notes_in, order, ref_spots};
use crate::package::{Package, relationships};
use crate::patch::{rels_path, resolve_target};
use crate::{NS_W, Result, outline};

/// 一种（脚注或尾注）的编号
#[derive(Clone, Debug, Default)]
pub struct Shown {
    /// 「脚注 N」：第 N - 1 个是它的 id（和 `word_read` 一样）
    pub order: Vec<String>,
    /// id → 显示的号（自定义标记的是标记；算不出的是 None）
    pub shown: BTreeMap<String, Option<String>>,
    /// 自动编号的 id，按显示的先后
    pub auto: Vec<String>,
    /// 部件里一共几条（不算分隔线）
    pub count: usize,
}

impl Shown {
    /// 「脚注 N」的 N
    pub fn no(&self, id: &str) -> Option<usize> {
        self.order.iter().position(|x| x == id).map(|i| i + 1)
    }

    pub fn shown(&self, id: &str) -> Option<&str> {
        self.shown.get(id).and_then(|s| s.as_deref())
    }

    pub fn auto(&self) -> &[String] {
        &self.auto
    }
}

/// 脚注、尾注两种的编号
#[derive(Clone, Debug, Default)]
pub struct Numbers {
    pub foot: Shown,
    pub end: Shown,
}

impl Numbers {
    pub fn of(&self, kind: NoteKind) -> &Shown {
        match kind {
            NoteKind::Footnote => &self.foot,
            NoteKind::Endnote => &self.end,
        }
    }
}

#[derive(Clone, Debug)]
struct Pr {
    fmt: String,
    start: i64,
    restart: String,
}

impl Pr {
    fn with(&self, node: Option<Node>) -> Pr {
        let mut p = self.clone();
        let Some(n) = node else { return p };
        for c in n.children().filter(|c| c.is_element()) {
            let v = c.attribute((NS_W, "val")).unwrap_or("");
            match c.tag_name().name() {
                "numFmt" if !v.is_empty() => p.fmt = v.to_string(),
                "numStart" => p.start = v.trim().parse().unwrap_or(p.start),
                "numRestart" if !v.is_empty() => p.restart = v.to_string(),
                _ => {}
            }
        }
        p
    }
}

/// 一份文档里脚注、尾注的编号。`parts`：两种脚注的部件名（没有的部件 `count` 是 0）
pub fn numbers(pkg: &Package, main: &str, parts: &BTreeMap<NoteKind, String>) -> Result<Numbers> {
    let src = pkg.get_str(main)?;
    let tree = outline::parse(&src).map_err(|e| e.in_part(main))?;
    let settings = relationships(pkg, &rels_path(main))
        .into_iter()
        .find(|r| r.1.ends_with("/settings") && r.3 != "External")
        .and_then(|r| pkg.get_str(&resolve_target(main, &r.2)).ok());
    let settings_tree = match &settings {
        Some(x) => outline::parse(x).ok(),
        None => None,
    };
    let mut out = Numbers::default();
    for kind in NoteKind::BOTH {
        let default_fmt = if kind == NoteKind::Footnote {
            "decimal"
        } else {
            "lowerRoman"
        };
        let mut base = Pr {
            fmt: default_fmt.into(),
            start: 1,
            restart: "continuous".into(),
        }
        .with(
            settings_tree
                .as_ref()
                .and_then(|t| t.root_element().children().find(|c| is_w(c, kind.pr()))),
        );
        // Word 只认分节里写的编号格式：`settings.xml` 里的 `numFmt` 不管（借 Word 实测，`docs/decisions.md`「脚注和域」）
        base.fmt = default_fmt.into();
        let spots = ref_spots(&tree, kind);
        let mut shown = Shown {
            order: order(&spots),
            ..Shown::default()
        };
        number(&tree, &spots, kind, &base, &mut shown);
        if let Some(name) = parts.get(&kind)
            && let Ok(x) = pkg.get_str(name)
        {
            let t = outline::parse(&x).map_err(|e| e.in_part(name))?;
            shown.count = notes_in(&t, kind).len();
        }
        match kind {
            NoteKind::Footnote => out.foot = shown,
            NoteKind::Endnote => out.end = shown,
        }
    }
    Ok(out)
}

fn number(
    tree: &roxmltree::Document,
    spots: &[RefSpot],
    kind: NoteKind,
    base: &Pr,
    out: &mut Shown,
) {
    // 分节：段落属性里的 sectPr 在那一段的末尾分节，body 下的是最后一节
    let mut sections: Vec<(usize, Pr)> = Vec::new();
    if let Some(body) = tree.descendants().find(|n| is_w(n, "body")) {
        for s in body.descendants().filter(|n| is_w(n, "sectPr")) {
            let pr = base.with(s.children().find(|c| is_w(c, kind.pr())));
            match s.parent() {
                Some(pp) if is_w(&pp, "pPr") => {
                    if let Some(p) = pp.parent().filter(|p| is_w(p, "p")) {
                        sections.push((p.range().end, pr));
                    }
                }
                Some(b) if is_w(&b, "body") => sections.push((usize::MAX, pr)),
                _ => {}
            }
        }
    }
    sections.sort_by_key(|s| s.0);
    let first = sections.first().map_or(base.clone(), |s| s.1.clone());
    let (mut global, mut local, mut last_sect) = (0i64, 0i64, usize::MAX);
    for s in spots.iter().filter(|s| !s.gone) {
        if out.shown.contains_key(s.id) {
            continue;
        }
        if s.custom {
            out.shown.insert(s.id.to_string(), Some(s.mark_text()));
            continue;
        }
        let at = s.node.range().start;
        let si = sections
            .iter()
            .position(|(end, _)| at < *end)
            .unwrap_or(sections.len());
        let pr = sections.get(si).map_or(&first, |x| &x.1);
        let shown = match pr.restart.as_str() {
            "eachPage" => None,
            "eachSect" => {
                if si != last_sect {
                    local = 0;
                    last_sect = si;
                }
                local += 1;
                Some(format(pr.start + local - 1, &pr.fmt))
            }
            _ => {
                global += 1;
                Some(format(first.start + global - 1, &first.fmt))
            }
        };
        out.auto.push(s.id.to_string());
        out.shown.insert(s.id.to_string(), shown);
    }
}

/// 照 Word 的编号格式写一个号（不认的格式按阿拉伯数字）
pub(crate) fn format(n: i64, fmt: &str) -> String {
    if n <= 0 {
        return n.to_string();
    }
    let u = n as u64;
    match fmt {
        "upperRoman" => roman(u),
        "lowerRoman" => roman(u).to_lowercase(),
        "upperLetter" => letters(u),
        "lowerLetter" => letters(u).to_lowercase(),
        "decimalEnclosedCircle" | "decimalEnclosedCircleChinese" if (1..=20).contains(&u) => {
            char::from_u32(0x2460 + u as u32 - 1).map_or(n.to_string(), String::from)
        }
        "decimalEnclosedParen" if (1..=20).contains(&u) => {
            char::from_u32(0x2474 + u as u32 - 1).map_or(n.to_string(), String::from)
        }
        "decimalFullWidth" | "decimalFullWidth2" => n
            .to_string()
            .chars()
            .map(|c| char::from_u32(c as u32 - '0' as u32 + 0xFF10).unwrap_or(c))
            .collect(),
        "decimalZero" if u < 10 => format!("0{u}"),
        "chicago" => {
            let marks = ['*', '†', '‡', '§'];
            let k = ((u - 1) / 4 + 1) as usize;
            marks[((u - 1) % 4) as usize].to_string().repeat(k)
        }
        "chineseCounting"
        | "chineseCountingThousand"
        | "chineseLegalSimplified"
        | "ideographDigital" => chinese(u, fmt),
        "ideographTraditional" if (1..=10).contains(&u) => {
            ["甲", "乙", "丙", "丁", "戊", "己", "庚", "辛", "壬", "癸"][(u - 1) as usize].into()
        }
        "ideographZodiac" if (1..=12).contains(&u) => [
            "子", "丑", "寅", "卯", "辰", "巳", "午", "未", "申", "酉", "戌", "亥",
        ][(u - 1) as usize]
            .into(),
        _ => n.to_string(),
    }
}

fn roman(mut n: u64) -> String {
    const T: &[(u64, &str)] = &[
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
    for (v, r) in T {
        while n >= *v {
            s.push_str(r);
            n -= v;
        }
    }
    s
}

/// Word 的字母编号：A…Z，再 AA…ZZ（同一个字母重复）
fn letters(n: u64) -> String {
    let c = (b'A' + ((n - 1) % 26) as u8) as char;
    c.to_string().repeat(((n - 1) / 26 + 1) as usize)
}

fn chinese(n: u64, fmt: &str) -> String {
    let digits: [&str; 10] = if fmt == "chineseLegalSimplified" {
        ["零", "壹", "贰", "叁", "肆", "伍", "陆", "柒", "捌", "玖"]
    } else {
        ["〇", "一", "二", "三", "四", "五", "六", "七", "八", "九"]
    };
    if fmt == "ideographDigital" {
        return n
            .to_string()
            .chars()
            .map(|c| digits[c.to_digit(10).unwrap_or(0) as usize])
            .collect();
    }
    if n >= 100 {
        return n.to_string();
    }
    let ten = if fmt == "chineseLegalSimplified" {
        "拾"
    } else {
        "十"
    };
    match (n / 10, n % 10) {
        (0, d) => digits[d as usize].into(),
        (1, 0) => ten.into(),
        (1, d) => format!("{ten}{}", digits[d as usize]),
        (t, 0) => format!("{}{ten}", digits[t as usize]),
        (t, d) => format!("{}{ten}{}", digits[t as usize], digits[d as usize]),
    }
}

#[cfg(test)]
mod tests {
    use super::format;

    #[test]
    fn formats_like_word() {
        assert_eq!(format(3, "decimal"), "3");
        assert_eq!(format(4, "lowerRoman"), "iv");
        assert_eq!(format(14, "upperRoman"), "XIV");
        assert_eq!(format(28, "lowerLetter"), "bb");
        assert_eq!(format(2, "decimalEnclosedCircle"), "②");
        assert_eq!(format(21, "decimalEnclosedCircle"), "21");
        assert_eq!(format(5, "chicago"), "**");
        assert_eq!(format(6, "chicago"), "††");
        assert_eq!(format(12, "chineseCounting"), "十二");
        assert_eq!(format(20, "chineseCounting"), "二十");
        assert_eq!(format(7, "decimalFullWidth"), "７");
    }
}
