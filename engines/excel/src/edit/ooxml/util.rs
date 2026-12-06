//! 小工具：读部件（按真解压的字节卡上限）、`_xHHHH_` 转义、属性串、拒绝原因的写法。
use super::*;

/// 规划和写出的内部函数用字符串交回拒绝原因，取消也走这条路；入口处再查一次 `Cancel`，换成
/// `Error::Cancelled`。所以这里不直接用 `Cancel::check`。
pub(super) fn check_cancel(cancel: Option<&Cancel>) -> Result<(), String> {
    if cancel.is_some_and(Cancel::is_cancelled) {
        return Err("操作已取消".into());
    }
    Ok(())
}

pub(super) fn bad() -> String {
    "工作簿里有读不懂的 XML，不能这样改".into()
}

pub(super) fn tail_bad(sheet: &str) -> String {
    format!("表「{sheet}」的条件格式、数据验证或超链接的范围认不出，不能增删行")
}

pub(super) fn too_large(max: u64) -> Error {
    Error::TooLarge {
        limit_mb: max / (1024 * 1024),
    }
}

/// 解压一个部件，按真解压出来的字节数卡上限（ZIP 头里写的大小可能是假的）。
pub(super) fn read_part(data: &[u8], name: &str, max: u64) -> crate::Result<Option<String>> {
    let damaged = Error::Damaged { part: "工作簿" };
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(data)).map_err(|_| damaged.clone())?;
    let f = match zip.by_name(name) {
        Ok(file) => file,
        Err(zip::result::ZipError::FileNotFound) => return Ok(None),
        Err(_) => return Err(damaged),
    };
    if f.size() > max {
        return Err(too_large(max));
    }
    let mut bytes = Vec::new();
    crate::xlsx::Limited {
        inner: f,
        left: max,
    }
    .read_to_end(&mut bytes)
    .map_err(|e| {
        if crate::xlsx::is_too_large(&e) {
            too_large(max)
        } else {
            damaged.clone()
        }
    })?;
    String::from_utf8(bytes).map(Some).map_err(|_| damaged)
}

#[cfg(test)]
pub(super) fn part(data: &[u8], name: &str) -> crate::Result<Option<String>> {
    read_part(data, name, Limits::default().max_part)
}

pub(super) fn raw_attrs(e: &BytesStart, skip: &[&str]) -> String {
    let mut out = String::new();
    for a in e.attributes().flatten() {
        let key = a.key.as_ref().to_string();
        if !skip.contains(&key.as_str()) {
            out.push_str(&format!(" {key}=\"{}\"", a.value.replace('"', "&quot;")));
        }
    }
    out
}

/// 去掉 `raw_attrs` 写出的属性串里的几个属性（按本地名）。
pub(super) fn without_keys(attrs: &str, keys: &[&str]) -> String {
    let mut out = String::new();
    let mut rest = attrs;
    while let Some(eq) = rest.find("=\"") {
        let Some(close) = rest[eq + 2..].find('"').map(|i| eq + 2 + i + 1) else {
            break;
        };
        let key = rest[..eq].trim();
        let local = key.rsplit(':').next().unwrap_or(key);
        if !keys.contains(&local) {
            out.push_str(&rest[..close]);
        }
        rest = &rest[close..];
    }
    out.push_str(rest);
    out
}
