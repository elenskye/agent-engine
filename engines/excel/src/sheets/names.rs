//! 定义的名称（`excel_sheet` 的 `names`）：查名字合不合 Excel 的规矩、一批里的冲突，排出每个名称改成什么样。
//! 名称在公式里的改名、被谁用到由 `write` 扫各部件时一起做（`refs::name_refs`）。只看名称清单和表名，不读部件。

use super::NameEdit;
use super::layout::Layout;
use super::refs;
use crate::edit::{Item, Kind, Report};
use std::collections::{HashMap, HashSet};

/// 内置名称（文件里写 `_xlnm.` 开头）的短名，小写。
const BUILTIN: &[&str] = &[
    "print_area",
    "print_titles",
    "_filterdatabase",
    "criteria",
    "extract",
    "consolidate_area",
    "database",
    "sheet_title",
    "auto_open",
    "auto_close",
    "auto_activate",
    "auto_deactivate",
    "recorder",
    "data_form",
];

/// 公式最长 8192 字（Excel 的上限）。
const MAX_FORMULA: usize = 8192;

pub(super) fn key(name: &str) -> String {
    name.to_lowercase()
}

/// 工作簿里原有的一个名称。
pub(super) struct Existing {
    pub name: String,
    /// `localSheetId`：原来的第几张表。
    pub local: Option<usize>,
}

impl Existing {
    fn builtin(&self) -> bool {
        self.name.len() > 6
            && self
                .name
                .get(..6)
                .is_some_and(|p| p.eq_ignore_ascii_case("_xlnm."))
    }
}

/// 新加的名称。
pub(super) struct Added {
    pub name: String,
    pub local: Option<usize>,
    /// 指向（文件里的写法，表名、名称还是改之前的；不带 `=`）。
    pub text: String,
    pub comment: Option<String>,
    /// 请求 `names` 里第几项。
    pub op: usize,
}

/// 这一批名称的改动：原有的按序号，新加的另列。
#[derive(Default)]
pub(super) struct NamePlan {
    pub deleted: HashSet<usize>,
    /// 原有的序号 → 新名字。
    pub renamed: HashMap<usize, String>,
    /// 原有的序号 → 新指向（同 `Added::text`）。
    pub refers: HashMap<usize, String>,
    /// 原有的序号 → 新备注（`None` 去掉）。
    pub comments: HashMap<usize, Option<String>>,
    pub added: Vec<Added>,
    /// 原有的序号 → 请求 `names` 里第几项。
    pub ops: HashMap<usize, usize>,
    /// 每一项的预览（`op` 是 `names`）。
    pub report: Report,
}

impl NamePlan {
    /// 有没有要在公式里跟着改、要查谁用到的（改名、删除）。
    pub(super) fn touches_formulas(&self) -> bool {
        !self.deleted.is_empty() || !self.renamed.is_empty()
    }
}

/// 像 R1C1 写法的格子（`R`、`C`、`R1`、`C12`、`RC`、`R1C1`）。
fn r1c1_like(name: &str) -> bool {
    let up = name.to_ascii_uppercase();
    let digits = |s: &str| s.bytes().all(|b| b.is_ascii_digit());
    if let Some(rest) = up.strip_prefix('R') {
        return match rest.split_once('C') {
            Some((r, c)) => digits(r) && digits(c),
            None => digits(rest),
        };
    }
    up.strip_prefix('C').is_some_and(digits)
}

