//! 图表的内嵌工作簿换数据（`crate::chart::part`）：只写图用的那一块格子，写之前看这一块能不能写。
use super::*;

/// 要写的一格：(列, 行)、写什么、样式照改之前的哪一格（`None` 照它自己原来的）。
pub(crate) struct BlockCell {
    pub at: (u32, u32),
    pub put: Put,
    pub like: Option<(u32, u32)>,
}

/// 一处换数据：在哪张表、原来占哪块、改完占哪块。
pub(crate) struct Block<'a> {
    pub sheet: &'a str,
    pub old: Area,
    pub new: Area,
    pub cells: Vec<BlockCell>,
}

/// 写好的：表部件和它的新 XML、工作簿里有没有公式（有就要重算）。
pub(crate) struct Written {
    pub part: String,
    pub xml: String,
    pub formulas: bool,
}

fn meets(a: (u32, u32, u32, u32), b: (u32, u32, u32, u32)) -> bool {
    a.0 <= b.2 && b.0 <= a.2 && a.1 <= b.3 && b.1 <= a.3
}

/// 写这一块。里面有公式、合并格、数组公式，变大的地方已经有内容，表设了保护：交原因，一格都不写。
pub(crate) fn write_block(
    data: &[u8],
    max_part: u64,
    cancel: Option<&Cancel>,
    block: Block<'_>,
) -> crate::Result<Result<Written, String>> {
    let mut book = Workbook::read(data, max_part, None, cancel)?;
    let i = match book.sheet_index(block.sheet) {
        Ok(i) => i,
        Err(why) => return Ok(Err(why)),
    };
    let s = &book.sheets[i];
    if s.protected {
        return Ok(Err(format!("表「{}」设了保护", s.name)));
    }
    let touched = [block.old.bounds(), block.new.bounds()];
    if let Some(m) = s
        .merged
        .iter()
        .find(|m| touched.iter().any(|t| meets(**m, *t)))
    {
        return Ok(Err(format!("{} 是合并格", cell_name(m.0, m.1))));
    }
    if let Some((_, at)) = book
        .array_ranges(s)
        .into_iter()
        .find(|(a, _)| touched.iter().any(|t| meets(*a, *t)))
    {
        return Ok(Err(format!("{at} 是数组公式")));
    }
    for r in &s.rows {
        for c in &r.cells {
            let (old, new) = (
                block.old.contains(c.col, r.r),
                block.new.contains(c.col, r.r),
            );
            if (old || new) && c.f.is_some() {
                return Ok(Err(format!("{} 是公式", cell_name(c.col, r.r))));
            }
            let filled = c.v.as_deref().is_some_and(|v| !v.is_empty()) || c.is_raw.is_some();
            if new && !old && filled {
                return Ok(Err(format!(
                    "数据变多了，会盖住 {} 已有的内容",
                    cell_name(c.col, r.r)
                )));
            }
        }
    }
    let formulas = book
        .sheets
        .iter()
        .flat_map(|s| &s.rows)
        .flat_map(|r| &r.cells)
        .any(|c| c.f.is_some());
    let mut like: HashMap<(u32, u32), Option<u32>> = HashMap::new();
    for at in block.cells.iter().filter_map(|c| c.like) {
        like.insert(at, book.cell_at(s, at.0, at.1).and_then(|c| c.s));
    }
    let has_styles = book.has_styles;
    for c in block.cells {
        let value = match c.put {
            Put::Text(t) => Typed::Text(t),
            Put::Number(x) => Typed::Num(x),
            _ => Typed::Empty,
        };
        let (styles, sheet) = (&mut book.styles, &mut book.sheets[i]);
        sheet.put(styles, has_styles, c.at, value);
        if let Some(style) = c.like.and_then(|at| like.get(&at)) {
            sheet.restyle(c.at, *style);
        }
    }
    let s = &book.sheets[i];
    Ok(Ok(Written {
        part: s.part.clone(),
        xml: s.xml(),
        formulas,
    }))
}
