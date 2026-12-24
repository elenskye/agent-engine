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
    callers::{CallerReport, UsageReport},
    command,
    overrides::Overrides,
    process,
    tool::ToolSpec,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    process::Command,
    time::Duration,
};

/// App 交给 `engine` 的东西。格式是 [`command::Context`]（只写那一份，`docs/design.md` §4.3），
/// 这里只把 `read` 改成必填：总是交过去，空着就是一份都不让读（App 忘了填不会变成整块盘都能读）。
#[derive(Clone, Debug, Default)]
pub struct Context {
    /// 记进账本的名字。
    pub app: Option<String>,
    /// 开关和日志用的调用方编号；不写就按 App 名识别。
    pub caller: Option<String>,
    /// 密钥：`tavily`、`mathpix_app_id`、`mathpix_app_key`、`pdf_password:<文件>` 等。
    pub keys: BTreeMap<String, Zeroizing<String>>,
    /// 允许读的文件和文件夹（绝对路径）。
    pub read: Vec<PathBuf>,
    /// 模型写的名字 → 真路径：参数里写名字的文件照这里找，结果里也只出现名字。
    pub names: BTreeMap<String, PathBuf>,
    /// 账本、开关和调用日志的底；`None` 用共用的，`"off"` 不读写。
    pub ledger: Option<String>,
    pub prices: BTreeMap<String, BTreeMap<String, f64>>,
    pub overrides: Overrides,
    /// 网页引擎的设置（engine-web 的 `docs/toolkit.md`「命令行」）。
    pub web: Map<String, Value>,
    /// 音频引擎的设置（engine-audio 的 `docs/toolkit.md`「命令行」）。
    pub audio: Map<String, Value>,
}

/// 写出来就是 [`command::Context`] 的格式（`read` 总在）。
impl Serialize for Context {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        command::Context::from(self).serialize(serializer)
    }
}

impl From<&Context> for command::Context {
    fn from(c: &Context) -> Self {
        Self {
            app: c.app.clone(),
            caller: c.caller.clone(),
            keys: c.keys.clone(),
            read: Some(c.read.clone()),
            names: c.names.clone(),
            out: None,
            ledger: c.ledger.clone(),
            prices: c.prices.clone(),
            overrides: c.overrides.clone(),
            web: c.web.clone(),
            audio: c.audio.clone(),
        }
    }
}

/// 清单里的一个工具：引擎的 [`ToolSpec`]，加它属于哪个引擎。
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct RemoteSpec {
    #[serde(flatten)]
    pub spec: ToolSpec,
    pub engine: String,
}

/// 这一版认得的清单项（[`ToolSpec`] 的字段加 `engine`）。
const KNOWN_FIELDS: &[&str] = &[
    "name",
    "title",
    "summary",
    "description",
    "details",
    "params",
    "result",
    "result_schema",
    "errors",
    "cost",
    "rates",
    "confirm",
    "effects",
    "revises",
    "files",
    "note",
    "examples",
    "engine",
];

