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
        let value = |attr: &str| attribute(tag, attr).and_then(|r| decoded_attribute(&tag[r]));
        let external =
            value("TargetMode").is_some_and(|m| m.trim().eq_ignore_ascii_case("external"));
        let kind = value("Type")
            .map(|t| {
                t.trim()
                    .rsplit('/')
                    .next()
                    .unwrap_or_default()
                    .to_ascii_lowercase()
            })
            .unwrap_or_default();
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

/// XML 属性值中的预定义实体和数字字符引用。
fn decoded_attribute(mut value: &str) -> Option<String> {
    let mut out = String::new();
    while let Some((before, entity)) = value.split_once('&') {
        out.push_str(before);
        let (entity, rest) = entity.split_once(';')?;
        let c = match entity {
            "amp" => '&',
            "lt" => '<',
            "gt" => '>',
            "apos" => '\'',
            "quot" => '"',
            _ => {
                let number = if let Some(hex) = entity.strip_prefix("#x") {
                    u32::from_str_radix(hex, 16).ok()?
                } else {
                    entity.strip_prefix('#')?.parse().ok()?
                };
                char::from_u32(number)?
            }
        };
        out.push(c);
        value = rest;
    }
    out.push_str(value);
    Some(out)
}

/// 关系部件的 XML 文字（UTF-8 或带 BOM 的 UTF-16）。
pub fn relationship_text(bytes: &[u8]) -> Result<std::borrow::Cow<'_, str>, Error> {
    let bad = || Error::Io("关系部件编码无效".into());
    if bytes.starts_with(&[0xff, 0xfe]) || bytes.starts_with(&[0xfe, 0xff]) {
        let little = bytes[0] == 0xff;
        let (pairs, rest) = bytes[2..].as_chunks::<2>();
        if !rest.is_empty() {
            return Err(bad());
        }
        let units: Vec<_> = pairs
            .iter()
            .map(|p| {
                if little {
                    u16::from_le_bytes(*p)
                } else {
                    u16::from_be_bytes(*p)
                }
            })
            .collect();
        return String::from_utf16(&units)
            .map(Into::into)
            .map_err(|_| bad());
    }
    std::str::from_utf8(bytes)
        .map(Into::into)
        .map_err(|_| bad())
}

/// 按原关系部件的 BOM 写回（原字节的开头即可）。
pub fn relationship_bytes(xml: &str, original: &[u8]) -> Vec<u8> {
    if original.starts_with(&[0xff, 0xfe]) || original.starts_with(&[0xfe, 0xff]) {
        let little = original[0] == 0xff;
        let mut out = original[..2].to_vec();
        out.extend(xml.encode_utf16().flat_map(|u| {
            if little {
                u.to_le_bytes()
            } else {
                u.to_be_bytes()
            }
        }));
        out
    } else {
        xml.as_bytes().to_vec()
    }
}

/// 关系部件按原编码屏蔽外链。
pub fn without_remote_bytes(bytes: &[u8]) -> Result<Option<Vec<u8>>, Error> {
    Ok(without_remote(&relationship_text(bytes)?).map(|xml| relationship_bytes(&xml, bytes)))
}

/// 读取之前和读取过程中都守住大小上限（包括正在被 Office 写大的文件）。
pub fn read_within(path: &Path, max: u64) -> std::io::Result<Vec<u8>> {
    use std::io::Read;
    let file = std::fs::File::open(path)?;
    if file.metadata()?.len() > max {
        return Err(std::io::ErrorKind::FileTooLarge.into());
    }
    let mut bytes = Vec::new();
    file.take(max.saturating_add(1)).read_to_end(&mut bytes)?;
    if bytes.len() as u64 > max {
        return Err(std::io::ErrorKind::FileTooLarge.into());
    }
    Ok(bytes)
}

