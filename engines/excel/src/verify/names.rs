//! `excel_sheet` 的 `names` 的独立核对：改完以后的名称清单、各处公式里名称的改名，都在这里自己从请求算（自己认
//! 公式里的名称、自己按范围找是哪个名称），不调用 `sheets` 的写入代码。另外逐个部件比条件格式、数据验证、超链接、
//! 图表、表格对象、透视表数据源里的公式（calamine 读不到它们）。

use super::pkg::Zip;
use crate::error::{Error, Result};
use crate::sheets::SheetEdit;
use crate::xml::attr;
use quick_xml::events::Event;
use std::collections::{HashMap, HashSet};

/// 一个定义的名称：名字、局部的第几张表、指向（不带 `=`）、备注。
pub(super) type Named = (String, Option<usize>, String, Option<String>);

fn low(s: &str) -> String {
    s.to_lowercase()
}

fn builtin(name: &str) -> bool {
    name.len() > 6
        && name
            .get(..6)
            .is_some_and(|p| p.eq_ignore_ascii_case("_xlnm."))
}

/// 请求要的名称改动，按原来的名称序号。
#[derive(Default)]
pub(super) struct Wanted {
    pub gone: HashSet<usize>,
    pub to: HashMap<usize, String>,
    pub refers: HashMap<usize, String>,
    pub comment: HashMap<usize, Option<String>>,
    /// 新加的：名字、局部的原来第几张表、指向、备注。
    pub added: Vec<Named>,
    /// (小写名字, 局部的原来第几张表) → 序号（内置的不算）。
    index: HashMap<(String, Option<usize>), usize>,
    /// 原来的表名（小写）→ 第几张。
    sheets: HashMap<String, usize>,
}

impl Wanted {
    /// 从请求排：表名都是改之前的；找不到的算核对不过（写入器那边应该已经拒绝了）。
    pub(super) fn of(old: &[Named], sheets: &[String], req: &SheetEdit) -> Result<Wanted> {
        let mut w = Wanted::default();
        for (i, s) in sheets.iter().enumerate() {
            w.sheets.entry(low(s)).or_insert(i);
        }
        for (k, (name, local, _, _)) in old.iter().enumerate() {
            if !builtin(name) {
                w.index.entry((low(name), *local)).or_insert(k);
            }
        }
        for item in &req.names {
            let local = match item.sheet.as_deref().map(str::trim) {
                None | Some("") => None,
                Some(s) => Some(*w.sheets.get(&low(s)).ok_or(Error::VerifyFailed)?),
            };
            let name = item.name.trim();
            let found = w.index.get(&(low(name), local)).copied();
            let refers = item.refers_to.as_ref().map(|f| {
                let f = f.trim();
                f.strip_prefix('=').unwrap_or(f).trim().to_string()
            });
            let comment = item
                .comment
                .as_ref()
                .map(|c| (!c.trim().is_empty()).then(|| c.clone()));
            match found {
                Some(k) if item.delete => {
                    w.gone.insert(k);
                }
                Some(k) => {
                    if let Some(t) = &item.to {
                        w.to.insert(k, t.trim().to_string());
                    }
                    if let Some(f) = refers {
                        w.refers.insert(k, f);
                    }
                    if let Some(c) = comment {
                        w.comment.insert(k, c);
                    }
                }
                None => {
                    let f = refers.ok_or(Error::VerifyFailed)?;
                    if item.delete || item.to.is_some() {
                        return Err(Error::VerifyFailed);
                    }
                    w.added
                        .push((name.to_string(), local, f, comment.flatten()));
                }
            }
        }
        Ok(w)
    }

    /// 公式里的一个名称（`scope`：`None` 没写，`Some(Some(表))` 写了表名，`Some(None)` 是 `[0]!`），在第 `ctx`
    /// 张表上：是哪个原来的名称。
    fn which(&self, scope: Option<Option<&str>>, word: &str, ctx: Option<usize>) -> Option<usize> {
        let sheet = match scope {
            None => ctx,
            Some(Some(s)) => Some(*self.sheets.get(&low(s))?),
            Some(None) => None,
        };
        let w = low(word);
        sheet
            .and_then(|i| self.index.get(&(w.clone(), Some(i))))
            .or_else(|| self.index.get(&(w, None)))
            .copied()
    }

