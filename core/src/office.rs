//! 借本机 Office 的槽位（`docs/design.md` §13，只在 Mac）：引擎在自己的固定目录里放副本，让 Excel / Word
//! 只打开那份，跑一段 AppleScript，读回存过的字节。不碰用户原路径上的文件和用户自己开着的文档，只退出自己启动且已无文稿的 PowerPoint、Keynote，不杀 Office。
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
    PowerPoint,
    Keynote,
}

impl App {
    pub fn bundle_id(self) -> &'static str {
        match self {
            Self::Excel => "com.microsoft.Excel",
            Self::Word => "com.microsoft.Word",
            Self::PowerPoint => "com.microsoft.Powerpoint",
            Self::Keynote => "com.apple.Keynote",
        }
    }

    fn slides(self) -> bool {
        matches!(self, Self::PowerPoint | Self::Keynote)
    }

    /// AppleScript 里的名字。
    pub fn script_name(self) -> &'static str {
        match self {
            Self::Excel => "Microsoft Excel",
            Self::Word => "Microsoft Word",
            Self::PowerPoint => "Microsoft PowerPoint",
            Self::Keynote => "Keynote",
        }
    }

    /// 给人看的名字。
    pub fn label(self) -> &'static str {
        match self {
            Self::Excel => "Excel",
            Self::Word => "Word",
            Self::PowerPoint => "PowerPoint",
            Self::Keynote => "Keynote",
        }
    }

    fn dir_name(self) -> &'static str {
        match self {
            Self::Excel => "excel",
            Self::Word => "word",
            Self::PowerPoint => "powerpoint",
            Self::Keynote => "keynote",
        }
    }

    /// AppleScript 里的一份文档。
    fn document(self) -> &'static str {
        match self {
            Self::Excel => "workbook",
            Self::Word => "document",
            Self::PowerPoint => "presentation",
            Self::Keynote => "document",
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
    /// 脚本超时：多半停在一个对话框上（修复、密码、只读提示），也可能是表太大没算完。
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
                "{} 没在时限内做完（多半停在一个对话框上），请到 {} 里看看，有对话框就关掉再试。",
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

/// 换掉的外部关系指向的地方：本机一个不存在的文件（Word、Excel、PowerPoint 实测都不弹框，图的位置是空框）。
pub const NOWHERE: &str = "file:///engine-removed-link";

/// 交给 Office 的副本里，一份关系部件（`*.rels` 的文字）去掉会让 Office 自己去取东西的外部关系：外链图片、
/// 远程模板、链接的对象这类，打开、导出时 Office 不问就去取（等于告诉对方文件被打开了）。目标改指 [`NOWHERE`]，
/// 关系和编号留着，版式照旧、取不到的地方是空框。留着不动的：超链接（点了才去），Excel 的外部工作簿
/// （引擎另设了不更新；改了地址会改公式的字）。没有要换的交 `None`。
pub fn without_remote(rels: &str) -> Option<String> {
    let mut out = String::new();
    let mut done = 0;
    let mut at = 0;
    while let Some(lt) = rels[at..].find('<').map(|i| at + i) {
        if let Some(skip) = [("<!--", "-->"), ("<?", "?>")]
            .iter()
            .find_map(|(open, close)| rels[lt..].starts_with(open).then_some(*close))
        {
            let Some(end) = rels[lt..].find(skip) else {
                break;
            };
            at = lt + end + skip.len();
            continue;
        }
        // 标签的结尾：引号里的 > 不算
        let mut quote = None;
        let Some(end) = rels[lt..].char_indices().find_map(|(i, c)| {
            match (quote, c) {
                (None, '"' | '\'') => quote = Some(c),
                (Some(q), c) if q == c => quote = None,
                (None, '>') => return Some(lt + i + 1),
                _ => {}
            }
            None
        }) else {
            break;
        };
        at = end;
        let tag = &rels[lt..end];
        let name = tag[1..]
            .split(|c: char| c.is_whitespace() || c == '/' || c == '>')
            .next()
            .unwrap_or_default();
        if name.rsplit(':').next() != Some("Relationship") {
            continue;
        }
        let value = |attr: &str| attribute(tag, attr).map(|r| &tag[r]);
        let external =
            value("TargetMode").is_some_and(|m| m.trim().eq_ignore_ascii_case("external"));
        let kind = value("Type")
            .and_then(|t| t.trim().rsplit('/').next())
            .unwrap_or_default()
            .to_ascii_lowercase();
        if !external || kind == "hyperlink" || kind.ends_with("externallinkpath") {
            continue;
        }
        if let Some(r) = attribute(tag, "Target") {
            out.push_str(&rels[done..lt + r.start]);
            out.push_str(NOWHERE);
            done = lt + r.end;
        }
    }
    (done > 0).then(|| out + &rels[done..])
}

/// 开始标签里一个属性的值在哪（不含引号）。
fn attribute(tag: &str, name: &str) -> Option<std::ops::Range<usize>> {
    // 元素名到第一个空白为止
    let mut at = tag.find(char::is_whitespace)?;
    loop {
        let key = at + tag[at..].find(|c: char| !c.is_whitespace())?;
        let eq = key + tag[key..].find('=')?;
        let open = eq + 1 + tag[eq + 1..].find(|c: char| !c.is_whitespace())?;
        let quote = tag[open..]
            .chars()
            .next()
            .filter(|c| matches!(c, '"' | '\''))?;
        let end = open + 1 + tag[open + 1..].find(quote)?;
        if tag[key..eq].trim_end() == name {
            return Some(open + 1..end);
        }
        at = end + 1;
    }
}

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
    if app == App::Keynote {
        return dirs
            .into_iter()
            .flat_map(|dir| std::fs::read_dir(dir).into_iter().flatten().flatten())
            .map(|entry| entry.path())
            .filter(|path| {
                path.file_name()
                    .is_some_and(|n| n.to_string_lossy().starts_with("Keynote"))
                    && path.extension().is_some_and(|e| e == "app")
            })
            .find(|path| {
                let mut cmd = std::process::Command::new("/usr/bin/plutil");
                cmd.args(["-extract", "CFBundleIdentifier", "raw", "-o", "-"])
                    .arg(path.join("Contents/Info.plist"));
                crate::process::run(
                    &mut cmd,
                    &crate::process::Run {
                        limit: Some(Duration::from_secs(3)),
                        ..Default::default()
                    },
                )
                .is_ok_and(|r| {
                    r.status.success()
                        && String::from_utf8_lossy(&r.stdout).trim() == app.bundle_id()
                })
            });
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
/// 交给它打开、还没露面就被取消的副本，从交出去算起最多等它多久，等到了就关。
const APPEAR: Duration = Duration::from_secs(12);
/// 打开、关掉这类小步骤最长多久。
const STEP: Duration = Duration::from_secs(45);
/// 槽位目录里记着改宏的设置之前的值的文件。
const SECURITY: &str = "macro-setting";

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
    /// 交出去打开、还没有脚本跑成过：可能还没露面。
    opening: Option<std::time::Instant>,
    /// 改宏的设置之前的值。
    security: Option<String>,
    was_running: Option<bool>,
    outputs: Vec<PathBuf>,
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
        let mut slot = Self {
            app,
            dir,
            _lock: lock,
            cancel: cancel.clone(),
            tools,
            files: Vec::new(),
            opened: Vec::new(),
            opening: None,
            security: None,
            was_running: None,
            outputs: vec![],
        };
        // 上一次没改回宏的设置（进程被杀、Office 卡在对话框上）：先改回去
        if app != App::Keynote
            && let Ok(was) = std::fs::read_to_string(slot.dir.join(SECURITY))
        {
            slot.security = Some(was.trim().to_owned());
            slot.restore_macros();
        }
        Ok(slot)
    }

    pub fn app(&self) -> App {
        self.app
    }

    /// 放一份副本进槽位，交回它的路径（名字 `engine-<随机>.<ext>`，唯一）。
    pub fn put(&mut self, ext: &str, bytes: &[u8]) -> Result<PathBuf, Error> {
        let path = self.reserve(ext);
        std::fs::write(&path, bytes).map_err(io)?;
        Ok(path)
    }

    /// 给 Office 写出来的文件（另存、导出 PDF）留一个槽位里的路径：名字唯一，不先建文件，用完一样删掉。
    pub fn reserve(&mut self, ext: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let path = self.dir.join(format!(
            "engine-{}-{nanos:x}-{}.{ext}",
            std::process::id(),
            self.files.len()
        ));
        self.files.push(path.clone());
        path
    }

    /// 给导出留一个已存在的空文件。
    pub fn reserve_empty(&mut self, ext: &str) -> Result<PathBuf, Error> {
        let path = self.put(ext, b"")?;
        self.outputs.push(path.clone());
        Ok(path)
    }

    /// 文件夹式文稿的副本，不跟符号链接。
    pub fn put_dir(&mut self, ext: &str, source: &Path) -> Result<PathBuf, Error> {
        let path = self.reserve(ext);
        copy_dir(source, &path, &self.cancel)?;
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
        if self.app.slides() && self.was_running.is_none() {
            let source = format!("application id \"{}\" is running", self.app.bundle_id());
            self.was_running = Some(self.script(&source, &[], STEP)? != "false");
        }
        if self.app != App::Keynote && self.security.is_none() {
            self.disable_macros()?;
        }
        let mut open = std::process::Command::new(&self.tools.open);
        open.args(["-g", "-b", self.app.bundle_id()]).arg(path);
        // 先记下：打开超时、取消时也要按名字关掉它（Office 可能晚一步才打开）
        self.opened.push(Self::name(path));
        self.opening = Some(std::time::Instant::now());
        let done = self.run(&mut open, STEP)?;
        if !done.status.success() {
            // 系统的原话带着副本的路径，不往外交
            return Err(Error::Script(format!(
                "{} 打不开这份副本。",
                self.app.label()
            )));
        }
        Ok(())
    }

    /// Office 里这份文档换了名字（脚本里另存过）：出错、取消、用完时也按这个名字关掉它。
    pub fn renamed(&mut self, path: &Path) {
        self.opened.push(Self::name(path));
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
            let error = script_error(self.app, &done.stderr);
            if self.app.slides() && matches!(error, Error::Stuck(_)) {
                self.settle_outputs();
                self.close_all();
            }
            return Err(error);
        }
        self.opening = None;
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
                self.settle_outputs();
                self.close_all();
                Err(Error::Cancelled)
            }
            Err(crate::process::Stopped::TimedOut { .. }) => {
                self.settle_outputs();
                self.close_all();
                Err(Error::Stuck(self.app))
            }
            Err(e) => Err(Error::Script(format!("{}：{e}", self.app.label()))),
        }
    }

    fn disable_macros(&mut self) -> Result<(), Error> {
        let name = self.app.bundle_id();
        // 交回固定的词，不把 Office 的写法拼回脚本
        let script = format!(
            "tell application id \"{name}\"\nwith timeout of 30 seconds\nset s to automation security\n\
             if s is msoAutomationSecurityLow then\nset was to \"low\"\n\
             else if s is msoAutomationSecurityByUI then\nset was to \"by_ui\"\n\
             else if s is msoAutomationSecurityForceDisable then\nset was to \"force_disable\"\n\
             else\nset was to \"unknown\"\nend if\n\
             set automation security to msoAutomationSecurityForceDisable\nreturn was\nend timeout\nend tell"
        );
        let read = self.script(&script, &[], STEP)?;
        let known = |w: &str| MACRO_SETTINGS.iter().any(|(k, _)| *k == w);
        // 槽位目录里还记着上一次的原值（上次没改回去，这次开头也没改成）：那才是用户原来的，
        // 现在读到的多半是上次留下的「强制禁用」
        let kept = std::fs::read_to_string(self.dir.join(SECURITY))
            .ok()
            .map(|w| w.trim().to_owned())
            .filter(|w| known(w));
        // 读不出原来的值：改回「按界面问」，既不留在强制禁用，也不放开宏
        let was = match kept {
            Some(w) => w,
            None if known(&read) => read,
            None => "by_ui".into(),
        };
        // 记进槽位目录：这次没能改回去，下一次拿槽位时改
        let _ = std::fs::write(self.dir.join(SECURITY), &was);
        self.security = Some(was);
        Ok(())
    }

    /// 不保存关掉打开过的（按名字，只碰自己的）。Office 没在跑就不管。还没露面的等一等（[`APPEAR`]）；
    /// 一份都没关成的名字留着，丢掉槽位时再关一次。
    fn close_all(&mut self) {
        if self.opened.is_empty() {
            return;
        }
        let names = std::mem::take(&mut self.opened);
        while !self.close(&names) {
            if self.opening.is_none_or(|at| at.elapsed() >= APPEAR) {
                self.opened = names;
                return;
            }
            std::thread::sleep(Duration::from_millis(500));
        }
        self.opening = None;
    }

    /// 关成了哪怕一份就算（另存过的，原来的名字已经不在了）。一句话里按名字取、按名字关：先按序号认、再按序号关，
    /// 中间有文稿关掉，序号就会落到用户的文稿上。
    fn close(&self, names: &[String]) -> bool {
        let (name, doc) = (self.app.bundle_id(), self.app.document());
        let close = format!("close {doc} (n as text) saving no\nset done to \"closed\"");
        let script = format!(
            "on run argv\nset done to \"\"\nif application id \"{name}\" is running then\ntell application id \"{name}\"\n\
             with timeout of 10 seconds\nrepeat with n in argv\ntry\n{close}\n\
             end try\nend repeat\nend timeout\nend tell\nend if\nreturn done\nend run"
        );
        let mut cmd = std::process::Command::new(&self.tools.osascript);
        cmd.arg("-e").arg(script).args(names);
        crate::process::run(
            &mut cmd,
            &crate::process::Run {
                limit: Some(Duration::from_secs(15)),
                ..crate::process::Run::default()
            },
        )
        .is_ok_and(|r| String::from_utf8_lossy(&r.stdout).trim() == "closed")
    }

    fn settle_outputs(&self) {
        // 还没打开成的不会在写
        if !self.app.slides() || self.outputs.is_empty() || self.opening.is_some() {
            return;
        }
        let sizes = || {
            self.outputs
                .iter()
                .map(|p| std::fs::metadata(p).ok().map(|m| m.len()))
                .collect::<Vec<_>>()
        };
        let mut previous = sizes();
        let mut still = 0;
        for _ in 0..10 {
            std::thread::sleep(Duration::from_secs(1));
            let current = sizes();
            still = if current == previous { still + 1 } else { 0 };
            if still >= 3 {
                break;
            }
            previous = current;
        }
    }

    fn quit_if_owned(&self) {
        if self.was_running != Some(false) {
            return;
        }
        let id = self.app.bundle_id();
        let doc = self.app.document();
        let script = format!(
            "if application id \"{id}\" is running then\ntell application id \"{id}\"\nwith timeout of 5 seconds\nif (count of {doc}s) is 0 then\nquit saving ask\nelse\nreturn\nend if\nend timeout\nend tell\nend if\nrepeat 20 times\nif application id \"{id}\" is not running then exit repeat\ndelay 0.2\nend repeat"
        );
        let mut cmd = std::process::Command::new(&self.tools.osascript);
        cmd.arg("-e").arg(script);
        let _ = crate::process::run(
            &mut cmd,
            &crate::process::Run {
                limit: Some(Duration::from_secs(10)),
                ..Default::default()
            },
        );
    }

    /// 改回宏的设置；改成了（或 Office 没在跑，设置随它退出就没了）才删掉槽位目录里记着的原值。
    fn restore_macros(&mut self) {
        let Some(was) = self.security.take() else {
            return;
        };
        let marker = self.dir.join(SECURITY);
        let Some((_, was)) = MACRO_SETTINGS.iter().find(|(w, _)| *w == was) else {
            let _ = std::fs::remove_file(marker);
            return;
        };
        let name = self.app.bundle_id();
        let script = format!(
            "if application id \"{name}\" is running then\ntell application id \"{name}\"\nwith timeout of 10 seconds\n\
             set automation security to {was}\nend timeout\nend tell\nend if"
        );
        let mut cmd = std::process::Command::new(&self.tools.osascript);
        cmd.arg("-e").arg(script);
        let done = crate::process::run(
            &mut cmd,
            &crate::process::Run {
                limit: Some(Duration::from_secs(15)),
                ..crate::process::Run::default()
            },
        );
        if done.is_ok_and(|d| d.status.success()) {
            let _ = std::fs::remove_file(marker);
        }
    }
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.close_all();
        self.restore_macros();
        self.quit_if_owned();
        for file in &self.files {
            remove_copy(file);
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
        // Office 自己留下的锁文件是 `~$engine-…`
        if (name.starts_with("engine-") || name.starts_with("~$engine-")) && old {
            remove_copy(&e.path());
        }
    }
}

