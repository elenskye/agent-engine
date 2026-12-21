//! 本机的导出（[`Local`]）：借 Word 在 core 的槽位（`engine_core::office`）里打开副本、存成 PDF；没装 Word 时
//! 用系统的快速查看（`qlmanage -t`）拿第一页缩略图。
//!
//! 对话框（实测，见 `docs/decisions.md`「借本机 Word 和 Pages」）：Word 的 `display alerts` 是「全部提示」时，带「打开时更新域」的文档一打开就弹框，
//! 文档一直不出现、后面的打开也跟着排队。所以副本先去掉 `w:updateFields`（`prepared`），打开前再把 `display alerts`
//! 设成「不提示」，导完改回原来的值（读到的是固定的三个词之一，不把 Word 的原话拼回脚本）。宏照槽位的规矩强制禁用。

use super::Export;
use crate::Result;
use engine_core::Cancel;

/// 本机：装了 Word 借 Word，没装用快速查看。
#[derive(Clone, Copy, Debug, Default)]
pub struct Local;

impl Export for Local {
    fn word(&self) -> bool {
        engine_core::office::installed(engine_core::office::App::Word)
    }

    fn pdf(&self, ext: &str, copy: &[u8], cancel: &Cancel) -> Result<Vec<u8>> {
        imp::pdf(ext, copy, cancel)
    }

    fn thumbnail(
        &self,
        ext: &str,
        bytes: &[u8],
        max_side: u32,
        cancel: &Cancel,
    ) -> Result<Vec<u8>> {
        imp::thumbnail(ext, bytes, max_side, cancel)
    }
}

// 打开、等候停在对话框上（`Stuck`）都算这一次没等到，交给 `wait_twice` 再试；别的错误原样交回。
#[cfg(any(target_os = "macos", test))]
fn not_stuck(result: std::result::Result<(), engine_core::office::Error>) -> Result<bool> {
    match result {
        Ok(()) => Ok(true),
        Err(engine_core::office::Error::Stuck(_)) => Ok(false),
        Err(e) => Err(super::from_office(e)),
    }
}

