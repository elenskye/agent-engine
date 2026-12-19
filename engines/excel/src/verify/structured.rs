//! 核对用的结构化引用：自己另认一遍（不调 `crate::structured`），从旧公式算出改表格名、改列名、换成普通引用
//! 以后该是什么，交给核对和新文件比（比之前统一写法）。只认核对要的那几种写法，认不出的整段照旧。

use super::same;
use crate::addr::{Area, col_name};

/// 一处 `名字[…]` 或不带名字的 `[…]`：字符下标的区间、表名、方括号里的原文。
#[derive(Debug, Clone)]
struct Found {
    from: usize,
    to: usize,
    table: Option<String>,
    inner: String,
}

/// 方括号里的东西拆开：特殊项（小写、去空白）和列名（去掉转义）。
#[derive(Debug, Default)]
struct Spec {
    items: Vec<String>,
    cols: Vec<String>,
    this_row: bool,
}

fn name_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_' || c == '.' || c == '\\' || c == '?'
}

/// 从 `chars[at]`（`[`）起找配对的 `]`。
fn matching(chars: &[char], at: usize) -> Option<usize> {
    let mut depth = 0;
    let mut k = at;
    while k < chars.len() {
        match chars[k] {
            '\'' => k += 1,
            '[' => depth += 1,
            ']' => {
                depth -= 1;
                if depth == 0 {
                    return Some(k);
                }
            }
            _ => {}
        }
        k += 1;
    }
    None
}

/// 公式里的结构化引用和单独的词（只写表名的引用候选），字符串、带引号的表名、外部工作簿跳过。
fn find(formula: &str) -> (Vec<Found>, Vec<(usize, usize)>) {
    let chars: Vec<char> = formula.chars().collect();
    let mut refs = vec![];
    let mut words = vec![];
    let mut k = 0;
    while k < chars.len() {
        let c = chars[k];
        if c == '"' || c == '\'' {
            k += 1;
            while k < chars.len() {
                if chars[k] == c {
                    if chars.get(k + 1) == Some(&c) {
                        k += 2;
                        continue;
                    }
                    break;
                }
                k += 1;
            }
            k += 1;
            continue;
        }
        if c == '[' {
            let Some(end) = matching(&chars, k) else {
                break;
            };
            let inner: String = chars[k + 1..end].iter().collect();
            if !inner.is_empty() && inner.chars().all(|x| x.is_ascii_digit()) {
                // 外部工作簿：连后面的名字一起跳过
                k = end + 1;
                while k < chars.len() && (name_char(chars[k]) || chars[k] == '!' || chars[k] == '$')
                {
                    k += 1;
                }
                if chars.get(k) == Some(&'[') {
                    k = matching(&chars, k).map_or(chars.len(), |e| e + 1);
                }
                continue;
            }
            refs.push(Found {
                from: k,
                to: end + 1,
                table: None,
                inner,
            });
            k = end + 1;
            continue;
        }
        if name_char(c) && (k == 0 || !name_char(chars[k - 1])) {
            let mut e = k;
            while e < chars.len() && name_char(chars[e]) {
                e += 1;
            }
            let prev = k.checked_sub(1).map(|p| chars[p]);
            if chars.get(e) == Some(&'[')
                && prev != Some('!')
                && let Some(end) = matching(&chars, e)
            {
                refs.push(Found {
                    from: k,
                    to: end + 1,
                    table: Some(chars[k..e].iter().collect()),
                    inner: chars[e + 1..end].iter().collect(),
                });
                k = end + 1;
                continue;
            }
            let next = chars.get(e).copied();
            // `表1:表3!A1` 的第一个表名不是表格名
            let sheet_range = next == Some(':') && {
                let mut j = e + 1;
                while j < chars.len() && name_char(chars[j]) {
                    j += 1;
                }
                j > e + 1 && chars.get(j) == Some(&'!')
            };
            if !matches!(next, Some('(' | '!' | '['))
                && !matches!(prev, Some('!' | '\'' | ']'))
                && !sheet_range
            {
                words.push((k, e));
            }
            k = e;
            continue;
        }
        k += 1;
    }
    (refs, words)
}