fn remove_copy(path: &Path) {
    if path.symlink_metadata().is_ok_and(|m| m.is_dir()) {
        let _ = std::fs::remove_dir_all(path);
    } else {
        let _ = std::fs::remove_file(path);
    }
}

fn copy_dir(from: &Path, to: &Path, cancel: &Cancel) -> Result<(), Error> {
    if !from.symlink_metadata().map_err(io)?.is_dir() {
        return Err(Error::Io("不是文稿目录".into()));
    }
    std::fs::create_dir(to).map_err(io)?;
    for entry in std::fs::read_dir(from).map_err(io)? {
        if cancel.is_cancelled() {
            return Err(Error::Cancelled);
        }
        let entry = entry.map_err(io)?;
        let kind = entry.file_type().map_err(io)?;
        let target = to.join(entry.file_name());
        if kind.is_dir() {
            copy_dir(&entry.path(), &target, cancel)?;
        } else if kind.is_file() {
            std::fs::copy(entry.path(), target).map_err(io)?;
        }
    }
    Ok(())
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
        // 原话是英文、可能带路径：只交错误号
        match error_number(&text) {
            Some(n) => Error::Script(format!("{} 的脚本出错（错误号 {n}）。", app.label())),
            None => Error::Script(format!("{} 的脚本出错。", app.label())),
        }
    }
}

