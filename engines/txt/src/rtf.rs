//! RTF（只在 macOS）：借系统的 `textutil` 转成纯文字，一行一段，位置是转出来的文字的行号（`docs/design.md` §3.5）。
//!
//! 字节从标准输入交给 `/usr/bin/textutil`，不写临时文件；一次性子进程，经 `engine_core::process` 起，等的时候查取消，取消就杀掉。
//! 只交文字，不留粗体、颜色。选 textutil 不选 AppKit 的理由见 `docs/decisions.md`「RTF 用系统的 textutil」。

use crate::{Document, Error, Options};

#[cfg(target_os = "macos")]
pub(crate) fn read(bytes: &[u8], opts: &Options) -> Result<Document, Error> {
    use crate::text::{line_count, lines_as_paragraphs};
    use crate::{Format, Meta};

    opts.cancel.check()?;
    let raw = sys::textutil(bytes, &opts.cancel)?;
    let text = raw.replace("\r\n", "\n").replace('\r', "\n");
    let text = text.strip_prefix('\u{feff}').unwrap_or(&text);
    // textutil 把每个 RTF 段落写成一行、段之间不空行：一行一段
    let units = lines_as_paragraphs(text, &opts.cancel)?;
    let meta = Meta {
        bytes: bytes.len() as u64,
        lines: line_count(text),
        ..Meta::default()
    };
    Ok(Document {
        format: Format::Rtf,
        meta,
        outline: vec![],
        units,
    })
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn read(_bytes: &[u8], _opts: &Options) -> Result<Document, Error> {
    Err(Error::Unsupported("RTF 只在 macOS 上能读"))
}

#[cfg(target_os = "macos")]
mod sys {
    use engine_core::process::{self, Run, Stopped};
    use std::process::Command;

    use crate::{Cancel, Error};

    const TEXTUTIL: &str = "/usr/bin/textutil";

    /// RTF 字节 → 文字（让 textutil 写 UTF-16）。textutil 读坏文件时退出码也是 0，只在 stderr 写一句，所以「没有输出、stderr 有话」算坏了。
    pub(super) fn textutil(bytes: &[u8], cancel: &Cancel) -> Result<String, Error> {
        cancel.check()?;
        let mut command = Command::new(TEXTUTIL);
        command.args([
            "-stdin",
            "-format",
            "rtf",
            "-convert",
            "txt",
            "-encoding",
            "UTF-16",
            "-stdout",
        ]);
        let run = Run {
            input: Some(bytes),
            cancel: Some(cancel),
            ..Run::default()
        };
        let done = process::run(&mut command, &run).map_err(|stopped| match stopped {
            Stopped::Spawn(_) => Error::Unsupported("没找到系统的 textutil"),
            Stopped::Cancelled { .. } | Stopped::TimedOut { .. } => Error::Cancelled,
            Stopped::Wait(e) => e.into(),
        })?;
        let (status, out, err) = (done.status, done.stdout, done.stderr);
        if !status.success() || (out.is_empty() && !err.iter().all(u8::is_ascii_whitespace)) {
            return Err(Error::Damaged);
        }
        // UTF-16 能装下 RTF 里没配对的代理（`\u-10187`），UTF-8 装不下、textutil 会直接失败；没配对的换成替换符
        let le = !out.starts_with(&[0xFE, 0xFF]);
        let body = out
            .strip_prefix(&[0xFF, 0xFE])
            .or_else(|| out.strip_prefix(&[0xFE, 0xFF]))
            .unwrap_or(&out);
        let units: Vec<u16> = body
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| {
                if le {
                    u16::from_le_bytes([c[0], c[1]])
                } else {
                    u16::from_be_bytes([c[0], c[1]])
                }
            })
            .collect();
        Ok(String::from_utf16_lossy(&units))
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn converts_and_reports_damage() {
            let rtf = b"{\\rtf1\\ansi\\ansicpg936 Hello\\par \\'d6\\'d0\\'ce\\'c4\\par}";
            assert_eq!(
                textutil(rtf, &Cancel::new()).unwrap(),
                "Hello\n\u{4e2d}\u{6587}\n"
            );
            assert_eq!(
                textutil(b"not rtf at all", &Cancel::new()),
                Err(Error::Damaged)
            );
            assert_eq!(textutil(b"{\\rtf1}", &Cancel::new()).unwrap(), "");
        }

        #[test]
        fn unpaired_surrogates_do_not_break_it() {
            // pandoc 的 test/rtf/unicode.rtf 里有没配对的 \u-10187；textutil 写 UTF-8 会失败
            let rtf = b"{\\rtf1\\ansi \\uc1\\u-10187 ?unpaired\\par}";
            assert_eq!(textutil(rtf, &Cancel::new()).unwrap(), "\u{fffd}unpaired\n");
        }

        #[test]
        fn cancel_kills_the_process() {
            let c = Cancel::new();
            c.cancel();
            assert_eq!(textutil(b"{\\rtf1 x}", &c), Err(Error::Cancelled));
        }
    }
}