    /// 公式里改了名的名称换成新名字。
    pub(super) fn apply(&self, formula: &str, ctx: Option<usize>) -> String {
        if self.to.is_empty() {
            return formula.to_string();
        }
        renamed(formula, &|scope, word| {
            self.which(scope, word, ctx)
                .and_then(|k| self.to.get(&k).cloned())
        })
    }
}

fn plain(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '.' | '\\') || (!c.is_ascii() && !c.is_whitespace())
}

/// 像 `A1`、`XFD1048576` 的格子地址。
/// 只认 ASCII 的词（`addr::parse_cell` 会把 `ß` 这类大写成字母）。
fn is_cell(word: &str) -> bool {
    word.is_ascii() && crate::addr::parse_cell(word).is_some()
}

/// 一个词换成什么：(范围, 词) → 新名字。范围同 [`Wanted::which`]。
type Fate<'a> = dyn Fn(Option<Option<&str>>, &str) -> Option<String> + 'a;

/// 照 `fate(范围, 词)` 换公式里像名称的词（交 `Some` 就换）。字符串、错误值、函数名、表名、表格对象名和方括号里的、
/// `$` 连着的、格子地址、整行整列、外部工作簿的不算。
fn renamed(formula: &str, fate: &Fate<'_>) -> String {
    let chars: Vec<char> = formula.chars().collect();
    let mut out = String::with_capacity(formula.len());
    let mut i = 0;
    // 前面刚写了 `表!`：Some(Some(表))；`[0]!`：Some(None)；外部或跨几张表的：skip。
    let mut scope: Option<Option<String>> = None;
    let mut skip = false;
    let mut bracket = false;
    let mut dollar = false;
    let reset = |scope: &mut Option<Option<String>>, skip: &mut bool, bracket: &mut bool| {
        *scope = None;
        *skip = false;
        *bracket = false;
    };
    while i < chars.len() {
        let c = chars[i];
        if c == '"' {
            let s = i;
            i += 1;
            while i < chars.len() {
                if chars[i] == '"' {
                    if chars.get(i + 1) == Some(&'"') {
                        i += 2;
                        continue;
                    }
                    i += 1;
                    break;
                }
                i += 1;
            }
            out.extend(&chars[s..i]);
            reset(&mut scope, &mut skip, &mut bracket);
            dollar = false;
        } else if c == '#' {
            let s = i;
            i += 1;
            while chars
                .get(i)
                .is_some_and(|d| d.is_ascii_alphanumeric() || *d == '/')
            {
                i += 1;
            }
            if matches!(chars.get(i), Some('!' | '?')) {
                i += 1;
            }
            out.extend(&chars[s..i]);
            reset(&mut scope, &mut skip, &mut bracket);
            dollar = false;
        } else if c == '\'' {
            let s = i;
            let mut name = String::new();
            let mut j = i + 1;
            while j < chars.len() {
                if chars[j] == '\'' {
                    if chars.get(j + 1) == Some(&'\'') {
                        name.push('\'');
                        j += 2;
                        continue;
                    }
                    break;
                }
                name.push(chars[j]);
                j += 1;
            }
            if chars.get(j + 1) == Some(&'!') {
                out.extend(&chars[s..j + 2]);
                skip = bracket || name.contains('[') || name.contains(':');
                scope = Some(Some(name));
                bracket = false;
                i = j + 2;
            } else {
                let end = (j + 1).min(chars.len());
                out.extend(&chars[s..end]);
                i = end;
                reset(&mut scope, &mut skip, &mut bracket);
            }
            dollar = false;
        } else if c == '[' {
            let s = i;
            let mut depth = 0;
            while i < chars.len() {
                depth += (chars[i] == '[') as i32 - (chars[i] == ']') as i32;
                i += 1;
                if depth == 0 {
                    break;
                }
            }
            out.extend(&chars[s..i]);
            let inside: String = chars[s..i].iter().collect();
            if inside == "[0]" && chars.get(i) == Some(&'!') {
                out.push('!');
                i += 1;
                scope = Some(None);
                skip = false;
                bracket = false;
            } else {
                scope = None;
                skip = false;
                bracket = true;
            }
            dollar = false;
        } else if c == '$' {
            out.push('$');
            i += 1;
            dollar = true;
        } else if plain(c) {
            let s = i;
            while chars.get(i).is_some_and(|d| plain(*d)) {
                i += 1;
            }
            let word: String = chars[s..i].iter().collect();
            let next = chars.get(i).copied();
            if next == Some('!') {
                out.push_str(&word);
                out.push('!');
                i += 1;
                skip = bracket;
                scope = Some(Some(word));
                bracket = false;
                dollar = false;
                continue;
            }
            if next == Some(':') && scope.is_none() && !bracket {
                let mut k = i + 1;
                while chars.get(k).is_some_and(|d| plain(*d)) {
                    k += 1;
                }
                if k > i + 1 && chars.get(k) == Some(&'!') {
                    out.extend(&chars[s..=k]);
                    i = k + 1;
                    scope = Some(Some(String::new()));
                    skip = true;
                    dollar = false;
                    continue;
                }
            }
            // 挨着 `:` 的短字母词可能是整列（`A:C`），也可能是名称（`fee:B5`）：不靠长短猜，交给 `fate` 按名称表认，
            // 名称表里没有的原样留着。整行（`1:3`）是数字开头，本来就不算。
            let maybe = !skip
                && !bracket
                && !dollar
                && !matches!(next, Some('(' | '[' | '$'))
                && !word.starts_with(|d: char| d.is_ascii_digit())
                && !is_cell(&word);
            let new = if maybe {
                fate(scope.as_ref().map(|s| s.as_deref()), &word)
            } else {
                None
            };
            out.push_str(new.as_deref().unwrap_or(&word));
            reset(&mut scope, &mut skip, &mut bracket);
            dollar = false;
        } else {
            out.push(c);
            i += 1;
            reset(&mut scope, &mut skip, &mut bracket);
            dollar = false;
        }
    }
    out
}

