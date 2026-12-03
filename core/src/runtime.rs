//! App 这一头：找到装好的 `engine` 命令、读它的清单、起它调一个工具（`engine call --json --context -`）。
//!
//! 模型用的工具走这条路（Pith、Pomelo 启动时读清单，重装 `engine` 就有新工具，App 不用跟着改）；
//! App 自己调的（阅读器、入库、抓取）照旧直接用各引擎的库。命令怎么用见 `docs/design.md` §4.1。
//!
//! - [`Engine::find`]：`ENGINE_BIN` 环境变量、`~/.local/bin/engine`、PATH 里的 `engine`，第一个能跑的。
//! - [`Engine::manifest`]：`engine tools --context -`，带版本、编进去的能力和每个工具属于哪个引擎。
//! - [`Engine::call`]：参数和 [`Context`] 从标准输入交（密钥不出现在命令行上），附件放在这次调用自己的临时文件夹，
//!   [`Called`] 丢掉时一起删。要先问用户时交回 [`Called::Quote`]，用户同意了用 `yes` 再调一次。
//!   取消：先发 SIGTERM（工具在下一个检查点停下、交回 `cancelled`），过几秒还没走就强行结束。

use crate::{
    call::{Quote, ToolError, Usage, Zeroizing},
    overrides::Overrides,
    tool::ToolSpec,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::{
    collections::BTreeMap,
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    thread,
    time::{Duration, Instant},
};

/// 交给 `engine` 的东西（和命令那一头的 [`crate::command::Context`] 同一个格式，`tests` 里对过）。除了 `read` 都可以不写。
#[derive(Clone, Debug, Default, Serialize)]
pub struct Context {
    /// 记进账本的名字。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
    /// 密钥：`tavily`、`mathpix_app_id`、`mathpix_app_key`、`pdf_password:<文件>` 等。
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub keys: BTreeMap<String, Zeroizing<String>>,
    /// 允许读的文件和文件夹（绝对路径）。总是交过去：空着就是一份都不让读（App 忘了填不会变成整块盘都能读）。
    pub read: Vec<PathBuf>,
    /// 账本：`None` 是所有 App 共用的；`"off"` 不记；别的是账本的底（文件夹）。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub ledger: Option<String>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub prices: BTreeMap<String, BTreeMap<String, f64>>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub overrides: Overrides,
    /// 网页引擎的设置：`seen_urls`（数组）、`article`（布尔）。
    #[serde(skip_serializing_if = "Map::is_empty")]
    pub web: Map<String, Value>,
}

/// 清单里的一个工具：引擎的 [`ToolSpec`]，加它属于哪个引擎。
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct RemoteSpec {
    #[serde(flatten)]
    pub spec: ToolSpec,
    pub engine: String,
}

/// `engine tools` 交回的。
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Manifest {
    pub version: String,
    pub features: Map<String, Value>,
    pub tools: Vec<RemoteSpec>,
    /// 读不懂的工具的名字（装着的 `engine` 比 App 编进来的 `core` 新、清单多了这边不认识的项）：只跳过它们。
    pub skipped: Vec<String>,
}

impl Manifest {
    /// 读 `engine tools` 的输出。整份不是清单才算错；单个工具读不懂记进 `skipped`。
    pub fn parse(text: &str) -> Result<Self, String> {
        #[derive(Deserialize)]
        struct Raw {
            version: String,
            #[serde(default)]
            features: Map<String, Value>,
            tools: Vec<Value>,
        }
        let raw: Raw = serde_json::from_str(text).map_err(|e| e.to_string())?;
        let mut tools = Vec::new();
        let mut skipped = Vec::new();
        for tool in raw.tools {
            let name = tool["name"].as_str().unwrap_or("?").to_owned();
            match serde_json::from_value::<RemoteSpec>(tool) {
                Ok(spec) => tools.push(spec),
                Err(_) => skipped.push(name),
            }
        }
        Ok(Self {
            version: raw.version,
            features: raw.features,
            tools,
            skipped,
        })
    }
}

impl Manifest {
    pub fn get(&self, name: &str) -> Option<&RemoteSpec> {
        self.tools.iter().find(|t| t.spec.name == name)
    }
}

/// 写出来的一个附件（页图、新文件、太长的全文）。文件在 [`Called`] 丢掉前一直在。
#[derive(Clone, Debug, PartialEq)]
pub struct Attachment {
    pub path: PathBuf,
    pub mime_type: String,
}

impl Attachment {
    pub fn filename(&self) -> &str {
        self.path.file_name().and_then(|n| n.to_str()).unwrap_or("")
    }
}

/// 调一次的结果。
#[derive(Debug)]
pub enum Called {
    Done(Done),
    /// 要先问用户：用户同意了用 `yes = true` 再调一次。
    Quote {
        quote: Option<Quote>,
        why: Option<String>,
    },
    /// 工具交回的错（`kind`、`message`、`hint`，含 `cancelled`、`auth`）。
    Failed(ToolError),
}

#[derive(Debug)]
pub struct Done {
    pub text: String,
    pub data: Value,
    pub usage: Option<Usage>,
    /// 没读完时接着取的参数（合并进原来的参数再调一次）。
    pub next: Option<Value>,
    pub attachments: Vec<Attachment>,
    /// 这次调用的附件文件夹，丢掉时删。
    _out: Option<tempfile::TempDir>,
}

/// 进度回调：（做完几个, 一共几个, 一句话）。
pub type Progress = dyn Fn(u64, Option<u64>, &str) + Sync;

/// 一次调用的选项。
#[derive(Default)]
pub struct Options<'a> {
    /// 用户已经同意花这笔钱（[`Called::Quote`] 之后）。
    pub yes: bool,
    /// 取消了没有（App 的停止按钮）。`Cancel` 用 `&|| cancel.is_cancelled()`。
    pub cancelled: Option<&'a (dyn Fn() -> bool + Sync)>,
    /// 进度：（做完几个, 一共几个, 一句话）。
    pub progress: Option<&'a Progress>,
    /// 一次最长跑多久，到了当取消。不写是不限。
    pub timeout: Option<Duration>,
}