/// 照 Excel 的规矩查名称，不行交一句原因。
pub(crate) fn bad_name(name: &str) -> Option<String> {
    let Some(first) = name.chars().next() else {
        return Some("名称不能是空的".into());
    };
    if name.chars().count() > 255 {
        return Some(format!("「{name}」超过 255 个字"));
    }
    if name.chars().any(char::is_whitespace) {
        return Some(format!("「{name}」里有空格，名称不能有空格（可以用 _）"));
    }
    if !(first.is_alphabetic() || first == '_' || first == '\\') {
        return Some(format!("「{name}」要以字母、汉字或 _ 开头"));
    }
    if let Some(c) = name
        .chars()
        .find(|c| !(c.is_alphanumeric() || matches!(c, '_' | '.' | '\\')))
    {
        return Some(format!(
            "「{name}」里有 Excel 不许的字符 {c}（只能用字母、汉字、数字、_ 和 .）"
        ));
    }
    if refs_cell_like(name) || r1c1_like(name) {
        return Some(format!("「{name}」像格子地址，Excel 不许这样起名"));
    }
    if name.eq_ignore_ascii_case("true") || name.eq_ignore_ascii_case("false") {
        return Some(format!("「{name}」是逻辑值，不能当名称"));
    }
    None
}

fn refs_cell_like(name: &str) -> bool {
    let letters = name.chars().take_while(char::is_ascii_alphabetic).count();
    let digits = &name[letters..];
    if !(1..=3).contains(&letters)
        || digits.is_empty()
        || !digits.bytes().all(|b| b.is_ascii_digit())
    {
        return false;
    }
    let col = name[..letters]
        .to_ascii_uppercase()
        .bytes()
        .fold(0u32, |n, b| n * 26 + u32::from(b - b'A' + 1));
    let row: u64 = digits.parse().unwrap_or(0);
    col <= 16384 && (1..=1_048_576).contains(&row)
}

/// 是不是内置名称（`Print_Area`、`_xlnm.Print_Area` 都算）；是的交短名。
fn builtin_short(name: &str) -> Option<&str> {
    let short = if name.len() > 6
        && name
            .get(..6)
            .is_some_and(|p| p.eq_ignore_ascii_case("_xlnm."))
    {
        &name[6..]
    } else {
        name
    };
    let lower = short.to_ascii_lowercase();
    (BUILTIN.contains(&lower.as_str()) || short.len() != name.len()).then_some(short)
}

fn scope_text(local: Option<usize>, sheets: &[String]) -> String {
    match local {
        Some(i) => format!("（只在「{}」）", sheets[i]),
        None => String::new(),
    }
}

