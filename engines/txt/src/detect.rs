//! 认格式：先看扩展名，认不出再看开头（`docs/decisions.md`「认格式」）。

use crate::{Error, Format, OtherFormat};

/// 按文件名和开头的字节认格式。
///
/// 归别的引擎的报 `OtherEngine`（App 可以据此把 `.html` 路由给 engine-web）；扩展名认不出、开头也认不出的当纯文本，
/// 是不是真的文字、什么编码，读的时候再看。
pub fn detect(name: Option<&str>, head: &[u8]) -> Result<Format, Error> {
    if let Some(known) = name.and_then(extension).and_then(|ext| by_extension(&ext)) {
        return known;
    }
    sniff(head).unwrap_or(Ok(Format::Text))
}

fn extension(name: &str) -> Option<String> {
    let base = name.rsplit(['/', '\\']).next().unwrap_or(name);
    let (stem, ext) = base.rsplit_once('.')?;
    (!stem.is_empty() && !ext.is_empty()).then(|| ext.to_ascii_lowercase())
}

fn by_extension(ext: &str) -> Option<Result<Format, Error>> {
    let other = |f| Some(Err(Error::OtherEngine(f)));
    match ext {
        "txt" | "text" => Some(Ok(Format::Text)),
        "md" | "markdown" | "mdown" | "mkd" | "mkdn" | "mdwn" => Some(Ok(Format::Markdown)),
        "srt" | "vtt" => Some(Ok(Format::Subtitles)),
        "rtf" => Some(Ok(Format::Rtf)),
        "epub" => Some(Ok(Format::Epub)),
        "html" | "htm" | "xhtml" | "xht" | "shtml" | "mht" | "mhtml" => other(OtherFormat::Html),
        "pdf" => other(OtherFormat::Pdf),
        "doc" | "docx" | "docm" | "dot" | "dotx" | "dotm" | "odt" | "pages" | "wps" => {
            other(OtherFormat::Word)
        }
        "xls" | "xlsx" | "xlsm" | "xlsb" | "xltx" | "ods" | "numbers" | "csv" | "tsv" | "et" => {
            other(OtherFormat::Sheet)
        }
        "ppt" | "pptx" | "pptm" | "pps" | "ppsx" | "potx" | "odp" | "key" | "dps" => {
            other(OtherFormat::Slides)
        }
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "heic" | "heif" | "tif" | "tiff" | "bmp"
        | "svg" | "ico" => other(OtherFormat::Image),
        _ => None,
    }
}

/// 看开头：PDF、RTF、EPUB、HTML、常见图片。
fn sniff(head: &[u8]) -> Option<Result<Format, Error>> {
    if head.starts_with(b"%PDF-") {
        return Some(Err(Error::OtherEngine(OtherFormat::Pdf)));
    }
    if head.starts_with(b"\x89PNG")
        || head.starts_with(b"\xFF\xD8\xFF")
        || head.starts_with(b"GIF8")
    {
        return Some(Err(Error::OtherEngine(OtherFormat::Image)));
    }
    if head.starts_with(b"PK\x03\x04")
        && head.get(30..38) == Some(b"mimetype")
        && head.get(38..58) == Some(b"application/epub+zip")
    {
        return Some(Ok(Format::Epub));
    }
    let text = head.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(head);
    let start = text
        .iter()
        .position(|b| !b.is_ascii_whitespace())
        .unwrap_or(text.len());
    let text = &text[start..];
    if text.starts_with(b"{\\rtf") {
        return Some(Ok(Format::Rtf));
    }
    let lower = text[..text.len().min(32)].to_ascii_lowercase();
    if lower.starts_with(b"<!doctype html") || lower.starts_with(b"<html") {
        return Some(Err(Error::OtherEngine(OtherFormat::Html)));
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn by_extension_first() {
        assert_eq!(detect(Some("a/b/Notes.MD"), b""), Ok(Format::Markdown));
        assert_eq!(detect(Some("movie.srt"), b""), Ok(Format::Subtitles));
        assert_eq!(
            detect(Some("x.csv"), b""),
            Err(Error::OtherEngine(OtherFormat::Sheet))
        );
        assert_eq!(
            detect(Some("x.htm"), b""),
            Err(Error::OtherEngine(OtherFormat::Html))
        );
        // .txt 不看内容
        assert_eq!(detect(Some("x.txt"), b"<html>"), Ok(Format::Text));
    }

    #[test]
    fn unknown_extensions_are_sniffed_then_text() {
        assert_eq!(detect(Some("server.log"), b"2026 start"), Ok(Format::Text));
        assert_eq!(
            detect(Some("noext"), b"\n  <!DOCTYPE HTML>"),
            Err(Error::OtherEngine(OtherFormat::Html))
        );
        assert_eq!(
            detect(None, b"%PDF-1.7"),
            Err(Error::OtherEngine(OtherFormat::Pdf))
        );
        assert_eq!(detect(Some("doc.data"), b"{\\rtf1\\ansi"), Ok(Format::Rtf));
        // 以点开头的文件名没有扩展名
        assert_eq!(detect(Some(".bashrc"), b"export A=1"), Ok(Format::Text));
        assert_eq!(
            detect(Some("feed.xml"), b"<?xml version=\"1.0\"?>"),
            Ok(Format::Text)
        );
    }
}
