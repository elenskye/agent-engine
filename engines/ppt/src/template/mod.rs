//! 模板：版式和占位符怎么认、有哪些（[`info`]）、自带的默认模板（[`builtin`]）。
mod builtin;
mod info;
mod pick;

pub use builtin::builtin;
pub(crate) use info::clip;
pub use info::{Font, FontPair, Info, LayoutInfo, SlotInfo, ThemeInfo, info};
pub(crate) use pick::{Miss, find_layout, find_slot, layout_key, slot_key};