/// 页图的页码（从小到大）写回「1-3,5」。
pub fn page_spec(pages: &[u32]) -> String {
    let mut parts: Vec<String> = vec![];
    let mut i = 0;
    while i < pages.len() {
        let mut j = i;
        while j + 1 < pages.len() && pages[j + 1] == pages[j] + 1 {
            j += 1;
        }
        parts.push(if i == j {
            pages[i].to_string()
        } else {
            format!("{}-{}", pages[i], pages[j])
        });
        i = j + 1;
    }
    parts.join(",")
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
/// 出错、取消后关闭副本的总时限（含析构重试）。
const APPEAR: Duration = Duration::from_secs(12);
/// 关一份文稿的脚本最长多久。
const STEP_CLOSE: Duration = Duration::from_secs(15);
/// 打开、关掉这类小步骤最长多久。
const STEP: Duration = Duration::from_secs(45);
/// 冷启动等软件回应的时限。
const STARTUP: Duration = Duration::from_secs(60);
/// 槽位目录里记着改宏的设置之前的值的文件。
const SECURITY: &str = "macro-setting";
/// 同上，改 Word 的提示设置之前的值。
const ALERTS: &str = "word-alerts";
/// Word 的提示设置：交回、记下的词，和改回去的写法。本来就不弹的不用改。
const ALERT_LEVELS: [(&str, &str); 2] =
    [("all", "alerts all"), ("message box", "alerts message box")];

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

/// 拿到的槽位：丢掉时关掉打开过的文档、删副本、改回宏和提示的设置、放开锁。
pub struct Slot {
    app: App,
    dir: PathBuf,
    _lock: std::fs::File,
    cancel: Cancel,
    tools: Tools,
    /// 放进来的副本。
    files: Vec<PathBuf>,
    /// 交给 Office 打开过的，每份文稿的原名及另存后的名字。
    opened: Vec<Vec<String>>,
    /// Word 更新先登记另存的名字，再交给 Office 打开。
    pending_names: Vec<String>,
    cleanup_deadline: Option<std::time::Instant>,
    /// 交出去打开、还没有脚本跑成过：可能还没露面。
    opening: Option<std::time::Instant>,
    /// 改宏的设置之前的值。
    security: Option<String>,
    /// 改 Word 的提示设置之前的值（[`ALERT_LEVELS`] 里的一条）。
    alerts: Option<(&'static str, &'static str)>,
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
        let mut slot = Self {
            app,
            dir,
            _lock: lock,
            cancel: cancel.clone(),
            tools,
            files: Vec::new(),
            opened: Vec::new(),
            pending_names: Vec::new(),
            cleanup_deadline: None,
            opening: None,
            security: None,
            alerts: None,
            was_running: None,
            outputs: vec![],
        };
        // 上一个借的人正常走完不留副本；留着的才可能还开在软件里
        if leftovers(&slot.dir) && slot.recover_copies() {
            clear_stale(&slot.dir);
        }
        // 上一次没改回宏的设置（进程被杀、Office 卡在对话框上）：先改回去
        if app != App::Keynote
            && let Ok(was) = std::fs::read_to_string(slot.dir.join(SECURITY))
        {
            slot.security = Some(was.trim().to_owned());
            slot.restore_macros();
        }
        if app == App::Word {
            slot.alerts = slot.kept_alerts();
            slot.restore_alerts();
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
    // 按名字关闭副本的前提是这个名字唯一。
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
        if self.opened.is_empty() && !self.cancel.is_cancelled() {
            self.cleanup_deadline = None;
        }
        self.ensure_running(STARTUP)?;
        if self.app != App::Keynote && self.security.is_none() {
            self.disable_macros()?;
        }
        let mut open = std::process::Command::new(&self.tools.open);
        open.args(["-g", "-b", self.app.bundle_id()]).arg(path);
        // 先记下：打开超时、取消时也要按名字关掉它（Office 可能晚一步才打开）
        let mut names = vec![Self::name(path)];
        names.append(&mut self.pending_names);
        if let Some(existing) = self.opened.iter_mut().find(|old| old[0] == names[0]) {
            existing.extend(names.into_iter().skip(1));
        } else {
            self.opened.push(names);
        }
        self.opening = Some(std::time::Instant::now());
        let done = self.run(&mut open, STEP)?;
        if !done.status.success() {
            self.close_all();
            // 系统的原话带着副本的路径，不往外交
            return Err(Error::Script(format!(
                "{} 打不开这份副本。",
                self.app.label()
            )));
        }
        Ok(())
    }

    /// 等不到打开的副本时重开：先按登记的名字关掉自己的副本（若已打开），再交给 Office。
    pub fn reopen(&mut self, path: &Path) -> Result<(), Error> {
        self.close_all();
        self.cleanup_deadline = None;
        self.open(path)
    }

    /// Office 里这份文档换了名字（脚本里另存过）：出错、取消、用完时也按这个名字关掉它。
    pub fn renamed(&mut self, path: &Path) {
        if let Some(names) = self.opened.last_mut() {
            names.push(Self::name(path));
        } else {
            self.pending_names.push(Self::name(path));
        }
    }

    /// 跑一段 AppleScript（`on run argv` 收 `args`），交回它的标准输出（去掉末尾换行）。脚本自己要带
    /// `with timeout`；`limit` 是外面的保险，到了当它卡在对话框上：不保存关掉打开过的，报 [`Error::Stuck`]。
    pub fn script(
        &mut self,
        source: &str,
        args: &[&str],
        limit: Duration,
    ) -> Result<String, Error> {
        self.ensure_running(STARTUP)?;
        let mut cmd = std::process::Command::new(&self.tools.osascript);
        cmd.arg("-e").arg(source).args(args);
        let done = self.run(&mut cmd, limit)?;
        if !done.status.success() {
            let error = script_error(self.app, &done.stderr);
            self.cleanup_deadline
                .get_or_insert_with(|| std::time::Instant::now() + APPEAR);
            if matches!(error, Error::Stuck(_)) {
                self.settle_outputs();
            }
            self.close_all();
            return Err(error);
        }
        self.opening = None;
        Ok(String::from_utf8_lossy(&done.stdout)
            .trim_end_matches('\n')
            .to_owned())
    }

    /// Word 在脚本运行时不弹提示；槽位丢掉时改回原来的（取消了也改回）。
    pub fn quiet_word(&mut self) -> Result<(), Error> {
        let tell = |line: &str| {
            format!(
                "tell application id \"{}\"\nwith timeout of 30 seconds\n{line}\nend timeout\nend tell",
                App::Word.bundle_id()
            )
        };
        // 交回固定的词，不把 Word 的写法拼回脚本
        let was = self.script(
            &tell(
                "set a to display alerts\nif a is alerts none then return \"none\"\nif a is alerts message box then return \"message box\"\nreturn \"all\"",
            ),
            &[],
            STEP,
        )?;
        // 上次没改回去的，记着的才是用户原来的
        let kept = self.kept_alerts();
        if kept.is_none() && was == "none" {
            return Ok(());
        }
        let level = kept
            .or_else(|| ALERT_LEVELS.into_iter().find(|(w, _)| *w == was))
            .unwrap_or(ALERT_LEVELS[0]);
        // 先记下再改：改到一半被取消、整个进程被杀，都知道原来是什么
        if kept.is_none() {
            std::fs::write(self.dir.join(ALERTS), level.0).map_err(io)?;
        }
        self.alerts = Some(level);
        self.script(&tell("set display alerts to alerts none"), &[], STEP)?;
        Ok(())
    }

    /// 首次借用时，冷启动加进程级防 App Nap 参数，避免后台空闲后脚本被降优先级。
    fn ensure_running(&mut self, limit: Duration) -> Result<(), Error> {
        if self.was_running.is_some() {
            return Ok(());
        }
        let id = self.app.bundle_id();
        let mut cmd = std::process::Command::new(&self.tools.osascript);
        cmd.arg("-e")
            .arg(format!("application id \"{id}\" is running"));
        let done = self.run(&mut cmd, STEP)?;
        if !done.status.success() {
            return Err(script_error(self.app, &done.stderr));
        }
        if String::from_utf8_lossy(&done.stdout).trim() != "false" {
            self.was_running = Some(true);
            return Ok(());
        }
        let mut cmd = std::process::Command::new(&self.tools.open);
        cmd.args(["-g", "-b", id, "--args", "-NSAppSleepDisabled", "YES"]);
        let done = self.run(&mut cmd, STEP)?;
        if !done.status.success() {
            return Err(Error::Script(format!("{} 启动失败。", self.app.label())));
        }
        let mut cmd = std::process::Command::new(&self.tools.osascript);
        cmd.arg("-e").arg(format!(
            "repeat until application id \"{id}\" is running\ndelay 0.2\nend repeat\nwith timeout of {} seconds\ntell application id \"{id}\" to get version\nend timeout",
            limit.as_secs().max(1)
        ));
        let done = self.run(&mut cmd, limit)?;
        if !done.status.success() {
            return Err(script_error(self.app, &done.stderr));
        }
        self.was_running = Some(false);
        Ok(())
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
                self.cleanup_deadline
                    .get_or_insert_with(|| std::time::Instant::now() + APPEAR);
                self.settle_outputs();
                self.close_all();
                Err(Error::Cancelled)
            }
            Err(crate::process::Stopped::TimedOut { .. }) => {
                self.cleanup_deadline
                    .get_or_insert_with(|| std::time::Instant::now() + APPEAR);
                self.settle_outputs();
                self.close_all();
                Err(Error::Stuck(self.app))
            }
            Err(e) => {
                self.close_all();
                Err(Error::Script(format!("{}：{e}", self.app.label())))
            }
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
             return was\nend timeout\nend tell"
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
        let had_record = kept.is_some();
        let was = match kept {
            Some(w) => w,
            None if known(&read) => read,
            None => "by_ui".into(),
        };
        // 记进槽位目录：这次没能改回去，下一次拿槽位时改
        if !had_record {
            std::fs::write(self.dir.join(SECURITY), &was).map_err(io)?;
        }
        self.security = Some(was);
        let script = format!(
            "tell application id \"{name}\"\nwith timeout of 30 seconds\nset automation security to msoAutomationSecurityForceDisable\nend timeout\nend tell"
        );
        self.script(&script, &[], STEP)?;
        Ok(())
    }

    /// 进程被杀后，槽位里可能还有打开的副本。先按路径认出自己的文稿、收集名字，再按名字关。
    /// 不为恢复去启动软件；失败时保留旧文件。
    fn recover_copies(&self) -> bool {
        let Ok(dir) = self.dir.canonicalize() else {
            return false;
        };
        let prefix = format!("{}/", dir.to_string_lossy());
        let script = recovery_script(self.app);
        let mut cmd = std::process::Command::new(&self.tools.osascript);
        cmd.arg("-e").arg(script).arg(prefix);
        crate::process::run(
            &mut cmd,
            &crate::process::Run {
                limit: Some(Duration::from_secs(10)),
                cancel: Some(&self.cancel),
                ..Default::default()
            },
        )
        .is_ok_and(|r| r.status.success() && String::from_utf8_lossy(&r.stdout).trim() != "true")
    }

    /// 不保存关掉打开过的（按名字，只碰自己的）；每份文稿独立确认，另存前后的名字算一份。
    /// 软件里已经没有的（脚本自己关了、软件没在跑）不用等；交出去还没露面的、关不掉的，
    /// 重试到截止时间（和析构共用一个绝对时间，[`APPEAR`]），到点还没确认的留着名字和副本，
    /// 下一次拿槽位时再关（[`Self::recover_copies`]）。
    fn close_all(&mut self) {
        if self.opened.is_empty() {
            return;
        }
        let deadline = *self
            .cleanup_deadline
            .get_or_insert_with(|| std::time::Instant::now() + APPEAR);
        loop {
            let mut i = 0;
            while i < self.opened.len() {
                let remaining = deadline.saturating_duration_since(std::time::Instant::now());
                if remaining.is_zero() {
                    return;
                }
                let settled = match self.close(&self.opened[i], remaining.min(STEP_CLOSE)) {
                    Closed::Yes => true,
                    // 交出去打开、还没有脚本跑成过：可能只是还没露面
                    Closed::Gone => self.opening.is_none(),
                    Closed::Unknown => false,
                };
                if settled {
                    self.opened.remove(i);
                } else {
                    i += 1;
                }
            }
            if self.opened.is_empty() {
                break;
            }
            let remaining = deadline.saturating_duration_since(std::time::Instant::now());
            if remaining.is_zero() {
                return;
            }
            std::thread::sleep(remaining.min(Duration::from_millis(500)));
        }
        self.opening = None;
    }

    /// 关一份文稿（它用过的几个名字）。一句话里按名字取、按名字关：先按序号认、再按序号关，
    /// 中间有文稿关掉，序号就会落到用户的文稿上。名单取不到时照样按名字试着关，关不成算不知道。
    fn close(&self, names: &[String], limit: Duration) -> Closed {
        let (name, doc) = (self.app.bundle_id(), self.app.document());
        let script = format!(
            "on run argv\nset done to \"gone\"\nif application id \"{name}\" is running then\n\
             tell application id \"{name}\"\nwith timeout of 10 seconds\n\
             set listed to true\nset present to {{}}\n\
             try\nif (count of every {doc}) > 0 then set present to name of every {doc}\n\
             on error\nset listed to false\nend try\n\
             repeat with n in argv\nif (not listed) or (present contains (n as text)) then\n\
             set done to \"unknown\"\n\
             try\nclose {doc} (n as text) saving no\nset done to \"closed\"\nexit repeat\nend try\n\
             end if\nend repeat\nend timeout\nend tell\nend if\nreturn done\nend run"
        );
        let mut cmd = std::process::Command::new(&self.tools.osascript);
        cmd.arg("-e").arg(script).args(names);
        let ran = crate::process::run(
            &mut cmd,
            &crate::process::Run {
                limit: Some(limit),
                ..Default::default()
            },
        );
        match ran {
            Ok(r) if r.status.success() => match String::from_utf8_lossy(&r.stdout).trim() {
                "closed" => Closed::Yes,
                "gone" => Closed::Gone,
                _ => Closed::Unknown,
            },
            _ => Closed::Unknown,
        }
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
            let remaining = self.cleanup_deadline.map_or(Duration::from_secs(1), |at| {
                at.saturating_duration_since(std::time::Instant::now())
            });
            if remaining.is_zero() {
                break;
            }
            std::thread::sleep(remaining.min(Duration::from_secs(1)));
            let current = sizes();
            still = if current == previous { still + 1 } else { 0 };
            if still >= 3 {
                break;
            }
            previous = current;
        }
    }

    // 查询运行状态与打开之间、数完文稿与退出之间各有毫秒级窗口；saving ask 保留未存的改动。
    fn quit_if_owned(&self) {
        if !self.app.slides() || self.was_running != Some(false) || !self.opened.is_empty() {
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
        if self.put_back(&format!("set automation security to {was}")) {
            let _ = std::fs::remove_file(marker);
        }
    }

    /// 槽位目录里记着的提示设置原值。
    fn kept_alerts(&self) -> Option<(&'static str, &'static str)> {
        let was = std::fs::read_to_string(self.dir.join(ALERTS)).ok()?;
        ALERT_LEVELS.into_iter().find(|(w, _)| *w == was.trim())
    }

    /// 改回 Word 的提示设置，改成了才删掉记着的原值（没改成的下次拿槽位再改）。
    fn restore_alerts(&mut self) {
        if let Some((_, was)) = self.alerts.take()
            && self.put_back(&format!("set display alerts to {was}"))
        {
            let _ = std::fs::remove_file(self.dir.join(ALERTS));
        }
    }

    /// 改回一项设置：自己的时限、不看取消；软件没在跑就不为它启动。交回做成了没有。
    fn put_back(&self, line: &str) -> bool {
        let name = self.app.bundle_id();
        let script = format!(
            "if application id \"{name}\" is running then\ntell application id \"{name}\"\nwith timeout of 10 seconds\n\
             {line}\nend timeout\nend tell\nend if"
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
        done.is_ok_and(|d| d.status.success())
    }
}

/// 按路径认出槽位里还开着的副本、按名字关；交回有没有关不掉的。
fn recovery_script(app: App) -> String {
    let (id, doc) = (app.bundle_id(), app.document());
    let path = match app {
        App::Keynote => format!("set p to POSIX path of (file of {doc} n)"),
        App::PowerPoint => format!(
            "try\nset p to full name of {doc} n as text\nif p does not start with \"/\" then set p to POSIX path of (p as alias)\non error\nset p to path of {doc} n as text\nif p does not start with \"/\" then set p to POSIX path of (p as alias)\nif p does not end with \"/\" then set p to p & \"/\"\nset p to p & n\nend try"
        ),
        _ => format!(
            "set p to full name of {doc} n as text\nif p does not start with \"/\" then set p to POSIX path of (p as alias)"
        ),
    };
    // 先要一串名字再逐个看：Word 不认 `repeat with d in every document`（-1708）。
    // `considering case` 放在 `tell` 外面：Word 自己有个属性叫 case，写在里面编译不过。
    format!(
        "on run argv\nset slotPrefix to item 1 of argv\nset ownedNames to {{}}\nset allNames to {{}}\nset couldNotClose to false\nconsidering case\nif application id \"{id}\" is running then\ntell application id \"{id}\"\nwith timeout of 8 seconds\nif (count of {doc}s) > 0 then set allNames to name of every {doc}\nrepeat with d in allNames\ntry\nset n to d as text\nif n starts with \"engine-\" then\n{path}\nif p is (slotPrefix & n) or p is (slotPrefix & n & \"/\") then set end of ownedNames to n\nend if\nend try\nend repeat\nrepeat with n in ownedNames\ntry\nclose {doc} (n as text) saving no\non error\nset couldNotClose to true\nend try\nend repeat\nend timeout\nend tell\nend if\nend considering\nreturn couldNotClose\nend run"
    )
}

/// 关一份文稿的结果。
enum Closed {
    Yes,
    /// 软件没在跑，或它的文稿里没有这几个名字。
    Gone,
    /// 关不掉、脚本没跑成：不知道还在不在。
    Unknown,
}

impl Drop for Slot {
    fn drop(&mut self) {
        self.close_all();
        self.restore_alerts();
        self.restore_macros();
        self.quit_if_owned();
        if self.opened.is_empty() {
            for file in &self.files {
                remove_copy(file);
            }
        }
    }
}

/// 槽位里有没有上一次留下的副本（含 Office 自己的 `~$engine-…` 锁文件）。
fn leftovers(dir: &Path) -> bool {
    std::fs::read_dir(dir).is_ok_and(|entries| {
        entries.flatten().any(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            name.starts_with("engine-") || name.starts_with("~$engine-")
        })
    })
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
            // 问它什么都没有回话（变量没定义、没有结果）：开着启动时的提示框就是这样，不会自己好
            Some(-2753 | -2763) => Error::Script(format!(
                "{0} 不回话，多半开着一个提示框：到 {0} 里关掉它再试。",
                app.label()
            )),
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
                "#!/bin/sh\nshift; echo \"$1\" >> '{scripts}'; source=$1; shift\ncase \"$source\" in *'set ownedNames to'*) echo recovery >> '{log}'; exit 0 ;; esac\ncase \"$source\" in \"application id \"*' is running') case \"$(cat '{mode}' 2>/dev/null)\" in cold|cold_other) echo false ;; *) echo true ;; esac; exit 0 ;; esac\necho \"script $*\" >> '{log}'\nif [ -f '{hang_on}' ]; then case \"$source\" in *\"$(cat '{hang_on}')\"*) rm '{hang_on}'; touch '{hung}'; sleep 30 ;; esac; fi\ncase \"$(cat '{mode}' 2>/dev/null)\" in\n\
                 cold|cold_other) case \"$source\" in *'quit saving ask'*) if [ \"$(cat '{mode}')\" = cold ]; then echo quit >> '{log}'; fi ;; *'set done to'*) echo closed ;; *) echo low ;; esac ;;\n                 warm) case \"$source\" in *'set done to'*) echo closed ;; *) echo true ;; esac ;;\n                 late) case \"$source\" in *'set done to'*) rm '{mode}' ;; *) echo low ;; esac ;;\n                 hang) rm '{mode}'; sleep 30 ;;\nfail) rm '{mode}'; echo '/tmp/x.scpt: execution error: Parameter error. (-50)' >&2; exit 1 ;;\ndenied) echo 'execution error: Not authorized (-1743)' >&2; exit 1 ;;\n\
                 *) case \"$source\" in *'set done to'*) echo closed ;; *) echo low ;; esac ;;\nesac\n",
                log = log.display(),
                mode = mode.display(),
                scripts = scripts.display(),
                hang_on = dir.join("hang_on").display(),
                hung = dir.join("hung").display()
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
    fn page_specs_join_runs() {
        assert_eq!(page_spec(&[1, 2, 3, 5, 7, 8]), "1-3,5,7-8");
    }

    #[test]
    fn cold_office_starts_without_app_nap_before_talking_to_it() {
        for app in [App::Excel, App::Word, App::PowerPoint, App::Keynote] {
            for mode in ["cold", "warm"] {
                let (dir, tools) = setup();
                std::fs::write(dir.path().join("mode"), mode).unwrap();
                let mut slot =
                    Slot::take_in(app, &dir.path().join("slots"), &Cancel::new(), WAIT, tools)
                        .unwrap();
                let input = slot.put("docx", b"x").unwrap();
                slot.open(&input).unwrap();
                slot.script("x", &[], STEP).unwrap();
                let calls = log(dir.path());
                let launch = format!(
                    "open -g -b {} --args -NSAppSleepDisabled YES",
                    app.bundle_id()
                );
                if mode == "cold" {
                    assert_eq!(calls.lines().next(), Some(launch.as_str()), "{calls}");
                    assert_eq!(calls.lines().filter(|line| *line == launch).count(), 1);
                    assert!(
                        std::fs::read_to_string(dir.path().join("scripts"))
                            .unwrap()
                            .contains("get version")
                    );
                } else {
                    assert!(!calls.contains("-NSAppSleepDisabled"));
                }
            }
        }
    }

    #[test]
    fn cold_office_readiness_timeout_is_stuck() {
        let (dir, tools) = setup();
        std::fs::write(
            &tools.osascript,
            "#!/bin/sh\ncase \"$2\" in *' is running') echo false ;; *) sleep 30 ;; esac\n",
        )
        .unwrap();
        let mut slot = Slot::take_in(
            App::Excel,
            &dir.path().join("slots"),
            &Cancel::new(),
            WAIT,
            tools,
        )
        .unwrap();
        assert_eq!(
            slot.ensure_running(Duration::from_millis(300)),
            Err(Error::Stuck(App::Excel))
        );
        assert!(log(dir.path()).contains("-NSAppSleepDisabled YES"));
    }

    #[test]
    fn cold_office_readiness_can_be_cancelled() {
        let (dir, tools) = setup();
        let ready = dir.path().join("waiting");
        std::fs::write(
            &tools.osascript,
            format!("#!/bin/sh\ncase \"$2\" in *' is running') echo false ;; *) touch '{}' ; sleep 30 ;; esac\n", ready.display()),
        )
        .unwrap();
        let cancel = Cancel::new();
        let mut slot =
            Slot::take_in(App::Excel, &dir.path().join("slots"), &cancel, WAIT, tools).unwrap();
        let worker = std::thread::spawn(move || {
            let start = std::time::Instant::now();
            while !ready.exists() && start.elapsed() < Duration::from_secs(10) {
                std::thread::sleep(Duration::from_millis(20));
            }
            cancel.cancel();
            assert!(ready.exists(), "冷启动未进入等待脚本");
        });
        assert_eq!(slot.script("x", &[], STEP), Err(Error::Cancelled));
        worker.join().unwrap();
        assert!(log(dir.path()).contains("-NSAppSleepDisabled YES"));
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
    fn bounded_read_rejects_sparse_file_before_reading() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("output");
        std::fs::write(&path, b"1234").unwrap();
        assert_eq!(read_within(&path, 4).unwrap(), b"1234");
        let file = std::fs::File::options().write(true).open(&path).unwrap();
        file.set_len(1 << 30).unwrap();
        assert_eq!(
            read_within(&path, 4).unwrap_err().kind(),
            std::io::ErrorKind::FileTooLarge
        );
    }

    #[test]
    fn renamed_copy_is_one_document() {
        let (dir, tools) = setup();
        let mut slot = Slot::take_in(
            App::Keynote,
            &dir.path().join("slots"),
            &Cancel::new(),
            WAIT,
            tools.clone(),
        )
        .unwrap();
        let original = slot.put("key", b"x").unwrap();
        slot.open(&original).unwrap();
        let renamed = slot.reserve("pptx");
        slot.renamed(&renamed);
        // 两个名字一起交给一次关闭，关成一个就算这一份关了
        let both = format!("{} {}", Slot::name(&original), Slot::name(&renamed));
        std::fs::write(
            &tools.osascript,
            format!("#!/bin/sh\nshift 2\n[ \"$*\" = '{both}' ] && echo closed\n"),
        )
        .unwrap();
        slot.close_all();
        assert!(slot.opened.is_empty());
    }

    #[test]
    fn names_registered_before_open_are_kept() {
        let (dir, tools) = setup();
        let mut slot = Slot::take_in(
            App::Word,
            &dir.path().join("slots"),
            &Cancel::new(),
            WAIT,
            tools,
        )
        .unwrap();
        let input = slot.put("doc", b"x").unwrap();
        let base = slot.reserve("docx");
        let out = slot.reserve("docx");
        slot.renamed(&base);
        slot.renamed(&out);
        slot.open(&input).unwrap();
        assert_eq!(
            slot.opened,
            vec![vec![
                Slot::name(&input),
                Slot::name(&base),
                Slot::name(&out)
            ]]
        );
    }

    #[test]
    fn entity_encoded_relationship_attributes() {
        let xml = r#"<Relationships><Relationship TargetMode="Extern&#97;l" Type="x/image" Target="https://a.b"/><Relationship TargetMode="Ext&#x65;rnal" Type="x/hyperl&#105;nk" Target="https://keep"/></Relationships>"#;
        let out = without_remote(xml).unwrap();
        assert!(out.contains(NOWHERE));
        assert!(out.contains("https://keep"));
        assert!(!out.contains("https://a.b"));
    }

    #[test]
    fn recovery_precedes_stale_cleanup() {
        for app in [App::Word, App::Excel, App::PowerPoint, App::Keynote] {
            let (dir, tools) = setup();
            let base = dir.path().join("slots");
            let stale = base.join(app.dir_name()).join("engine-old.doc");
            std::fs::create_dir_all(stale.parent().unwrap()).unwrap();
            std::fs::write(&stale, b"x").unwrap();
            std::fs::File::open(&stale)
                .unwrap()
                .set_modified(std::time::SystemTime::now() - STALE * 2)
                .unwrap();
            std::fs::write(
                &tools.osascript,
                format!(
                    "#!/bin/sh\n[ -f '{}' ] || exit 1\nprintf '%s\\n' \"$2\" \"$3\" > '{}'\necho recovered >> '{}'\n",
                    stale.display(),
                    dir.path().join("scripts").display(),
                    dir.path().join("log").display()
                ),
            )
            .unwrap();
            let _slot = Slot::take_in(app, &base, &Cancel::new(), WAIT, tools).unwrap();
            assert!(log(dir.path()).contains("recovered"));
            assert!(!stale.exists());
            let script = std::fs::read_to_string(dir.path().join("scripts")).unwrap();
            assert!(script.contains(&format!(
                "application id \"{}\" is running",
                app.bundle_id()
            )));
            assert!(script.contains("slotPrefix & n"));
            assert!(script.contains(&format!("close {} (n as text) saving no", app.document())));
            assert!(script.contains(match app {
                App::Keynote => "file of document n",
                App::Word => "full name of document n",
                App::Excel => "full name of workbook n",
                App::PowerPoint => "path of presentation n",
            }));
        }
    }

    #[test]
    fn failed_recovery_does_not_block_borrowing_or_remove_stale_files() {
        let (dir, tools) = setup();
        let base = dir.path().join("slots");
        let stale = base.join("keynote").join("engine-old.key");
        std::fs::create_dir_all(stale.parent().unwrap()).unwrap();
        std::fs::write(&stale, b"x").unwrap();
        std::fs::File::open(&stale)
            .unwrap()
            .set_modified(std::time::SystemTime::now() - STALE * 2)
            .unwrap();
        std::fs::write(&tools.osascript, "#!/bin/sh\necho true\n").unwrap();
        let mut slot = Slot::take_in(App::Keynote, &base, &Cancel::new(), WAIT, tools).unwrap();
        assert!(stale.exists());
        assert!(slot.put("key", b"next").is_ok());
    }

    #[test]
    fn closing_one_copy_does_not_forget_the_other() {
        let (dir, tools) = setup();
        let mut slot = Slot::take_in(
            App::Keynote,
            &dir.path().join("slots"),
            &Cancel::new(),
            WAIT,
            tools.clone(),
        )
        .unwrap();
        let first = slot.put("key", b"a").unwrap();
        let second = slot.put("key", b"b").unwrap();
        slot.open(&first).unwrap();
        slot.open(&second).unwrap();
        let first = Slot::name(&first);
        let second = Slot::name(&second);
        // 第一份一次就关掉；第二份头一回关不成，第二回才成
        std::fs::write(
            &tools.osascript,
            format!(
                "#!/bin/sh\nshift 2\necho \"$*\" >> '{log}'\ncase \"$*\" in '{first}') echo closed ;; *) if [ -f '{flag}' ]; then echo closed; else touch '{flag}'; echo unknown; fi ;; esac\n",
                log = dir.path().join("log").display(),
                flag = dir.path().join("flag").display()
            ),
        )
        .unwrap();
        slot.close_all();
        let calls = log(dir.path());
        assert_eq!(calls.lines().filter(|l| *l == first).count(), 1, "{calls}");
        assert_eq!(calls.lines().filter(|l| *l == second).count(), 2, "{calls}");
        assert!(slot.opened.is_empty());
    }

    /// 脚本自己关了文稿（Excel 的做法）、软件里已经没有：不等，副本照删。
    #[test]
    fn a_copy_the_script_closed_itself_is_not_waited_for() {
        let (dir, tools) = setup();
        let mut slot = Slot::take_in(
            App::Excel,
            &dir.path().join("slots"),
            &Cancel::new(),
            WAIT,
            tools.clone(),
        )
        .unwrap();
        let path = slot.put("xlsx", b"x").unwrap();
        slot.open(&path).unwrap();
        slot.script("x", &[], STEP).unwrap();
        std::fs::write(&tools.osascript, "#!/bin/sh\necho gone\n").unwrap();
        let start = std::time::Instant::now();
        drop(slot);
        assert!(start.elapsed() < Duration::from_secs(5));
        assert!(!path.exists());
    }

    /// 交出去打开、还没有脚本跑成过：软件里没有也可能只是没露面，等到截止时间，副本留给下次恢复。
    #[test]
    fn a_copy_that_never_shows_up_is_left_for_recovery() {
        let (dir, tools) = setup();
        let base = dir.path().join("slots");
        let mut slot =
            Slot::take_in(App::Keynote, &base, &Cancel::new(), WAIT, tools.clone()).unwrap();
        let path = slot.put("key", b"x").unwrap();
        slot.open(&path).unwrap();
        std::fs::write(&tools.osascript, "#!/bin/sh\necho gone\n").unwrap();
        slot.cleanup_deadline = Some(std::time::Instant::now() + Duration::from_secs(1));
        drop(slot);
        assert!(path.exists());
        // 下一次拿槽位：有留下的副本，先恢复
        std::fs::write(
            &tools.osascript,
            format!(
                "#!/bin/sh\necho recovered >> '{}'\n",
                dir.path().join("log").display()
            ),
        )
        .unwrap();
        let _slot = Slot::take_in(App::Keynote, &base, &Cancel::new(), WAIT, tools).unwrap();
        assert!(log(dir.path()).contains("recovered"));
    }

    #[test]
    fn macro_setting_is_recorded_before_disabling() {
        let (dir, tools) = setup();
        let mut slot = Slot::take_in(
            App::Excel,
            &dir.path().join("slots"),
            &Cancel::new(),
            WAIT,
            tools.clone(),
        )
        .unwrap();
        let marker = slot.dir.join(SECURITY);
        std::fs::write(&tools.osascript, format!("#!/bin/sh\ncase \"$2\" in *'set automation security to msoAutomationSecurityForceDisable'*) test \"$(cat '{}')\" = low ;; *) echo low ;; esac\n", marker.display())).unwrap();
        let input = slot.put("xlsx", b"x").unwrap();
        slot.open(&input).unwrap();
        assert_eq!(std::fs::read_to_string(marker).unwrap(), "low");
        // fake 关文稿时也回报名字，避免无关的超时
        std::fs::write(&tools.osascript, "#!/bin/sh\necho closed\n").unwrap();
    }

    #[test]
    fn macro_record_failure_prevents_setting_change() {
        let (dir, tools) = setup();
        let mut slot = Slot::take_in(
            App::Excel,
            &dir.path().join("slots"),
            &Cancel::new(),
            WAIT,
            tools,
        )
        .unwrap();
        std::fs::create_dir(slot.dir.join(SECURITY)).unwrap();
        let input = slot.put("xlsx", b"x").unwrap();
        assert!(slot.open(&input).is_err());
        let scripts = std::fs::read_to_string(dir.path().join("scripts")).unwrap();
        assert!(!scripts.contains("set automation security to msoAutomationSecurityForceDisable"));
        assert!(!log(dir.path()).contains("open -g"));
    }

    #[test]
    fn closing_budget_is_shared_with_drop() {
        let (dir, tools) = setup();
        let mut slot = Slot::take_in(
            App::Keynote,
            &dir.path().join("slots"),
            &Cancel::new(),
            WAIT,
            tools.clone(),
        )
        .unwrap();
        let path = slot.put("key", b"x").unwrap();
        slot.open(&path).unwrap();
        // 已运行的应用，关闭脚本一直卡着。
        slot.was_running = Some(true);
        std::fs::write(&tools.osascript, "#!/bin/sh\nsleep 30\n").unwrap();
        let start = std::time::Instant::now();
        assert_eq!(
            slot.script("export", &[], Duration::from_millis(50)),
            Err(Error::Stuck(App::Keynote))
        );
        drop(slot);
        assert!(start.elapsed() < APPEAR + Duration::from_secs(2));
        assert!(path.exists(), "未确认关闭的副本留给下次恢复");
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
    fn word_alerts_are_put_back_even_after_a_cancel() {
        let scripts = |dir: &Path| std::fs::read_to_string(dir.join("scripts")).unwrap();
        let off = "set display alerts to alerts none";
        let back = "set display alerts to alerts all";
        // 正常走完；导出的时候取消；关提示的那一步上取消
        for stop_at in ["", "export", "quiet"] {
            let (dir, tools) = setup();
            let cancel = Cancel::new();
            let base = dir.path().join("slots");
            let mut slot = Slot::take_in(App::Word, &base, &cancel, WAIT, tools).unwrap();
            let cancel_on = |line: &'static str| {
                let (stop, dir) = (cancel.clone(), dir.path().to_owned());
                std::fs::write(dir.join("hang_on"), line).unwrap();
                std::thread::spawn(move || {
                    while !dir.join("hung").exists() {
                        std::thread::sleep(Duration::from_millis(20));
                    }
                    stop.cancel();
                })
            };
            if stop_at == "quiet" {
                let stopper = cancel_on(off);
                assert_eq!(slot.quiet_word(), Err(Error::Cancelled));
                stopper.join().unwrap();
            } else {
                slot.quiet_word().unwrap();
                assert!(scripts(dir.path()).contains(off));
            }
            if stop_at == "export" {
                let stopper = cancel_on("export");
                assert_eq!(slot.script("export", &[], STEP), Err(Error::Cancelled));
                stopper.join().unwrap();
            }
            assert!(!scripts(dir.path()).contains(back));
            drop(slot);
            let all = scripts(dir.path());
            let last = all
                .rfind(back)
                .unwrap_or_else(|| panic!("{stop_at}：{all}"));
            assert!(last > all.rfind(off).unwrap(), "{stop_at}");
            // 先看 Word 在不在跑，不为改回去启动它
            assert!(all[..last].ends_with(
                "if application id \"com.microsoft.Word\" is running then\ntell application id \"com.microsoft.Word\"\nwith timeout of 10 seconds\n"
            ));
        }
    }

    /// 照真软件的词典编译（不运行、不打开它）：假的 osascript 看不出词典里的名字撞了。
    #[cfg(target_os = "macos")]
    #[test]
    fn the_recovery_script_compiles_against_the_real_apps() {
        let dir = tempfile::tempdir().unwrap();
        for (app, name) in [
            (App::Word, "Microsoft Word"),
            (App::Excel, "Microsoft Excel"),
            (App::PowerPoint, "Microsoft PowerPoint"),
            (App::Keynote, "Keynote"),
        ] {
            if !Path::new(&format!("/Applications/{name}.app")).exists() {
                continue;
            }
            let done = std::process::Command::new("/usr/bin/osacompile")
                .arg("-o")
                .arg(dir.path().join("a.scpt"))
                .arg("-e")
                .arg(recovery_script(app))
                .output()
                .unwrap();
            let error = String::from_utf8_lossy(&done.stderr);
            assert!(done.status.success(), "{app:?}: {error}");
        }
    }

    #[test]
    fn word_alerts_left_by_a_killed_process_are_put_back_next_time() {
        let (dir, tools) = setup();
        let base = dir.path().join("slots");
        let marker = base.join("word").join(ALERTS);
        let scripts = || std::fs::read_to_string(dir.path().join("scripts")).unwrap();
        let cancel = Cancel::new();
        let mut slot = Slot::take_in(App::Word, &base, &cancel, WAIT, tools.clone()).unwrap();
        std::fs::write(&marker, "message box").unwrap();
        // 记着的比现在读到的准；没改成（脚本出错）就接着留着
        slot.quiet_word().unwrap();
        assert_eq!(std::fs::read_to_string(&marker).unwrap(), "message box");
        std::fs::write(dir.path().join("mode"), "denied").unwrap();
        drop(slot);
        assert!(marker.exists());
        std::fs::remove_file(dir.path().join("mode")).unwrap();
        std::fs::remove_file(dir.path().join("scripts")).unwrap();

        drop(Slot::take_in(App::Word, &base, &cancel, WAIT, tools).unwrap());
        assert!(scripts().contains("set display alerts to alerts message box"));
        assert!(!marker.exists());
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

    /// 真 Word 停在启动时的提示框上：脚本报「变量没定义」
    #[test]
    fn a_dialog_at_launch_is_named() {
        let raw = "75:104: execution error: The variable n is not defined. (-2753)";
        let e = script_error(App::Word, raw.as_bytes()).to_string();
        assert!(e.contains("提示框") && !e.contains("2753"), "{e}");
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
