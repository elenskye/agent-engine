//! 按内容认格式（扩展名只在内容说不清时参考：CSV）。

use crate::error::{Error, Result};
use serde::Serialize;
use std::io::{Cursor, Read};

/// 表格文件的格式。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Format {
    Xlsx,
    /// 带宏的 .xlsx：宏只原样保留，从不执行。
    Xlsm,
    Xls,
    Xlsb,
    Ods,
    Csv,
    Numbers,
    /// Excel 2003 的 XML 表格（SpreadsheetML，常被存成 .xls 或 .xml）。
    Xml2003,
}

impl Format {
    /// 给人看的名字：`.xlsx`。
    pub fn label(self) -> &'static str {
        match self {
            Format::Xlsx => ".xlsx",
            Format::Xlsm => ".xlsm",
            Format::Xls => ".xls",
            Format::Xlsb => ".xlsb",
            Format::Ods => ".ods",
            Format::Csv => "CSV",
            Format::Numbers => ".numbers",
            Format::Xml2003 => "Excel 2003 XML 表格",
        }
    }
}

const OLE: &[u8] = &[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];

/// 认格式。加了密码的 .xlsx（一个带 `EncryptedPackage` 的 OLE 文件）报 `Locked`。
pub fn sniff(bytes: &[u8], name: &str) -> Result<Format> {
    if bytes.starts_with(b"PK\x03\x04") || bytes.starts_with(b"PK\x05\x06") {
        return zip_format(bytes);
    }
    if bytes.starts_with(OLE) {
        if has_utf16(bytes, "EncryptedPackage") {
            return Err(Error::Locked);
        }
        if has_utf16(bytes, "Workbook") || has_utf16(bytes, "Book") {
            return Ok(Format::Xls);
        }
        return Err(Error::NotSpreadsheet);
    }
    let ext = name
        .rsplit_once('.')
        .map(|(_, e)| e.to_ascii_lowercase())
        .unwrap_or_default();
    // 文字开头的：Excel 2003 的 XML 表格；冒充 .xls 的网页（国内不少网站下载的「.xls」其实是这两种）
    let head = text_head(bytes);
    if head.starts_with('<')
        && (head.contains("urn:schemas-microsoft-com:office:spreadsheet")
            || head.contains("progid=\"excel.sheet\""))
        && !head.contains("<html")
    {
        return Ok(Format::Xml2003);
    }
    if is_web_page(&head) {
        return Err(Error::WebPage);
    }
    if matches!(ext.as_str(), "csv" | "tsv") && !bytes.is_empty() {
        return Ok(Format::Csv);
    }
    Err(Error::NotSpreadsheet)
}

/// 开头 4 KB 的字（小写、去掉前面的空白和 BOM；UTF-16 的照 BOM 解）。
fn text_head(bytes: &[u8]) -> String {
    let head = &bytes[..bytes.len().min(4096)];
    let text = match encoding_rs::Encoding::for_bom(head) {
        Some((enc, bom)) => enc.decode_without_bom_handling(&head[bom..]).0.into_owned(),
        None => String::from_utf8_lossy(head).into_owned(),
    };
    text.trim_start().to_lowercase()
}

/// 网页：`<!doctype html>`、`<html>`，或开头就是 `<table>` / `<meta>` 这类标签；存成「单个文件网页」的 .mht。
fn is_web_page(head: &str) -> bool {
    if head.starts_with("mime-version:") && head.contains("multipart/related") {
        return true;
    }
    if !head.starts_with('<') {
        return false;
    }
    head.starts_with("<!doctype html")
        || head.contains("<html")
        || ["<table", "<meta", "<head", "<body", "<style", "<div"]
            .iter()
            .any(|t| head.starts_with(t))
}

