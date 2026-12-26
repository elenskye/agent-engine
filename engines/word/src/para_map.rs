//! 排版前后的段落编号对应（`format::Report::para_map`）。排版只有目录会插进、删掉段落（新生成的连标题，
//! 更新的把条目整批重写）；别的段一段不多、一段不少，只是跟着挪。编号从 1 起，照 `outline` 的数法
//! （表格、文本框里的段也算）。

use serde::Serialize;

/// 一处改动：从排版前第 `at` 段起删掉 `removed` 段，原地插进 `added` 段（只插不删时插在第 `at` 段前面）
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
pub struct ParaEdit {
    pub at: usize,
    pub removed: usize,
    pub added: usize,
}

/// 排版前后的段落编号对应。更新的目录里旧条目都算删掉的、新条目都算插进的，不逐条对
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize)]
pub struct ParaMap {
    /// 照排版前的编号从小到大，互不重叠
    edits: Vec<ParaEdit>,
}

impl ParaMap {
    pub(crate) fn new(mut edits: Vec<ParaEdit>) -> ParaMap {
        edits.retain(|e| e.removed + e.added > 0);
        edits.sort_by_key(|e| e.at);
        ParaMap { edits }
    }

    /// 排版没插进、没删掉段落：编号都没变
    pub fn is_identity(&self) -> bool {
        self.edits.is_empty()
    }

    /// 排版前的编号 → 排版后的；排版删掉的（旧目录的条目）是 `None`
    pub fn old_to_new(&self, old: usize) -> Option<usize> {
        let mut new = old;
        for e in self.edits.iter().take_while(|e| old >= e.at) {
            if old < e.at + e.removed {
                return None;
            }
            new = new + e.added - e.removed;
        }
        (old > 0).then_some(new)
    }

    /// 排版后的编号 → 排版前的；排版插进的是 `None`
    pub fn new_to_old(&self, new: usize) -> Option<usize> {
        let mut old = new;
        for e in &self.edits {
            // 走到这里 `old` 是照前面几处改动折回去的编号
            if old < e.at {
                break;
            }
            if old < e.at + e.added {
                return None;
            }
            old = old + e.removed - e.added;
        }
        (new > 0).then_some(old)
    }

    /// 排版后的这一段是排版插进的（目录的标题、条目）
    pub fn inserted(&self, new: usize) -> bool {
        new > 0 && self.new_to_old(new).is_none()
    }

    /// 每一处改动，照排版前的编号从小到大
    pub fn edits(&self) -> &[ParaEdit] {
        &self.edits
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn edit(at: usize, removed: usize, added: usize) -> ParaEdit {
        ParaEdit { at, removed, added }
    }

    #[test]
    fn numbers_go_both_ways() {
        // 第 3 段起 2 段换成 4 段，第 8 段起 3 段换成 1 段，第 12 段前面插 2 段
        let m = ParaMap::new(vec![edit(12, 0, 2), edit(3, 2, 4), edit(8, 3, 1)]);
        let news: Vec<Option<usize>> = (1..=13).map(|n| m.old_to_new(n)).collect();
        assert_eq!(
            news,
            [
                Some(1),
                Some(2),
                None,
                None,
                Some(7),
                Some(8),
                Some(9),
                None,
                None,
                None,
                Some(11),
                Some(14),
                Some(15)
            ]
        );
        let inserted: Vec<usize> = (1..=15).filter(|n| m.inserted(*n)).collect();
        assert_eq!(inserted, [3, 4, 5, 6, 10, 12, 13]);
        for old in 1..=13 {
            if let Some(new) = m.old_to_new(old) {
                assert_eq!(m.new_to_old(new), Some(old));
            }
        }
        assert_eq!((m.old_to_new(0), m.new_to_old(0)), (None, None));
        assert!(!m.inserted(0));
    }

    #[test]
    fn nothing_moved() {
        let m = ParaMap::new(vec![edit(3, 0, 0)]);
        assert!(m.is_identity());
        assert_eq!((m.old_to_new(7), m.new_to_old(7)), (Some(7), Some(7)));
        assert!(!m.inserted(7));
    }
}