// 两次等候独立计时；只重试打开超时，别的错误原样交回。
#[cfg(any(target_os = "macos", test))]
fn wait_twice(mut attempt: impl FnMut(bool) -> Result<bool>) -> Result<()> {
    if attempt(false)? || attempt(true)? {
        Ok(())
    } else {
        Err(crate::Error::WordOpenTimeout)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn first_timeout_then_success() {
        let mut attempts = Vec::new();
        wait_twice(|retry| {
            attempts.push(retry);
            Ok(retry)
        })
        .unwrap();
        assert_eq!(attempts, [false, true]);
    }

    #[test]
    fn both_attempts_timeout() {
        let mut attempts = Vec::new();
        let error = wait_twice(|retry| {
            attempts.push(retry);
            Ok(false)
        })
        .unwrap_err();
        assert_eq!(attempts, [false, true]);
        assert_eq!(error.kind(), "word_stuck");
        assert!(error.retry());
        assert_eq!(
            error.to_string(),
            "Word 一分钟内没打开副本（可能停在对话框上）"
        );
        assert!(error.hint().contains("对话框"));
    }

    #[test]
    fn stuck_while_opening_is_retried_other_errors_are_not() {
        use engine_core::office::{App, Error as O};
        let mut attempts = Vec::new();
        wait_twice(|retry| {
            attempts.push(retry);
            let opened = if retry {
                Ok(())
            } else {
                Err(O::Stuck(App::Word))
            };
            not_stuck(opened)
        })
        .unwrap();
        assert_eq!(attempts, [false, true]);
        let mut attempts = 0;
        let error = wait_twice(|_| {
            attempts += 1;
            not_stuck(Err(O::Unsupported))
        })
        .unwrap_err();
        assert_eq!(attempts, 1);
        assert_ne!(error.kind(), "word_stuck");
    }
}

#[cfg(target_os = "macos")]
pub(super) use imp::Scratch;

#[cfg(target_os = "macos")]
mod imp {
    use super::super::{failed, from_office};
    use crate::{Error, Result};
    use engine_core::Cancel;
    use engine_core::office::{App, Slot};
    use engine_core::process::{self, Run, Stopped};
    use std::path::PathBuf;
    use std::time::Duration;

    /// 导出一份的时限（脚本里的 `with timeout` 比它短一点）。上百页的论文 Word 要导十几秒到几十秒。
    const LIMIT: Duration = Duration::from_secs(300);
    /// 快速查看的时限。
    const QUICKLOOK: Duration = Duration::from_secs(60);

    /// 记下原来的提示设置、改成不提示，交回原来的（固定的词）。
    const QUIET: &str = r#"tell application "Microsoft Word"
with timeout of 30 seconds
set a to display alerts
set display alerts to alerts none
if a is alerts all then return "all"
if a is alerts message box then return "message box"
return "none"
end timeout
end tell"#;

    /// 等这份出现在 Word 里（最多一分钟）。
    const WAIT: &str = r#"on run argv
set docName to item 1 of argv
with timeout of 60 seconds
tell application "Microsoft Word"
  repeat 300 times
    if (exists document docName) then return "ok"
    delay 0.2
  end repeat
  if (exists document docName) then return "ok"
end tell
end timeout
return "missing"
end run"#;

    /// 存成 PDF。不关：槽位用完按名字不保存关掉。
    const EXPORT: &str = r#"on run argv
set docName to item 1 of argv
set outPath to item 2 of argv
with timeout of 280 seconds
tell application "Microsoft Word"
  save as document docName file name outPath file format format PDF
end tell
end timeout
return "ok"
end run"#;

    pub(super) fn pdf(ext: &str, copy: &[u8], cancel: &Cancel) -> Result<Vec<u8>> {
        let mut slot = Slot::take(App::Word, cancel).map_err(from_office)?;
        let was = slot
            .script(QUIET, &[], Duration::from_secs(45))
            .map_err(from_office)?;
        let out = export(&mut slot, ext, copy);
        // 改回原来的提示设置（尽力而为；Word 卡住时改不回，它只管脚本运行时的提示）
        let level = match was.as_str() {
            "all" => "alerts all",
            "message box" => "alerts message box",
            _ => "alerts none",
        };
        if level != "alerts none" {
            let _ = slot.script(
                &format!(
                    "tell application \"Microsoft Word\"\nwith timeout of 10 seconds\nset display alerts to {level}\nend timeout\nend tell"
                ),
                &[],
                Duration::from_secs(15),
            );
        }
        out
    }

    fn export(slot: &mut Slot, ext: &str, copy: &[u8]) -> Result<Vec<u8>> {
        let path = slot.put(ext, copy).map_err(from_office)?;
        let name = Slot::name(&path);
        super::wait_twice(|retry| {
            let opened = if retry {
                slot.reopen(&path)
            } else {
                slot.open(&path)
            };
            if !super::not_stuck(opened)? {
                return Ok(false);
            }
            match slot.script(WAIT, &[name.as_str()], Duration::from_secs(65)) {
                Ok(said) => Ok(said == "ok"),
                Err(engine_core::office::Error::Stuck(_)) => Ok(false),
                Err(e) => Err(from_office(e)),
            }
        })?;
        let pdf = slot.reserve("pdf");
        // 存成 PDF 以后 Word 里这份可能改叫 PDF 的名字：出错、用完时也按它关
        slot.renamed(&pdf);
        let said = slot
            .script(EXPORT, &[name.as_str(), &pdf.to_string_lossy()], LIMIT)
            .map_err(from_office)?;
        if said != "ok" {
            return Err(failed("Word 没导出 PDF"));
        }
        match slot.read(&pdf) {
            Ok(b) if b.starts_with(b"%PDF") => Ok(b),
            _ => Err(failed("Word 没导出 PDF")),
        }
    }

    pub(super) fn thumbnail(
        ext: &str,
        bytes: &[u8],
        max_side: u32,
        cancel: &Cancel,
    ) -> Result<Vec<u8>> {
        let missing = || Error::AppMissing("Microsoft Word（快速查看也没给出缩略图）");
        let dir = Scratch::new()?;
        let file = dir.path(&format!("doc.{ext}"));
        std::fs::write(&file, bytes).map_err(|e| Error::Internal(format!("临时文件：{e}")))?;
        let mut cmd = std::process::Command::new("/usr/bin/qlmanage");
        cmd.arg("-t")
            .arg("-s")
            .arg(max_side.to_string())
            .arg("-o")
            .arg(&dir.0)
            .arg(&file);
        process::run(
            &mut cmd,
            &Run {
                cancel: Some(cancel),
                limit: Some(QUICKLOOK),
                ..Run::default()
            },
        )
        .map_err(|s| match s {
            Stopped::Cancelled { .. } => Error::Cancelled,
            Stopped::TimedOut { .. } => Error::Timeout("快速查看"),
            _ => missing(),
        })?;
        // qlmanage 出不了也是 0：看有没有出图
        match std::fs::read(dir.path(&format!("doc.{ext}.png"))) {
            Ok(b) if b.starts_with(b"\x89PNG") => Ok(b),
            _ => Err(missing()),
        }
    }

    /// 系统临时目录里的一个目录（`engine-word-pages-<进程>-<时间>-<序号>`），用完删掉。
    pub struct Scratch(pub(super) PathBuf);

    impl Scratch {
        pub fn new() -> Result<Scratch> {
            use std::sync::atomic::{AtomicUsize, Ordering};
            static N: AtomicUsize = AtomicUsize::new(0);
            let nanos = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos());
            let dir = std::env::temp_dir().join(format!(
                "engine-word-pages-{}-{nanos}-{}",
                std::process::id(),
                N.fetch_add(1, Ordering::Relaxed)
            ));
            std::fs::create_dir_all(&dir).map_err(|e| Error::Internal(format!("临时目录：{e}")))?;
            Ok(Scratch(dir))
        }

        pub fn path(&self, name: &str) -> PathBuf {
            self.0.join(name)
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

#[cfg(not(target_os = "macos"))]
mod imp {
    use crate::{Error, Result};
    use engine_core::Cancel;

    fn unsupported() -> Error {
        Error::Unsupported("页图只有 Mac 上能出（借本机的 Word）".into())
    }

    pub(super) fn pdf(_: &str, _: &[u8], _: &Cancel) -> Result<Vec<u8>> {
        Err(unsupported())
    }

    pub(super) fn thumbnail(_: &str, _: &[u8], _: u32, _: &Cancel) -> Result<Vec<u8>> {
        Err(unsupported())
    }
}
