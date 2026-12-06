//! 借本机 Office 的槽位（`docs/design.md` §13，只在 Mac）：引擎在自己的固定目录里放副本，让 Excel / Word
//! 只打开那份，跑一段 AppleScript，读回存过的字节。不碰用户原路径上的文件和用户自己开着的文档，从不退出、不杀 Office。
//!
//! ```no_run
//! # use engine_core::{office, Cancel};
//! # fn demo(bytes: &[u8], script: &str) -> Result<Vec<u8>, office::Error> {
//! let cancel = Cancel::new();
//! let mut slot = office::Slot::take(office::App::Excel, &cancel)?;
//! let path = slot.put("xlsx", bytes)?;
//! slot.open(&path)?;
//! let name = office::Slot::name(&path);
//! slot.script(script, &[name.as_str()], std::time::Duration::from_secs(60))?;
//! slot.read(&path)
//! # }
//! ```

use crate::cancel::Cancel;
use std::{
    fmt,
    path::{Path, PathBuf},
    time::Duration,
};

/// 借哪个。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum App {
    Excel,
    Word,
}

impl App {
    pub fn bundle_id(self) -> &'static str {
        match self {
            Self::Excel => "com.microsoft.Excel",
            Self::Word => "com.microsoft.Word",
        }
    }

    /// AppleScript 里的名字。
    pub fn script_name(self) -> &'static str {
        match self {
            Self::Excel => "Microsoft Excel",
            Self::Word => "Microsoft Word",
        }
    }

    /// 给人看的名字。
    pub fn label(self) -> &'static str {
        match self {
            Self::Excel => "Excel",
            Self::Word => "Word",
        }
    }

    fn dir_name(self) -> &'static str {
        match self {
            Self::Excel => "excel",
            Self::Word => "word",
        }
    }

    /// AppleScript 里的一份文档。
    fn document(self) -> &'static str {
        match self {
            Self::Excel => "workbook",
            Self::Word => "document",
        }
    }
}

/// 借不成。`Display` 是一句给人看的中文。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Error {
    /// 不在 Mac 上。
    Unsupported,
    NotInstalled(App),
    /// 别的调用一直占着槽位，等过了时限。
    Busy(App),
    /// 脚本超时：多半停在一个对话框上（修复、密码、只读提示）。
    Stuck(App),
    Cancelled,
    /// 脚本出错（没给自动化权限也在这里）：一句话。
    Script(String),
    /// 槽位目录读写出错。
    Io(String),
}

impl Error {
    /// 对应的通用错误种类（`docs/design.md` §2）。
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Unsupported | Self::NotInstalled(_) => "unsupported",
            Self::Busy(_) | Self::Stuck(_) => "timeout",
            Self::Cancelled => "cancelled",
            Self::Script(_) => "service",
            Self::Io(_) => "internal",
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Unsupported => f.write_str("只有 Mac 上能借本机的 Office。"),
            Self::NotInstalled(app) => write!(f, "这台 Mac 没装 {}。", app.label()),
            Self::Busy(app) => write!(f, "{} 正被别的调用占着，等了很久没轮到。", app.label()),
            Self::Stuck(app) => write!(
                f,
                "{} 停在一个对话框上，请到 {} 里关掉它再试。",
                app.label(),
                app.label()
            ),
            Self::Cancelled => f.write_str("已取消。"),
            Self::Script(message) => f.write_str(message),
            Self::Io(message) => write!(f, "槽位目录读写出错：{message}"),
        }
    }
}

impl std::error::Error for Error {}

/// 这台 Mac 装没装（`/Applications`、`~/Applications` 里有没有 `Microsoft Excel.app` 这类）。
pub fn installed(app: App) -> bool {
    cfg!(target_os = "macos") && app_path(app).is_some()
}

fn app_path(app: App) -> Option<PathBuf> {
    let name = format!("{}.app", app.script_name());
    let mut dirs = vec![PathBuf::from("/Applications")];
    if let Some(home) = std::env::var_os("HOME") {
        dirs.push(PathBuf::from(home).join("Applications"));
    }
    dirs.into_iter()
        .map(|d| d.join(&name))
        .find(|p| p.join("Contents/Info.plist").is_file())
}