fn plain_name(raw: &str) -> String {
    let mut out = String::new();
    let mut esc = false;
    for c in raw.chars() {
        if esc {
            out.push(c);
            esc = false;
        } else if c == '\'' {
            esc = true;
        } else {
            out.push(c);
        }
    }
    out
}

/// 方括号里拆成几段：最外层的 `[…]` 一段一段，或整段一个名字。
fn spec(inner: &str) -> Spec {
    let mut s = Spec::default();
    let mut body = inner;
    if let Some(rest) = body.strip_prefix('@') {
        s.this_row = true;
        body = rest;
    }
    let trimmed = body.trim();
    if trimmed.is_empty() {
        return s;
    }
    if !trimmed.starts_with('[') {
        if trimmed.starts_with('#') {
            s.items.push(norm_item(trimmed));
        } else {
            s.cols.push(plain_name(body));
        }
        return s;
    }
    let chars: Vec<char> = trimmed.chars().collect();
    let mut k = 0;
    while k < chars.len() {
        if chars[k] == '[' {
            let Some(end) = matching(&chars, k) else {
                break;
            };
            let piece: String = chars[k + 1..end].iter().collect();
            if piece.trim_start().starts_with('#') {
                s.items.push(norm_item(&piece));
            } else {
                s.cols.push(plain_name(&piece));
            }
            k = end + 1;
        } else {
            k += 1;
        }
    }
    if s.items.iter().any(|i| i == "#thisrow") {
        s.this_row = true;
    }
    s
}

fn norm_item(s: &str) -> String {
    s.chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
        .to_lowercase()
}

fn splice(formula: &str, edits: &mut [(usize, usize, String)]) -> String {
    let chars: Vec<char> = formula.chars().collect();
    edits.sort_by_key(|e| e.0);
    let mut out = String::new();
    let mut at = 0;
    for (a, b, t) in edits.iter() {
        out.extend(&chars[at..*a]);
        out.push_str(t);
        at = *b;
    }
    out.extend(&chars[at..]);
    out
}

/// 公式点名用着表格 `table` 吗：带表名的结构化引用，或只写表名。
pub(super) fn mentions(formula: &str, table: &str) -> bool {
    let (refs, words) = find(formula);
    let chars: Vec<char> = formula.chars().collect();
    refs.iter()
        .any(|r| r.table.as_deref().is_some_and(|t| same(t, table)))
        || words
            .iter()
            .any(|(a, b)| same(&chars[*a..*b].iter().collect::<String>(), table))
}

/// 按列名（含不带列名的结构化项）引用表格；单写表格名仍可跟着表格变化。
pub(super) fn structured_mentions(formula: &str, table: &str, own: Option<&str>) -> bool {
    find(formula)
        .0
        .iter()
        .any(|r| r.table.as_deref().or(own).is_some_and(|t| same(t, table)))
}

/// 表格改名以后的公式。
pub(super) fn renamed_table(formula: &str, old: &str, new: &str) -> String {
    let (refs, words) = find(formula);
    let mut edits = vec![];
    for r in refs {
        if let Some(t) = &r.table
            && same(t, old)
        {
            let n = t.chars().count();
            edits.push((r.from, r.from + n, new.to_string()));
        }
    }
    let chars: Vec<char> = formula.chars().collect();
    for (a, b) in words {
        let w: String = chars[a..b].iter().collect();
        if same(&w, old) {
            edits.push((a, b, new.to_string()));
        }
    }
    splice(formula, &mut edits)
}

/// 列名写回引用里的样子（转义 `[ ] # '`；要括号的加一对）。
pub(super) fn written(name: &str, own_brackets: bool) -> String {
    let esc: String = name
        .chars()
        .flat_map(|c| {
            if "[]#'".contains(c) {
                vec!['\'', c]
            } else {
                vec![c]
            }
        })
        .collect();
    let special = name
        .chars()
        .any(|c| c.is_whitespace() || ",:.[]#'\"{}$^&*+=-><\\/".contains(c) && c != '\\');
    if own_brackets || !special {
        esc
    } else {
        format!("[{esc}]")
    }
}

