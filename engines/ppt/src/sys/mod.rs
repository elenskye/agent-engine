//! 系统接口：所有 `unsafe` 都在这里。
#[cfg(target_os = "macos")]
pub(crate) mod coretext;
