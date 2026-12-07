//! 填充和排序的写入：格子整个抄过去、挪过去（值、公式、样式），公式的相对引用照 Excel 复制那样挪
//! （`formula::copied`，挪出表外的写成 `#REF!`）。都在增删行列之前、按改之前的位置做。
use super::*;
use std::collections::BTreeMap;

/// 一行里要放的格：(列, 格)，`None` 是清掉。
type RowCells = Vec<(u32, Option<Cell>)>;

impl Sheet {
    /// 共享公式里有一格落在这块里的，整组展开成普通公式（要抄、要挪、要盖掉之前）。
    fn expand_shared_in(&mut self, (c1, r1, c2, r2): (u32, u32, u32, u32)) {
        let mut groups = vec![];
        for r in self.rows.iter().filter(|r| (r1..=r2).contains(&r.r)) {
            for c in r.cells.iter().filter(|c| (c1..=c2).contains(&c.col)) {
                if let Some(f) = &c.f
                    && f.kind == FKind::Shared
                    && let Some(si) = f.si
                    && !groups.contains(&si)
                {
                    groups.push(si);
                }
            }
        }
        for si in groups {
            self.expand_shared(Some(si));
        }
    }

    /// 一次放好很多格：键是 (行, 列)，`None` 是清掉那一格。行、格都按顺序合并，整张表走一遍
    /// （一格一格插到中间是平方级）。原来没有的行只在真放了格子时才建。
    fn place_cells(&mut self, batch: BTreeMap<(u32, u32), Option<Cell>>) {
        if batch.is_empty() {
            return;
        }
        let mut by_row: Vec<(u32, RowCells)> = vec![];
        for ((row, col), cell) in batch {
            match by_row.last_mut() {
                Some((r, cells)) if *r == row => cells.push((col, cell)),
                _ => by_row.push((row, vec![(col, cell)])),
            }
        }
        let fresh = |row: u32, cells: RowCells| {
            let cells: Vec<Cell> = cells.into_iter().filter_map(|(_, c)| c).collect();
            (!cells.is_empty()).then(|| Row {
                r: row,
                cells,
                ..Row::default()
            })
        };
        let old = std::mem::take(&mut self.rows);
        let mut out = Vec::with_capacity(old.len() + by_row.len());
        let mut news = by_row.into_iter().peekable();
        for mut r in old {
            while news.peek().is_some_and(|(row, _)| *row < r.r) {
                let (row, cells) = news.next().expect("刚看过");
                out.extend(fresh(row, cells));
            }
            if news.peek().is_some_and(|(row, _)| *row == r.r) {
                let (_, cells) = news.next().expect("刚看过");
                r.cells = merge_cells(std::mem::take(&mut r.cells), cells);
            }
            out.push(r);
        }
        for (row, cells) in news {
            out.extend(fresh(row, cells));
        }
        self.rows = out;
    }

    /// 填充：第一行（`right` 时第一列）抄满整块。值、样式照抄；公式按位置挪，不带上次的结果。
    pub(super) fn fill_area(&mut self, area: (u32, u32, u32, u32), right: bool) {
        self.expand_shared_in(area);
        let (c1, r1, c2, r2) = area;
        let source = |s: &Sheet, col: u32, row: u32| {
            let k = s.rows.binary_search_by_key(&row, |r| r.r).ok()?;
            let cells = &s.rows[k].cells;
            let j = cells.binary_search_by_key(&col, |c| c.col).ok()?;
            Some(cells[j].clone())
        };
        let mut batch = BTreeMap::new();
        for row in r1..=r2 {
            for col in c1..=c2 {
                let (sc, sr) = if right { (c1, row) } else { (col, r1) };
                if (col, row) == (sc, sr) {
                    continue;
                }
                let cell = source(self, sc, sr).map(|mut c| {
                    c.col = col;
                    c.raw = None;
                    if let Some(f) = c.f.as_mut() {
                        f.text = crate::formula::copied(
                            &f.text,
                            col as i64 - sc as i64,
                            row as i64 - sr as i64,
                        );
                        f.kind = FKind::Normal;
                        f.si = None;
                        f.reference = None;
                        c.v = None;
                        c.t = None;
                    }
                    c
                });
                batch.insert((row, col), cell);
            }
        }
        self.place_cells(batch);
        self.changed = true;
    }

    /// 排序：`cols` 这几列、从 `first` 行起，第 k 行换成原来的 `order[k]` 行的格子（值、公式、样式，公式按挪的
    /// 行数改相对引用，存的结果照留）。
    pub(super) fn sort_rows(&mut self, (c1, c2): (u32, u32), first: u32, order: &[u32]) {
        let last = first + order.len() as u32 - 1;
        self.expand_shared_in((c1, first, c2, last));
        let mut taken: HashMap<u32, Vec<Cell>> = HashMap::new();
        for r in self
            .rows
            .iter_mut()
            .filter(|r| (first..=last).contains(&r.r))
        {
            let (keep, moved): (Vec<Cell>, Vec<Cell>) = std::mem::take(&mut r.cells)
                .into_iter()
                .partition(|c| !(c1..=c2).contains(&c.col));
            r.cells = keep;
            taken.insert(r.r, moved);
        }
        let mut batch = BTreeMap::new();
        for (k, old) in order.iter().enumerate() {
            let new = first + k as u32;
            for mut c in taken.remove(old).unwrap_or_default() {
                c.raw = None;
                if let Some(f) = c.f.as_mut()
                    && new != *old
                {
                    f.text = crate::formula::copied(&f.text, 0, new as i64 - *old as i64);
                }
                batch.insert((new, c.col), Some(c));
            }
        }
        self.place_cells(batch);
        self.changed = true;
    }
}

/// 一行里原有的格子（按列排好）和要放的（按列排好）合起来：同一列以要放的为准，`None` 去掉。
fn merge_cells(old: Vec<Cell>, new: RowCells) -> Vec<Cell> {
    let mut out = Vec::with_capacity(old.len() + new.len());
    let mut news = new.into_iter().peekable();
    for c in old {
        while news.peek().is_some_and(|(col, _)| *col < c.col) {
            out.extend(news.next().expect("刚看过").1);
        }
        if news.peek().is_some_and(|(col, _)| *col == c.col) {
            out.extend(news.next().expect("刚看过").1);
        } else {
            out.push(c);
        }
    }
    out.extend(news.filter_map(|(_, c)| c));
    out
}
