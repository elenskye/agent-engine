//! 一行一行读一张表时的约定：读法（.xlsx 流式、别的格式读好的）都照这个交行。

use crate::addr::Area;
use crate::book::Frame;

/// `visit` 交回：接着读，还是停。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Flow {
    Go,
    Stop,
}

/// 读完（或停下）一张表以后知道的。
#[derive(Debug, Clone, Default)]
pub(crate) struct Scanned {
    /// 表头表尾的：保护、合并的格子、隐藏的列、不能增删行的原因。停下了又没要的时候是 `None`。
    pub frame: Option<Frame>,
    /// 读过的行里的数组公式范围（读完整张表才是全的）。
    pub arrays: Vec<Area>,
    /// 读到了最后一行。
    pub complete: bool,
    /// 读过的行里有内容的最后一行（略读的行看有没有值、公式）。
    pub last_row: u32,
}