/// 部件里写公式的地方是哪一类。
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Part {
    Sheet,
    Chart,
    Table,
    Pivot,
}

/// 每张表上的部件：(路径, 哪一类, 在第几张表上)。图表、表格对象跟着第一张走到它的表。
pub(super) fn parts(zip: &Zip<'_>) -> Result<Vec<(String, Part, Option<usize>)>> {
    let mut out: Vec<(String, Part, Option<usize>)> = vec![];
    let mut seen: HashSet<String> = HashSet::new();
    for (i, (_, rel)) in zip.sheets()?.into_iter().enumerate() {
        let Some(rel) = rel else { continue };
        if rel.kind == "worksheet" && seen.insert(rel.target.to_lowercase()) {
            out.push((rel.target.clone(), Part::Sheet, Some(i)));
        }
        let mut todo = vec![(rel.target.clone(), 0)];
        while let Some((part, depth)) = todo.pop() {
            if depth > 4 {
                continue;
            }
            for r in zip.rels(&part)? {
                let kind = match r.kind.as_str() {
                    "chart" | "chartEx" => Some((Part::Chart, Some(i))),
                    "table" => Some((Part::Table, Some(i))),
                    "pivotCacheDefinition" => Some((Part::Pivot, None)),
                    _ => None,
                };
                if seen.insert(r.target.to_lowercase()) {
                    if let Some((k, at)) = kind {
                        out.push((r.target.clone(), k, at));
                    }
                    todo.push((r.target.clone(), depth + 1));
                }
            }
        }
    }
    Ok(out)
}

