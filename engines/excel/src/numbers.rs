//! Numbers（.numbers）：借本机装的 Numbers 导出成 .xlsx 再读（`docs/decisions/0004`）。
//!
//! 数据在 Apple 自己的压缩格式里（IWA），不自己解析。macOS 上：把字节写进临时目录，`osascript` 让 Numbers 打开、
//! 导出成 Excel、关掉不存（原来没开着的就退出），读导出的 .xlsx，删掉临时目录。没装 Numbers 报 `numbers_missing`；
//! 别的系统交 `Unsupported`。

use crate::cancel::Cancel;
use crate::error::{Error, Result};

/// 导出最多等多久（秒）。
pub const TIMEOUT_SECS: u64 = 120;

/// 交回 Numbers 导出的 .xlsx 的字节。
#[cfg(target_os = "macos")]
pub(crate) fn to_xlsx(bytes: &[u8], cancel: Option<&Cancel>) -> Result<Vec<u8>> {
    use std::io::Write;
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    let Some(id) = bundle_id() else {
        return Err(Error::NumbersMissing);
    };
    let dir = TempDir::new().map_err(|_| Error::NumbersFailed("建不了临时目录"))?;
    let src = dir.0.join("in.numbers");
    let dst = dir.0.join("out.xlsx");
    std::fs::write(&src, bytes).map_err(|_| Error::NumbersFailed("写不了临时文件"))?;
    let mut child = Command::new("/usr/bin/osascript")
        .arg("-")
        .arg(&src)
        .arg(&dst)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|_| Error::NumbersFailed("运行不了 osascript"))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(SCRIPT.replace("{ID}", id).as_bytes())
            .map_err(|_| Error::NumbersFailed("运行不了 osascript"))?;
    }
    let started = Instant::now();
    let status = loop {
        if let Some(s) = child
            .try_wait()
            .map_err(|_| Error::NumbersFailed("运行不了 osascript"))?
        {
            break s;
        }
        if cancel.is_some_and(Cancel::is_cancelled) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(Error::Cancelled);
        }
        if started.elapsed() > Duration::from_secs(TIMEOUT_SECS) {
            let _ = child.kill();
            let _ = child.wait();
            return Err(Error::NumbersFailed(
                "等了两分钟 Numbers 还没导出完；第一次用要先打开 Numbers，点掉欢迎页和提示",
            ));
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let mut err = String::new();
    if let Some(mut e) = child.stderr.take() {
        use std::io::Read;
        let _ = e.read_to_string(&mut err);
    }
    if !status.success() {
        return Err(Error::NumbersFailed(if err.contains("-1743") {
            "没有允许控制 Numbers（系统设置 › 隐私与安全性 › 自动化）"
        } else {
            "Numbers 打不开或导不出这份文件"
        }));
    }
    std::fs::read(&dst).map_err(|_| Error::NumbersFailed("Numbers 没有导出文件"))
}

#[cfg(not(target_os = "macos"))]
pub(crate) fn to_xlsx(_bytes: &[u8], _cancel: Option<&Cancel>) -> Result<Vec<u8>> {
    Err(Error::Unsupported {
        what: "在这个系统上读 Numbers 文件（只有装了 Numbers 的 Mac 能读）",
    })
}

/// 这台 Mac 装没装 Numbers。
pub fn installed() -> bool {
    bundle_id().is_some()
}

/// 装着的 Numbers 的 bundle id：新版（Numbers Creator Studio）是 `com.apple.Numbers`，旧版是
/// `com.apple.iWork.Numbers`。在 `/Applications`、`~/Applications` 里找名字带 Numbers 的 .app，看它的 Info.plist。
#[cfg(target_os = "macos")]
fn bundle_id() -> Option<&'static str> {
    const IDS: [&str; 2] = ["com.apple.iWork.Numbers", "com.apple.Numbers"];
    let mut dirs = vec![
        std::path::PathBuf::from("/Applications"),
        std::path::PathBuf::from("/Applications/iWork"),
    ];
    if let Some(home) = std::env::var_os("HOME") {
        dirs.push(std::path::PathBuf::from(home).join("Applications"));
    }
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().to_string();
            if !(name.ends_with(".app") && name.contains("Numbers")) {
                continue;
            }
            let Ok(plist) = std::fs::read(e.path().join("Contents/Info.plist")) else {
                continue;
            };
            // XML 的写成 <string>id</string>，二进制的 id 原样在里面；先看长的（iWork 的那个里含着短的）
            for id in IDS {
                let xml = format!("<string>{id}</string>");
                if contains(&plist, xml.as_bytes())
                    || (!plist.starts_with(b"<?xml") && contains(&plist, id.as_bytes()))
                {
                    return Some(id);
                }
            }
        }
    }
    None
}

#[cfg(not(target_os = "macos"))]
fn bundle_id() -> Option<&'static str> {
    None
}

#[cfg(target_os = "macos")]
fn contains(hay: &[u8], needle: &[u8]) -> bool {
    memchr::memmem::find(hay, needle).is_some()
}

/// 打开、导出成 Excel（不要 Numbers 加在最前面的「导出摘要」工作表）、关掉不存；Numbers 原来没开着的，用完退出。路径在 `tell` 外面换成文件。按 bundle id 找
/// （新版的 .app 叫「Numbers Creator Studio」，按名字找不到）；`{ID}` 换成 [`bundle_id`]。
#[cfg(target_os = "macos")]
const SCRIPT: &str = r#"on run argv
    set src to POSIX file (item 1 of argv)
    set dst to POSIX file (item 2 of argv)
    set wasRunning to application id "{ID}" is running
    tell application id "{ID}"
        set d to open src
        try
            export d to dst as Microsoft Excel with properties {exclude summary worksheet:true}
        on error m number n
            close d saving no
            if not wasRunning then quit
            error m number n
        end try
        close d saving no
        if not wasRunning then quit
    end tell
end run
"#;

/// 用完就删的临时目录。
#[cfg(target_os = "macos")]
struct TempDir(std::path::PathBuf);

#[cfg(target_os = "macos")]
impl TempDir {
    fn new() -> std::io::Result<TempDir> {
        use std::sync::atomic::{AtomicU64, Ordering};
        static N: AtomicU64 = AtomicU64::new(0);
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let dir = std::env::temp_dir().join(format!(
            "engine-excel-numbers-{}-{}-{nanos}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        std::fs::create_dir_all(&dir)?;
        Ok(TempDir(dir))
    }
}

#[cfg(target_os = "macos")]
impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}
