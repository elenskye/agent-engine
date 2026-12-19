use crate::OldFormat;
use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    NotPptx,
    BadArgs,
    BadPage(usize),
    StaleCursor,
    OldFormat(OldFormat),
    Damaged(String),
    Locked,
    TooLarge,
    Cancelled,
    UnsupportedCompression,
}
pub type Result<T> = std::result::Result<T, Error>;

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::BadArgs => f.write_str("参数写法不对"),
            Self::BadPage(total) => write!(f, "没有这一页：一共 {total} 页"),
            Self::StaleCursor => f.write_str("文件变了，接不上"),
            Self::NotPptx => f.write_str("这不是演示文稿"),
            Self::OldFormat(kind) => write!(f, "请先将 {} 文稿转为 .pptx", kind.label()),
            Self::Damaged(reason) => write!(f, "演示文稿损坏（{reason}）"),
            Self::Locked => f.write_str("文稿加了打开密码"),
            Self::TooLarge => f.write_str("文稿超过读取上限"),
            Self::Cancelled => f.write_str("已取消"),
            Self::UnsupportedCompression => f.write_str("不支持压缩包的压缩方式"),
        }
    }
}
impl std::error::Error for Error {}
impl From<engine_core::Cancelled> for Error {
    fn from(_: engine_core::Cancelled) -> Self {
        Self::Cancelled
    }
}