/// osascript 出错那行末尾的「(-50)」。
fn error_number(text: &str) -> Option<i32> {
    let line = first_line(text.as_bytes());
    let inner = line.trim_end().strip_suffix(')')?;
    let at = inner.rfind('(')?;
    inner[at + 1..].parse().ok()
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    /// 假的 `open`、`osascript`：把参数记进 log；osascript 照 `mode` 文件里写的表现（`hang` 只卡一次）。
    fn fake(dir: &Path) -> Tools {
        let log = dir.join("log");
        let mode = dir.join("mode");
        let scripts = dir.join("scripts");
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
                "#!/bin/sh\nshift; echo \"$1\" >> '{scripts}'; source=$1; shift\necho \"script $*\" >> '{log}'\ncase \"$(cat '{mode}' 2>/dev/null)\" in\n\
                 cold|cold_other) case \"$source\" in \"application id \"*' is running') echo false ;; *'quit saving ask'*) if [ \"$(cat '{mode}')\" = cold ]; then echo quit >> '{log}'; fi ;; *'set done to'*) echo closed ;; *) echo low ;; esac ;;\n                 warm) case \"$source\" in *'set done to'*) echo closed ;; *) echo true ;; esac ;;\n                 late) case \"$source\" in *'set done to'*) rm '{mode}' ;; *) echo low ;; esac ;;\n                 hang) rm '{mode}'; sleep 30 ;;\nfail) rm '{mode}'; echo '/tmp/x.scpt: execution error: Parameter error. (-50)' >&2; exit 1 ;;\ndenied) echo 'execution error: Not authorized (-1743)' >&2; exit 1 ;;\n\
                 *) case \"$source\" in *'set done to'*) echo closed ;; *) echo low ;; esac ;;\nesac\n",
                log = log.display(),
                mode = mode.display(),
                scripts = scripts.display()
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
    fn slides_slots_close_their_own_copies_and_only_quit_cold_apps() {
        for (app, mode) in [
            (App::PowerPoint, "cold"),
            (App::Keynote, "cold"),
            (App::PowerPoint, "warm"),
            (App::Keynote, "cold_other"),
        ] {
            let (dir, tools) = setup();
            std::fs::write(dir.path().join("mode"), mode).unwrap();
            let base = dir.path().join("slots");
            let path;
            let output;
            {
                let mut slot = Slot::take_in(app, &base, &Cancel::new(), WAIT, tools).unwrap();
                path = slot.put("pptx", b"x").unwrap();
                output = slot.reserve_empty("pdf").unwrap();
                assert_eq!(std::fs::metadata(&output).unwrap().len(), 0);
                slot.open(&path).unwrap();
                assert_eq!(slot.was_running, Some(mode == "warm"));
                assert_eq!(slot.dir.join(SECURITY).exists(), app == App::PowerPoint);
            }
            assert!(!path.exists() && !output.exists());
            let scripts = std::fs::read_to_string(dir.path().join("scripts")).unwrap();
            assert_eq!(scripts.contains("quit saving ask"), mode != "warm");
            assert_eq!(
                log(dir.path()).lines().any(|line| line == "quit"),
                mode == "cold"
            );
            if app == App::Keynote {
                assert!(!scripts.contains("automation security"));
                assert!(scripts.contains("close document (n as text) saving no"));
            } else {
                assert!(
                    scripts.contains("if (count of presentations) is 0 then") || mode == "warm"
                );
                assert!(scripts.contains("close presentation (n as text) saving no"));
            }
        }
    }

    #[test]
    fn cancelled_slide_export_waits_for_output_then_cleans() {
        let (dir, tools) = setup();
        let cancel = Cancel::new();
        let mut slot = Slot::take_in(
            App::Keynote,
            &dir.path().join("slots"),
            &cancel,
            WAIT,
            tools,
        )
        .unwrap();
        let input = slot.put("key", b"copy").unwrap();
        let output = slot.reserve_empty("pdf").unwrap();
        slot.open(&input).unwrap();
        std::fs::write(dir.path().join("mode"), "hang").unwrap();
        let writer = output.clone();
        let stop = cancel.clone();
        let worker = std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(200));
            stop.cancel();
            std::thread::sleep(Duration::from_secs(1));
            std::fs::write(&writer, b"export").unwrap();
            std::thread::sleep(Duration::from_secs(1));
            std::fs::write(writer, b"export complete").unwrap();
        });
        assert_eq!(slot.script("export", &[], STEP), Err(Error::Cancelled));
        worker.join().unwrap();
        assert_eq!(std::fs::read(&output).unwrap(), b"export complete");
        assert!(got_closed(&log(dir.path()), &Slot::name(&input)));
        drop(slot);
        assert!(!input.exists() && !output.exists());
    }

    /// 取消时副本还没在软件里露面：等到它露面再关，不是扑一次空就算了。
    #[test]
    fn a_copy_that_opens_late_is_still_closed() {
        let (dir, tools) = setup();
        let mut slot = Slot::take_in(
            App::PowerPoint,
            &dir.path().join("slots"),
            &Cancel::new(),
            WAIT,
            tools,
        )
        .unwrap();
        let path = slot.put("pptx", b"x").unwrap();
        slot.open(&path).unwrap();
        std::fs::write(dir.path().join("mode"), "late").unwrap();
        slot.close_all();
        let name = Slot::name(&path);
        let closes = |log: &str| {
            log.lines()
                .filter(|l| *l == format!("script {name}"))
                .count()
        };
        assert_eq!(closes(&log(dir.path())), 2, "{}", log(dir.path()));
        drop(slot);
        assert_eq!(closes(&log(dir.path())), 2, "关成了不再关");
    }

    #[test]
    fn slides_package_copy_is_cleaned_and_links_are_skipped() {
        let (dir, tools) = setup();
        let source = dir.path().join("source.key");
        std::fs::create_dir_all(source.join("Index")).unwrap();
        std::fs::write(source.join("Index/data"), "data").unwrap();
        std::os::unix::fs::symlink(source.join("Index/data"), source.join("link")).unwrap();
        let copy;
        {
            let mut slot = Slot::take_in(
                App::Keynote,
                &dir.path().join("slots"),
                &Cancel::new(),
                WAIT,
                tools,
            )
            .unwrap();
            copy = slot.put_dir("key", &source).unwrap();
            assert_eq!(std::fs::read(copy.join("Index/data")).unwrap(), b"data");
            assert!(!copy.join("link").exists());
        }
        assert!(!copy.exists() && source.exists());
    }

    #[test]
    fn remote_relationships_point_nowhere() {
        let t = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
        let link = format!(
            r#"<Relationship Id="rId1" Type="{t}/hyperlink" Target="https://a.b/c" TargetMode="External"/>"#
        );
        let book = format!(
            r#"<Relationship Id="rId2" Type="{t}/externalLinkPath" Target="https://a.b/x.xlsx" TargetMode="External"/>"#
        );
        let inside = format!(r#"<Relationship Id="rId3" Type="{t}/image" Target="media/a.png"/>"#);
        let kept =
            format!("<?xml version=\"1.0\"?><Relationships>{link}{book}{inside}</Relationships>");
        assert_eq!(without_remote(&kept), None);
        // 写法不同也认得出：前缀、单引号、引号里的 >、大小写、空格、注释、带结束标签的
        let remote = format!(
            "<Relationships><!-- <a> --><p:Relationship TargetMode = 'external' Target='http://a.b/x?1>2' Id='rId4' Type='{t}/image'></p:Relationship>\
             {link}<Relationship Id=\"rId5\" Type=\"{t}/attachedTemplate\" Target=\"\\\\host\\t.dotm\" TargetMode=\"External\"/></Relationships>"
        );
        let out = without_remote(&remote).unwrap();
        assert_eq!(out.matches(NOWHERE).count(), 2);
        assert!(!out.contains("x?1>2") && !out.contains("t.dotm"), "{out}");
        assert!(out.contains(&link) && out.contains("Id='rId4'") && out.contains("Id=\"rId5\""));
        assert_eq!(without_remote(&out).as_deref(), Some(out.as_str()));
        // 坏掉的 XML 不崩
        for bad in [
            "<",
            "<Relationship",
            "<!-- ",
            "<Relationship Target=\"x",
            "<Relationship a b='",
        ] {
            assert_eq!(without_remote(bad), None);
        }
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
        // 放开后机器忙时锁可能晚一点才放出，等一会儿再取
        assert!(Slot::take_in(App::Word, &base, &cancel, WAIT, tools).is_ok());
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
    fn a_macro_setting_left_behind_is_restored_on_the_next_take() {
        let (dir, tools) = setup();
        let base = dir.path().join("slots");
        let cancel = Cancel::new();
        {
            let mut slot = Slot::take_in(App::Excel, &base, &cancel, WAIT, tools.clone()).unwrap();
            let path = slot.put("xlsx", b"x").unwrap();
            slot.open(&path).unwrap();
            assert_eq!(
                std::fs::read_to_string(base.join("excel").join(SECURITY)).unwrap(),
                "low",
                "改之前记下原值"
            );
            let out = slot.reserve("pdf");
            assert!(out.starts_with(base.join("excel")) && !out.exists());
        }
        let marker = base.join("excel").join(SECURITY);
        assert!(!marker.exists(), "改回去了就删掉");
        // 上一次没改回去（进程被杀）：下一次拿槽位时改
        std::fs::write(&marker, "by_ui").unwrap();
        let before = log(dir.path()).lines().count();
        let _slot = Slot::take_in(App::Excel, &base, &cancel, WAIT, tools).unwrap();
        assert!(!marker.exists());
        assert_eq!(log(dir.path()).lines().count(), before + 1);
    }

    #[test]
    fn the_original_macro_setting_survives_a_failed_restore() {
        let (dir, tools) = setup();
        let base = dir.path().join("slots");
        let marker = base.join("excel").join(SECURITY);
        std::fs::create_dir_all(marker.parent().unwrap()).unwrap();
        std::fs::write(&marker, "by_ui").unwrap();
        // 拿槽位时改回没成功：记着的原值留着
        std::fs::write(dir.path().join("mode"), "fail").unwrap();
        let cancel = Cancel::new();
        let mut slot = Slot::take_in(App::Excel, &base, &cancel, WAIT, tools).unwrap();
        assert_eq!(std::fs::read_to_string(&marker).unwrap(), "by_ui");
        // 这次读到的（假的一律答 low）不盖掉它
        let path = slot.put("xlsx", b"x").unwrap();
        slot.open(&path).unwrap();
        assert_eq!(std::fs::read_to_string(&marker).unwrap(), "by_ui");
    }

    #[test]
    fn script_errors_keep_only_the_number() {
        let (dir, tools) = setup();
        let base = dir.path().join("slots");
        let cancel = Cancel::new();
        let mut slot = Slot::take_in(App::Excel, &base, &cancel, WAIT, tools).unwrap();
        std::fs::write(dir.path().join("mode"), "fail").unwrap();
        let e = slot.script("x", &[], STEP).unwrap_err().to_string();
        assert!(e.contains("错误号 -50"), "{e}");
        assert!(!e.contains("/tmp") && !e.contains("Parameter"), "{e}");
    }

    #[test]
    fn old_copies_are_cleared_on_take() {
        let (dir, tools) = setup();
        let base = dir.path().join("slots");
        let excel = base.join("excel");
        std::fs::create_dir_all(&excel).unwrap();
        let old = excel.join("engine-old.xlsx");
        let owner = excel.join("~$engine-old.xlsx");
        let fresh = excel.join("engine-fresh.xlsx");
        let old_dir = excel.join("engine-old.key");
        std::fs::create_dir(&old_dir).unwrap();
        std::fs::write(old_dir.join("file"), b"x").unwrap();
        let past = std::time::SystemTime::now() - Duration::from_secs(7200);
        for f in [&old, &owner, &fresh] {
            std::fs::write(f, b"").unwrap();
        }
        std::fs::File::open(&old_dir)
            .unwrap()
            .set_modified(past)
            .unwrap();
        for f in [&old, &owner] {
            std::fs::File::options()
                .write(true)
                .open(f)
                .unwrap()
                .set_modified(past)
                .unwrap();
        }
        let _slot = Slot::take_in(App::Excel, &base, &Cancel::new(), WAIT, tools).unwrap();
        assert!(!old.exists() && !owner.exists() && !old_dir.exists() && fresh.exists());
    }
}
