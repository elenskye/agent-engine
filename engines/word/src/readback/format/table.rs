//! 表格条件的优先级和格子声明的有效格式。

use super::*;
use std::collections::HashMap;

const CONDITIONS: [&str; 12] = [
    "band1Vert",
    "band2Vert",
    "band1Horz",
    "band2Horz",
    "firstCol",
    "lastCol",
    "firstRow",
    "lastRow",
    "nwCell",
    "neCell",
    "swCell",
    "seCell",
];
const SIDES: [&str; 4] = ["top", "bottom", "left", "right"];
const CELL_BORDERS: [&str; 4] = [
    "cell_border_top",
    "cell_border_bottom",
    "cell_border_left",
    "cell_border_right",
];

/// 条件及四条边是否在最外圈。独立于具体的表格、格子编号。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(in crate::readback) struct TableVariant {
    conditions: u16,
    outer: [bool; 4],
}

#[derive(Clone, Copy)]
pub(in crate::readback) struct Position {
    row: usize,
    bottom: usize,
    left: usize,
    right: usize,
    rows: usize,
    cols: usize,
}

/// 同一张表只计算一次网格位置；纵向合并格的各段共用合并后的行范围。
pub(in crate::readback) struct Grid {
    positions: HashMap<roxmltree::NodeId, Position>,
}

impl Grid {
    pub(in crate::readback) fn new(table: Node, cancel: &Cancel) -> crate::Result<Self> {
        let rows: Vec<_> = table
            .descendants()
            .filter(|n| {
                is(n, "tr")
                    && n.ancestors().find(|a| is(a, "tbl")) == Some(table)
                    && !crate::dom::in_fallback(*n)
            })
            .collect();
        let grid_cols = child(table, "tblGrid").map_or(0, |grid| {
            grid.children().filter(|n| is(n, "gridCol")).count()
        });
        let mut cols = grid_cols;
        let mut groups: Vec<(Position, Vec<roxmltree::NodeId>)> = Vec::new();
        let mut previous = HashMap::new();
        for (row, tr) in rows.iter().copied().enumerate() {
            cancel.check()?;
            let trpr = child(tr, "trPr");
            let count = |name| {
                trpr.and_then(|n| child(n, name))
                    .and_then(wval)
                    .and_then(|v| v.parse::<usize>().ok())
                    .unwrap_or(0)
            };
            let mut left = count("gridBefore");
            let mut current = HashMap::new();
            for tc in tr.descendants().filter(|n| {
                is(n, "tc")
                    && n.ancestors().find(|a| is(a, "tr")) == Some(tr)
                    && !crate::dom::in_fallback(*n)
            }) {
                cancel.check()?;
                let pr = child(tc, "tcPr");
                let span = pr
                    .and_then(|p| child(p, "gridSpan"))
                    .and_then(wval)
                    .and_then(|v| v.parse::<usize>().ok())
                    .unwrap_or(1)
                    .max(1);
                let right = left.saturating_add(span);
                let merge = pr
                    .and_then(|p| child(p, "vMerge"))
                    .map(|n| wval(n).unwrap_or("continue"));
                let group = if merge == Some("continue") {
                    previous.get(&(left, right)).copied()
                } else {
                    None
                };
                let index = if let Some(index) = group {
                    let (position, members): &mut (Position, Vec<_>) = &mut groups[index];
                    position.bottom = row + 1;
                    members.push(tc.id());
                    index
                } else {
                    groups.push((
                        Position {
                            row,
                            bottom: row + 1,
                            left,
                            right,
                            rows: rows.len(),
                            cols: 0,
                        },
                        vec![tc.id()],
                    ));
                    groups.len() - 1
                };
                if merge.is_some() {
                    current.insert((left, right), index);
                }
                left = right;
            }
            cols = cols.max(left.saturating_add(count("gridAfter")));
            previous = current;
        }
        let mut positions = HashMap::new();
        for (mut position, members) in groups {
            cancel.check()?;
            position.cols = cols;
            positions.extend(members.into_iter().map(|id| (id, position)));
        }
        Ok(Self { positions })
    }

    pub(in crate::readback) fn position(&self, cell: Node) -> Option<Position> {
        self.positions.get(&cell.id()).copied()
    }
}