fn zip_format(bytes: &[u8]) -> Result<Format> {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes))
        .map_err(|_| Error::Damaged { part: "压缩包" })?;
    let names: Vec<String> = zip.file_names().flatten().map(|n| n.to_string()).collect();
    let has = |n: &str| names.iter().any(|x| x.eq_ignore_ascii_case(n));
    if let Ok(mut f) = zip.by_name("mimetype") {
        let mut m = String::new();
        let _ = f.by_ref().take(200).read_to_string(&mut m);
        if m.trim() == "application/vnd.oasis.opendocument.spreadsheet" {
            return Ok(Format::Ods);
        }
        return Err(Error::NotSpreadsheet);
    }
    if names
        .iter()
        .any(|n| n.starts_with("Index/") && n.ends_with(".iwa"))
        || has("Index.zip")
    {
        return Ok(Format::Numbers);
    }
    let types = text_of(&mut zip, "[Content_Types].xml");
    if names.iter().any(|n| n.ends_with("workbook.bin"))
        || types.contains("sheet.binary.macroEnabled")
        || types.contains("ms-excel.sheet.binary")
    {
        return Ok(Format::Xlsb);
    }
    let excel = types.contains("spreadsheetml")
        || types.contains("ms-excel")
        || names.iter().any(|n| n.starts_with("xl/"));
    if !excel {
        return Err(Error::NotSpreadsheet);
    }
    if types.contains("macroEnabled") || names.iter().any(|n| n.ends_with("vbaProject.bin")) {
        return Ok(Format::Xlsm);
    }
    Ok(Format::Xlsx)
}

fn text_of(zip: &mut zip::ZipArchive<Cursor<&[u8]>>, name: &str) -> String {
    let mut out = String::new();
    if let Ok(f) = zip.by_name(name) {
        let _ = f.take(4 * 1024 * 1024).read_to_string(&mut out);
    }
    out
}

/// OLE 目录里的名字是 UTF-16 LE。
fn has_utf16(bytes: &[u8], name: &str) -> bool {
    let needle: Vec<u8> = name.encode_utf16().flat_map(u16::to_le_bytes).collect();
    bytes.windows(needle.len()).any(|w| w == needle.as_slice())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn by_content() {
        assert_eq!(sniff(b"", "a.xlsx"), Err(Error::NotSpreadsheet));
        assert_eq!(sniff(b"a,b\n1,2\n", "a.csv"), Ok(Format::Csv));
        assert_eq!(sniff(b"a,b\n1,2\n", "a.txt"), Err(Error::NotSpreadsheet));
        assert_eq!(
            sniff(b"PK\x03\x04broken", "a.xlsx"),
            Err(Error::Damaged { part: "压缩包" })
        );
        let mut ole = OLE.to_vec();
        ole.extend("EncryptedPackage".encode_utf16().flat_map(u16::to_le_bytes));
        assert_eq!(sniff(&ole, "a.xlsx"), Err(Error::Locked));
        let mut xls = OLE.to_vec();
        xls.extend("Workbook".encode_utf16().flat_map(u16::to_le_bytes));
        assert_eq!(sniff(&xls, "a.xls"), Ok(Format::Xls));
        assert_eq!(sniff(OLE, "a.doc"), Err(Error::NotSpreadsheet));
        // 冒充 .xls 的网页、Excel 2003 的 XML
        for page in [
            &b"<html><head><meta charset=gb2312></head><table><tr><td>1</td></tr></table>"[..],
            b"\xEF\xBB\xBF\r\n<!DOCTYPE html><html></html>",
            b"<table border=1><tr><td>a</td></tr></table>",
            b"MIME-Version: 1.0\r\nContent-Type: multipart/related; boundary=\"x\"\r\n",
            b"<?xml version=\"1.0\"?><html xmlns:x=\"urn:schemas-microsoft-com:office:excel\" xmlns=\"urn:schemas-microsoft-com:office:spreadsheet\">",
        ] {
            assert_eq!(sniff(page, "报表.xls"), Err(Error::WebPage), "{}", String::from_utf8_lossy(page));
        }
        let xml = b"<?xml version=\"1.0\"?>\n<?mso-application progid=\"Excel.Sheet\"?>\n<Workbook xmlns=\"urn:schemas-microsoft-com:office:spreadsheet\">";
        assert_eq!(sniff(xml, "a.xls"), Ok(Format::Xml2003));
        assert_eq!(sniff(b"<a,b>\n1,2", "a.csv"), Ok(Format::Csv));
    }
}
