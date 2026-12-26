pub(crate) mod chart;
pub(crate) mod color;
pub(crate) mod comments;
pub(crate) mod deck;
mod element;
pub(crate) mod text;
mod types;
pub(crate) use deck::read;
pub(crate) use element::{Inner, onto_page};
pub use types::*;

use serde::{Serialize, Serializer};
use std::{fmt, str::FromStr};
impl fmt::Display for ElementId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (i, id) in self.0.iter().enumerate() {
            if i > 0 {
                f.write_str("/")?;
            }
            write!(f, "{id}")?;
        }
        Ok(())
    }
}
impl FromStr for ElementId {
    type Err = crate::Error;
    fn from_str(s: &str) -> crate::Result<Self> {
        s.split('/')
            .map(str::parse)
            .collect::<Result<Vec<_>, _>>()
            .map(Self)
            .map_err(|_| crate::Error::Damaged("元素编号无效".into()))
    }
}
impl Serialize for ElementId {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}
impl fmt::Display for Rgb {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "#{:02X}{:02X}{:02X}", self.0[0], self.0[1], self.0[2])
    }
}
impl FromStr for Rgb {
    type Err = crate::Error;
    fn from_str(s: &str) -> crate::Result<Self> {
        let s = s.strip_prefix('#').unwrap_or(s);
        if s.len() == 6
            && s.is_ascii()
            && let Ok(n) = u32::from_str_radix(s, 16)
        {
            return Ok(Self([(n >> 16) as u8, (n >> 8) as u8, n as u8]));
        }
        Err(crate::Error::Damaged("颜色无效".into()))
    }
}
impl Serialize for Rgb {
    fn serialize<S: Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.collect_str(self)
    }
}
impl Deck {
    pub fn layout(&self, r: LayoutRef) -> Option<&Layout> {
        self.masters.get(r.master)?.layouts.get(r.layout)
    }
    pub fn page_layout(&self, page: &Page) -> Option<&Layout> {
        self.layout(page.layout)
    }
}
impl Page {
    pub fn walk(&self) -> impl Iterator<Item = &Element> {
        let mut stack: Vec<_> = self.elements.iter().rev().collect();
        std::iter::from_fn(move || {
            let e = stack.pop()?;
            if let Kind::Group(children) = &e.kind {
                stack.extend(children.iter().rev());
            }
            Some(e)
        })
    }
    pub fn find(&self, id: &ElementId) -> Option<&Element> {
        self.walk().find(|e| &e.id == id)
    }
    pub fn title(&self) -> Option<String> {
        self.walk()
            .find(|e| {
                e.slot
                    .as_ref()
                    .is_some_and(|s| matches!(s.kind, SlotKind::Title | SlotKind::CenterTitle))
            })?
            .text
            .as_ref()
            .map(|t| t.plain().split_whitespace().collect::<Vec<_>>().join(" "))
    }
}
impl Table {
    /// 按 `a16:rowId`、`a16:colId` 找第几行第几列（下标）。
    pub(crate) fn cell_at(&self, row: &str, col: &str) -> Option<(usize, usize)> {
        Some((
            self.rows
                .iter()
                .position(|r| r.id.as_deref() == Some(row))?,
            self.column_ids
                .iter()
                .position(|id| id.as_deref() == Some(col))?,
        ))
    }
}
impl TextBody {
    pub fn plain(&self) -> String {
        self.paras
            .iter()
            .map(Para::plain)
            .collect::<Vec<_>>()
            .join("\n")
    }
}
impl Para {
    pub fn plain(&self) -> String {
        self.spans
            .iter()
            .map(|s| {
                if s.what == SpanKind::Break {
                    "\u{b}"
                } else {
                    s.text.as_str()
                }
            })
            .collect()
    }
}
fn sourced<T>(value: T, from: Layer) -> Sourced<T> {
    Sourced { value, from }
}
