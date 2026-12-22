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
        | "svg" | "ico" | "avif" => other(OtherFormat::Image),
        "mp3" | "m4a" | "m4b" | "aac" | "wav" | "flac" | "ogg" | "oga" | "opus" | "aiff"
        | "amr" | "wma" => other(OtherFormat::Audio),
        "mp4" | "m4v" | "mov" | "mkv" | "avi" | "webm" => other(OtherFormat::Video),
        _ => None,
    }
}

/// 看开头：PDF、RTF、EPUB、HTML、常见图片、录音和视频。
fn sniff(head: &[u8]) -> Option<Result<Format, Error>> {
    if head.starts_with(b"%PDF-") {
        return Some(Err(Error::OtherEngine(OtherFormat::Pdf)));
    }
    if head.starts_with(b"\x89PNG")
        || head.starts_with(b"\xFF\xD8\xFF")
        || head.starts_with(b"GIF8")
        || head.starts_with(b"II*\0")
        || head.starts_with(b"MM\0*")
    {
        return Some(Err(Error::OtherEngine(OtherFormat::Image)));
    }
    if let Some(media) = media(head) {
        return Some(Err(Error::OtherEngine(media)));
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

/// 录音、视频，和同一种容器里的图片（HEIC、AVIF 也是 `ftyp`，WebP 也是 `RIFF`）。
fn media(head: &[u8]) -> Option<OtherFormat> {
    use OtherFormat::{Audio, Image, Video};
    if head.starts_with(b"RIFF") {
        return match head.get(8..12)? {
            b"WAVE" => Some(Audio),
            b"WEBP" => Some(Image),
            b"AVI " => Some(Video),
            _ => None,
        };
    }
    if head.get(4..8) == Some(b"ftyp") {
        let size = u32::from_be_bytes(head.get(..4)?.try_into().ok()?) as usize;
        let picture = |b: &[u8]| {
            matches!(
                b,
                b"heic"
                    | b"heix"
                    | b"heim"
                    | b"heis"
                    | b"hevc"
                    | b"hevx"
                    | b"mif1"
                    | b"msf1"
                    | b"avif"
                    | b"avis"
                    | b"crx "
            )
        };
        let major = head.get(8..12)?;
        let others = head.get(16..size.min(head.len())).unwrap_or(&[]);
        return Some(match major {
            b"M4A " | b"M4B " | b"M4P " => Audio,
            _ if picture(major) || others.chunks(4).any(picture) => Image,
            _ => Video,
        });
    }
    // ID3v2 的版本号在 2–4，文字里的「ID3」后面不会是控制字符
    if head.starts_with(b"ID3") && matches!(head.get(3..5), Some([2..=4, _]))
        || head.starts_with(b"fLaC\0")
        || head.starts_with(b"OggS\0")
        || mpeg_frame(head)
    {
        return Some(Audio);
    }
    head.starts_with(b"\x1A\x45\xDF\xA3").then_some(Video)
}

/// 没有 ID3 的 MP3、AAC（ADTS）：第一帧的帧头。UTF-16 的 BOM（FF FE）落在 Layer I 上，不收。
fn mpeg_frame(head: &[u8]) -> bool {
    let &[0xFF, b, c, ..] = head else {
        return false;
    };
    let mp3 = b & 0xE0 == 0xE0
        && b & 0x18 != 0x08
        && matches!(b & 0x06, 0x02 | 0x04)
        && !matches!(c >> 4, 0 | 15)
        && c & 0x0C != 0x0C;
    let aac = b & 0xF6 == 0xF0 && (c >> 2) & 0x0F < 13;
    mp3 || aac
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
        for (head, want) in [
            (&b"ID3\x03\0\0\0\0\0\0"[..], OtherFormat::Audio),
            (b"\xFF\xFB\x90\x64\0", OtherFormat::Audio),
            (b"\xFF\xF1\x50\x80\0", OtherFormat::Audio),
            (b"RIFF\x24\0\0\0WAVEfmt ", OtherFormat::Audio),
            (b"fLaC\0\0\0\x22", OtherFormat::Audio),
            (b"OggS\0\x02", OtherFormat::Audio),
            (
                b"\0\0\0\x1cftypM4A \0\0\0\0M4A mp42isom",
                OtherFormat::Audio,
            ),
            (b"\0\0\0\x18ftypmp42\0\0\0\0isommp42", OtherFormat::Video),
            (b"\0\0\0\x14ftypqt  \0\0\0\0qt  ", OtherFormat::Video),
            (b"\0\0\0\x18ftypheic\0\0\0\0mif1heic", OtherFormat::Image),
            (b"\0\0\0\x18ftypmif1\0\0\0\0mif1avif", OtherFormat::Image),
            (
                b"\0\0\0\x1cftypavif\0\0\0\0avifmif1miaf",
                OtherFormat::Image,
            ),
            (b"RIFF\x24\0\0\0WEBPVP8 ", OtherFormat::Image),
        ] {
            assert_eq!(
                detect(Some("noext"), head),
                Err(Error::OtherEngine(want)),
                "{head:?}"
            );
        }
        // UTF-16 的 BOM 和帧头的开头像；提到这些名字的文字还是文字
        for head in [
            &b"\xFF\xFEa\0b\0"[..],
            b"\xFF\xFE\x90\x64",
            b"ID3 tags explained",
            b"RIFF, WAVE and more",
            b"fLaC is a codec",
        ] {
            assert_eq!(detect(Some("noext"), head), Ok(Format::Text), "{head:?}");
        }
        // 以点开头的文件名没有扩展名
        assert_eq!(detect(Some(".bashrc"), b"export A=1"), Ok(Format::Text));
        assert_eq!(
            detect(Some("feed.xml"), b"<?xml version=\"1.0\"?>"),
            Ok(Format::Text)
        );
    }
}
