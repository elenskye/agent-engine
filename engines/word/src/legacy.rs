//! 旧格式和苹果格式只读文字（`docs/decisions/0003`）。
//!
//! - .doc、.rtf、.odt：借系统的 `/usr/bin/textutil` 读成纯文字（macOS）。
//! - Pages：借装着的 Pages 导出成 .docx（AppleScript，导完关掉文稿；Pages 原来没开就退出），再用本引擎读。
//!   第一次用时系统会问要不要允许控制 Pages，由用户点；没装 Pages 报 `AppMissing`，没给权限报 `AutomationDenied`。
//! - .docx 不借系统，直接用 `Document::text`。
//! - [`open`]：认格式后打开，工具包的 `word_read`、`word_outline`、`word_find` 都从这里进（`decisions/0004`）。
//!
//! 字节接口先把文件写进临时目录（用完删掉）；`*_at` 接口直接用 App 给的本机路径（Pages 仍先复制一份，
//! 不让 Pages 碰原文件）。借系统的事都有时限，超时报 `Timeout`；`cancel` 了就杀掉进程、报 `Cancelled`
//! （Pages 那时可能还开着那份临时副本）。非 macOS 上除 .docx 以外都报 `Unsupported`。

use std::path::Path;

use engine_core::Cancel;
use engine_core::find::{Found, Query};

use crate::document::{Document, sniff};
use crate::error::{Error, Format, Result};
use crate::find::{Scope, WordLoc};
use crate::read::{self, ReadOptions, Reading};

/// 读出来的文字
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Text {
    pub format: Format,
    /// 一段一行（.docx 和 Pages 照 `Document::text`：表格一行一行、单元格用「 | 」隔开）
    pub text: String,
}

/// 读出文字：.docx、.doc、.rtf、.odt、Pages 都行。
pub fn text(bytes: &[u8], cancel: &Cancel) -> Result<Text> {
    match sniff(bytes) {
        Format::Docx => Ok(Text {
            format: Format::Docx,
            text: Document::open(bytes)?.text()?,
        }),
        Format::Encrypted => Err(Error::Locked),
        f @ (Format::Doc | Format::Rtf | Format::Odt) => {
            imp::textutil_bytes(bytes, f, cancel).map(|text| Text { format: f, text })
        }
        Format::Pages => docx_text(&pages_to_docx(bytes, cancel)?, Format::Pages),
        found => Err(Error::NotDocx { found }),
    }
}

/// 同 `text`，但直接用本机路径（textutil 读原文件，不复制）。文件夹式的 Pages 包也行。
pub fn text_at(path: &Path, cancel: &Cancel) -> Result<Text> {
    if path.is_dir() {
        return docx_text(&pages_to_docx_at(path, cancel)?, Format::Pages);
    }
    let bytes = std::fs::read(path).map_err(|e| Error::File(e.kind().to_string()))?;
    match sniff(&bytes) {
        f @ (Format::Doc | Format::Rtf | Format::Odt) => {
            imp::textutil_path(path, cancel).map(|text| Text { format: f, text })
        }
        _ => text(&bytes, cancel),
    }
}

/// Pages 文稿 → .docx 的字节（借装着的 Pages 导出）。
pub fn pages_to_docx(bytes: &[u8], cancel: &Cancel) -> Result<Vec<u8>> {
    match sniff(bytes) {
        Format::Pages => imp::pages_bytes(bytes, cancel),
        found => Err(Error::NotDocx { found }),
    }
}

/// 同 `pages_to_docx`，用本机路径（单个文件或文件夹式的包）。
pub fn pages_to_docx_at(path: &Path, cancel: &Cancel) -> Result<Vec<u8>> {
    imp::pages_path(path, cancel)
}

fn docx_text(docx: &[u8], format: Format) -> Result<Text> {
    Ok(Text {
        format,
        text: Document::open(docx)?.text()?,
    })
}

/// 认格式后打开的文件
#[derive(Clone)]
pub enum Opened {
    /// .docx（`format` 是 `Docx`），或 Pages 导出的 .docx（`format` 是 `Pages`，只能读，改了也回不到 Pages）
    Word { format: Format, doc: Document },
    /// .doc、.rtf、.odt：只有文字，一行一段
    Text(Text),
}

/// 认格式后打开：.docx 直接开，Pages 借 Pages 导出后开，.doc、.rtf、.odt 读成文字。别的报 `NotDocx`、`Locked`……
pub fn open(bytes: &[u8], cancel: &Cancel) -> Result<Opened> {
    match sniff(bytes) {
        Format::Pages => Ok(Opened::Word {
            format: Format::Pages,
            doc: Document::open(&pages_to_docx(bytes, cancel)?)?,
        }),
        f @ (Format::Doc | Format::Rtf | Format::Odt) => Ok(Opened::Text(Text {
            format: f,
            text: imp::textutil_bytes(bytes, f, cancel)?,
        })),
        Format::Encrypted => Err(Error::Locked),
        _ => Ok(Opened::Word {
            format: Format::Docx,
            doc: Document::open(bytes)?,
        }),
    }
}