/// 整表在最前；各级条件按 Word 的优先级叠，每一级内部按 basedOn 就近取值。
pub(super) fn style_layers<'a>(chain: &[Node<'a, 'a>], variant: TableVariant) -> Vec<Node<'a, 'a>> {
    let condition_node = |s: Node<'a, 'a>, condition: &str| {
        s.children()
            .find(|n| is(n, "tblStylePr") && n.attribute((NS_W, "type")) == Some(condition))
    };
    let mut layers: Vec<_> = chain
        .iter()
        .flat_map(|&s| std::iter::once(s).chain(condition_node(s, "wholeTable")))
        .collect();
    for (i, condition) in CONDITIONS.into_iter().enumerate() {
        if variant.conditions & (1 << i) != 0 {
            layers.extend(chain.iter().filter_map(|&s| condition_node(s, condition)));
        }
    }
    layers
}

/// 开关的位和有没有哪一层写过 `w:tblLook`。
#[derive(Clone, Copy, Default)]
pub(super) struct Look(u16, bool);

impl Look {
    // 旧式十六进制的这些位和新版六个属性一一对应。
    const FLAGS: [(&str, u16); 6] = [
        ("firstRow", 0x20),
        ("lastRow", 0x40),
        ("firstColumn", 0x80),
        ("lastColumn", 0x100),
        ("noHBand", 0x200),
        ("noVBand", 0x400),
    ];

    // 哪一层都没写 `w:tblLook` 时 Word 当成 04A0（首行、首列、镶边行）：没写的表格照样套首行的条件格式，
    // 原样另存时补写的也是这个值。
    const MISSING: u16 = 0x04a0;

    fn bits(self) -> u16 {
        if self.1 { self.0 } else { Self::MISSING }
    }

    fn apply(&mut self, tblpr: Node) {
        let Some(look) = child(tblpr, "tblLook") else {
            return;
        };
        self.1 = true;
        if let Some(bits) = wval(look).and_then(|v| u16::from_str_radix(v, 16).ok()) {
            self.0 = bits & 0x7e0;
        }
        for (name, bit) in Self::FLAGS {
            if let Some(value) = look.attribute((NS_W, name)) {
                if is_on(value) {
                    self.0 |= bit;
                } else {
                    self.0 &= !bit;
                }
            }
        }
    }

    pub(super) fn from_style(layers: &[Node]) -> Self {
        let mut look = Self::default();
        for pr in layers.iter().filter_map(|s| child(*s, "tblPr")) {
            look.apply(pr);
        }
        look
    }

    pub(super) fn value(self) -> Value {
        let bits = self.bits();
        let enabled = |i: usize| (bits & Self::FLAGS[i].1 != 0) ^ (i >= 4);
        let shown = ["首行", "末行", "首列", "末列", "镶边行", "镶边列"]
            .into_iter()
            .enumerate()
            .map(|(i, name)| format!("{name}{}", if enabled(i) { "开" } else { "关" }))
            .collect::<Vec<_>>()
            .join("，");
        Value::new(format!("{bits:04X}"), shown, format!("tblLook={bits:04X}"))
    }

    fn variant(self, pos: Position, row_band: usize, col_band: usize) -> TableVariant {
        let outer = [
            pos.row == 0,
            pos.bottom == pos.rows,
            pos.left == 0,
            pos.right == pos.cols,
        ];
        let bits = self.bits();
        let first_row = bits & 0x20 != 0;
        let last_row = bits & 0x40 != 0;
        let first_col = bits & 0x80 != 0;
        let last_col = bits & 0x100 != 0;
        let [top, bottom, left, right] = outer;
        let [fr, lr, fc, lc] = [
            first_row && top,
            last_row && bottom,
            first_col && left,
            last_col && right,
        ];
        let mut conditions = 0;
        if bits & 0x400 == 0 && !fc && !lc {
            conditions |= 1 << ((pos.left.saturating_sub(usize::from(first_col)) / col_band) % 2);
        }
        if bits & 0x200 == 0 && !fr && !lr {
            conditions |=
                1 << (2 + (pos.row.saturating_sub(usize::from(first_row)) / row_band) % 2);
        }
        for (i, enabled) in [fc, lc, fr, lr, fr && fc, fr && lc, lr && fc, lr && lc]
            .into_iter()
            .enumerate()
        {
            if enabled {
                conditions |= 1 << (4 + i);
            }
        }
        TableVariant { conditions, outer }
    }
}

pub(super) struct Table<'a> {
    pub(super) variant: TableVariant,
    pub(super) look: Value,
    pub(super) layers: Vec<Node<'a, 'a>>,
    pub(super) format: Format,
}