/// 改列名以后的公式：`own` 是公式所在的表格（认不带表名的）。整段按自己的写法重写这一处引用。
pub(super) fn renamed_column(
    formula: &str,
    table: &str,
    own: Option<&str>,
    old: &str,
    new: &str,
) -> String {
    let (refs, _) = find(formula);
    let mut edits = vec![];
    for r in refs {
        let hit = match &r.table {
            Some(t) => same(t, table),
            None => own.is_some_and(|o| same(o, table)),
        };
        let sp = spec(&r.inner);
        if !hit || !sp.cols.iter().any(|c| same(c, old)) {
            continue;
        }
        // 重写方括号里的内容
        let inner = rewrite_inner(&r.inner, old, new);
        let head = r.table.clone().unwrap_or_default();
        edits.push((r.from, r.to, format!("{head}[{inner}]")));
    }
    splice(formula, &mut edits)
}

/// 方括号里把列 `old` 换成 `new`：一段一段的 `[…]` 里逐段换；整段一个名字的整段换。
fn rewrite_inner(inner: &str, old: &str, new: &str) -> String {
    let (at, body) = match inner.strip_prefix('@') {
        Some(b) => ("@", b),
        None => ("", inner),
    };
    if !body.trim_start().starts_with('[') {
        return format!("{at}{}", written(new, false));
    }
    let chars: Vec<char> = body.chars().collect();
    let mut out = String::from(at);
    let mut k = 0;
    while k < chars.len() {
        if chars[k] == '[' {
            let end = matching(&chars, k).unwrap_or(chars.len() - 1);
            let piece: String = chars[k + 1..end].iter().collect();
            if !piece.trim_start().starts_with('#') && same(&plain_name(&piece), old) {
                out.push('[');
                out.push_str(&written(new, true));
                out.push(']');
            } else {
                out.extend(&chars[k..=end]);
            }
            k = end + 1;
        } else {
            out.push(chars[k]);
            k += 1;
        }
    }
    out
}

/// 换成普通引用时的表格样子。
pub(super) struct Shape<'a> {
    pub name: &'a str,
    pub sheet: &'a str,
    pub area: Area,
    pub header: bool,
    pub totals: bool,
    pub columns: &'a [String],
}

fn quote(sheet: &str) -> String {
    let chars: Vec<char> = sheet.chars().collect();
    let simple = chars
        .first()
        .is_some_and(|c| c.is_alphabetic() || *c == '_')
        && chars
            .iter()
            .all(|c| c.is_alphanumeric() || *c == '_' || *c == '.');
    let letters = chars.iter().take_while(|c| c.is_ascii_alphabetic()).count();
    let cellish =
        (1..=3).contains(&letters) && chars.get(letters).is_some_and(char::is_ascii_digit);
    let up: Vec<char> = sheet.to_ascii_uppercase().chars().collect();
    let r1c1 = matches!(up.first(), Some('R' | 'C'))
        && up
            .get(1)
            .is_none_or(|c| c.is_ascii_digit() || *c == 'R' || *c == 'C');
    let logical = matches!(sheet.to_ascii_uppercase().as_str(), "TRUE" | "FALSE");
    if simple && !cellish && !r1c1 && !logical {
        sheet.to_string()
    } else {
        format!("'{}'", sheet.replace('\'', "''"))
    }
}

