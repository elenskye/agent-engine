//! 页的动作：加、删、挪、复制、换版式、隐藏和显示。
use super::{Reason, revise::Edit, session::Session};

/// 一批里页的动作，连同是第几条；比换字先做。改 `s.pages`，做不了的 `s.refuse`。
pub(super) fn apply(s: &mut Session, edits: &[(usize, &Edit)]) {
    for (i, edit) in edits {
        let why = format!("{} 还没做，这一版只能换字和备注。", edit.action.name());
        s.refuse(*i, Reason::new("refused", why));
    }
}