/// 同 `open`，用本机路径（文件夹式的 Pages 包只能走这里）。
pub fn open_at(path: &Path, cancel: &Cancel) -> Result<Opened> {
    if path.is_dir() {
        return Ok(Opened::Word {
            format: Format::Pages,
            doc: Document::open(&pages_to_docx_at(path, cancel)?)?,
        });
    }
    let bytes = std::fs::read(path).map_err(|e| Error::File(e.kind().to_string()))?;
    match sniff(&bytes) {
        f @ (Format::Doc | Format::Rtf | Format::Odt) => Ok(Opened::Text(Text {
            format: f,
            text: imp::textutil_path(path, cancel)?,
        })),
        _ => open(&bytes, cancel),
    }
}

impl Opened {
    pub fn format(&self) -> Format {
        match self {
            Opened::Word { format, .. } => *format,
            Opened::Text(t) => t.format,
        }
    }

    /// .docx、Pages 导出的才有
    pub fn document(&self) -> Option<&Document> {
        match self {
            Opened::Word { doc, .. } => Some(doc),
            Opened::Text(_) => None,
        }
    }

    /// 按段落编号读（`Document::read`；只有文字的照 `read::from_text`）
    pub fn read(&self, opts: &ReadOptions) -> Result<Reading> {
        match self {
            Opened::Word { doc, .. } => doc.read(opts),
            Opened::Text(t) => read::from_text(&t.text, opts),
        }
    }