/// 槽位的底：`ENGINE_OFFICE_DIR`，否则 `~/Library/Application Support/engine-office`。
pub fn base_dir() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("ENGINE_OFFICE_DIR") {
        return Some(PathBuf::from(dir));
    }
    std::env::var_os("HOME").map(|home| {
        PathBuf::from(home)
            .join("Library/Application Support")
            .join("engine-office")
    })
}

/// 宏的设置：脚本交回的词 → AppleScript 的常量。
const MACRO_SETTINGS: [(&str, &str); 3] = [
    ("low", "msoAutomationSecurityLow"),
    ("by_ui", "msoAutomationSecurityByUI"),
    ("force_disable", "msoAutomationSecurityForceDisable"),
];

/// 拿槽位时等多久（默认）。
pub const WAIT: Duration = Duration::from_secs(120);
/// 留下的副本多久以后算旧的、拿槽位时顺手删。
const STALE: Duration = Duration::from_secs(3600);
/// 打开、关掉这类小步骤最长多久。
const STEP: Duration = Duration::from_secs(45);

/// 系统程序（测试里换成假的）。
#[derive(Clone, Debug)]
struct Tools {
    open: PathBuf,
    osascript: PathBuf,
}

impl Default for Tools {
    fn default() -> Self {
        Self {
            open: "/usr/bin/open".into(),
            osascript: "/usr/bin/osascript".into(),
        }
    }
}

/// 拿到的槽位：丢掉时关掉打开过的文档、删副本、改回宏的设置、放开锁。
pub struct Slot {
    app: App,
    dir: PathBuf,
    _lock: std::fs::File,
    cancel: Cancel,
    tools: Tools,
    /// 放进来的副本。
    files: Vec<PathBuf>,
    /// 交给 Office 打开过的（文件名）。
    opened: Vec<String>,
    /// 改宏的设置之前的值。
    security: Option<String>,
}

impl Slot {
    /// 排队拿槽位，最多等 [`WAIT`]。
    pub fn take(app: App, cancel: &Cancel) -> Result<Self, Error> {
        Self::take_within(app, cancel, WAIT)
    }

    pub fn take_within(app: App, cancel: &Cancel, wait: Duration) -> Result<Self, Error> {
        if !cfg!(target_os = "macos") {
            return Err(Error::Unsupported);
        }
        if !installed(app) {
            return Err(Error::NotInstalled(app));
        }
        let base = base_dir().ok_or_else(|| Error::Io("找不到用户目录".into()))?;
        Self::take_in(app, &base, cancel, wait, Tools::default())
    }

