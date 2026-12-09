//! 取消：engine-core 的 `Cancel`（可克隆、跨线程）。`Cancelled` 经 `?` 换成 `Error::Cancelled`。

pub use engine_core::{Cancel, Cancelled};

impl From<Cancelled> for crate::Error {
    fn from(_: Cancelled) -> crate::Error {
        crate::Error::Cancelled
    }
}

/// 调用方给了 `Cancel` 就查一下，取消了交 `Error::Cancelled`。
pub(crate) fn check(cancel: Option<&Cancel>) -> crate::Result<()> {
    if let Some(c) = cancel {
        c.check()?;
    }
    Ok(())
}
