//! OPC 包（.docx、.xlsx、.pptx）的底层：路径换算、限量解压、按序写包。
//!
//! 只给读入和写入用，独立核对不许用它：两边共用一处，换算错了会一起错。不解析 XML，不决定部件去留。
//! 重名、大小写、名字对不上时怎么找，三家的容忍程度不同，留在各家（`docs/decisions.md`「OPC 底层」）。

use std::io::{self, Cursor, Read, Seek, Write};

use zip::read::ZipFile;
use zip::result::{ZipError, ZipResult};
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, DateTime, ZipArchive, ZipWriter};

/// 读一个部件没成功。`source()` 是底层的原话，只进日志。
#[derive(Debug)]
pub enum Error {
    /// 定位、打开条目失败（加了密、压缩方式不支持也在这里）
    Zip(ZipError),
    /// 解压到一半坏了
    Io(io::Error),
    /// 声明的大小或真解压出来的字节超过上限
    TooLarge,
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Error::Zip(_) => "压缩包里的部件打不开",
            Error::Io(_) => "部件解压失败",
            Error::TooLarge => "部件解压后超过上限",
        })
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::Zip(e) => Some(e),
            Error::Io(e) => Some(e),
            Error::TooLarge => None,
        }
    }
}

// ---------- 路径 ----------

/// `..` 多得越过了包根怎么办。
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum AboveRoot {
    /// 停在根，接着走后面的
    Clamp,
    /// 算指空
    Reject,
}

/// 部件所在的目录，带结尾的 `/`；在根上的是空串。
pub fn dir_of(part: &str) -> &str {
    part.rfind('/').map_or("", |i| &part[..=i])
}

/// 部件的关系文件；空串（整个包）是 `_rels/.rels`。
pub fn rels_of(owner: &str) -> String {
    let dir = dir_of(owner);
    format!("{dir}_rels/{}.rels", &owner[dir.len()..])
}

/// 内部关系的 Target → 包里的名字，不带开头的 `/`。`base` 是所属部件的 [`dir_of`]；`/` 开头的从根算。
/// 百分号转义、大小写、片段（`#…`）都原样留着。
pub fn resolve(base: &str, target: &str, above: AboveRoot) -> Option<String> {
    let base = if target.starts_with('/') { "" } else { base };
    let mut parts = vec![];
    for piece in base.split('/').chain(target.split('/')) {
        match piece {
            "" | "." => {}
            ".." => {
                if parts.pop().is_none() && above == AboveRoot::Reject {
                    return None;
                }
            }
            piece => parts.push(piece),
        }
    }
    Some(parts.join("/"))
}

/// 从部件 `owner` 指到部件 `target` 的相对写法；不转义。
pub fn relative(owner: &str, target: &str) -> String {
    let (from, to) = (dir_of(owner), dir_of(target));
    let same: Vec<_> = from
        .split_terminator('/')
        .zip(to.split_terminator('/'))
        .take_while(|(a, b)| a == b)
        .map(|(a, _)| a.len() + 1)
        .collect();
    let up = from.matches('/').count() - same.len();
    "../".repeat(up) + &target[same.iter().sum::<usize>()..]
}

/// 照原样找不到部件时再试的名字：百分号转义解一次。没有转义、转义坏了、不是 UTF-8、会解出新的路径层级
/// （`/`、`\`、`.`、`..`）或 NUL 的都是 `None`。
pub fn decoded_name(name: &str) -> Option<String> {
    if !name.contains('%') {
        return None;
    }
    let pieces: Option<Vec<String>> = name.split('/').map(decoded_piece).collect();
    Some(pieces?.join("/"))
}

fn decoded_piece(piece: &str) -> Option<String> {
    let mut out = Vec::with_capacity(piece.len());
    let mut bytes = piece.bytes();
    while let Some(b) = bytes.next() {
        if b == b'%' {
            let mut hex = || char::from(bytes.next()?).to_digit(16);
            out.push((hex()? * 16 + hex()?) as u8);
        } else {
            out.push(b);
        }
    }
    let piece = String::from_utf8(out).ok()?;
    let safe = !piece.contains(['/', '\\', '\0']) && piece != "." && piece != "..";
    safe.then_some(piece)
}

// ---------- 限量解压 ----------