/// `engine tools` 交回的。
#[derive(Clone, Debug, Serialize, PartialEq)]
pub struct Manifest {
    pub version: String,
    pub features: Map<String, Value>,
    pub tools: Vec<RemoteSpec>,
    /// 读不懂的工具的名字（装着的 `engine` 比 App 编进来的 `core` 新、某一项的写法这边不认识）：只跳过它们。
    /// 只是多了这边不认识的顶层项的，去掉这几项照用。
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
            match serde_json::from_value::<RemoteSpec>(tool.clone()).or_else(|_| {
                // 装着的 `engine` 更新、清单多了这边不认识的项：去掉这几项再读，读得懂就照用
                let mut known = tool;
                if let Some(fields) = known.as_object_mut() {
                    fields.retain(|key, _| KNOWN_FIELDS.contains(&key.as_str()));
                }
                serde_json::from_value::<RemoteSpec>(known)
            }) {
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

/// 只报价一次的结果（[`Engine::quote`]）。
#[derive(Debug)]
pub enum Quoted {
    Ready {
        quote: Option<Quote>,
        why: Option<String>,
        confirm: bool,
    },
    /// 准备或报价阶段出错（`bad_args`、`disabled`、`file`、`cancelled` 等）。
    Failed(ToolError),
}

#[derive(Debug)]
pub struct Done {
    pub text: String,
    pub data: Value,
    pub usage: Option<Usage>,
    pub extra_usage: Vec<Usage>,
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
    /// 同意的金额上限（美元）；重新报价超过它就不执行。
    pub max_usd: Option<f64>,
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

enum Invoked {
    Reply {
        code: Option<i32>,
        reply: Value,
        out: tempfile::TempDir,
    },
    Failed(ToolError),
}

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

    /// `engine tools`：这个调用方可用的清单（`context` 里的覆盖、web 设置照样生效）。
    /// 短版清单（`engine tools`，`docs/design.md` §1.1）：给模型的就用它。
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

    /// 读取完整开关表。`ledger` 的含义同 [`Context::ledger`]。
    pub fn callers(&self, ledger: Option<&str>) -> Result<CallerReport, String> {
        self.management(&["callers"], ledger)
    }

    /// 设置一个工具、一个引擎或 `all`，交回更新后的开关表。
    pub fn set_caller(
        &self,
        caller: &str,
        target: &str,
        on: bool,
        ledger: Option<&str>,
    ) -> Result<CallerReport, String> {
        let state = if on { "on" } else { "off" };
        self.management(&["callers", "set", caller, target, state], ledger)
    }

    /// 恢复一个调用方的默认值；调用方不写就恢复全部。
    pub fn reset_callers(
        &self,
        caller: Option<&str>,
        ledger: Option<&str>,
    ) -> Result<CallerReport, String> {
        let mut args = vec!["callers", "reset"];
        args.extend(caller);
        self.management(&args, ledger)
    }

    /// 读取滚动用量和各付费服务的账本合计。
    pub fn usage(&self, ledger: Option<&str>) -> Result<UsageReport, String> {
        self.management(&["usage"], ledger)
    }

    fn management<T: serde::de::DeserializeOwned>(
        &self,
        command: &[&str],
        ledger: Option<&str>,
    ) -> Result<T, String> {
        let input = serde_json::to_string(&command::Context {
            ledger: ledger.map(str::to_owned),
            ..command::Context::default()
        })
        .map_err(|e| e.to_string())?;
        let mut args = command.to_vec();
        args.extend(["--json", "--context", "-"]);
        let (code, stdout, stderr) = self.run_plain(&args, &input)?;
        let name = command.join(" ");
        if code != 0 {
            return Err(format!(
                "engine {name} 出错（{code}）：{}",
                first_line(&stderr, &stdout)
            ));
        }
        serde_json::from_str(&stdout).map_err(|e| format!("engine {name} 交回的结果读不懂：{e}"))
    }

    /// 调一个工具。`args` 是工具的参数（JSON 对象）。
    pub fn call(
        &self,
        tool: &str,
        args: &Value,
        context: &Context,
        options: &Options<'_>,
    ) -> Result<Called, String> {
        let (code, reply, out) = match self.invoke(tool, args, context, options, false)? {
            Invoked::Failed(error) => return Ok(Called::Failed(error)),
            Invoked::Reply { code, reply, out } => (code, reply, out),
        };
        if code == Some(3) {
            return Ok(Called::Quote {
                quote: serde_json::from_value(reply["quote"].clone()).ok(),
                why: reply["why"].as_str().map(str::to_owned),
            });
        }
        let Some(text) = reply["text"].as_str() else {
            return Err("engine 交回的结果读不懂".into());
        };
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
            text: text.to_owned(),
            data: reply["data"].clone(),
            usage: serde_json::from_value(reply["usage"].clone())
                .ok()
                .flatten(),
            extra_usage: reply
                .get("extra_usage")
                .and_then(|v| serde_json::from_value(v.clone()).ok())
                .unwrap_or_default(),
            next: reply.get("next").filter(|v| !v.is_null()).cloned(),
            attachments,
            _out: Some(out),
        }))
    }

    /// 只报价、不执行（`engine call --quote-only`）。`options.yes` 在这里忽略。
    pub fn quote(
        &self,
        tool: &str,
        args: &Value,
        context: &Context,
        options: &Options<'_>,
    ) -> Result<Quoted, String> {
        let (code, reply) = match self.invoke(tool, args, context, options, true)? {
            Invoked::Failed(error) => return Ok(Quoted::Failed(error)),
            Invoked::Reply { code, reply, .. } => (code, reply),
        };
        if code != Some(0) {
            return Err(format!(
                "engine call --quote-only 出错（{}）",
                code.map_or("—".into(), |c| c.to_string())
            ));
        }
        let quote = match reply.get("quote") {
            None | Some(Value::Null) => None,
            Some(v) => Some(
                serde_json::from_value(v.clone())
                    .map_err(|e| format!("engine 的报价读不懂：{e}"))?,
            ),
        };
        let why = match reply.get("why") {
            None | Some(Value::Null) => None,
            Some(Value::String(s)) => Some(s.clone()),
            Some(_) => return Err("engine 的报价原因读不懂".into()),
        };
        let confirm = reply
            .get("confirm")
            .and_then(Value::as_bool)
            .ok_or_else(|| "engine 的报价缺少 confirm 字段".to_owned())?;
        Ok(Quoted::Ready {
            quote,
            why,
            confirm,
        })
    }

    fn invoke(
        &self,
        tool: &str,
        args: &Value,
        context: &Context,
        options: &Options<'_>,
        quote_only: bool,
    ) -> Result<Invoked, String> {
        let out = tempfile::Builder::new()
            .prefix("engine-app-")
            .tempdir()
            .map_err(|e| format!("建不了附件的临时文件夹：{e}"))?;
        // 参数和 context 一起从标准输入交：参数也可能带原文
        let mut wire = command::Context::from(context);
        wire.out = Some(out.path().to_path_buf());
        let input = serde_json::to_string(&wire)
            .map(Zeroizing::new)
            .map_err(|e| e.to_string())?;
        let args_file = tempfile::Builder::new()
            .prefix("args-")
            .suffix(".json")
            .tempfile_in(out.path())
            .map_err(|e| format!("写不了参数：{e}"))?;
        std::fs::write(args_file.path(), args.to_string())
            .map_err(|e| format!("写不了参数：{e}"))?;
        let at = format!("@{}", args_file.path().display());
        let max_usd = options.max_usd.map(|v| v.to_string());
        let mut argv = vec!["call", tool, at.as_str(), "--json", "--context", "-"];
        if quote_only {
            argv.push("--quote-only");
        } else if options.yes {
            argv.push("--yes");
        }
        if let Some(max) = max_usd.as_deref() {
            argv.push("--max-usd");
            argv.push(max);
        }
        if options.progress.is_some() {
            argv.push("--progress");
        }
        let progress = options.progress;
        let take = |line: &str| match (progress, serde_json::from_str::<Value>(line)) {
            (Some(report), Ok(v)) if v.get("progress").is_some() => {
                let p = &v["progress"];
                report(
                    p["completed"].as_u64().unwrap_or(0),
                    p["total"].as_u64(),
                    p["message"].as_str().unwrap_or(""),
                );
                true
            }
            _ => false,
        };
        let ran = process::run(
            Command::new(&self.program).args(&argv),
            &process::Run {
                input: Some(input.as_bytes()),
                stop: options.cancelled,
                limit: options.timeout,
                grace: Some(GRACE),
                lines: Some(&take),
                ..process::Run::default()
            },
        );
        drop(args_file);
        // 叫停、到时间的：先 SIGTERM，engine 在下一个检查点交回 `cancelled`；没走到检查点的被强行结束
        let (code, stopped, stdout, stderr) = match ran {
            Ok(done) => (done.status.code(), false, done.stdout, done.stderr),
            Err(process::Stopped::Cancelled { stdout, stderr })
            | Err(process::Stopped::TimedOut { stdout, stderr }) => (None, true, stdout, stderr),
            Err(e) => return Err(self.failed(&e)),
        };
        let stdout = String::from_utf8_lossy(&stdout).into_owned();
        let stderr = String::from_utf8_lossy(&stderr).into_owned();
        let reply: Value = match serde_json::from_str(stdout.trim()) {
            Ok(v) => v,
            // 叫停以后没走到检查点、被强行结束的：和工具自己交回 `cancelled` 一样
            Err(_) if stopped => return Ok(Invoked::Failed(ToolError::of("cancelled"))),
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
            return Ok(Invoked::Failed(error));
        }
        // 叫停时没有退出码：带 `text` 的是真做完了（可能花了钱），照交；只写出报价的算取消
        if stopped && reply.get("text").is_none() {
            return Ok(Invoked::Failed(ToolError::of("cancelled")));
        }
        Ok(Invoked::Reply { code, reply, out })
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

    fn failed(&self, e: &process::Stopped) -> String {
        match e {
            process::Stopped::Spawn(e) => format!("起不了 {}：{e}", self.program.display()),
            e => format!("{}：{e}", self.program.display()),
        }
    }

    /// 问版本、读清单这类马上就该回的：[`PLAIN_TIMEOUT`] 没回就结束它（卡住的 `engine` 不能拖住 App）。
    fn run_plain(&self, args: &[&str], input: &str) -> Result<(i32, String, String), String> {
        let ran = process::run(
            Command::new(&self.program).args(args),
            &process::Run {
                input: Some(input.as_bytes()),
                limit: Some(PLAIN_TIMEOUT),
                grace: Some(GRACE),
                ..process::Run::default()
            },
        );
        match ran {
            Ok(done) => Ok((
                done.status.code().unwrap_or(-1),
                String::from_utf8_lossy(&done.stdout).into_owned(),
                String::from_utf8_lossy(&done.stderr).into_owned(),
            )),
            Err(process::Stopped::TimedOut { .. }) => Err(format!(
                "engine {} 过了 {} 秒没回应",
                args.first().copied().unwrap_or(""),
                PLAIN_TIMEOUT.as_secs()
            )),
            Err(e) => Err(self.failed(&e)),
        }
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
    serde_json::to_string(&command::Context::from(context))
        .map(Zeroizing::new)
        .map_err(|e| e.to_string())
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
        c.names.insert("预算.xlsx".into(), "/tmp/b.xlsx".into());
        let mut v = serde_json::to_value(&c).unwrap();
        v["out"] = Value::String("/tmp/out".into());
        let there: crate::command::Context = serde_json::from_value(v).unwrap();
        assert_eq!(there.app.as_deref(), Some("Pith"));
        assert_eq!(there.read, Some(vec![PathBuf::from("/tmp/a.pdf")]));
        assert_eq!(there.out, Some(PathBuf::from("/tmp/out")));
        assert_eq!(there.ledger.as_deref(), Some("off"));
        assert_eq!(
            there.names.get("预算.xlsx"),
            Some(&PathBuf::from("/tmp/b.xlsx"))
        );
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

    #[test]
    fn unknown_top_level_items_are_dropped_and_the_tool_kept() {
        let mut newer = serde_json::json!({
            "name": "pdf_read", "title": "读", "description": "读一页", "engine": "pdf",
            "details": "长说明", "params": {"type": "object", "properties": {}},
            "result": "文字", "result_schema": {}, "errors": [], "cost": {"kind": "free"},
            "confirm": {"kind": "never"}, "effects": {"network": false, "writes": "none"},
            "examples": []
        });
        let fields = newer.as_object_mut().unwrap();
        fields.insert("future_field".into(), 1.into());
        fields.insert(
            "future_list".into(),
            serde_json::json!([{"kind": "新东西"}]),
        );
        let text = serde_json::json!({
            "version": "9.9.9",
            "features": {"pdf": true},
            "tools": [newer],
            "future_top": "整份多出来的项也不挡"
        })
        .to_string();
        let m = Manifest::parse(&text).unwrap();
        assert!(m.skipped.is_empty(), "{:?}", m.skipped);
        assert_eq!(m.tools.len(), 1);
        let tool = &m.tools[0];
        assert_eq!(tool.engine, "pdf");
        assert_eq!(tool.spec.name, "pdf_read");
        assert_eq!(tool.spec.description, "读一页");
        let back = serde_json::to_value(tool).unwrap();
        assert!(back.get("future_field").is_none(), "{back}");
        assert!(back.get("future_list").is_none(), "{back}");
    }

    /// 写出 `reply`、再照 `then` 走的假 `engine`；`then` 里的 `$0.wrote` 是「写完了」的记号。
    #[cfg(unix)]
    fn fake_engine(dir: &Path, reply: &str, then: &str) -> Engine {
        use std::os::unix::fs::PermissionsExt;

        let script = dir.join("fake-engine");
        let body = format!("#!/bin/sh\ncat >/dev/null\nprintf '%s\\n' '{reply}'\n{then}\n");
        std::fs::write(&script, body).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        Engine::at(script)
    }

    #[cfg(unix)]
    #[test]
    fn a_reply_cut_short_is_done_only_if_the_tool_really_finished() {
        const DONE: &str = r#"{"text":"好了","data":{},"usage":{"service":"s","unit":"u","units":1.0,"usd":0.5,"estimated":false},"next":null}"#;
        const ASK: &str = r#"{"tool":"t","quote":{"service":"s","unit":"u","units":1.0,"usd":4.0},"why":"超过门槛","hint":""}"#;
        const PRICED: &str = r#"{"tool":"t","quote":null,"why":null,"confirm":false}"#;
        let context = Context::default();
        let args = serde_json::json!({});

        // 回复写完了、进程还没退时叫停：退出码是没有的
        let dir = tempfile::tempdir().unwrap();
        let wrote = dir.path().join("fake-engine.wrote");
        let stop = || wrote.exists();
        let options = Options {
            cancelled: Some(&stop),
            ..Options::default()
        };
        let hang = "touch \"$0.wrote\"; exec sleep 30";
        let call = |reply| {
            let _ = std::fs::remove_file(&wrote);
            fake_engine(dir.path(), reply, hang).call("t", &args, &context, &options)
        };
        match call(DONE).unwrap() {
            Called::Done(done) => assert_eq!(done.usage.unwrap().usd, 0.5),
            other => panic!("{other:?}"),
        }
        match call(ASK).unwrap() {
            Called::Failed(e) => assert_eq!(e.kind, "cancelled"),
            other => panic!("{other:?}"),
        }
        let _ = std::fs::remove_file(&wrote);
        match fake_engine(dir.path(), PRICED, hang).quote("t", &args, &context, &options) {
            Ok(Quoted::Failed(e)) => assert_eq!(e.kind, "cancelled"),
            other => panic!("{other:?}"),
        }

        // 自己退出的：照退出码，对不上的不当成功
        let exits = |reply, then| {
            fake_engine(dir.path(), reply, then).call("t", &args, &context, &Options::default())
        };
        assert!(matches!(exits(ASK, "exit 3"), Ok(Called::Quote { .. })));
        assert!(exits(ASK, "exit 0").is_err());
        assert!(exits("{}", "exit 0").is_err());
    }

    #[cfg(unix)]
    #[test]
    fn done_keeps_extra_usage_from_json_reply() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let script = dir.path().join("fake-engine");
        std::fs::write(
            &script,
            "#!/bin/sh\ncat >/dev/null\nprintf '%s\\n' '{\"text\":\"好了\",\"data\":{\"ok\":true},\"usage\":{\"service\":\"parallel\",\"unit\":\"url\",\"units\":1.0,\"usd\":0.001,\"estimated\":false},\"extra_usage\":[{\"service\":\"deepseek\",\"unit\":\"request\",\"units\":1.0,\"usd\":0.00075,\"estimated\":false}]}'\n",
        )
        .unwrap();
        let mut perm = std::fs::metadata(&script).unwrap().permissions();
        perm.set_mode(0o755);
        std::fs::set_permissions(&script, perm.clone()).unwrap();

        let called = Engine::at(&script)
            .call(
                "web_fetch",
                &serde_json::json!({"url": "https://example.com"}),
                &Context::default(),
                &Options::default(),
            )
            .unwrap();
        let Called::Done(done) = called else {
            panic!("预期 Called::Done");
        };
        assert_eq!(done.usage.as_ref().unwrap().service, "parallel");
        assert_eq!(done.extra_usage.len(), 1);
        assert_eq!(done.extra_usage[0].service, "deepseek");
        assert_eq!(done.extra_usage[0].usd, 0.00075);

        let plain = dir.path().join("fake-engine-plain");
        std::fs::write(
            &plain,
            "#!/bin/sh\ncat >/dev/null\nprintf '%s\\n' '{\"text\":\"ok\",\"data\":{}}'\n",
        )
        .unwrap();
        std::fs::set_permissions(&plain, perm).unwrap();
        let called = Engine::at(&plain)
            .call(
                "web_fetch",
                &serde_json::json!({"url": "https://example.com"}),
                &Context::default(),
                &Options::default(),
            )
            .unwrap();
        let Called::Done(done) = called else {
            panic!("预期 Called::Done");
        };
        assert!(done.usage.is_none());
        assert!(done.extra_usage.is_empty());
    }

    #[test]
    fn audio_context_round_trips_and_old_struct_literal_still_compiles() {
        let old = Context {
            app: Some("Pith".into()),
            ..Default::default()
        };
        let v = serde_json::to_value(&old).unwrap();
        assert!(v.get("audio").is_none(), "{v}");

        let mut c = Context {
            app: Some("Pith".into()),
            ..Default::default()
        };
        c.audio
            .insert("bailian_region".into(), Value::String("singapore".into()));
        let v = serde_json::to_value(&c).unwrap();
        assert_eq!(v["audio"]["bailian_region"], "singapore");
        let there: crate::command::Context = serde_json::from_value(v).unwrap();
        assert_eq!(
            there.audio.get("bailian_region"),
            Some(&Value::String("singapore".into()))
        );
    }

    #[cfg(unix)]
    #[test]
    fn quote_and_max_usd_pass_expected_flags_and_parse_replies() {
        use std::os::unix::fs::PermissionsExt;

        let dir = tempfile::tempdir().unwrap();
        let args_log = dir.path().join("args.txt");
        let write_script = |name: &str, body: &str| {
            let path = dir.path().join(name);
            std::fs::write(&path, body).unwrap();
            let mut perm = std::fs::metadata(&path).unwrap().permissions();
            perm.set_mode(0o755);
            std::fs::set_permissions(&path, perm).unwrap();
            path
        };

        // Engine::quote：传 --quote-only 与 --max-usd，忽略 options.yes
        let quote_script = write_script(
            "fake-quote",
            &format!(
                "#!/bin/sh\ncat >/dev/null\nprintf '%s\\n' \"$@\" > '{}'\nprintf '%s\\n' '{{\"tool\":\"demo_meter\",\"quote\":{{\"service\":\"demo\",\"unit\":\"项\",\"units\":2.0,\"usd\":0.02}},\"why\":\"这一次预计 $0.0200，超过同意的 $0.0100。\",\"confirm\":true}}'\n",
                args_log.display()
            ),
        );
        let quoted = Engine::at(&quote_script)
            .quote(
                "demo_meter",
                &serde_json::json!({"units": 2}),
                &Context::default(),
                &Options {
                    yes: true,
                    max_usd: Some(0.01),
                    ..Default::default()
                },
            )
            .unwrap();
        let Quoted::Ready {
            quote,
            why,
            confirm,
        } = quoted
        else {
            panic!("预期 Quoted::Ready，实际 {quoted:?}");
        };
        assert_eq!(quote.unwrap().usd, 0.02);
        assert!(why.unwrap().contains("超过同意的"));
        assert!(confirm);
        let argv: Vec<String> = std::fs::read_to_string(&args_log)
            .unwrap()
            .lines()
            .map(str::to_owned)
            .collect();
        assert!(argv.iter().any(|a| a == "--quote-only"), "{argv:?}");
        assert!(!argv.iter().any(|a| a == "--yes"), "{argv:?}");
        let pos = argv.iter().position(|a| a == "--max-usd").unwrap();
        assert_eq!(argv[pos + 1], "0.01");

        // 不计费工具的 quote（null）
        let free_script = write_script(
            "fake-quote-free",
            "#!/bin/sh\ncat >/dev/null\nprintf '%s\\n' '{\"tool\":\"demo_echo\",\"quote\":null,\"why\":null,\"confirm\":false}'\n",
        );
        let quoted = Engine::at(&free_script)
            .quote(
                "demo_echo",
                &serde_json::json!({"text": "hi"}),
                &Context::default(),
                &Options::default(),
            )
            .unwrap();
        let Quoted::Ready {
            quote,
            why,
            confirm,
        } = quoted
        else {
            panic!("预期 Quoted::Ready，实际 {quoted:?}");
        };
        assert!(quote.is_none() && why.is_none() && !confirm);

        // prepare 出错 -> Quoted::Failed
        let err_script = write_script(
            "fake-quote-err",
            "#!/bin/sh\ncat >/dev/null\nprintf '%s\\n' '{\"error\":{\"kind\":\"disabled\",\"message\":\"关了\",\"hint\":\"无\",\"retry\":false}}'\nexit 1\n",
        );
        let quoted = Engine::at(&err_script)
            .quote(
                "demo_meter",
                &serde_json::json!({}),
                &Context::default(),
                &Options::default(),
            )
            .unwrap();
        assert!(matches!(quoted, Quoted::Failed(e) if e.kind == "disabled"));

        // Engine::call：传 --yes 与 --max-usd，退出码 3 交回 Called::Quote
        let call_script = write_script(
            "fake-call-max",
            &format!(
                "#!/bin/sh\ncat >/dev/null\nprintf '%s\\n' \"$@\" > '{}'\nprintf '%s\\n' '{{\"tool\":\"demo_meter\",\"quote\":{{\"service\":\"demo\",\"unit\":\"项\",\"units\":2.0,\"usd\":0.02}},\"why\":\"这一次预计 $0.0200，超过同意的 $0.0100。\",\"hint\":\"要先问用户\"}}'\nexit 3\n",
                args_log.display()
            ),
        );
        let called = Engine::at(&call_script)
            .call(
                "demo_meter",
                &serde_json::json!({"units": 2}),
                &Context::default(),
                &Options {
                    yes: true,
                    max_usd: Some(0.01),
                    ..Default::default()
                },
            )
            .unwrap();
        let Called::Quote { quote, why } = called else {
            panic!("预期 Called::Quote，实际 {called:?}");
        };
        assert_eq!(quote.unwrap().usd, 0.02);
        assert!(why.unwrap().contains("超过同意的"));
        let argv: Vec<String> = std::fs::read_to_string(&args_log)
            .unwrap()
            .lines()
            .map(str::to_owned)
            .collect();
        assert!(argv.iter().any(|a| a == "--yes"), "{argv:?}");
        assert!(!argv.iter().any(|a| a == "--quote-only"), "{argv:?}");
        let pos = argv.iter().position(|a| a == "--max-usd").unwrap();
        assert_eq!(argv[pos + 1], "0.01");
    }
}
