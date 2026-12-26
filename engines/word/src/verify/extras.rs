//! 排版新补几样的独立核对（`docs/decisions.md`「排版」）：用 roxmltree 重新读排版前后的文档，不看排版器的报告。
//!
//! - 保真：目录那几段（含新加的标题）整段不比，标题上新加的 `_Toc` 书签不算，编号公式段比文字时不看空白；
//!   别的照 `verify::structure::compare` 一样，一个字、一个结构都不许变。目录插进、删掉了段落时，
//!   分区、受保护段落、段前分页这几项按挪过的编号对。
//! - 生效：目录的位置、域代码、条目（和排版后文档里的标题一条一条对：级别、字（带标题的自动编号）、先后）、
//!   链接和页码域、打开时更新域，几个正文目录各对各的；目录里的分节符一个不少（`toc_problems`）；分级写的目录样式；编号公式每段只剩「制表符、公式、制表符、编号」，居中、靠右两个制表位按版心宽度、
//!   左对齐、缩进 0。

use std::collections::{BTreeMap, BTreeSet, HashMap};

use roxmltree::{Document, Node};

use crate::checks::squash;
use crate::dom::{child, is, wattr};
use crate::equation_numbers::{self as equations, Kind, Target};
use crate::outline;
use crate::package::Package;
use crate::para_map::ParaMap;
use crate::plan::Plan;
use crate::spec::{Spec, TocStyle};
use crate::toc::{self, Shift};
use crate::verify::{Check, Mask};
use crate::{NS_M, NS_W, Result};

const DOC: &str = "word/document.xml";