impl<'a> Table<'a> {
    pub(super) fn new(
        cascade: &Cascade<'a>,
        table: Node<'a, 'a>,
        cell: Node<'a, 'a>,
        pos: Position,
        id: Option<&str>,
        chain: &[Node<'a, 'a>],
    ) -> Self {
        let base = style_layers(chain, TableVariant::default());
        let tblpr = child(table, "tblPr");
        let row = cell.ancestors().find(|n| is(n, "tr"));
        let exception = row.and_then(|r| child(r, "tblPrEx"));
        let inherited_look = Look::from_style(&base);
        let mut look = inherited_look;
        if let Some(pr) = tblpr {
            look.apply(pr);
        }
        let mut bands = [1, 1];
        for pr in base.iter().filter_map(|s| child(*s, "tblPr")).chain(tblpr) {
            for (i, name) in ["tblStyleRowBandSize", "tblStyleColBandSize"]
                .into_iter()
                .enumerate()
            {
                if let Some(n) = child(pr, name)
                    .and_then(wval)
                    .and_then(|v| v.parse::<usize>().ok())
                {
                    bands[i] = n.max(1);
                }
            }
        }
        let variant = look.variant(pos, bands[0], bands[1]);
        let layers = style_layers(chain, variant);
        let (style_table, style_cell) = cell_layers(&layers);
        let mut inherited = cell_values(
            &cascade.theme,
            variant,
            &style_table,
            &style_cell,
            &Layer::new(),
            &Layer::new(),
            true,
        );
        inherited.insert("table_look", inherited_look.value());
        let mut direct_table = Layer::new();
        for pr in [tblpr, exception] {
            layer(&mut direct_table, pr, &["shd", "tblBorders"], false);
        }
        let mut direct_cell = Layer::new();
        layer(
            &mut direct_cell,
            child(cell, "tcPr"),
            &["shd", "tcBorders"],
            false,
        );
        let mut direct = cell_values(
            &cascade.theme,
            variant,
            &Layer::new(),
            &Layer::new(),
            &direct_table,
            &direct_cell,
            false,
        );
        if let Some(pr) = tblpr.filter(|pr| child(*pr, "tblLook").is_some()) {
            let mut declaration = Look::default();
            declaration.apply(pr);
            direct.insert("table_look", declaration.value());
        }
        let values = cell_values(
            &cascade.theme,
            variant,
            &style_table,
            &style_cell,
            &direct_table,
            &direct_cell,
            true,
        );
        Self {
            variant,
            look: look.value(),
            layers,
            format: Format {
                values,
                inherited,
                direct,
                chain: chain
                    .iter()
                    .filter_map(|s| s.attribute((NS_W, "styleId")))
                    .map(str::to_string)
                    .collect(),
                selected_style: id.map(str::to_string),
                table_style: id.map(str::to_string),
                table_variant: Some(variant),
                ..Format::default()
            },
        }
    }
}

fn cell_layers(layers: &[Node]) -> (Layer, Layer) {
    let mut table = Layer::new();
    let mut cell = Layer::new();
    for &s in layers {
        layer(&mut table, child(s, "tblPr"), &["shd", "tblBorders"], false);
        layer(&mut cell, child(s, "tcPr"), &["shd", "tcBorders"], false);
    }
    (table, cell)
}

pub(super) fn style_cell_values(theme: &Theme, variant: TableVariant, layers: &[Node]) -> Values {
    let (table, cell) = cell_layers(layers);
    cell_values(
        theme,
        variant,
        &table,
        &cell,
        &Layer::new(),
        &Layer::new(),
        true,
    )
}

fn cell_values(
    theme: &Theme,
    variant: TableVariant,
    style_table: &Layer,
    style_cell: &Layer,
    direct_table: &Layer,
    direct_cell: &Layer,
    defaults: bool,
) -> Values {
    let mut out = Values::new();
    let shading = direct_cell
        .get("shd")
        .or_else(|| style_cell.get("shd"))
        .or_else(|| direct_table.get("shd"))
        .or_else(|| style_table.get("shd"));
    if defaults || shading.is_some() {
        out.insert("cell_shading", theme.shading(shading));
    }
    for (i, (side, prop)) in SIDES.into_iter().zip(CELL_BORDERS).enumerate() {
        let cell_key = format!("tcBorders:{side}");
        let table_side = if variant.outer[i] {
            side
        } else if i < 2 {
            "insideH"
        } else {
            "insideV"
        };
        let table_key = format!("tblBorders:{table_side}");
        let border = direct_cell
            .get(&cell_key)
            .or_else(|| style_cell.get(&cell_key))
            .or_else(|| direct_table.get(&table_key))
            .or_else(|| style_table.get(&table_key));
        if defaults || border.is_some() {
            out.insert(prop, theme.border(border));
        }
    }
    out
}
