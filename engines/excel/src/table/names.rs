//! 表格名、列名的规矩（`docs/design.md` §8.6）：表格名照定义的名称的规矩，不能叫 `R`、`C`，不分大小写不和别的表格对象、
//! 定义的名称重名，默认 `表N`；列名空的写 `列N`，重名加数字，数和日期写成读出来的字，公式、错误值拒绝。
//! `excel_table` 和 `excel_edit`（表格里加列、改表头格子）共用。

/// 名字（表格名、列名、字段、透视表、表、定义的名称）不分大小写地比：照 Unicode 的小写，和核对、Excel 一样。
pub(crate) trait SameText {
    fn same_text(&self, other: &str) -> bool;
}

impl SameText for str {
    fn same_text(&self, other: &str) -> bool {
        self == other || self.to_lowercase() == other.to_lowercase()
    }
}

/// 表头的一格：读出来是什么。
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum HeaderCell {
    /// 文字，照原样当列名。
    Text(String),
    /// 数、日期、百分比、布尔：`excel_read` 读出来的字。
    Shown(String),
    Empty,
    /// 公式、错误值：交一句为什么不行（如「B2 是公式」）。
    Bad(String),
}

/// 列名最长几个字。
pub(crate) const MAX_COLUMN: usize = 255;

/// 表格名行不行：不行交一句原因。`tables`、`defined` 是别的表格对象、定义的名称（这一项自己的旧名不算在里面）。
pub(crate) fn table_name_problem(
    name: &str,
    tables: &[String],
    defined: &[String],
) -> Option<String> {
    if let Some(why) = crate::sheets::names::bad_name(name) {
        return Some(format!("表格名不行：{}", why.replace("名称", "表格名")));
    }
    if name.same_text("r") || name.same_text("c") {
        return Some(format!("「{name}」是 Excel 留着的名字，不能当表格名"));
    }
    if let Some(t) = tables.iter().find(|t| t.same_text(name)) {
        return Some(format!("已经有叫「{t}」的表格对象（不分大小写），换个名字"));
    }
    if let Some(d) = defined.iter().find(|d| d.same_text(name)) {
        return Some(format!("「{name}」和定义的名称「{d}」重名，换个名字"));
    }
    None
}

/// 没用过的 `表N`（N 从 1 起）。
pub(crate) fn default_table_name(tables: &[String], defined: &[String]) -> String {
    (1..)
        .map(|n| format!("表{n}"))
        .find(|n| !tables.iter().chain(defined).any(|t| t.same_text(n)))
        .unwrap_or_else(|| "表1".into())
}

/// 一批新列名：`cells` 从左到右，`taken` 是这张表格里留着的列名（不分大小写不能和它们重）。交回每列的
/// (列名, 要不要把表头格子改写成列名)。有公式、错误值，或太长的，交 `Err`（一句原因）。
pub(crate) fn column_names(
    cells: &[HeaderCell],
    taken: &[String],
) -> Result<Vec<(String, bool)>, String> {
    let mut used: Vec<String> = taken.iter().map(|t| t.to_lowercase()).collect();
    // 给了字的先占着，空的「列N」不和它们撞
    let given: Vec<String> = cells
        .iter()
        .filter_map(|c| match c {
            HeaderCell::Text(t) | HeaderCell::Shown(t) if !t.is_empty() => Some(t.to_lowercase()),
            _ => None,
        })
        .collect();
    let mut out = vec![];
    for cell in cells {
        let (want, rewrite) = match cell {
            HeaderCell::Bad(why) => return Err(why.clone()),
            HeaderCell::Text(t) if !t.is_empty() => (Some(t.clone()), false),
            HeaderCell::Shown(t) if !t.is_empty() => (Some(t.clone()), true),
            _ => (None, true),
        };
        let name = match want {
            Some(base) => {
                if used.contains(&base.to_lowercase()) {
                    let n = (2..)
                        .map(|k| format!("{base}{k}"))
                        .find(|n| {
                            !used.contains(&n.to_lowercase()) && !given.contains(&n.to_lowercase())
                        })
                        .unwrap_or_default();
                    (n, true)
                } else {
                    (base, rewrite)
                }
            }
            None => (
                (1..)
                    .map(|k| format!("列{k}"))
                    .find(|n| {
                        !used.contains(&n.to_lowercase()) && !given.contains(&n.to_lowercase())
                    })
                    .unwrap_or_default(),
                true,
            ),
        };
        if name.0.chars().count() > MAX_COLUMN {
            return Err(format!(
                "列名「{}…」超过 {MAX_COLUMN} 个字",
                name.0.chars().take(20).collect::<String>()
            ));
        }
        used.push(name.0.to_lowercase());
        out.push(name);
    }
    Ok(out)
}

/// 读出来的一格 → 表头的一格。`at` 是地址（拒绝时说）。
pub(crate) fn header_cell(cell: Option<&crate::Cell>, at: &str) -> HeaderCell {
    use crate::Value;
    let Some(cell) = cell else {
        return HeaderCell::Empty;
    };
    if cell.formula.is_some() {
        return HeaderCell::Bad(format!("表头 {at} 是公式，列名要是字：先把它改成字"));
    }
    match &cell.value {
        Value::Empty => HeaderCell::Empty,
        Value::Text(t) => HeaderCell::Text(t.clone()),
        Value::Error(e) => HeaderCell::Bad(format!("表头 {at} 是错误值 {e}，列名要是字")),
        v => HeaderCell::Shown(v.display()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_names_follow_the_rules() {
        let tables = vec!["订单".to_string()];
        let defined = vec!["合计格".to_string()];
        assert!(
            table_name_problem("合计格", &tables, &defined)
                .unwrap()
                .contains("和定义的名称「合计格」重名")
        );
        assert!(table_name_problem("订单", &tables, &defined).is_some());
        assert!(table_name_problem("r", &tables, &defined).is_some());
        assert!(table_name_problem("A1", &tables, &defined).is_some());
        assert!(table_name_problem("有 空格", &tables, &defined).is_some());
        assert!(table_name_problem("销售", &tables, &defined).is_none());
        assert_eq!(default_table_name(&["表1".into()], &[]), "表2");
    }

    #[test]
    fn column_names_like_excel() {
        use HeaderCell::*;
        let got = column_names(
            &[
                Text("金额".into()),
                Empty,
                Text("金额".into()),
                Shown("2024".into()),
                Text("列1".into()),
            ],
            &[],
        )
        .unwrap();
        assert_eq!(
            got,
            vec![
                ("金额".into(), false),
                ("列2".into(), true),
                ("金额2".into(), true),
                ("2024".into(), true),
                ("列1".into(), false),
            ]
        );
        assert!(column_names(&[Bad("B2 是公式".into())], &[]).is_err());
        assert_eq!(
            column_names(&[Text("单价".into())], &["单价".into()]).unwrap(),
            vec![("单价2".into(), true)]
        );
    }
}