    fn take_in(
        app: App,
        base: &Path,
        cancel: &Cancel,
        wait: Duration,
        tools: Tools,
    ) -> Result<Self, Error> {
        let dir = base.join(app.dir_name());
        std::fs::create_dir_all(&dir).map_err(io)?;
        let lock = std::fs::OpenOptions::new()
            .create(true)
            .truncate(false)
            .write(true)
            .open(dir.join("lock"))
            .map_err(io)?;
        let start = std::time::Instant::now();
        loop {
            match lock.try_lock() {
                Ok(()) => break,
                Err(std::fs::TryLockError::WouldBlock) => {}
                Err(std::fs::TryLockError::Error(e)) => return Err(io(e)),
            }
            if cancel.is_cancelled() {
                return Err(Error::Cancelled);
            }
            if start.elapsed() >= wait {
                return Err(Error::Busy(app));
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        clear_stale(&dir);
        Ok(Self {
            app,
            dir,
            _lock: lock,
            cancel: cancel.clone(),
            tools,
            files: Vec::new(),
            opened: Vec::new(),
            security: None,
        })
    }

    pub fn app(&self) -> App {
        self.app
    }

    /// 放一份副本进槽位，交回它的路径（名字 `engine-<随机>.<ext>`，唯一）。
    pub fn put(&mut self, ext: &str, bytes: &[u8]) -> Result<PathBuf, Error> {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let path = self.dir.join(format!(
            "engine-{}-{nanos:x}-{}.{ext}",
            std::process::id(),
            self.files.len()
        ));
        std::fs::write(&path, bytes).map_err(io)?;
        self.files.push(path.clone());
        Ok(path)
    }

    /// 读回（Office 存过以后）。
    pub fn read(&self, path: &Path) -> Result<Vec<u8>, Error> {
        std::fs::read(path).map_err(io)
    }

    /// 脚本里按这个名字找文档。
    pub fn name(path: &Path) -> String {
        path.file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default()
    }

    /// 交给 Office 打开（经系统的「打开文件」，沙盒放行这一份；不抢前台）。打开前把宏设成强制禁用。
    pub fn open(&mut self, path: &Path) -> Result<(), Error> {
        if self.security.is_none() {
            self.disable_macros()?;
        }
        let mut open = std::process::Command::new(&self.tools.open);
        open.args(["-g", "-b", self.app.bundle_id()]).arg(path);
        // 先记下：打开超时、取消时也要按名字关掉它（Office 可能晚一步才打开）
        self.opened.push(Self::name(path));
        let done = self.run(&mut open, STEP)?;
        if !done.status.success() {
            return Err(Error::Script(format!(
                "{} 打不开这份副本：{}",
                self.app.label(),
                first_line(&done.stderr)
            )));
        }
        Ok(())
    }

    /// 跑一段 AppleScript（`on run argv` 收 `args`），交回它的标准输出（去掉末尾换行）。脚本自己要带
    /// `with timeout`；`limit` 是外面的保险，到了当它卡在对话框上：不保存关掉打开过的，报 [`Error::Stuck`]。
    pub fn script(
        &mut self,
        source: &str,
        args: &[&str],
        limit: Duration,
    ) -> Result<String, Error> {
        let mut cmd = std::process::Command::new(&self.tools.osascript);
        cmd.arg("-e").arg(source).args(args);
        let done = self.run(&mut cmd, limit)?;
        if !done.status.success() {
            return Err(script_error(self.app, &done.stderr));
        }
        Ok(String::from_utf8_lossy(&done.stdout)
            .trim_end_matches('\n')
            .to_owned())
    }

    fn run(
        &mut self,
        cmd: &mut std::process::Command,
        limit: Duration,
    ) -> Result<crate::process::Finished, Error> {
        let ran = crate::process::run(
            cmd,
            &crate::process::Run {
                cancel: Some(&self.cancel),
                limit: Some(limit),
                ..crate::process::Run::default()
            },
        );
        match ran {
            Ok(done) => Ok(done),
            Err(crate::process::Stopped::Cancelled { .. }) => {
                self.close_all();
                Err(Error::Cancelled)
            }
            Err(crate::process::Stopped::TimedOut { .. }) => {
                self.close_all();
                Err(Error::Stuck(self.app))
            }
            Err(e) => Err(Error::Script(format!("{}：{e}", self.app.label()))),
        }
    }

    fn disable_macros(&mut self) -> Result<(), Error> {
        let name = self.app.script_name();
        // 交回固定的词，不把 Office 的写法拼回脚本
        let script = format!(
            "tell application \"{name}\"\nwith timeout of 30 seconds\nset s to automation security\n\
             if s is msoAutomationSecurityLow then\nset was to \"low\"\n\
             else if s is msoAutomationSecurityByUI then\nset was to \"by_ui\"\n\
             else if s is msoAutomationSecurityForceDisable then\nset was to \"force_disable\"\n\
             else\nset was to \"unknown\"\nend if\n\
             set automation security to msoAutomationSecurityForceDisable\nreturn was\nend timeout\nend tell"
        );
        let was = self.script(&script, &[], STEP)?;
        // 读不出原来的值：改回「按界面问」（Office 的默认），不留在强制禁用
        self.security = Some(if MACRO_SETTINGS.iter().any(|(w, _)| *w == was) {
            was
        } else {
            "by_ui".into()
        });
        Ok(())
    }

    /// 不保存关掉打开过的（按名字，只碰自己的）。Office 没在跑就不管。尽力而为，出错不报。
    fn close_all(&mut self) {
        if self.opened.is_empty() {
            return;
        }
        let names = std::mem::take(&mut self.opened);
        let (name, doc) = (self.app.script_name(), self.app.document());
        let script = format!(
            "on run argv\nif application \"{name}\" is running then\ntell application \"{name}\"\n\
             with timeout of 10 seconds\nrepeat with n in argv\ntry\nclose {doc} (n as text) saving no\n\
             end try\nend repeat\nend timeout\nend tell\nend if\nend run"
        );
        let mut cmd = std::process::Command::new(&self.tools.osascript);
        cmd.arg("-e").arg(script).args(&names);
        let _ = crate::process::run(
            &mut cmd,
            &crate::process::Run {
                limit: Some(Duration::from_secs(15)),
                ..crate::process::Run::default()
            },
        );
    }

    fn restore_macros(&mut self) {
        let Some(was) = self.security.take() else {
            return;
        };
        let Some((_, was)) = MACRO_SETTINGS.iter().find(|(w, _)| *w == was) else {
            return;
        };
        let name = self.app.script_name();
        let script = format!(
            "if application \"{name}\" is running then\ntell application \"{name}\"\nwith timeout of 10 seconds\n\
             set automation security to {was}\nend timeout\nend tell\nend if"
        );
        let mut cmd = std::process::Command::new(&self.tools.osascript);
        cmd.arg("-e").arg(script);
        let _ = crate::process::run(
            &mut cmd,
            &crate::process::Run {
                limit: Some(Duration::from_secs(15)),
                ..crate::process::Run::default()
            },
        );
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.close_all();
        self.restore_macros();
        for file in &self.files {
            let _ = std::fs::remove_file(file);
        }
    }
}

fn clear_stale(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let name = e.file_name().to_string_lossy().into_owned();
        let old = e
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age > STALE);
        if name.starts_with("engine-") && old {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

fn io(e: std::io::Error) -> Error {
    Error::Io(e.kind().to_string())
}

fn first_line(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes)
        .lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("")
        .chars()
        .take(200)
        .collect()
}

/// osascript 的出错：-1743 是没给自动化权限，-1712 是 Apple Event 超时（多半卡在对话框上）。
fn script_error(app: App, stderr: &[u8]) -> Error {
    let text = String::from_utf8_lossy(stderr);
    if text.contains("-1743") {
        Error::Script(format!(
            "没有控制 {} 的权限：到「系统设置 → 隐私与安全性 → 自动化」里打开。",
            app.label()
        ))
    } else if text.contains("-1712") {
        Error::Stuck(app)
    } else {
        Error::Script(format!("{} 出错：{}", app.label(), first_line(stderr)))
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// 假的 `open`、`osascript`：把参数记进 log；osascript 照 `mode` 文件里写的表现（`hang` 只卡一次）。
    fn fake(dir: &Path) -> Tools {
        let log = dir.join("log");
        let mode = dir.join("mode");
        let write = |name: &str, body: String| {
            let path = dir.join(name);
            std::fs::write(&path, body).unwrap();
            std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).unwrap();
            path
        };
        let open = write(
            "open",
            format!("#!/bin/sh\necho \"open $*\" >> '{}'\n", log.display()),
        );
        let osascript = write(
            "osascript",
            format!(
                "#!/bin/sh\nshift; shift\necho \"script $*\" >> '{log}'\ncase \"$(cat '{mode}' 2>/dev/null)\" in\n\
                 hang) rm '{mode}'; sleep 30 ;;\ndenied) echo 'execution error: Not authorized (-1743)' >&2; exit 1 ;;\n\
                 *) echo low ;;\nesac\n",
                log = log.display(),
                mode = mode.display()
            ),
        );
        Tools { open, osascript }
    }

    fn setup() -> (tempfile::TempDir, Tools) {
        let dir = tempfile::tempdir().unwrap();
        let tools = fake(dir.path());
        (dir, tools)
    }

    fn log(dir: &Path) -> String {
        std::fs::read_to_string(dir.join("log")).unwrap_or_default()
    }

    #[test]
    fn copies_open_close_and_clean_up() {
        let (dir, tools) = setup();
        let base = dir.path().join("slots");
        let cancel = Cancel::new();
        let path;
        {
            let mut slot = Slot::take_in(App::Excel, &base, &cancel, WAIT, tools).unwrap();
            path = slot.put("xlsx", b"bytes").unwrap();
            assert!(path.starts_with(base.join("excel")));
            slot.open(&path).unwrap();
            let name = Slot::name(&path);
            assert_eq!(slot.script("x", &[&name], STEP).unwrap(), "low");
            assert_eq!(slot.read(&path).unwrap(), b"bytes");
        }
        assert!(!path.exists(), "副本删了");
        let log = log(dir.path());
        let name = Slot::name(&path);
        assert!(log.contains(&format!(
            "open -g -b com.microsoft.Excel {}",
            path.display()
        )));
        // 关掉的只有自己打开的这一份
        assert!(log.lines().any(|l| l == format!("script {name}")), "{log}");
    }

    #[test]
    fn one_at_a_time_and_busy_after_the_wait() {
        let (dir, tools) = setup();
        let base = dir.path().join("slots");
        let cancel = Cancel::new();
        let held = Slot::take_in(App::Word, &base, &cancel, WAIT, tools.clone()).unwrap();
        let second = Slot::take_in(
            App::Word,
            &base,
            &cancel,
            Duration::from_millis(300),
            tools.clone(),
        );
        assert_eq!(second.err(), Some(Error::Busy(App::Word)));
        // 另一个 App 的槽位不受影响
        assert!(Slot::take_in(App::Excel, &base, &cancel, Duration::ZERO, tools.clone()).is_ok());
        drop(held);
        assert!(Slot::take_in(App::Word, &base, &cancel, Duration::ZERO, tools).is_ok());
    }

    #[test]
    fn cancel_while_waiting_or_running() {
        let (dir, tools) = setup();
        let base = dir.path().join("slots");
        let cancel = Cancel::new();
        let _held = Slot::take_in(App::Excel, &base, &cancel, WAIT, tools.clone()).unwrap();
        let stop = Cancel::new();
        stop.cancel();
        let waiting = Slot::take_in(App::Excel, &base, &stop, WAIT, tools.clone());
        assert_eq!(waiting.err(), Some(Error::Cancelled));

        let base2 = dir.path().join("slots2");
        std::fs::write(dir.path().join("mode"), "hang").unwrap();
        let running = Cancel::new();
        let mut slot = Slot::take_in(App::Excel, &base2, &running, WAIT, tools).unwrap();
        let r = running.clone();
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            r.cancel();
        });
        let start = std::time::Instant::now();
        assert_eq!(slot.script("x", &[], STEP).err(), Some(Error::Cancelled));
        assert!(start.elapsed() < Duration::from_secs(10));
    }