/// 找到的 `engine` 命令。
#[derive(Clone, Debug, PartialEq)]
pub struct Engine {
    pub program: PathBuf,
}

/// 收到取消以后等多久再强行结束。
const GRACE: Duration = Duration::from_secs(5);

/// 问版本、读清单最多等多久。
const PLAIN_TIMEOUT: Duration = Duration::from_secs(15);

impl Engine {
    pub fn at(program: impl Into<PathBuf>) -> Self {
        Self {
            program: program.into(),
        }
    }

    /// 找装好的 `engine`：`ENGINE_BIN`、`~/.local/bin/engine`、PATH 里的。App 从访达打开时 PATH 很短，所以先看家目录。
    pub fn find() -> Option<Self> {
        let mut candidates: Vec<PathBuf> = Vec::new();
        if let Some(bin) = std::env::var_os("ENGINE_BIN") {
            candidates.push(bin.into());
        }
        if let Some(home) = std::env::var_os("HOME") {
            candidates.push(Path::new(&home).join(".local/bin/engine"));
        }
        if let Some(path) = std::env::var_os("PATH") {
            candidates.extend(std::env::split_paths(&path).map(|d| d.join("engine")));
        }
        candidates.into_iter().find(|p| runnable(p)).map(Self::at)
    }

    /// `engine tools`：全部清单（`context` 里的覆盖、web 设置照样生效）。
    pub fn manifest(&self, context: &Context) -> Result<Manifest, String> {
        let input = context_json(context)?;
        let (code, stdout, stderr) = self.run_plain(&["tools", "--context", "-"], &input)?;
        if code != 0 {
            return Err(format!(
                "engine tools 出错（{code}）：{}",
                first_line(&stderr, &stdout)
            ));
        }
        Manifest::parse(&stdout).map_err(|e| format!("engine tools 交回的清单读不懂：{e}"))
    }

