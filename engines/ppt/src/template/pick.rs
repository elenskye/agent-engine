//! 照名字或引用找版式、占位符：名字唯一就用名字，重名、没名字只认引用（`M2/L3`、`#13`）。
use crate::model::{Deck, Element, Layout, LayoutRef};

/// 没找到，或名字对上了好几个：`choices` 是能用的写法，给模型照抄。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Miss {
    pub ambiguous: bool,
    pub choices: Vec<String>,
}

fn layouts(deck: &Deck) -> impl Iterator<Item = (LayoutRef, &Layout)> {
    deck.masters.iter().enumerate().flat_map(|(m, master)| {
        master.layouts.iter().enumerate().map(move |(l, layout)| {
            (
                LayoutRef {
                    master: m,
                    layout: l,
                },
                layout,
            )
        })
    })
}

/// 说得清是哪个版式的写法：名字唯一写名字，否则写引用。
pub(crate) fn layout_key(deck: &Deck, at: LayoutRef) -> String {
    let layout = &deck.masters[at.master].layouts[at.layout];
    let name = layout.name.trim();
    if !name.is_empty() && layouts(deck).filter(|(_, l)| l.name.trim() == name).count() == 1 {
        name.into()
    } else {
        layout.reference.clone()
    }
}

pub(crate) fn find_layout(deck: &Deck, key: &str) -> Result<LayoutRef, Miss> {
    let key = key.trim();
    let named: Vec<_> = layouts(deck)
        .filter(|(_, l)| !key.is_empty() && l.name.trim() == key)
        .map(|(at, _)| at)
        .collect();
    if let [one] = named[..] {
        return Ok(one);
    }
    if let Some((at, _)) = layouts(deck).find(|(_, l)| l.reference.eq_ignore_ascii_case(key)) {
        return Ok(at);
    }
    let among: Vec<_> = if named.is_empty() {
        layouts(deck).map(|(at, _)| at).collect()
    } else {
        named.clone()
    };
    Err(Miss {
        ambiguous: !named.is_empty(),
        choices: among.into_iter().map(|at| layout_key(deck, at)).collect(),
    })
}

/// 说得清是哪个占位符的写法：名字唯一写名字，否则写 `#idx`。
pub(crate) fn slot_key(layout: &Layout, element: &Element) -> String {
    let name = element.name.trim();
    let same = slots(layout).filter(|e| e.name.trim() == name).count();
    if !name.is_empty() && same == 1 {
        name.into()
    } else {
        format!("#{}", element.slot.as_ref().map_or(0, |s| s.idx))
    }
}

fn slots(layout: &Layout) -> impl Iterator<Item = &Element> {
    layout.elements.iter().filter(|e| e.slot.is_some())
}

pub(crate) fn find_slot<'a>(layout: &'a Layout, key: &str) -> Result<&'a Element, Miss> {
    let key = key.trim();
    let named: Vec<_> = slots(layout)
        .filter(|e| !key.is_empty() && e.name.trim() == key)
        .collect();
    if let [one] = named[..] {
        return Ok(one);
    }
    if let Some(idx) = key.strip_prefix('#').and_then(|n| n.parse::<u32>().ok()) {
        let same: Vec<_> = slots(layout)
            .filter(|e| e.slot.as_ref().is_some_and(|s| s.idx == idx))
            .collect();
        if let [one] = same[..] {
            return Ok(one);
        }
    }
    Err(Miss {
        ambiguous: !named.is_empty(),
        choices: if named.is_empty() {
            slots(layout).map(|e| slot_key(layout, e)).collect()
        } else {
            named.iter().map(|e| slot_key(layout, e)).collect()
        },
    })
}