/// 部件里的公式，照文件里的先后。
pub(super) fn formulas(xml: &str, kind: Part) -> Result<Vec<String>> {
    let mut out = vec![];
    let mut r = quick_xml::reader::NsReader::from_str(xml);
    let mut chart_uri = None;
    r.config_mut().check_end_names = false;
    loop {
        let event = r.read_event().map_err(|_| Error::VerifyFailed)?;
        let (e, empty) = match &event {
            Event::Start(e) => (e.clone(), false),
            Event::Empty(e) => (e.clone(), true),
            Event::Eof => break,
            _ => continue,
        };
        let local = e.local_name();
        let local: &str = local.as_ref();
        let local = local.to_string();
        let ns = r.resolver().resolve_element(e.name()).0;
        if kind == Part::Chart
            && local == "chartSpace"
            && chart_uri.is_none()
            && let quick_xml::name::ResolveResult::Bound(uri) = &ns
        {
            chart_uri = Some(uri.0.to_string());
        }
        let texty = match kind {
            Part::Sheet => matches!(local.as_str(), "f" | "formula" | "formula1" | "formula2"),
            Part::Chart => local == "f" && chart_uri.as_deref().is_none_or(|uri|
                matches!(&ns, quick_xml::name::ResolveResult::Bound(bound)
                    if bound.0 == uri || bound.0 == "http://schemas.microsoft.com/office/drawing/2012/chart")
            ),
            Part::Table => matches!(
                local.as_str(),
                "calculatedColumnFormula" | "totalsRowFormula"
            ),
            Part::Pivot => false,
        };
        if texty {
            if empty {
                out.push(String::new());
                continue;
            }
            let span = r
                .read_to_end(e.to_end().name())
                .map_err(|_| Error::VerifyFailed)?;
            let raw = &xml[span.start as usize..span.end as usize];
            if raw.contains('<') {
                let node = super::charts::dom(&format!("<formula>{raw}</formula>"))
                    .ok_or(Error::VerifyFailed)?;
                if node.kids.is_empty() {
                    out.push(node.text);
                } else {
                    // x14:formula1/xm:f 交给里面的 f。
                    out.extend(formulas(raw, kind)?);
                }
                continue;
            }
            out.push(
                quick_xml::escape::unescape(raw)
                    .map_err(|_| Error::VerifyFailed)?
                    .into_owned(),
            );
            continue;
        }
        match (kind, local.as_str()) {
            (Part::Sheet, "cfvo") if attr(&e, "type").as_deref() == Some("formula") => {
                out.extend(attr(&e, "val"));
            }
            (Part::Sheet, "hyperlink") => out.extend(attr(&e, "location")),
            (Part::Pivot, "worksheetSource") => out.extend(attr(&e, "name")),
            _ => {}
        }
    }
    Ok(out)
}

/// 两份都有的部件里的公式：原来的换过名称（`names`）、换过表名（`canon`）以后和新的一样。
pub(super) fn compare_parts(
    before: &[u8],
    after: &[u8],
    max: u64,
    names: &Wanted,
    canon: &dyn Fn(&str) -> String,
    cancel: Option<&crate::Cancel>,
) -> Result<()> {
    let old = Zip::open(before, max)?;
    let new = Zip::open(after, max)?;
    for (path, kind, at) in parts(&old)? {
        if let Some(c) = cancel {
            c.check()?;
        }
        let (Some(a), Some(b)) = (old.text(&path)?, new.text(&path)?) else {
            continue;
        };
        let ctx = if kind == Part::Pivot { None } else { at };
        let want: Vec<String> = formulas(&a, kind)?
            .iter()
            .map(|f| canon(&names.apply(f, ctx)))
            .collect();
        let got: Vec<String> = formulas(&b, kind)?.iter().map(|f| canon(f)).collect();
        if want != got {
            return Err(Error::VerifyFailed);
        }
        // 图表除了引用一字不变（`docs/design.md` §9）。
        if kind == Part::Chart {
            use super::charts::{dom, same_but_refs};
            match (dom(&a), dom(&b)) {
                (Some(x), Some(y)) if same_but_refs(&x, &y) => {}
                _ => return Err(Error::VerifyFailed),
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renames_only_name_words() {
        let fate = |scope: Option<Option<&str>>, w: &str| match (scope, w) {
            (None | Some(Some("名单")) | Some(None), "分数") => Some("成绩".to_string()),
            _ => None,
        };
        assert_eq!(
            renamed(
                r#"AVERAGE(分数)+名单!分数+[0]!分数+"分数"+[1]x!分数+SUM(A1:B2,$C$3,A:C)+汇总!分数"#,
                &fate
            ),
            r#"AVERAGE(成绩)+名单!成绩+[0]!成绩+"分数"+[1]x!分数+SUM(A1:B2,$C$3,A:C)+汇总!分数"#
        );
        assert_eq!(renamed("表1[分数]+分数(1)", &fate), "表1[分数]+分数(1)");
        assert!(is_cell("xfd1048576"));
        assert!(!is_cell("XYZ1"));
    }
}
