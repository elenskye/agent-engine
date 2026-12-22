//! 上限，只在这里定义（`docs/design.md` §10）。

use std::time::Duration;

/// 交进来的文件。
pub const MAX_FILE_BYTES: u64 = 4 * 1024 * 1024 * 1024;
/// 时长。
pub const MAX_DURATION_MS: u64 = 12 * 60 * 60 * 1000;
/// 一次交给模型的逐字稿文字。
pub const READ_CHARS: usize = 8000;
/// 一次调用从头到交回最多多久；最后 [`CALL_RESERVE`] 留给提交和写结果。
pub const CALL_BUDGET: Duration = Duration::from_secs(8 * 60);
pub const CALL_RESERVE: Duration = Duration::from_secs(10);