/// 换成普通引用以后的公式：`here` 是 (所在表, 所在行, 所在表格)。`#This Row` 却没有行时交 `None`。
pub(super) fn plain(
    formula: &str,
    t: &Shape<'_>,
    here: (Option<&str>, Option<u32>, Option<&str>),
) -> Option<String> {
    let (refs, words) = find(formula);
    let mut edits = vec![];
    let a = t.area;
    let first_data = a.first_row + t.header as u32;
    let last_data = a.last_row - t.totals as u32;
    let prefix = match here.0 {
        Some(s) if same(s, t.sheet) => String::new(),
        _ => format!("{}!", quote(t.sheet)),
    };
    let text = |sp: &Spec| -> Option<String> {
        let col_of = |n: &str| {
            t.columns
                .iter()
                .position(|c| same(c, n))
                .map(|k| a.first_col + k as u32)
        };
        let (c1, c2) = match sp.cols.len() {
            0 => (a.first_col, a.last_col),
            1 => match col_of(&sp.cols[0]) {
                Some(c) => (c, c),
                None => return Some("#REF!".into()),
            },
            _ => match (col_of(&sp.cols[0]), col_of(&sp.cols[1])) {
                (Some(x), Some(y)) => (x.min(y), x.max(y)),
                _ => return Some("#REF!".into()),
            },
        };
        let has = |i: &str| sp.items.iter().any(|x| x == i);
        let (r1, r2, rel) = if sp.this_row {
            let r = here.1?;
            if r < first_data || r > last_data {
                return Some("#REF!".into());
            }
            (r, r, true)
        } else if has("#all") {
            (a.first_row, a.last_row, false)
        } else {
            let mut lo = u32::MAX;
            let mut hi = 0;
            if has("#headers") {
                if !t.header {
                    return Some("#REF!".into());
                }
                lo = lo.min(a.first_row);
                hi = hi.max(a.first_row);
            }
            if has("#data") || sp.items.is_empty() {
                lo = lo.min(first_data);
                hi = hi.max(last_data);
            }
            if has("#totals") {
                if !t.totals {
                    return Some("#REF!".into());
                }
                lo = lo.min(a.last_row);
                hi = hi.max(a.last_row);
            }
            (lo, hi, false)
        };
        let one = |c: u32, r: u32| {
            if rel {
                format!("{}{r}", col_name(c))
            } else {
                format!("${}${r}", col_name(c))
            }
        };
        let body = if c1 == c2 && r1 == r2 {
            one(c1, r1)
        } else {
            format!("{}:{}", one(c1, r1), one(c2, r2))
        };
        Some(format!("{prefix}{body}"))
    };
    for r in refs {
        let hit = match &r.table {
            Some(n) => same(n, t.name),
            None => here.2.is_some_and(|o| same(o, t.name)),
        };
        if hit {
            edits.push((r.from, r.to, text(&spec(&r.inner))?));
        }
    }
    let chars: Vec<char> = formula.chars().collect();
    for (x, y) in words {
        let w: String = chars[x..y].iter().collect();
        if same(&w, t.name) {
            edits.push((x, y, text(&Spec::default())?));
        }
    }
    Some(splice(formula, &mut edits))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rewrites_match_excel() {
        assert_eq!(
            renamed_table("COUNTA(订单[客户])+SUM(订单)", "订单", "订单表"),
            "COUNTA(订单表[客户])+SUM(订单表)"
        );
        assert_eq!(
            renamed_column(
                "订单[[#This Row],[单价]]*[@单价]",
                "订单",
                Some("订单"),
                "单价",
                "单 价"
            ),
            "订单[[#This Row],[单 价]]*[@[单 价]]"
        );
        let cols: Vec<String> = ["品名", "单价", "数量", "小计"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        let t = Shape {
            name: "明细",
            sheet: "明细",
            area: Area::parse("A1:D5").unwrap(),
            header: true,
            totals: true,
            columns: &cols,
        };
        assert_eq!(
            plain("SUM(明细[小计])", &t, (Some("汇总"), Some(1), None)).unwrap(),
            "SUM(明细!$D$2:$D$4)"
        );
        assert_eq!(
            plain(
                "明细[[#This Row],[单价]]*明细[[#This Row],[数量]]",
                &t,
                (Some("明细"), Some(3), Some("明细"))
            )
            .unwrap(),
            "B3*C3"
        );
        assert_eq!(
            plain(
                "SUBTOTAL(109,明细[小计])",
                &t,
                (Some("明细"), Some(5), Some("明细"))
            )
            .unwrap(),
            "SUBTOTAL(109,$D$2:$D$4)"
        );
        assert!(plain("明细[@单价]", &t, (None, None, None)).is_none());
        assert_eq!(quote("预算 表"), "'预算 表'");
        assert_eq!(quote("Sheet1"), "Sheet1");
    }
}