    /// 找（`Document::find`；只有文字的一行一段地找）
    pub fn find(&self, query: &Query, scope: &Scope, cancel: &Cancel) -> Result<Found<WordLoc>> {
        match self {
            Opened::Word { doc, .. } => doc.find(query, scope, cancel),
            Opened::Text(t) => {
                let all = read::from_text(&t.text, &ReadOptions::ALL)?;
                crate::find::find(&all, query, scope, cancel)
            }
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod imp {
    use super::*;

    fn unsupported() -> Error {
        Error::Unsupported("只有 macOS 能读 .doc、.rtf、.odt 和 Pages 文稿的文字".into())
    }

    pub fn textutil_bytes(_: &[u8], _: Format, _: &Cancel) -> Result<String> {
        Err(unsupported())
    }

    pub fn textutil_path(_: &Path, _: &Cancel) -> Result<String> {
        Err(unsupported())
    }

    pub fn pages_bytes(_: &[u8], _: &Cancel) -> Result<Vec<u8>> {
        Err(unsupported())
    }

    pub fn pages_path(_: &Path, _: &Cancel) -> Result<Vec<u8>> {
        Err(unsupported())
    }
}

#[cfg(target_os = "macos")]
mod imp {
    use super::*;

    use std::fs::File;
    use std::path::PathBuf;
    use std::process::{Command, Stdio};
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    const TEXTUTIL: &str = "/usr/bin/textutil";
    const OSASCRIPT: &str = "/usr/bin/osascript";
    const TEXTUTIL_LIMIT: Duration = Duration::from_secs(60);
    const PAGES_LIMIT: Duration = Duration::from_secs(120);

    /// 导出用的 AppleScript：路径从参数进来，不拼进脚本。Pages 原来没开，导完就退出。
    const EXPORT: &str = r#"on run argv
	set wasRunning to application id "com.apple.Pages" is running
	set src to POSIX file (item 1 of argv)
	set dst to POSIX file (item 2 of argv)
	tell application id "com.apple.Pages"
		set d to open src
		try
			export d to dst as Microsoft Word
		on error m number n
			close d saving no
			if not wasRunning then quit
			error m number n
		end try
		close d saving no
		if not wasRunning then quit
	end tell
	return "ok"
end run"#;

    /// 用 LaunchServices 找 Pages，不会弹「Pages 在哪」的对话框
    const FIND_PAGES: &str = r#"ObjC.import("AppKit"); var u = $.NSWorkspace.sharedWorkspace.URLForApplicationWithBundleIdentifier("com.apple.Pages"); u.isNil() ? "" : u.path.js"#;

    /// 临时目录，用完删掉
    pub(super) struct Scratch(PathBuf);

    impl Scratch {
        pub(super) fn new() -> Result<Scratch> {
            static N: AtomicUsize = AtomicUsize::new(0);
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_nanos())
                .unwrap_or(0);
            let dir = std::env::temp_dir().join(format!(
                "engine-word-{}-{nanos}-{}",
                std::process::id(),
                N.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&dir).map_err(|e| Error::Internal(format!("临时目录：{e}")))?;
            Ok(Scratch(dir))
        }

        pub(super) fn path(&self, name: &str) -> PathBuf {
            self.0.join(name)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    pub(super) struct Ran {
        pub ok: bool,
        pub stdout: String,
        pub stderr: String,
    }

    /// 跑一个系统程序：输出写进临时文件（不会因为管道满了卡住），超过时限就杀掉，报 `Timeout(what)`；
    /// 取消了也杀掉，报 `Cancelled`
    pub(super) fn run(
        cmd: &mut Command,
        scratch: &Scratch,
        limit: Duration,
        what: &'static str,
        cancel: &Cancel,
    ) -> Result<Ran> {
        let (out, err) = (scratch.path("stdout"), scratch.path("stderr"));
        let file =
            |p: &PathBuf| File::create(p).map_err(|e| Error::Internal(format!("临时文件：{e}")));
        let mut child = cmd
            .stdin(Stdio::null())
            .stdout(file(&out)?)
            .stderr(file(&err)?)
            .spawn()
            .map_err(|e| Error::Internal(format!("启动 {what}：{e}")))?;
        let start = Instant::now();
        let status = loop {
            if let Some(s) = child
                .try_wait()
                .map_err(|e| Error::Internal(e.to_string()))?
            {
                break s;
            }
            if cancel.is_cancelled() {
                let _ = child.kill();
                let _ = child.wait();
                return Err(Error::Cancelled);
            }
            if start.elapsed() > limit {
                let _ = child.kill();
                let _ = child.wait();
                return Err(Error::Timeout(what));
            }
            std::thread::sleep(Duration::from_millis(20));
        };
        let read = |p: &PathBuf| {
            std::fs::read(p)
                .map(|b| String::from_utf8_lossy(&b).into_owned())
                .unwrap_or_default()
        };
        Ok(Ran {
            ok: status.success(),
            stdout: read(&out),
            stderr: read(&err),
        })
    }

    fn ext(f: Format) -> &'static str {
        match f {
            Format::Doc => "doc",
            Format::Rtf => "rtf",
            Format::Odt => "odt",
            _ => "bin",
        }
    }

    pub fn textutil_bytes(bytes: &[u8], f: Format, cancel: &Cancel) -> Result<String> {
        let s = Scratch::new()?;
        let input = s.path(&format!("in.{}", ext(f)));
        std::fs::write(&input, bytes).map_err(|e| Error::Internal(format!("临时文件：{e}")))?;
        textutil(&input, &s, ext(f), cancel)
    }

    pub fn textutil_path(path: &Path, cancel: &Cancel) -> Result<String> {
        let s = Scratch::new()?;
        let path = path
            .canonicalize()
            .map_err(|e| Error::File(e.kind().to_string()))?;
        let what = path
            .extension()
            .map(|e| e.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        textutil(
            &path,
            &s,
            if what.is_empty() { "文件" } else { &what },
            cancel,
        )
    }

    fn textutil(input: &Path, s: &Scratch, what: &str, cancel: &Cancel) -> Result<String> {
        let out = s.path("out.txt");
        let ran = run(
            Command::new(TEXTUTIL)
                .args(["-convert", "txt", "-encoding", "UTF-8", "-output"])
                .arg(&out)
                .arg(input),
            s,
            TEXTUTIL_LIMIT,
            "系统的 textutil 读文字",
            cancel,
        )?;
        let text = std::fs::read(&out).ok().filter(|_| ran.ok);
        let damaged = |detail: String| Error::Damaged {
            part: Some(format!(".{what}")),
            detail,
        };
        match text {
            // 读不懂的 .doc、.odt，textutil 不报错，把整个文件当纯文字交回（开头是文件头，满是 NUL）；
            // 真正的文字里不会有 NUL
            Some(b) if b.contains(&0) => Err(damaged("textutil 把文件当纯文字读了".into())),
            Some(b) => Ok(String::from_utf8_lossy(&b).replace("\r\n", "\n")),
            None => Err(damaged(ran.stderr.trim().to_string())),
        }
    }

    fn pages_installed(s: &Scratch, cancel: &Cancel) -> Result<bool> {
        let ran = run(
            Command::new(OSASCRIPT).args(["-l", "JavaScript", "-e", FIND_PAGES]),
            s,
            Duration::from_secs(20),
            "找 Pages",
            cancel,
        )?;
        Ok(ran.ok && !ran.stdout.trim().is_empty())
    }

    /// osascript 的报错换成错误种类
    pub(super) fn pages_error(stderr: &str) -> Error {
        if stderr.contains("(-1743)") {
            Error::AutomationDenied("Pages")
        } else if stderr.contains("(-600)")
            || stderr.contains("(-10814)")
            || stderr.contains("(-2700)")
        {
            Error::AppMissing("Pages")
        } else {
            Error::Damaged {
                part: Some("Pages 文稿".into()),
                detail: stderr.trim().to_string(),
            }
        }
    }

    fn export(input: &Path, s: &Scratch, cancel: &Cancel) -> Result<Vec<u8>> {
        if !pages_installed(s, cancel)? {
            return Err(Error::AppMissing("Pages"));
        }
        let out = s.path("out.docx");
        let ran = run(
            Command::new(OSASCRIPT)
                .arg("-e")
                .arg(EXPORT)
                .arg(input)
                .arg(&out),
            s,
            PAGES_LIMIT,
            "Pages 导出成 Word",
            cancel,
        )?;
        if !ran.ok {
            return Err(pages_error(&ran.stderr));
        }
        std::fs::read(&out)
            .map_err(|_| Error::Internal("Pages 说导出了，但没找到导出的文件".into()))
    }

    pub fn pages_bytes(bytes: &[u8], cancel: &Cancel) -> Result<Vec<u8>> {
        let s = Scratch::new()?;
        let input = s.path("in.pages");
        std::fs::write(&input, bytes).map_err(|e| Error::Internal(format!("临时文件：{e}")))?;
        export(&input, &s, cancel)
    }

    pub fn pages_path(path: &Path, cancel: &Cancel) -> Result<Vec<u8>> {
        let s = Scratch::new()?;
        let input = s.path("in.pages");
        if path.is_dir() {
            copy_dir(path, &input).map_err(|e| Error::File(e.kind().to_string()))?;
        } else {
            let bytes = std::fs::read(path).map_err(|e| Error::File(e.kind().to_string()))?;
            match sniff(&bytes) {
                Format::Pages => std::fs::write(&input, bytes)
                    .map_err(|e| Error::Internal(format!("临时文件：{e}")))?,
                found => return Err(Error::NotDocx { found }),
            }
        }
        export(&input, &s, cancel)
    }

    fn copy_dir(from: &Path, to: &Path) -> std::io::Result<()> {
        std::fs::create_dir_all(to)?;
        for e in std::fs::read_dir(from)? {
            let e = e?;
            let target = to.join(e.file_name());
            if e.file_type()?.is_dir() {
                copy_dir(&e.path(), &target)?;
            } else if e.file_type()?.is_file() {
                std::fs::copy(e.path(), target)?;
            }
        }
        Ok(())
    }
}

#[cfg(all(test, target_os = "macos"))]
mod tests {
    use super::imp::*;
    use super::*;

    #[test]
    fn slow_programs_time_out() {
        let s = Scratch::new().unwrap();
        let t = std::time::Instant::now();
        let e = match run(
            std::process::Command::new("/bin/sleep").arg("5"),
            &s,
            std::time::Duration::from_millis(200),
            "测试",
            &Cancel::new(),
        ) {
            Err(e) => e,
            Ok(_) => panic!("应该超时"),
        };
        assert_eq!(e, Error::Timeout("测试"));
        assert_eq!(e.to_string(), "测试没在时限内做完");
        assert!(t.elapsed().as_secs() < 3);
    }

    #[test]
    fn cancel_kills_the_program() {
        let s = Scratch::new().unwrap();
        let cancel = Cancel::new();
        let c = cancel.clone();
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_millis(100));
            c.cancel();
        });
        let t = std::time::Instant::now();
        let e = run(
            std::process::Command::new("/bin/sleep").arg("5"),
            &s,
            std::time::Duration::from_secs(60),
            "测试",
            &cancel,
        )
        .err()
        .unwrap();
        assert_eq!(e, Error::Cancelled);
        assert!(t.elapsed().as_secs() < 3);
    }

    #[test]
    fn scratch_is_removed() {
        let s = Scratch::new().unwrap();
        let p = s.path("x");
        std::fs::write(&p, b"1").unwrap();
        drop(s);
        assert!(!p.exists() && !p.parent().unwrap().exists());
    }

    #[test]
    fn osascript_errors_have_kinds() {
        assert_eq!(
            pages_error("execution error: Not authorized to send Apple events to Pages. (-1743)")
                .kind(),
            "automation_denied"
        );
        assert_eq!(
            pages_error("execution error: Can’t get application id \"com.apple.Pages\". (-2700)")
                .kind(),
            "app_missing"
        );
        let e = pages_error(
            "execution error: Pages got an error: The document “in.pages” could not be opened. (-10000)",
        );
        assert_eq!(e.to_string(), "文件损坏：Pages 文稿 读不出来");
        assert!(e.detail().unwrap().contains("-10000"));
    }
}