/// 排出这批名称的改动；预览和拒绝的原因记进 `out.report`。`sheets` 是原来的表名（照先后），`layout` 用来查表名
/// 改名、新指向里的表在不在。
pub(super) fn plan(
    existing: &[Existing],
    sheets: &[String],
    req: &[NameEdit],
    layout: &Layout,
) -> NamePlan {
    let mut out = NamePlan::default();
    let mut rejected = Report::default();
    let find_sheet = |name: &str| crate::book::pick_sheet(sheets.iter().map(String::as_str), name);
    let find = |name: &str, local: Option<usize>| {
        existing
            .iter()
            .position(|e| e.local == local && !e.builtin() && key(&e.name) == key(name))
    };
    let mut seen: HashSet<(String, Option<usize>)> = HashSet::new();
    for (j, item) in req.iter().enumerate() {
        let name = item.name.trim();
        let given = item.sheet.as_deref().map_or("", str::trim);
        let it = |local: Option<usize>| {
            Item::new(
                "names",
                j,
                Kind::Name,
                local.map_or(given, |i| sheets[i].as_str()),
                name,
            )
        };
        let local = match item.sheet.as_deref().map(str::trim) {
            None | Some("") => None,
            Some(s) => match find_sheet(s) {
                Some(i) => Some(i),
                None => {
                    rejected.reject(
                        it(None),
                        format!("名称「{name}」：没有叫「{s}」的表（names 里的表名写改之前的）"),
                    );
                    continue;
                }
            },
        };
        let label = format!("名称「{name}」{}", scope_text(local, sheets));
        if let Some(short) = builtin_short(name) {
            rejected.reject(it(local), format!(
                "「{short}」是 Excel 的内置名称，names 不能新加、改、改名或删除它（打印区域、打印标题请用户在 Excel 的「页面布局」里设，筛选用 excel_format 的 filter）"
            ));
            continue;
        }
        if !seen.insert((key(name), local)) {
            rejected.reject(
                it(local),
                format!("{label}在 names 里写了两次，一个名称一批里只能写一次"),
            );
            continue;
        }
        let found = find(name, local);
        // 找不到时看看是不是写错了范围
        let elsewhere = || -> String {
            let other: Vec<String> = existing
                .iter()
                .filter(|e| !e.builtin() && key(&e.name) == key(name) && e.local != local)
                .map(|e| match e.local {
                    Some(i) => format!("只在「{}」的（写 sheet「{}」）", sheets[i], sheets[i]),
                    None => "整份的（不写 sheet）".to_string(),
                })
                .collect();
            if other.is_empty() {
                String::new()
            } else {
                format!("；有{}", other.join("、"))
            }
        };
        if item.delete {
            if item.refers_to.is_some() || item.to.is_some() || item.comment.is_some() {
                rejected.reject(
                    it(local),
                    format!("{label}：delete 不能和 refers_to、to、comment 写在一起"),
                );
                continue;
            }
            match found {
                Some(k) => {
                    out.deleted.insert(k);
                    out.ops.insert(k, j);
                    out.report.done(
                        it(local).before(existing[k].name.clone()),
                        format!("删除{label}"),
                    );
                }
                None => rejected.reject(it(local), format!("没有{label}，删不了{}", elsewhere())),
            }
            continue;
        }
        if item.refers_to.is_none() && item.to.is_none() && item.comment.is_none() {
            rejected.reject(it(local), format!(
                "{label}：没写要做什么（新加或改指向写 refers_to，改名写 to，删除写 delete=true）"
            ));
            continue;
        }
        if found.is_none() && (item.to.is_some() || item.refers_to.is_none()) {
            let what = if item.to.is_some() {
                "改不了名（新加名称写 refers_to，不写 to）"
            } else {
                "新加名称要写 refers_to"
            };
            rejected.reject(it(local), format!("没有{label}，{what}{}", elsewhere()));
            continue;
        }
        if found.is_none()
            && let Some(why) = bad_name(name)
        {
            rejected.reject(it(local), format!("新名称不能这样起：{why}"));
            continue;
        }
        let text = match &item.refers_to {
            Some(f) => match refers_text(f, layout, sheets) {
                Ok(t) => Some(t),
                Err(why) => {
                    rejected.reject(it(local), format!("{label}的指向{why}"));
                    continue;
                }
            },
            None => None,
        };
        let comment = match &item.comment {
            Some(c) if c.chars().count() > 255 => {
                rejected.reject(it(local), format!("{label}的备注超过 255 个字"));
                continue;
            }
            Some(c) if crate::xml::text_ok(c).is_err() => {
                rejected.reject(
                    it(local),
                    format!("{label}的备注含 XML 存不了的字符（控制字符这类）"),
                );
                continue;
            }
            Some(c) => Some((!c.trim().is_empty()).then(|| c.clone())),
            None => None,
        };
        let Some(k) = found else {
            let text = text.unwrap_or_default();
            out.report.done(
                it(local).after(format!("={text}")),
                format!("新加{label}= {text}"),
            );
            out.added.push(Added {
                name: name.to_string(),
                local,
                text,
                comment: comment.flatten(),
                op: j,
            });
            continue;
        };
        out.ops.insert(k, j);
        let shown = format!(
            "名称「{}」{}",
            existing[k].name,
            scope_text(existing[k].local, sheets)
        );
        if let Some(to) = &item.to {
            let to = to.trim();
            if let Some(short) = builtin_short(to) {
                rejected.reject(
                    it(local),
                    format!("{shown}不能改名为「{short}」：那是 Excel 的内置名称"),
                );
                continue;
            }
            if let Some(why) = bad_name(to) {
                rejected.reject(it(local), format!("{shown}不能改名：{why}"));
                continue;
            }
            if to == existing[k].name {
                rejected.reject(it(local), format!("{shown}改名前后一样"));
                continue;
            }
            out.renamed.insert(k, to.to_string());
            out.report.done(
                it(local)
                    .before(existing[k].name.clone())
                    .after(to.to_string()),
                format!("{shown}改名为「{to}」"),
            );
        }
        if let Some(t) = text {
            out.report.done(
                it(local).after(format!("={t}")),
                format!("{shown}改指向 {t}"),
            );
            out.refers.insert(k, t);
        }
        if let Some(c) = comment {
            let line = match &c {
                Some(c) => format!("{shown}的备注改成「{c}」"),
                None => format!("{shown}去掉备注"),
            };
            out.report
                .done(it(local).after(c.clone().unwrap_or_default()), line);
            out.comments.insert(k, c);
        }
    }
    // 改完以后同一范围里不重名
    let mut taken: HashMap<(String, Option<usize>), String> = HashMap::new();
    for (k, e) in existing.iter().enumerate() {
        if out.deleted.contains(&k) || out.renamed.contains_key(&k) {
            continue;
        }
        taken.insert((key(&e.name), e.local), e.name.clone());
    }
    out.report.append(rejected);
    let mut claim = |name: &str, local: Option<usize>, j: usize, report: &mut Report| {
        if let Some(had) = taken.insert((key(name), local), name.to_string()) {
            let place = match local {
                Some(i) => format!("表「{}」里已经有局部名称「{had}」", sheets[i]),
                None => format!("整份已经有名称「{had}」"),
            };
            report.refuse(
                "names",
                j,
                None,
                format!("名称「{name}」和别的重名：{place}（名称不分大小写）"),
            );
        }
    };
    let mut renamed: Vec<(&usize, &String)> = out.renamed.iter().collect();
    renamed.sort();
    for (k, to) in renamed {
        claim(to, existing[*k].local, out.ops[k], &mut out.report);
    }
    for a in &out.added {
        claim(&a.name, a.local, a.op, &mut out.report);
    }
    out
}