fn norm(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

// ---------- 目录在哪 ----------

/// 一个正文目录域占的段落（段落编号）；紧挨在前面、用「TOC Heading」样式的段算它的标题
#[derive(Clone, Debug)]
pub(crate) struct Region {
    /// 域开始那一段
    pub first: usize,
    pub last: usize,
    pub code: String,
    /// 标题段（编号、字）
    pub title: Option<(usize, String)>,
    /// 域开始那一段里、域前面的字（目录域从「目录」那一段末尾开始的写法）
    pub lead: String,
    /// 域结束那一段里、域后面的字（下一个标题接在域结束后面的写法）
    pub tail: String,
}

impl Region {
    pub fn start(&self) -> usize {
        self.title.as_ref().map_or(self.first, |t| t.0)
    }

    pub fn len(&self) -> usize {
        self.last + 1 - self.start()
    }

    pub fn contains(&self, n: usize) -> bool {
        (self.start()..=self.last).contains(&n)
    }

    /// 算目录自己的段（挑条目时跳过）：域前面、后面有字的那一段不算（Word 照样收它）
    pub fn owns(&self, n: usize) -> bool {
        let multi = self.first < self.last;
        let from = self.first + usize::from(multi && !self.lead.trim().is_empty());
        let to = self.last - usize::from(multi && !self.tail.trim().is_empty());
        (from..=to).contains(&n)
    }
}

fn para_text(p: Node) -> String {
    p.descendants()
        .filter(|n| is(n, "t"))
        .filter_map(|n| n.text())
        .collect()
}

/// 段落的样式名（小写）
fn style_names(pkg: &Package) -> Result<(BTreeMap<String, String>, Option<String>)> {
    let (styles, default) = outline::read_styles(pkg)?;
    Ok((
        styles
            .into_iter()
            .map(|(id, s)| (id, s.name.to_lowercase()))
            .collect(),
        default,
    ))
}

fn style_of(p: Node, names: &BTreeMap<String, String>, default: Option<&str>) -> String {
    let id = child(p, "pPr")
        .and_then(|pp| child(pp, "pStyle"))
        .and_then(|s| wattr(s, "val"))
        .or(default)
        .unwrap_or("");
    names.get(id).cloned().unwrap_or_default()
}

/// 文档里的正文目录（不含 `\c`、`\a` 的图表目录）
pub(crate) fn toc_regions(pkg: &Package) -> Result<Vec<Region>> {
    let xml = pkg.get_str(DOC)?;
    let doc = crate::verify::parse(&xml)?;
    let Some(body) = doc.descendants().find(|n| is(n, "body")) else {
        return Ok(Vec::new());
    };
    let paras: Vec<Node> = body.descendants().filter(|n| is(n, "p")).collect();
    let ord: HashMap<_, usize> = paras
        .iter()
        .enumerate()
        .map(|(i, p)| (p.id(), i + 1))
        .collect();
    let para_of = |n: Node| {
        n.ancestors()
            .find(|a| is(a, "p"))
            .and_then(|p| ord.get(&p.id()).copied())
            .unwrap_or(0)
    };
    let mut stack: Vec<(usize, String, roxmltree::NodeId)> = Vec::new();
    let mut out = Vec::new();
    for n in body.descendants() {
        if is(&n, "fldChar") {
            match wattr(n, "fldCharType") {
                Some("begin") => stack.push((para_of(n), String::new(), n.id())),
                Some("end") => {
                    if let Some((first, code, begin)) = stack.pop()
                        && toc::is_main_toc(&code)
                    {
                        out.push((first, para_of(n), code, Some((begin, n.id()))));
                    }
                }
                _ => {}
            }
        } else if is(&n, "instrText") {
            if let Some(top) = stack.last_mut() {
                top.1.push_str(n.text().unwrap_or(""));
            }
        } else if is(&n, "fldSimple")
            && let Some(code) = wattr(n, "instr")
            && toc::is_main_toc(code)
        {
            let p = para_of(n);
            out.push((p, p, code.to_string(), None));
        }
    }
    let (names, default) = style_names(pkg)?;
    Ok(out
        .into_iter()
        .map(|(first, last, code, begin)| {
            let title = (first > 1)
                .then(|| paras[first - 2])
                .filter(|p| style_of(*p, &names, default.as_deref()) == toc::TOC_HEADING)
                .map(|p| (first - 1, para_text(p)));
            let tail = begin
                .map(|(_, e)| {
                    paras[last - 1]
                        .descendants()
                        .skip_while(|d| d.id() != e)
                        .filter(|d| is(d, "t"))
                        .filter_map(|d| d.text())
                        .collect()
                })
                .unwrap_or_default();
            let lead = begin
                .map(|(b, _)| {
                    paras[first - 1]
                        .descendants()
                        .take_while(|d| d.id() != b)
                        .filter(|d| is(d, "t"))
                        .filter_map(|d| d.text())
                        .collect()
                })
                .unwrap_or_default();
            Region {
                first,
                last,
                code,
                title,
                lead,
                tail,
            }
        })
        .collect())
}

fn bookmark_names(pkg: &Package) -> Result<BTreeSet<String>> {
    let xml = pkg.get_str(DOC)?;
    let doc = crate::verify::parse(&xml)?;
    Ok(doc
        .descendants()
        .filter(|n| is(n, "bookmarkStart"))
        .filter_map(|n| wattr(n, "name").map(String::from))
        .collect())
}

// ---------- 按规范和计划，排版前后该怎么对 ----------

/// 新补几样的预期：目录挪了几段、保真核对略过哪些段、要排的编号公式
#[derive(Clone, Debug, Default)]
pub(crate) struct Expect {
    /// 每个目录挪了几段（排版前的编号，按先后；从后往前挪）
    pub shifts: Vec<Shift>,
    pub before: Mask,
    pub after: Mask,
    /// 第一个目录排版前后
    pub toc_before: Option<Region>,
    pub toc_after: Option<Region>,
    /// 第二个起的目录排版前后
    pub more_tocs: Vec<(Region, Region)>,
    /// 排版前后正文目录的个数（不一样时保真报出来）
    pub toc_counts: (usize, usize),
    pub equations: Vec<Target>,
    /// Word 自己排的编号公式：（排版前的段落编号，独立公式排版前的样子）
    pub natives: Vec<(usize, String)>,
    /// 要排的表注（排版前的段落编号）
    pub notes: Vec<usize>,
}

impl Expect {
    pub fn masked(&self) -> bool {
        !(self.before.skip.is_empty()
            && self.after.skip.is_empty()
            && self.before.squash.is_empty()
            && self.after.marks.is_empty())
    }

    /// 目录挪了段落
    pub fn shifted(&self) -> bool {
        !self.shifts.is_empty()
    }

    /// 排版后分区的分界点（计划按挪过的编号）
    pub fn plan(&self, plan: &Plan) -> Plan {
        self.shifts
            .iter()
            .rev()
            .fold(plan.clone(), |p, s| p.shifted(s.from, s.delta))
    }

    /// 排版前的段落编号 → 排版后的
    pub fn map(&self, n: usize) -> usize {
        toc::map_all(&self.shifts, n)
    }

    /// 排版后的段落编号 → 排版前的；目录自己的那几段是 None
    pub fn back(&self, n: usize) -> Option<usize> {
        let firsts = self.toc_after.iter();
        let mut delta = 0isize;
        for (a, s) in firsts
            .chain(self.more_tocs.iter().map(|(_, a)| a))
            .zip(&self.shifts)
        {
            if a.contains(n) {
                return None;
            }
            if n > a.last {
                delta += s.delta;
            } else {
                break;
            }
        }
        Some(n.saturating_add_signed(-delta))
    }

    /// 排版后的第 `n` 段是目录的标题或条目
    pub fn in_toc(&self, n: usize) -> bool {
        self.toc_after
            .iter()
            .chain(self.more_tocs.iter().map(|(_, a)| a))
            .any(|a| a.owns(n) || a.title.as_ref().is_some_and(|t| t.0 == n))
    }

    /// 排版前后的目录，一对一对（新生成的排版前是 None）
    fn tocs(&self) -> Vec<(Option<&Region>, &Region)> {
        self.toc_after
            .iter()
            .map(|a| (self.toc_before.as_ref(), a))
            .chain(self.more_tocs.iter().map(|(b, a)| (Some(b), a)))
            .collect()
    }
}

pub(crate) fn expect(
    before: &Package,
    after: &Package,
    spec: &Spec,
    plan: &Plan,
) -> Result<Expect> {
    let st = &spec.structure;
    let mut ex = Expect::default();
    if st.toc.is_some() {
        let mut rb = toc_regions(before)?;
        let mut ra = toc_regions(after)?;
        rb.sort_by_key(|r| (r.first, r.last));
        ra.sort_by_key(|r| (r.first, r.last));
        ex.toc_counts = (rb.len(), ra.len());
        if rb.is_empty() {
            if let Some(a) = ra.first() {
                ex.shifts.push(Shift {
                    from: a.start(),
                    delta: a.len() as isize,
                });
            }
        } else {
            for (b, a) in rb.iter().zip(&ra) {
                ex.shifts.push(Shift {
                    from: b.last + 1,
                    delta: a.len() as isize - b.len() as isize,
                });
            }
        }
        for b in &rb {
            ex.before.skip.extend(b.start()..=b.last);
        }
        for a in &ra {
            ex.after.skip.extend(a.start()..=a.last);
        }
        if !ra.is_empty() {
            let had = bookmark_names(before)?;
            ex.after.marks = bookmark_names(after)?
                .into_iter()
                .filter(|n| n.starts_with("_Toc") && !had.contains(n))
                .collect();
        }
        let mut rb = rb.into_iter();
        let mut ra = ra.into_iter();
        ex.toc_before = rb.next();
        ex.toc_after = ra.next();
        ex.more_tocs = rb.zip(ra).collect();
    }
    if st.equation_numbers == Some(true) {
        let (list, _) = equations::targets(before, plan, &outline::read(before)?)?;
        for t in &list {
            if t.kind == Kind::Native {
                // Word 自己排的不改：记下排版前的样子，排版后要一模一样
                let xml = before.get_str(DOC)?;
                let doc = crate::verify::parse(&xml)?;
                let p = doc
                    .descendants()
                    .filter(|n| is(n, "p"))
                    .nth(t.paragraph - 1);
                ex.natives
                    .push((t.paragraph, p.map(display_shape).unwrap_or_default()));
                continue;
            }
            for n in [t.paragraph, t.number_para] {
                ex.before.squash.insert(n);
                ex.after.squash.insert(ex.map(n));
                if t.kind == Kind::Leader {
                    ex.before.dots.insert(n);
                    ex.after.dots.insert(ex.map(n));
                }
            }
        }
        ex.equations = list;
    }
    if spec.table_note.is_some() {
        ex.notes = crate::table_note_style::targets(before, plan, &outline::read(before)?)?.notes;
    }
    Ok(ex)
}

// ---------- 保真：目录里的分节符 ----------

/// 目录那几段里的分节符：(在目录里是第几段（从 0 起）, 是不是最后一段)
fn sects_in(paras: &[Node], r: &Region) -> Vec<(usize, bool)> {
    (r.first..=r.last)
        .filter(|n| {
            paras
                .get(n - 1)
                .and_then(|p| child(*p, "pPr"))
                .and_then(|pp| child(pp, "sectPr"))
                .is_some()
        })
        .map(|n| (n - r.first, n == r.last))
        .collect()
}

/// 目录的保真：正文目录的个数不变；每个目录里的分节符一个不少，
/// 最后一段带的还在最后一段，中间的还在中间（目录那几段整段不比，这里另外看）
pub(crate) fn toc_problems(
    before: &Package,
    after: &Package,
    ex: &Expect,
) -> Result<Vec<crate::verify::Problem>> {
    let mut out = Vec::new();
    let (nb, na) = ex.toc_counts;
    if nb > 0 && nb != na {
        out.push(crate::verify::Problem {
            part: DOC.into(),
            kind: "目录个数变化".into(),
            detail: format!("排版前有 {nb} 个正文目录，排版后有 {na} 个"),
        });
    }
    let pairs = ex.tocs();
    if pairs.iter().all(|(b, _)| b.is_none()) {
        return Ok(out);
    }
    let (xb, xa) = (before.get_str(DOC)?, after.get_str(DOC)?);
    let (db, da) = (crate::verify::parse(&xb)?, crate::verify::parse(&xa)?);
    let pb: Vec<Node> = db.descendants().filter(|n| is(n, "p")).collect();
    let pa: Vec<Node> = da.descendants().filter(|n| is(n, "p")).collect();
    for (k, (b, a)) in pairs.iter().enumerate() {
        let Some(b) = b else { continue };
        let (sb, sa) = (sects_in(&pb, b), sects_in(&pa, a));
        // 分节属性本身会被后面分区那一步改（页眉页脚、页码），这里只看个数和在不在最后一段
        let same = sb.len() == sa.len() && sb.iter().zip(&sa).all(|(x, y)| x.1 == y.1);
        if !same {
            out.push(crate::verify::Problem {
                part: DOC.into(),
                kind: "目录里的分节符变化".into(),
                detail: format!(
                    "第 {} 个目录：排版前 {} 个分节符（{} 个在最后一段），排版后 {} 个（{} 个在最后一段）",
                    k + 1,
                    sb.len(),
                    sb.iter().filter(|s| s.1).count(),
                    sa.len(),
                    sa.iter().filter(|s| s.1).count()
                ),
            });
        }
    }
    Ok(out)
}

// ---------- 保真：段落编号对应 ----------

/// 排版报告里的段落编号对应（`format::Report::para_map`）对不对，只看排版前后两份文件：一段不多一段不少；
/// 对上的两段字一样（编号公式挪编号、换点线的除外）；说插进的、删掉的都在正文目录里
pub fn check_para_map(
    before: &Package,
    after: &Package,
    map: &ParaMap,
) -> Result<Vec<crate::verify::Problem>> {
    let texts = |pkg: &Package| -> Result<Vec<String>> {
        let xml = pkg.get_str(DOC)?;
        let doc = crate::verify::parse(&xml)?;
        Ok(doc
            .descendants()
            .find(|n| is(n, "body"))
            .into_iter()
            .flat_map(|b| b.descendants().filter(|n| is(n, "p")))
            .map(para_text)
            .collect())
    };
    let (b, a) = (texts(before)?, texts(after)?);
    let mut bad: Vec<String> = Vec::new();
    let mut back = vec![None; a.len() + 1];
    let mut gone = Vec::new();
    let (equations, _) = equations::targets(before, &Plan::default(), &outline::read(before)?)?;
    for (i, text) in b.iter().enumerate() {
        let old = i + 1;
        let Some(new) = map.old_to_new(old) else {
            gone.push(old);
            continue;
        };
        match a.get(new.wrapping_sub(1)) {
            None => bad.push(format!(
                "原来的第 {old} 段对到第 {new} 段，排版后没有这一段"
            )),
            Some(_) if back[new].is_some() => bad.push(format!("有两段都对到第 {new} 段")),
            Some(now) => {
                back[new] = Some(old);
                let numbered = || {
                    equations
                        .iter()
                        .any(|t| t.paragraph == old || t.number_para == old)
                };
                if now != text && !numbered() {
                    bad.push(format!("原来的第 {old} 段对到第 {new} 段，字不一样"));
                }
            }
        }
    }
    let (rb, ra) = (toc_regions(before)?, toc_regions(after)?);
    let extra: Vec<usize> = (1..=a.len()).filter(|n| back[*n].is_none()).collect();
    for n in &extra {
        if !map.inserted(*n) || !ra.iter().any(|r| r.contains(*n)) {
            bad.push(format!("排版后的第 {n} 段没有对应，也不是目录里插进的"));
        }
    }
    for n in &gone {
        if !rb.iter().any(|r| r.contains(*n)) {
            bad.push(format!("说第 {n} 段删掉了，它不在目录里"));
        }
    }
    let more = bad.len();
    Ok(bad
        .into_iter()
        .next()
        .map(|first| crate::verify::Problem {
            part: DOC.into(),
            kind: "段落编号对应不对".into(),
            detail: if more > 1 {
                format!("{first}（一共 {more} 处）")
            } else {
                first
            },
        })
        .into_iter()
        .collect())
}

// ---------- 生效 ----------

/// 目录里的一条：级别（toc N）、字、链接指的书签、页码域指的书签
#[derive(Debug)]
struct Got {
    level: Option<u8>,
    text: String,
    anchor: Option<String>,
    pageref: Option<String>,
}

fn entry_of(p: Node, names: &BTreeMap<String, String>, default: Option<&str>) -> Option<Got> {
    let link = p
        .descendants()
        .find(|n| is(n, "hyperlink") && wattr(*n, "anchor").is_some())?;
    let level = style_of(p, names, default)
        .strip_prefix("toc ")
        .and_then(|n| n.parse().ok());
    let mut text = String::new();
    for n in link.descendants() {
        if is(&n, "fldChar") && wattr(n, "fldCharType") == Some("begin") {
            break;
        }
        if is(&n, "t") {
            text.push_str(n.text().unwrap_or(""));
        } else if is(&n, "tab") && n.parent().is_some_and(|r| is(&r, "r")) {
            text.push('\t');
        }
    }
    let code: String = link
        .descendants()
        .filter(|n| is(n, "instrText"))
        .filter_map(|n| n.text())
        .collect();
    let mut words = code.split_whitespace();
    let pageref = (words.next() == Some("PAGEREF")).then(|| words.next().unwrap_or("").to_string());
    Some(Got {
        level,
        text: text.trim_end_matches('\t').to_string(),
        anchor: wattr(link, "anchor").map(String::from),
        pageref,
    })
}

fn push(out: &mut Vec<Check>, item: &str, problem: Option<String>, good: String) {
    out.push(Check {
        item: item.to_string(),
        ok: problem.is_none(),
        detail: problem.unwrap_or(good),
    });
}

/// 样式名是「标题 N」的 N
fn chinese(name: &str) -> Option<u8> {
    let bare: String = name.chars().filter(|c| !c.is_whitespace()).collect();
    match bare.strip_prefix("标题")?.as_bytes() {
        [d @ b'1'..=b'9'] => Some(d - b'0'),
        _ => None,
    }
}

/// 域代码里 `\t` 的那几对，照写的先后：(样式名, 收成第几级)
fn code_styles(code: &str) -> Vec<(String, u8)> {
    let mut quoted = code.split('"');
    while let Some(plain) = quoted.next() {
        let inside = quoted.next().unwrap_or("");
        if plain.trim_end().ends_with("\\t") {
            let mut parts = inside.split([',', ';', '，']);
            let mut out = Vec::new();
            while let (Some(name), Some(level)) = (parts.next(), parts.next()) {
                if let Ok(l) = level.trim().parse() {
                    out.push((name.trim().to_string(), l));
                }
            }
            return out;
        }
    }
    Vec::new()
}

/// 带「标题 N」的域代码换了写法，收的还是那些吗：逐级看内置标题、别的样式、大纲级别、别的开关，
/// 剩下的「标题 N」都要有一对同级的英文名。`depth` 是规范写的级数。不对的交回说明
fn neutral_problem(
    before: &str,
    after: &str,
    depth: Option<u8>,
    literal: &BTreeSet<u8>,
) -> Option<String> {
    let (old, new) = (toc::rule_of(before), toc::rule_of(after));
    let (sb, sa) = (code_styles(before), code_styles(after));
    let english = |n: &str| {
        n.to_lowercase()
            .strip_prefix("heading ")
            .and_then(|d| d.trim().parse::<u8>().ok())
    };
    let depth = depth.filter(|d| toc::depth_of(before) != Some(*d));
    for n in 1..=9u8 {
        // 写在 `\t` 里、收成别的级的（英文名写的照自己级别的也算）照写的；别的照范围
        let named = sb.iter().find(|(s, l)| {
            chinese(s).or(english(s)) == Some(n)
                && (*l != n || english(s).is_some() || literal.contains(&n))
        });
        let want = match (named, depth) {
            (Some((_, l)), _) => Some(*l),
            (None, Some(d)) => (n <= d).then_some(n),
            (None, None) => old.level(&format!("heading {n}"), None),
        };
        let got = new.level(&format!("heading {n}"), None);
        if got != want {
            let say = |l: Option<u8>| l.map_or("不收".into(), |l| format!("收成第 {l} 级"));
            return Some(format!("{n} 级标题{}的（实际{}）", say(want), say(got)));
        }
        let want = match depth {
            Some(d) => (old.outline && n <= d).then_some(n),
            None => old.level("\u{0}", Some(n)),
        };
        if new.level("\u{0}", Some(n)) != want {
            return Some(format!("大纲级别 {n} 照原来收或不收的"));
        }
        if !literal.contains(&n)
            && sa.iter().any(|(s, l)| {
                chinese(s) == Some(n) && !sa.iter().any(|(e, m)| english(e) == Some(n) && m == l)
            })
        {
            return Some(format!("「标题 {n}」另有英文名 heading {n} 的"));
        }
    }
    let own = |list: &[(String, u8)]| -> Vec<(String, u8)> {
        list.iter()
            .filter(|(s, _)| chinese(s).or(english(s)).is_none())
            .cloned()
            .collect()
    };
    if own(&sb) != own(&sa) {
        return Some("别的样式照原来的".into());
    }
    // `\o`、`\t` 以外的开关
    let rest = |code: &str| -> Vec<String> {
        let mut words = Vec::new();
        for (i, part) in code.split('"').enumerate() {
            if i % 2 == 0 {
                words.extend(part.split_whitespace().map(String::from));
            } else if !matches!(words.last().map(String::as_str), Some("\\t" | "\\o")) {
                words.push(format!("\"{part}\""));
            }
        }
        // `\o 1-3` 不加引号也行
        words.retain(|w| {
            w != "\\t" && w != "\\o" && !matches!(w.as_bytes(), [b'1'..=b'9', b'-', b'1'..=b'9'])
        });
        words
    };
    (rest(before) != rest(after)).then(|| "别的开关照原来的".into())
}

fn toc_checks(
    before: &Package,
    after: &Package,
    spec: &Spec,
    plan: &Plan,
    ex: &Expect,
    out: &mut Vec<Check>,
) -> Result<()> {
    let Some(tb) = &spec.structure.toc else {
        return Ok(());
    };
    if ex.toc_after.is_none() {
        push(
            out,
            "目录",
            Some(if plan.layout.toc_at.is_none() {
                "文档里没有目录，计划里也没有指出目录放在哪（layout.toc_at）".into()
            } else {
                "排版后找不到目录".into()
            }),
            String::new(),
        );
        return Ok(());
    }
    let o = outline::read(after)?;
    let xml = after.get_str(DOC)?;
    let doc = crate::verify::parse(&xml)?;
    let paras: Vec<Node> = doc.descendants().filter(|n| is(n, "p")).collect();
    let (names, default) = style_names(after)?;
    // 条目前面的编号照排版后文档里标题的自动编号（`numbering`）；几个目录自己的段都不进条目
    let pre = toc::prefixes(after)?;
    let regions: Vec<&Region> = ex.tocs().into_iter().map(|(_, a)| a).collect();
    let marks: HashMap<&str, usize> = doc
        .descendants()
        .filter(|n| is(n, "bookmarkStart"))
        .filter_map(|n| {
            let p = n.ancestors().find(|x| is(x, "p"))?;
            let i = paras.iter().position(|x| x.id() == p.id())?;
            Some((wattr(n, "name")?, i + 1))
        })
        .collect();

    // 文档里真有样式叫「标题 N」的，不是中文版 Word 的内置名
    let literal: BTreeSet<u8> = names.values().filter_map(|n| chinese(n)).collect();
    for (k, (b, a)) in ex.tocs().into_iter().enumerate() {
        // 第一个目录的几项照原来的名字，第二个起加上第几个
        let name = |item: &str| {
            if k == 0 {
                format!("目录：{item}")
            } else {
                format!("目录 {}：{item}", k + 1)
            }
        };
        // 引擎排不了的（`\f`、`\b`）原样留着、交回了提示，不比条目
        if b.is_some_and(|b| toc::unsupported(&b.code).is_some()) {
            continue;
        }
        // 位置和标题
        let generated = b.is_none();
        let problem = if generated {
            let next = o.paragraphs.get(a.last).map(|p| squash(&p.text));
            match (&plan.layout.toc_at, tb.title()) {
                (None, _) => Some("排版前没有目录，计划里也没有目录的位置，却多了一个目录".into()),
                (Some(at), _) if !next.is_some_and(|t| t.starts_with(&squash(&at.text))) => Some(
                    format!("目录后面不是「{}」", outline::snippet(&at.text, 12)),
                ),
                (_, Some(t)) if a.title.as_ref().map(|x| squash(&x.1)) != Some(squash(t)) => {
                    Some(format!("目录的标题不是「{t}」"))
                }
                (_, None) if a.title.is_some() => Some("规范说不加标题，目录前面却有标题".into()),
                _ => None,
            }
        } else {
            let b = b.expect("排版前的目录");
            let want = ex.map(b.start());
            if a.start() != want {
                Some(format!("目录从第 {} 段挪到了第 {} 段", want, a.start()))
            } else if b.title.as_ref().map(|t| &t.1) != a.title.as_ref().map(|t| &t.1)
                || squash(&b.lead) != squash(&a.lead)
            {
                Some("目录的标题变了".into())
            } else {
                None
            }
        };
        push(
            out,
            &name("位置"),
            problem,
            if generated {
                format!(
                    "新生成，从第 {} 段起{}",
                    a.start(),
                    a.title
                        .as_ref()
                        .map(|t| format!("，标题「{}」", t.1))
                        .unwrap_or_default()
                )
            } else {
                format!("原来的位置（第 {} 段起）", a.start())
            },
        );

        // 域代码：新生成的收 1–N 级、带链接；更新的照原来的（规范改了级数就只改 \o）
        let localized = b.is_some_and(|b| {
            code_styles(&b.code).iter().any(|(s, l)| {
                // 已经有同级英文名的不用换，域代码该一字不变
                chinese(s).is_some_and(|n| {
                    !literal.contains(&n)
                        && !code_styles(&b.code)
                            .iter()
                            .any(|(e, m)| e.to_lowercase() == format!("heading {n}") && m == l)
                })
            })
        });
        let (code_ok, want_code) = match b {
            Some(b) if localized => {
                let why = neutral_problem(&b.code, &a.code, tb.depth, &literal);
                let ok = why.is_none();
                (
                    ok,
                    why.unwrap_or_else(|| {
                        format!("「{}」，标题样式用哪种界面都认的写法", norm(&a.code))
                    }),
                )
            }
            None => {
                let d = tb.depth.unwrap_or(toc::DEFAULT_DEPTH);
                (
                    toc::depth_of(&a.code) == Some(d)
                        && a.code.split_whitespace().any(|s| s == "\\h"),
                    format!("收 1–{d} 级标题，带跳到标题的链接"),
                )
            }
            Some(b) => {
                let want = match tb.depth {
                    Some(d) if toc::depth_of(&b.code) != Some(d) => toc::with_depth(&b.code, d),
                    _ => b.code.clone(),
                };
                (norm(&a.code) == norm(&want), format!("「{}」", norm(&want)))
            }
        };
        push(
            out,
            &name("域代码"),
            (!code_ok).then(|| format!("域代码是「{}」，应是 {want_code}", norm(&a.code))),
            want_code.clone(),
        );

        // 条目：和排版后文档里的标题一条一条对（带自动编号的，编号照 Word 的写法写在前面）
        let rule = toc::rule_of(&a.code);
        let want = toc::entries_numbered(&o, &rule, &|n| regions.iter().any(|r| r.owns(n)), &pre);
        let got: Vec<Got> = (a.first..=a.last)
            .filter_map(|n| paras.get(n - 1))
            .filter_map(|p| entry_of(*p, &names, default.as_deref()))
            .collect();
        let mut problem = None;
        if got.len() != want.len() {
            problem = Some(format!("目录有 {} 条，标题有 {} 个", got.len(), want.len()));
        }
        for (i, (g, w)) in got.iter().zip(&want).enumerate() {
            if problem.is_some() {
                break;
            }
            if g.level != Some(w.level) || norm(&g.text) != norm(&w.text) {
                problem = Some(format!(
                    "第 {} 条是「{}」（{} 级），标题是「{}」（{} 级）",
                    i + 1,
                    outline::snippet(&g.text, 16),
                    g.level.map_or("?".into(), |l| l.to_string()),
                    outline::snippet(&w.text, 16),
                    w.level
                ));
            }
        }
        push(
            out,
            &name("条目和标题对得上"),
            problem,
            format!("{} 条（字、级别、先后和标题一样）", want.len()),
        );

        // 链接、页码域
        let mut problem = None;
        for (i, (g, w)) in got.iter().zip(&want).enumerate() {
            let anchor = g.anchor.as_deref().unwrap_or("");
            let p = if marks.get(anchor) != Some(&w.paragraph) {
                Some("链接没有指到标题上的书签")
            } else if g.pageref.as_deref() != Some(anchor) {
                Some("页码域没有指到同一个书签")
            } else {
                None
            };
            if let Some(p) = p {
                problem = Some(format!(
                    "第 {} 条「{}」：{p}",
                    i + 1,
                    outline::snippet(&g.text, 16)
                ));
                break;
            }
        }
        push(
            out,
            &name("链接和页码域"),
            problem,
            "每条都跳到标题，页码域等 Word 更新".into(),
        );
    }

    // 打开时更新域
    let settings = after.get_str("word/settings.xml").unwrap_or_default();
    let on = crate::verify::parse(&settings).ok().is_some_and(|d| {
        d.root_element()
            .children()
            .find(|c| is(c, "updateFields"))
            .is_some_and(|u| !matches!(wattr(u, "val"), Some("false" | "0" | "off")))
    });
    push(
        out,
        "目录：打开时更新域",
        (!on).then(|| "没有打开「打开时更新域」，目录的页码不会自己填".into()),
        "Word 打开时更新目录和页码".into(),
    );
    let _ = before;
    Ok(())
}

/// 版心宽度：管着这一段的分节
fn width_of(p: Node) -> i64 {
    let body = p.ancestors().find(|a| is(a, "body"));
    let top = p
        .ancestors()
        .find(|a| a.parent().is_some_and(|x| is(&x, "body")))
        .unwrap_or(p);
    let sect = body.and_then(|b| {
        b.children()
            .filter(|c| c.is_element())
            .skip_while(|c| c.id() != top.id())
            .find_map(|c| child(c, "pPr").and_then(|pp| child(pp, "sectPr")))
            .or_else(|| child(b, "sectPr"))
    });
    let num = |e: Option<Node>, k: &str, d: i64| {
        e.and_then(|e| wattr(e, k))
            .and_then(|v| v.parse::<i64>().ok())
            .unwrap_or(d)
    };
    let (sz, mar) = (
        sect.and_then(|s| child(s, "pgSz")),
        sect.and_then(|s| child(s, "pgMar")),
    );
    (num(sz, "w", 11906) - num(mar, "left", 1800) - num(mar, "right", 1800) - num(mar, "gutter", 0))
        .max(2000)
}

/// 编号公式段排版后看得见的东西：制表符 `\t`、公式 `￼`、字
fn visible(p: Node) -> String {
    let mut out = String::new();
    let mut code: Vec<bool> = Vec::new();
    let mut stack = vec![p];
    let mut order = Vec::new();
    while let Some(n) = stack.pop() {
        order.push(n);
        let kids: Vec<Node> = n.children().filter(|c| c.is_element()).collect();
        for k in kids.into_iter().rev() {
            stack.push(k);
        }
    }
    let mut skip_under: Option<Node> = None;
    for n in order.into_iter().skip(1) {
        if let Some(s) = skip_under {
            if n.ancestors().any(|a| a.id() == s.id()) {
                continue;
            }
            skip_under = None;
        }
        let ns = n.tag_name().namespace();
        let name = n.tag_name().name();
        if ns == Some(NS_M) && name == "oMath" {
            out.push('\u{FFFC}');
            skip_under = Some(n);
            continue;
        }
        if ns != Some(NS_W) {
            continue;
        }
        match name {
            "pPr" | "rPr" | "instrText" => skip_under = Some(n),
            "object" | "drawing" | "pict" => {
                out.push('\u{FFFC}');
                skip_under = Some(n);
            }
            "fldChar" => match wattr(n, "fldCharType") {
                Some("begin") => code.push(true),
                Some("separate") => {
                    if let Some(x) = code.last_mut() {
                        *x = false;
                    }
                }
                Some("end") => {
                    code.pop();
                }
                _ => {}
            },
            "t" if !code.last().copied().unwrap_or(false) => out.push_str(n.text().unwrap_or("")),
            "tab" if n.parent().is_some_and(|r| is(&r, "r")) => out.push('\t'),
            "noBreakHyphen" => out.push_str(equations::NB_HYPHEN),
            _ => {}
        }
    }
    out
}

/// 公式段的字：`tail` 是最后一个公式后面应有的（同一段的是「⇥编号」，编号在下一段的是「⇥」，表格里的是空的）；
/// `tab_before`：第一个公式前面是不是一个制表符
fn formula_text(p: Node, tab_before: bool, tail: &str) -> Option<String> {
    let seen = visible(p);
    let head = if tab_before { "\t\u{FFFC}" } else { "\u{FFFC}" };
    let ok = seen.starts_with(head)
        && seen
            .rfind('\u{FFFC}')
            .is_some_and(|i| seen[i + '\u{FFFC}'.len_utf8()..] == *tail);
    (!ok).then(|| {
        format!(
            "排出来是「{}」，应是「{}公式{}」",
            seen.replace('\t', "⇥").replace('\u{FFFC}', "公式"),
            if tab_before { "⇥" } else { "" },
            tail.replace('\t', "⇥")
        )
    })
}

/// 段里独立公式（`m:oMathPara`）的样子：元素（命名空间、名字、排好序的属性）和字，按先后写成一串。
/// Word 自己排的编号公式排版前后要一模一样；段里没有独立公式、或段里还有别的字时是空的
fn display_shape(p: Node) -> String {
    let paras: Vec<Node> = p
        .children()
        .filter(|c| {
            c.is_element()
                && c.tag_name().namespace() == Some(NS_M)
                && c.tag_name().name() == "oMathPara"
        })
        .collect();
    let [para] = paras.as_slice() else {
        return String::new();
    };
    if !visible(p).trim().eq("\u{FFFC}") {
        return String::new();
    }
    let mut out = String::new();
    for d in para.descendants() {
        if d.is_element() {
            let mut attrs: Vec<String> = d
                .attributes()
                .map(|a| format!("{}:{}={}", a.namespace().unwrap_or(""), a.name(), a.value()))
                .collect();
            attrs.sort();
            out.push_str(&format!(
                "<{}:{} {}>",
                d.tag_name().namespace().unwrap_or(""),
                d.tag_name().name(),
                attrs.join(" ")
            ));
        } else if let Some(t) = d.text() {
            out.push_str(t);
        }
    }
    out
}

fn zero_indent(ppr: Option<Node>) -> bool {
    let ind = ppr.and_then(|pp| child(pp, "ind"));
    let zero = |k: &str| ind.and_then(|i| wattr(i, k)).is_some_and(|v| v == "0");
    let none = |k: &str| ind.is_some_and(|i| wattr(i, k).is_none_or(|v| v == "0"));
    zero("left")
        && zero("firstLine")
        && none("hanging")
        && none("hangingChars")
        && none("firstLineChars")
        && none("leftChars")
}

/// 表格里的一格：字对、对齐对、缩进 0
fn cell_problem(p: Node, number: Option<&str>) -> Option<String> {
    let (text, want) = match number {
        Some(n) => {
            let seen = visible(p);
            (
                (seen != n)
                    .then(|| format!("编号那格是「{}」，应是「{n}」", seen.replace('\t', "⇥"))),
                "right",
            )
        }
        None => (formula_text(p, false, ""), "center"),
    };
    if text.is_some() {
        return text;
    }
    let ppr = child(p, "pPr");
    let jc = ppr
        .and_then(|pp| child(pp, "jc"))
        .and_then(|j| wattr(j, "val"));
    let ok = match want {
        "right" => matches!(jc, Some("right" | "end")),
        _ => jc == Some("center"),
    };
    if !ok {
        return Some(format!(
            "{}那格对齐是 {}，应是{}",
            if number.is_some() { "编号" } else { "公式" },
            jc.unwrap_or("（随样式）"),
            if want == "right" { "靠右" } else { "居中" }
        ));
    }
    (!zero_indent(ppr)).then(|| "缩进没有清成 0".into())
}

fn equation_problem(
    p: Node,
    tail: &str,
    styles: Option<&Document>,
    default: Option<&str>,
) -> Option<String> {
    if let Some(bad) = formula_text(p, true, tail) {
        return Some(bad);
    }
    layout_problem(p, width_of(p), styles, default)
}

/// 居中、靠右两个制表位（版心宽度）、样式的制表位清掉、左对齐、缩进 0
fn layout_problem(
    p: Node,
    width: i64,
    styles: Option<&Document>,
    default: Option<&str>,
) -> Option<String> {
    let ppr = child(p, "pPr");
    let tabs: Vec<(String, i64)> = ppr
        .and_then(|pp| child(pp, "tabs"))
        .map(|t| {
            t.children()
                .filter(|c| is(c, "tab"))
                .map(|c| {
                    (
                        wattr(c, "val").unwrap_or("").to_string(),
                        wattr(c, "pos").and_then(|v| v.parse().ok()).unwrap_or(-1),
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    let has = |val: &str, pos: i64| tabs.iter().any(|(v, p)| v == val && (p - pos).abs() <= 2);
    if !has("center", width / 2) || !has("right", width) {
        return Some(format!(
            "制表位不对：应有居中 {} 和靠右 {}（版心宽 {width}）",
            width / 2,
            width
        ));
    }
    let sid = ppr
        .and_then(|pp| child(pp, "pStyle"))
        .and_then(|s| wattr(s, "val"))
        .or(default);
    if let Some(sd) = styles {
        for pos in equations::style_tabs(sd, sid) {
            if (pos - width / 2).abs() > 2 && (pos - width).abs() > 2 && !has("clear", pos) {
                return Some(format!("样式自带的制表位 {pos} 没清掉"));
            }
        }
    }
    let jc = ppr
        .and_then(|pp| child(pp, "jc"))
        .and_then(|j| wattr(j, "val"));
    if !matches!(jc, Some("left" | "start")) {
        return Some(format!("对齐是 {}，应是左对齐", jc.unwrap_or("（随样式）")));
    }
    (!zero_indent(ppr)).then(|| "缩进没有清成 0".into())
}

fn equation_checks(after: &Package, ex: &Expect, out: &mut Vec<Check>) -> Result<()> {
    if ex.equations.is_empty() {
        return Ok(());
    }
    let xml = after.get_str(DOC)?;
    let doc = crate::verify::parse(&xml)?;
    let paras: Vec<Node> = doc.descendants().filter(|n| is(n, "p")).collect();
    let sx = after.get_str("word/styles.xml").unwrap_or_default();
    let sdoc = crate::verify::parse(&sx).ok();
    let default = sdoc.as_ref().and_then(equations::default_style);
    let mut bad = Vec::new();
    for t in &ex.equations {
        let (n, k) = (ex.map(t.paragraph), ex.map(t.number_para));
        let (Some(p), Some(np)) = (paras.get(n - 1), paras.get(k - 1)) else {
            bad.push(format!(
                "第 {} 段{}：排版后找不到这一段",
                t.paragraph, t.number
            ));
            continue;
        };
        let (sd, df) = (sdoc.as_ref(), default.as_deref());
        let p = match t.kind {
            // 两个公式中间的字、点线删没删干净，保真那一步已经比过（只放行空白和点线）；这里看排成了「⇥公式…公式⇥编号」
            Kind::Inline | Kind::Words | Kind::Leader => {
                equation_problem(*p, &format!("\t{}", t.number), sd, df)
            }
            Kind::Native => {
                let want = ex.natives.iter().find(|x| x.0 == t.paragraph).map(|x| &x.1);
                let got = display_shape(*p);
                (want != Some(&got) || got.is_empty())
                    .then(|| "Word 自己排的独立公式变了（应原样不动）".to_string())
            }
            Kind::Hidden => equation_problem(*p, "\t", sd, df)
                .or_else(|| {
                    (!equations::hidden_mark(*p)).then(|| "公式段的段落标记不再隐藏".into())
                })
                .or_else(|| {
                    let seen = visible(*np);
                    (seen != t.number).then(|| {
                        format!(
                            "编号段是「{}」，应是「{}」",
                            seen.replace('\t', "⇥"),
                            t.number
                        )
                    })
                })
                .or_else(|| {
                    // 只有 vanish 时 Word 用编号段的排法：编号段也要同样的制表位
                    layout_problem(*np, width_of(*p), sd, df).map(|x| format!("编号段：{x}"))
                }),
            Kind::Table => cell_problem(*p, None).or_else(|| cell_problem(*np, Some(&t.number))),
        };
        if let Some(p) = p {
            bad.push(format!("第 {} 段{}：{p}", t.paragraph, t.number));
        }
    }
    push(
        out,
        "编号公式：公式居中、编号靠右",
        (!bad.is_empty()).then(|| {
            format!(
                "{} 段不对：{}",
                bad.len(),
                bad.iter().take(3).cloned().collect::<Vec<_>>().join("；")
            )
        }),
        {
            let of = |k: Kind| ex.equations.iter().filter(|t| t.kind == k).count();
            let mut parts = vec![format!(
                "{} 处（居中、靠右两个制表位，编号前后的空白换成了制表符",
                ex.equations.len() - of(Kind::Native)
            )];
            if of(Kind::Words) > 0 {
                parts.push(format!("两个公式中间有字的 {} 处", of(Kind::Words)));
            }
            if of(Kind::Leader) > 0 {
                parts.push(format!(
                    "手打点线的 {} 处：点线换成了制表符",
                    of(Kind::Leader)
                ));
            }
            if of(Kind::Native) > 0 {
                parts.push(format!(
                    "Word 自己的编号写法 {} 处：原样没动",
                    of(Kind::Native)
                ));
            }
            if of(Kind::Hidden) > 0 {
                parts.push(format!("编号在下一段的 {} 处", of(Kind::Hidden)));
            }
            if of(Kind::Table) > 0 {
                parts.push(format!(
                    "表格排的 {} 处：公式那格居中、编号那格靠右",
                    of(Kind::Table)
                ));
            }
            parts.join("；") + "）"
        },
    );
    Ok(())
}

fn note_checks(after: &Package, ex: &Expect, out: &mut Vec<Check>) -> Result<()> {
    if ex.notes.is_empty() {
        return Ok(());
    }
    let xml = after.get_str(DOC)?;
    let doc = crate::verify::parse(&xml)?;
    let paras: Vec<Node> = doc.descendants().filter(|n| is(n, "p")).collect();
    let (names, default) = style_names(after)?;
    let want = crate::format::TABLE_NOTE_STYLE.1.to_lowercase();
    let bad: Vec<String> = ex
        .notes
        .iter()
        .filter(|n| {
            paras
                .get(ex.map(**n) - 1)
                .is_none_or(|p| style_of(*p, &names, default.as_deref()) != want)
        })
        .map(|n| format!("第 {n} 段"))
        .collect();
    push(
        out,
        "表注：紧跟表格的「注：」段",
        (!bad.is_empty()).then(|| format!("{} 没有用表注样式", bad.join("、"))),
        format!("{} 段用了表注样式（RL Table Note）", ex.notes.len()),
    );
    Ok(())
}

/// 正文最后的分节（body 下的 sectPr）的版心宽度
fn body_width(doc: &Document) -> i64 {
    let sect = doc
        .descendants()
        .find(|n| is(n, "body"))
        .and_then(|b| child(b, "sectPr"));
    let num = |e: Option<Node>, k: &str, d: i64| {
        e.and_then(|e| wattr(e, k))
            .and_then(|v| v.parse::<i64>().ok())
            .unwrap_or(d)
    };
    let (sz, mar) = (
        sect.and_then(|s| child(s, "pgSz")),
        sect.and_then(|s| child(s, "pgMar")),
    );
    (num(sz, "w", 11906) - num(mar, "left", 1800) - num(mar, "right", 1800) - num(mar, "gutter", 0))
        .max(2000)
}

fn separator_checks(
    before: &Package,
    after: &Package,
    spec: &Spec,
    out: &mut Vec<Check>,
) -> Result<()> {
    let Some(fs) = &spec.structure.footnote_separator else {
        return Ok(());
    };
    let had = before
        .get_str("word/footnotes.xml")
        .is_ok_and(|x| x.contains("separator"));
    if !had {
        return Ok(());
    }
    // 排版前有接续分隔符的：也要改成下边框
    let had_cont = fs.continuation()
        && before
            .get_str("word/footnotes.xml")
            .ok()
            .and_then(|x| {
                let d = crate::verify::parse(&x).ok()?;
                Some(d.descendants().any(|n| {
                    is(&n, "footnote") && wattr(n, "type") == Some("continuationSeparator")
                }))
            })
            .unwrap_or(false);
    let xml = after.get_str("word/footnotes.xml")?;
    let doc = crate::verify::parse(&xml)?;
    let dx = after.get_str(DOC)?;
    let width = body_width(&crate::verify::parse(&dx)?);
    let (length, size) = (fs.length_twips(width), fs.size_eighths());
    let lines = [
        ("脚注分隔线", "separator", "分隔符", length),
        (
            "脚注接续分隔线",
            "continuationSeparator",
            "接续分隔符",
            width,
        ),
    ];
    for (item, kind, name, length) in lines {
        if kind == "continuationSeparator" && !had_cont {
            continue;
        }
        let sep: Vec<Node> = doc
            .descendants()
            .filter(|n| is(n, "footnote") && wattr(*n, "type") == Some(kind))
            .collect();
        push(
            out,
            item,
            separator_problem(&sep, kind, name, width, length, size),
            format!(
                "长 {:.2} cm、粗 {} 磅",
                length as f64 / 1440.0 * 2.54,
                size as f64 / 8.0
            ),
        );
    }
    Ok(())
}

/// 一种分隔符（`kind`：separator / continuationSeparator）的脚注改对了没有：Word 画的线去掉，
/// 段落下边框是实线、粗细对、线长对（左缩进 0，版心宽减右缩进，±2 twips）
fn separator_problem(
    sep: &[Node],
    kind: &str,
    name: &str,
    width: i64,
    length: i64,
    size: u32,
) -> Option<String> {
    if sep.is_empty() {
        return Some(format!("脚注部件里没有{name}"));
    }
    if sep.iter().any(|f| f.descendants().any(|n| is(&n, kind))) {
        return Some("Word 自己画的分隔线还在".into());
    }
    let line = sep
        .iter()
        .flat_map(|f| f.children())
        .filter(|p| is(p, "p"))
        .find_map(|p| {
            let ppr = child(p, "pPr")?;
            let b = child(ppr, "pBdr").and_then(|b| child(b, "bottom"))?;
            let ind = child(ppr, "ind");
            Some((
                wattr(b, "val").unwrap_or("").to_string(),
                wattr(b, "sz")
                    .and_then(|v| v.parse::<u32>().ok())
                    .unwrap_or(0),
                ind.and_then(|i| wattr(i, "right"))
                    .and_then(|v| v.parse::<i64>().ok())
                    .unwrap_or(0),
                ind.and_then(|i| wattr(i, "left"))
                    .and_then(|v| v.parse::<i64>().ok())
                    .unwrap_or(0),
            ))
        });
    match line {
        None => Some(format!("{name}段落没有下边框")),
        Some((val, _, _, _)) if val != "single" => Some(format!("分隔线是 {val}，应是实线")),
        Some((_, sz, _, _)) if sz != size => Some(format!(
            "分隔线粗 {} 磅，应是 {} 磅",
            sz as f64 / 8.0,
            size as f64 / 8.0
        )),
        Some((_, _, right, left)) if left != 0 || (width - right - length).abs() > 2 => {
            Some(format!(
                "分隔线长 {:.2} cm，应是 {:.2} cm",
                (width - right - left) as f64 / 1440.0 * 2.54,
                length as f64 / 1440.0 * 2.54
            ))
        }
        _ => None,
    }
}

/// 新补几样逐项核对（结构类的；`verify::structure::check` 末尾调）
pub(crate) fn check(
    before: &Package,
    after: &Package,
    spec: &Spec,
    plan: &Plan,
    ex: &Expect,
) -> Result<Vec<Check>> {
    let mut out = Vec::new();
    toc_checks(before, after, spec, plan, ex, &mut out)?;
    equation_checks(after, ex, &mut out)?;
    note_checks(after, ex, &mut out)?;
    separator_checks(before, after, spec, &mut out)?;
    Ok(out)
}

/// 新补几样里只是样式的（分级写的目录样式）
pub(crate) fn style_checks(after: &Package, spec: &Spec) -> Result<Vec<Check>> {
    let mut list = Vec::new();
    if let Some(TocStyle::Levels(v)) = &spec.toc {
        for h in v {
            list.push((
                format!("目录 {} 级", h.level),
                format!("toc {}", h.level),
                &h.style,
            ));
        }
    }
    if let Some(ts) = &spec.table_note {
        list.push((
            "表注".to_string(),
            crate::format::TABLE_NOTE_STYLE.1.to_string(),
            ts,
        ));
    }
    if list.is_empty() {
        return Ok(Vec::new());
    }
    crate::verify::check_named(after, &list)
}
