//! 取消：engine-core 的 `Cancel`（可克隆、跨线程）。`Cancelled` 经 `?` 换成 `Error::Cancelled`。

pub use engine_core::{Cancel, Cancelled};

impl From<Cancelled> for crate::Error {
    fn from(_: Cancelled) -> crate::Error {
        crate::Error::Cancelled
    }
}