/// 新指向：去掉开头的 `=`，照 excel_edit 的公式规则查、改成文件里的写法；里面的表名要是改之前就有的。
fn refers_text(raw: &str, layout: &Layout, sheets: &[String]) -> Result<String, String> {
    let f = raw.trim();
    let f = f.strip_prefix('=').unwrap_or(f).trim();
    if f.is_empty() {
        return Err("是空的（写成 =预算!$B$2:$B$9 或 =0.13）".into());
    }
    if f.chars().count() > MAX_FORMULA {
        return Err(format!("超过 {MAX_FORMULA} 个字"));
    }
    let text = crate::edit::ooxml::formula_for_file(f)?;
    for p in refs::scan(&text).prefixes {
        for n in &p.names {
            match crate::book::pick_sheet(sheets.iter().map(String::as_str), n) {
                Some(i) if layout.deleted.contains(&i) => {
                    return Err(format!("用到要删的表「{n}」"));
                }
                Some(_) => {}
                None => return Err(format!("里没有叫「{n}」的表（写改之前的表名）")),
            }
        }
    }
    Ok(text)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_follow_excel_rules() {
        for (name, ok) in [
            ("分数", true),
            ("_tax", true),
            ("Rate.2026", true),
            ("XYZ1", true),
            ("A1", false),
            ("TAX2023", false),
            ("R1C1", false),
            ("r", false),
            ("C12", false),
            ("RC", false),
            ("Rate", true),
            ("1st", false),
            ("税 率", false),
            ("a-b", false),
            ("TRUE", false),
            ("", false),
        ] {
            assert_eq!(bad_name(name).is_none(), ok, "{name}");
        }
        assert!(bad_name(&"名".repeat(256)).is_some());
        assert_eq!(builtin_short("Print_Area"), Some("Print_Area"));
        assert_eq!(builtin_short("_xlnm.Foo"), Some("Foo"));
        assert_eq!(builtin_short("分数"), None);
    }
}
