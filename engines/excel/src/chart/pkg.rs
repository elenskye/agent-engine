//! 表名在公式里的写法（新图的 `c:f`）。

/// 表名在公式里的写法：要引号的加引号。
pub(crate) fn quote_sheet(name: &str) -> String {
    let plain = name
        .chars()
        .next()
        .is_some_and(|c| c.is_ascii_alphabetic() || c == '_')
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.')
        && crate::addr::parse_cell(name).is_none()
        && !looks_r1c1(name);
    if plain {
        name.to_string()
    } else {
        format!("'{}'", name.replace('\'', "''"))
    }
}

fn looks_r1c1(name: &str) -> bool {
    let up = name.to_ascii_uppercase();
    let rest = up
        .strip_prefix('R')
        .map(|r| r.trim_start_matches(|c: char| c.is_ascii_digit()))
        .unwrap_or(&up);
    let rest = rest
        .strip_prefix('C')
        .map(|r| r.trim_start_matches(|c: char| c.is_ascii_digit()))
        .unwrap_or(rest);
    rest.is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quotes() {
        assert_eq!(quote_sheet("Sheet1"), "Sheet1");
        assert_eq!(quote_sheet("销售"), "'销售'");
        assert_eq!(quote_sheet("Bob's 表"), "'Bob''s 表'");
        assert_eq!(quote_sheet("A1"), "'A1'");
        assert_eq!(quote_sheet("R2C3"), "'R2C3'");
        assert_eq!(quote_sheet("1月"), "'1月'");
    }
}