    /// 调一个工具。`args` 是工具的参数（JSON 对象）。
    pub fn call(
        &self,
        tool: &str,
        args: &Value,
        context: &Context,
        options: &Options<'_>,
    ) -> Result<Called, String> {
        let out = tempfile::Builder::new()
            .prefix("engine-app-")
            .tempdir()
            .map_err(|e| format!("建不了附件的临时文件夹：{e}"))?;
        // 参数和 context 一起从标准输入交：参数也可能带原文
        let mut input = serde_json::to_value(context).map_err(|e| e.to_string())?;
        input["out"] = Value::String(out.path().to_string_lossy().into_owned());
        let input = Zeroizing::new(input.to_string());
        let args_file = tempfile::Builder::new()
            .prefix("args-")
            .suffix(".json")
            .tempfile_in(out.path())
            .map_err(|e| format!("写不了参数：{e}"))?;
        std::fs::write(args_file.path(), args.to_string())
            .map_err(|e| format!("写不了参数：{e}"))?;
        let at = format!("@{}", args_file.path().display());
        let mut argv = vec!["call", tool, at.as_str(), "--json", "--context", "-"];
        if options.yes {
            argv.push("--yes");
        }
        if options.progress.is_some() {
            argv.push("--progress");
        }
        let mut child = self.spawn(&argv)?;
        write_stdin(&mut child, &input);
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let (code, stdout, stderr) = thread::scope(|s| {
            let reading = s.spawn(move || read_all(stdout));
            let progress = options.progress;
            let errors = s.spawn(move || {
                let mut rest = String::new();
                let Some(stderr) = stderr else { return rest };
                for line in BufReader::new(stderr).lines().map_while(Result::ok) {
                    match (progress, serde_json::from_str::<Value>(&line)) {
                        (Some(report), Ok(v)) if v.get("progress").is_some() => {
                            let p = &v["progress"];
                            report(
                                p["completed"].as_u64().unwrap_or(0),
                                p["total"].as_u64(),
                                p["message"].as_str().unwrap_or(""),
                            );
                        }
                        _ => {
                            rest.push_str(&line);
                            rest.push('\n');
                        }
                    }
                }
                rest
            });
            let waited = wait(&mut child, options.cancelled, options.timeout);
            let stdout = reading.join().unwrap_or_default();
            let stderr = errors.join().unwrap_or_default();
            (waited, stdout, stderr)
        });
        drop(args_file);
        let (code, stopped) = code?;
        let reply: Value = match serde_json::from_str(stdout.trim()) {
            Ok(v) => v,
            // 叫停以后没走到检查点、被强行结束的：和工具自己交回 `cancelled` 一样
            Err(_) if stopped => return Ok(Called::Failed(ToolError::of("cancelled"))),
            Err(_) => {
                return Err(format!(
                    "engine 没有交回结果（退出码 {}）：{}",
                    code.map_or("—".into(), |c| c.to_string()),
                    first_line(&stderr, &stdout)
                ));
            }
        };
        if let Some(error) = reply.get("error") {
            let error: ToolError = serde_json::from_value(error.clone())
                .map_err(|e| format!("engine 的错读不懂：{e}"))?;
            return Ok(Called::Failed(error));
        }
        if code == Some(3) {
            return Ok(Called::Quote {
                quote: serde_json::from_value(reply["quote"].clone()).ok(),
                why: reply["why"].as_str().map(str::to_owned),
            });
        }
        let attachments = reply["attachments"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|a| {
                Some(Attachment {
                    path: PathBuf::from(a["path"].as_str()?),
                    mime_type: a["mime_type"].as_str().unwrap_or("").to_owned(),
                })
            })
            .collect();
        Ok(Called::Done(Done {
            text: reply["text"].as_str().unwrap_or("").to_owned(),
            data: reply["data"].clone(),
            usage: serde_json::from_value(reply["usage"].clone())
                .ok()
                .flatten(),
            next: reply.get("next").filter(|v| !v.is_null()).cloned(),
            attachments,
            _out: Some(out),
        }))
    }