struct Limited<R> {
    inner: R,
    left: u64,
}

impl<R: Read> Read for Limited<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        // 正好读到上限的再探一个字节：到头了（顺便让 ZIP 核对 CRC）还是超了
        if self.left == 0 {
            return match self.inner.read(&mut [0])? {
                0 => Ok(0),
                _ => Err(io::Error::other(Error::TooLarge)),
            };
        }
        let most = usize::try_from(self.left).map_or(buf.len(), |left| left.min(buf.len()));
        let n = self.inner.read(&mut buf[..most])?;
        self.left -= n as u64;
        Ok(n)
    }
}

/// 边解压边读第 `index` 个条目，解出的字节超过 `limit` 就报错（用 [`too_large`] 认）：声明的大小可能是假的。
pub fn reader<R: Read + Seek>(
    zip: &mut ZipArchive<R>,
    index: usize,
    limit: u64,
) -> Result<impl Read + '_, Error> {
    let inner = zip.by_index(index).map_err(Error::Zip)?;
    if inner.size() > limit {
        return Err(Error::TooLarge);
    }
    Ok(Limited { inner, left: limit })
}

/// 这个错是不是 [`reader`] 报的超限（quick-xml 这类会把读的错包一层再交回来）。
pub fn too_large(error: &io::Error) -> bool {
    let inner = error.get_ref().and_then(|e| e.downcast_ref());
    matches!(inner, Some(Error::TooLarge))
}

/// 整件解压，不照声明的大小预先分配。
pub fn read<R: Read + Seek>(
    zip: &mut ZipArchive<R>,
    index: usize,
    limit: u64,
) -> Result<Vec<u8>, Error> {
    let mut out = Vec::new();
    match reader(zip, index, limit)?.read_to_end(&mut out) {
        Ok(_) => Ok(out),
        Err(e) if too_large(&e) => Err(Error::TooLarge),
        Err(e) => Err(Error::Io(e)),
    }
}

// ---------- 写包 ----------

/// 照调用的先后写一个新包；同样的内容、先后，写出来逐字节一样（时间固定 1980-01-01）。
pub struct Writer(ZipWriter<Cursor<Vec<u8>>>);

impl Default for Writer {
    fn default() -> Self {
        Writer(ZipWriter::new(Cursor::new(Vec::new())))
    }
}

impl Writer {
    pub fn new() -> Self {
        Self::default()
    }

    /// 原样拷 `by_index_raw` 取的条目：不解压、不重新压缩，时间、压缩方式照旧。
    pub fn copy<R: Read>(&mut self, file: ZipFile<'_, R>) -> ZipResult<()> {
        self.0.raw_copy_file(file)
    }

    /// 同 [`Writer::copy`]，换个名字。
    pub fn copy_as<R: Read>(&mut self, file: ZipFile<'_, R>, name: &str) -> ZipResult<()> {
        self.0.raw_copy_file_rename(file, name)
    }

    /// 写一个部件（Deflate）。`level` 不给用默认的一档。
    pub fn put(&mut self, name: &str, data: &[u8], level: Option<i64>) -> ZipResult<()> {
        let options = SimpleFileOptions::default()
            .last_modified_time(DateTime::default())
            .compression_method(CompressionMethod::Deflated)
            .compression_level(level);
        self.0.start_file(name, options)?;
        Ok(self.0.write_all(data)?)
    }

    pub fn finish(self) -> ZipResult<Vec<u8>> {
        Ok(self.0.finish()?.into_inner())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 声明的大小不可信时靠它：正好读到上限不算超，多一个字节就报，提前停的不受影响。
    #[test]
    fn limited_reads_stop_at_the_limit() {
        let limited = |left| Limited {
            inner: &b"abcdef"[..],
            left,
        };
        let mut all = vec![];
        assert_eq!(limited(6).read_to_end(&mut all).unwrap(), 6);
        assert!(too_large(&limited(5).read_to_end(&mut all).unwrap_err()));
        let mut part = limited(5);
        part.read_exact(&mut [0; 5]).unwrap();
        assert_eq!(part.read(&mut []).unwrap(), 0);
        assert!(too_large(&part.read(&mut [0; 9]).unwrap_err()));
        assert!(!too_large(&io::Error::other("别的")));
    }
}