    #[test]
    fn a_hung_script_is_stuck_and_closes_its_copy() {
        let (dir, tools) = setup();
        let base = dir.path().join("slots");
        let cancel = Cancel::new();
        let mut slot = Slot::take_in(App::Excel, &base, &cancel, WAIT, tools).unwrap();
        let path = slot.put("xlsx", b"x").unwrap();
        slot.open(&path).unwrap();
        std::fs::write(dir.path().join("mode"), "hang").unwrap();
        let got = slot.script("x", &[], Duration::from_millis(300));
        assert_eq!(got.err(), Some(Error::Stuck(App::Excel)));
        assert!(got_closed(&log(dir.path()), &Slot::name(&path)));
        assert_eq!(Error::Stuck(App::Excel).kind(), "timeout");
    }

    fn got_closed(log: &str, name: &str) -> bool {
        log.lines().any(|l| l == format!("script {name}"))
    }

    #[test]
    fn denied_automation_says_where_to_allow_it() {
        let (dir, tools) = setup();
        std::fs::write(dir.path().join("mode"), "denied").unwrap();
        let cancel = Cancel::new();
        let mut slot =
            Slot::take_in(App::Word, &dir.path().join("slots"), &cancel, WAIT, tools).unwrap();
        let err = slot.script("x", &[], STEP).unwrap_err();
        assert!(err.to_string().contains("自动化"), "{err}");
        assert_eq!(err.kind(), "service");
    }

    #[test]
    fn old_copies_are_cleared_on_take() {
        let (dir, tools) = setup();
        let base = dir.path().join("slots");
        let excel = base.join("excel");
        std::fs::create_dir_all(&excel).unwrap();
        let old = excel.join("engine-old.xlsx");
        let fresh = excel.join("engine-fresh.xlsx");
        std::fs::write(&old, b"").unwrap();
        std::fs::write(&fresh, b"").unwrap();
        let past = std::time::SystemTime::now() - Duration::from_secs(7200);
        std::fs::File::options()
            .write(true)
            .open(&old)
            .unwrap()
            .set_modified(past)
            .unwrap();
        let _slot = Slot::take_in(App::Excel, &base, &Cancel::new(), WAIT, tools).unwrap();
        assert!(!old.exists() && fresh.exists());
    }
}
