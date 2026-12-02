//! 垫片：旧代码 `use` 到的几个小函数，从原处原样复制（Pomelo b35b3f6）。
#![allow(clippy::all, dead_code)]

/// Pomelo `youzi/word.rs`
pub(crate) fn attr(e: &quick_xml::events::BytesStart, key: &str) -> Option<String> {
    e.attributes().flatten().find(|a| AsRef::<str>::as_ref(&a.key.local_name()) == key).and_then(|a| quick_xml::escape::unescape(&a.value).ok().map(|v| v.to_string()))
}

/// Pomelo `youzi/word.rs`
pub(crate) fn esc(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;")
}

/// Pomelo `modules/common.rs`
pub fn days_from_civil(y: i64, m: u32, d: u32) -> i64 {
    let y = y - (m <= 2) as i64;
    let era = y.div_euclid(400);
    let yoe = y.rem_euclid(400);
    let mp = (m as i64 + 9) % 12;
    let doy = (153 * mp + 2) / 5 + d as i64 - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Pomelo `modules/common.rs`
pub fn civil_from_days(n: i64) -> (i64, u32, u32) {
    let z = n + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z.rem_euclid(146_097);
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (yoe + era * 400 + (m <= 2) as i64, m, d)
}

/// Pomelo `youzi/context.rs`
pub fn is_wide(c: char) -> bool {
    matches!(c as u32, 0x2E80..=0x9FFF | 0xAC00..=0xD7AF | 0xF900..=0xFAFF | 0xFE30..=0xFE4F | 0xFF00..=0xFFEF | 0x20000..=0x3FFFF)
}

/// Pomelo `youzi/context.rs`
pub fn estimate(text: &str) -> i64 {
    let (mut wide, mut other) = (0i64, 0i64);
    for c in text.chars() {
        if is_wide(c) {
            wide += 1;
        } else {
            other += 1;
        }
    }
    wide + (other + 2) / 3 + 1
}

/// Pomelo `youzi/files.rs`
pub fn decode(data: &[u8]) -> Result<String, String> {
    let bad = || "无法识别文件文字，请将文本另存为 UTF-8 后再添加".to_string();
    let text = if data.starts_with(&[0xFF, 0xFE]) || data.starts_with(&[0xFE, 0xFF]) {
        let le = data[0] == 0xFF;
        let units: Vec<u16> = data[2..].chunks_exact(2).map(|c| if le { u16::from_le_bytes([c[0], c[1]]) } else { u16::from_be_bytes([c[0], c[1]]) }).collect();
        String::from_utf16(&units).map_err(|_| bad())?
    } else {
        String::from_utf8(data.to_vec()).map_err(|_| bad())?
    };
    if text.contains('\0') {
        return Err(bad());
    }
    Ok(text.replace("\r\n", "\n").replace('\r', "\n").trim_start_matches('\u{feff}').to_string())
}