    /// `engine version --json`：（版本, 编进去的能力）。
    pub fn version(&self) -> Result<(String, Map<String, Value>), String> {
        let (code, stdout, stderr) = self.run_plain(&["version", "--json"], "")?;
        if code != 0 {
            return Err(format!(
                "engine version 出错（{code}）：{}",
                first_line(&stderr, &stdout)
            ));
        }
        let v: Value =
            serde_json::from_str(&stdout).map_err(|e| format!("engine version 读不懂：{e}"))?;
        Ok((
            v["version"].as_str().unwrap_or("").to_owned(),
            v["features"].as_object().cloned().unwrap_or_default(),
        ))
    }

    fn spawn(&self, args: &[&str]) -> Result<Child, String> {
        Command::new(&self.program)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("起不了 {}：{e}", self.program.display()))
    }

    /// 问版本、读清单这类马上就该回的：[`PLAIN_TIMEOUT`] 没回就结束它（卡住的 `engine` 不能拖住 App）。
    fn run_plain(&self, args: &[&str], input: &str) -> Result<(i32, String, String), String> {
        let mut child = self.spawn(args)?;
        write_stdin(&mut child, input);
        let stdout = child.stdout.take();
        let stderr = child.stderr.take();
        let (waited, stdout, stderr) = thread::scope(|s| {
            let out = s.spawn(move || read_all(stdout));
            let err = s.spawn(move || read_all(stderr));
            let waited = wait(&mut child, None, Some(PLAIN_TIMEOUT));
            (
                waited,
                out.join().unwrap_or_default(),
                err.join().unwrap_or_default(),
            )
        });
        let (code, stopped) = waited?;
        if stopped {
            return Err(format!(
                "engine {} 过了 {} 秒没回应",
                args.first().copied().unwrap_or(""),
                PLAIN_TIMEOUT.as_secs()
            ));
        }
        Ok((code.unwrap_or(-1), stdout, stderr))
    }
}

/// 版本 `a.b.c` 不低于 `min`。
pub fn at_least(version: &str, min: &str) -> bool {
    let parse = |v: &str| -> Vec<u64> {
        v.split(['.', '-', '+'])
            .take(3)
            .map(|n| n.parse().unwrap_or(0))
            .collect()
    };
    parse(version) >= parse(min)
}

fn context_json(context: &Context) -> Result<Zeroizing<String>, String> {
    serde_json::to_string(context)
        .map(Zeroizing::new)
        .map_err(|e| e.to_string())
}

fn write_stdin(child: &mut Child, input: &str) {
    if let Some(mut stdin) = child.stdin.take() {
        // 写不进去（命令已经退出）就让它自己报错
        let _ = stdin.write_all(input.as_bytes());
    }
}

fn read_all(pipe: Option<impl Read>) -> String {
    let mut s = String::new();
    if let Some(mut p) = pipe {
        let _ = p.read_to_string(&mut s);
    }
    s
}

/// 等它跑完；取消或到时间：先 SIGTERM，过 [`GRACE`] 还在就强行结束。
/// 交回（退出码，被信号结束的是 `None`；是不是叫停过）。
fn wait(
    child: &mut Child,
    cancelled: Option<&(dyn Fn() -> bool + Sync)>,
    timeout: Option<Duration>,
) -> Result<(Option<i32>, bool), String> {
    let started = Instant::now();
    let mut asked: Option<Instant> = None;
    loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            return Ok((status.code(), asked.is_some()));
        }
        let stop = cancelled.is_some_and(|c| c()) || timeout.is_some_and(|t| started.elapsed() > t);
        match asked {
            None if stop => {
                terminate(child);
                asked = Some(Instant::now());
            }
            Some(at) if at.elapsed() > GRACE => {
                let _ = child.kill();
            }
            _ => {}
        }
        thread::sleep(Duration::from_millis(20));
    }
}

#[cfg(unix)]
fn terminate(child: &mut Child) {
    // 只给自己起的这个进程发 SIGTERM
    let _ = Command::new("kill")
        .args(["-TERM", &child.id().to_string()])
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

#[cfg(not(unix))]
fn terminate(child: &mut Child) {
    let _ = child.kill();
}

/// 是个能执行的文件（不是随手放在那里的同名文件）。
fn runnable(path: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        path.metadata()
            .is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
    }
    #[cfg(not(unix))]
    {
        path.is_file()
    }
}

fn first_line(stderr: &str, stdout: &str) -> String {
    let text = if stderr.trim().is_empty() {
        stdout
    } else {
        stderr
    };
    text.lines()
        .find(|l| !l.trim().is_empty())
        .unwrap_or("没有说明")
        .chars()
        .take(300)
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions_compare_by_number() {
        assert!(at_least("1.0.0", "1.0.0"));
        assert!(at_least("1.10.0", "1.9.3"));
        assert!(!at_least("0.9.9", "1.0.0"));
        assert!(at_least("2.0.0-dev", "1.0.0"));
    }

    #[test]
    fn context_leaves_out_what_is_empty() {
        let mut c = Context {
            app: Some("Pith".into()),
            read: vec!["/tmp/a.pdf".into()],
            ..Default::default()
        };
        c.keys.insert("tavily".into(), Zeroizing::new("k".into()));
        let v = serde_json::to_value(&c).unwrap();
        assert_eq!(
            v,
            serde_json::json!({"app": "Pith", "keys": {"tavily": "k"}, "read": ["/tmp/a.pdf"]})
        );
    }

    #[test]
    fn an_empty_read_list_is_still_sent() {
        // 命令那一头：不写 `read` 是不限，空数组是一份都不让读。App 这一头总是写
        let v = serde_json::to_value(Context::default()).unwrap();
        assert_eq!(v, serde_json::json!({"read": []}));
    }

    #[test]
    fn the_command_side_reads_everything_this_side_writes() {
        let mut c = Context {
            app: Some("Pith".into()),
            read: vec!["/tmp/a.pdf".into()],
            ledger: Some("off".into()),
            ..Default::default()
        };
        c.keys.insert("tavily".into(), Zeroizing::new("k".into()));
        c.prices
            .insert("Mathpix".into(), BTreeMap::from([("page".into(), 0.005)]));
        c.web.insert("article".into(), Value::Bool(true));
        let mut v = serde_json::to_value(&c).unwrap();
        v["out"] = Value::String("/tmp/out".into());
        let there: crate::command::Context = serde_json::from_value(v).unwrap();
        assert_eq!(there.app.as_deref(), Some("Pith"));
        assert_eq!(there.read, Some(vec![PathBuf::from("/tmp/a.pdf")]));
        assert_eq!(there.out, Some(PathBuf::from("/tmp/out")));
        assert_eq!(there.ledger.as_deref(), Some("off"));
    }

    #[test]
    fn one_unreadable_tool_does_not_spoil_the_manifest() {
        let good = serde_json::json!({
            "name": "pdf_read", "title": "读", "description": "读一页", "engine": "pdf",
            "params": {"type": "object", "properties": {}}, "result": "文字", "result_schema": {},
            "errors": [], "cost": {"kind": "free"}, "confirm": {"kind": "never"},
            "effects": {"network": false, "writes": "none"}, "examples": []
        });
        let good = good.as_object().unwrap().clone();
        let mut bad = good.clone();
        bad.insert("name".into(), "pdf_future".into());
        bad.insert(
            "effects".into(),
            serde_json::json!({"writes": "something_new"}),
        );
        let text = serde_json::json!({"version": "9.9.9", "tools": [good, bad]}).to_string();
        let m = Manifest::parse(&text).unwrap();
        assert_eq!(m.tools.len(), 1);
        assert_eq!(m.skipped, vec!["pdf_future".to_owned()]);
        assert!(Manifest::parse("not json").is_err());
    }
}
