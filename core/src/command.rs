//! `engine` 命令的骨架：几个引擎的工具包放在一起，调用方用 [`Context`] 交东西。
//!
//! - `engine version`、`engine tools`（全部清单，JSON，App 用；默认短说明，`--full` 长的）、`engine list`（一行一个，Agent 看）、
//!   `engine describe <工具>`、`engine call <工具> '<JSON>'`。
//! - 调用方（App）用 `--context <文件>` 或 `--context -`（从标准输入读）交：名字、密钥、允许读的文件、附件放哪、
//!   账本、单价、清单的覆盖、引擎各自的设置。不交就是外面的 Agent：任何本机路径都能读，没有密钥（花钱的工具报 `auth`）。
//! - 默认打印给人和 Agent 看的文字；`--json` 打印整个结果（App 用）。文字太长时全文写进文件、只印开头。
//!
//! 密钥只从 context 来，不读环境变量：外面的 Agent 只能用不花钱的工具。

use crate::{
    call::{
        Approve, Attachment, AttachmentContent, Ctx, Files, Keys, Kit, Output, Prices, Progress,
        Quote, ToolError, Zeroizing,
    },
    callers::{self, CallEntry, Rule, Switches, UsageReport, engine_of},
    cancel::Cancel,
    overrides::Overrides,
    spend::Ledger,
    tool::{Cost, Detail, ToolSpec, Writes},
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    ffi::{OsStr, OsString},
    fs,
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::{Instant, SystemTime},
};

/// 文字模式下一次最多印多少字，超过的全文写进文件。Claude Code 的命令输出超过 3 万字会被截掉。
pub const MAX_INLINE: usize = 25_000;

/// 调用方交的东西（`docs/design.md` §4.1 的 context），格式只写这一份（§4.3）。都可以不写；多出的字段报错。
/// App 用 [`crate::runtime::Context`] 填，交给 `engine` 前换成这个。
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Context {
    /// 记进账本的名字（Pith、Pomelo）。不写是「命令行」。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub app: Option<String>,
    /// 开关和日志用的调用方编号；不写就按 App 名识别。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub caller: Option<String>,
    /// 密钥：`tavily`、`mathpix_app_id`、`mathpix_app_key`、`pdf_password:<文件>` 等，见各引擎的 `docs/toolkit.md`。
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub keys: BTreeMap<String, Zeroizing<String>>,
    /// 允许读的文件和文件夹（绝对路径）。不写就不限（终端里的 Agent）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read: Option<Vec<PathBuf>>,
    /// 名字 → 真路径（绝对路径）：参数里的文件写成这里的名字时读映射到的那份，不用另写进 `read`。
    /// 模型只见名字，结果里的也是名字；名字带上真实的扩展名（引擎按它认格式、给新文件起名）。
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub names: BTreeMap<String, PathBuf>,
    /// 附件（页图、新文件、太长的全文）放在哪个文件夹。不写就放一个临时文件夹（`engine-cli-*`，一天后可清）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub out: Option<PathBuf>,
    /// 账本、开关和调用日志的底；不写用共用的，`"off"` 不读写。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ledger: Option<String>,
    /// App 改过的单价：`{"Mathpix": {"page": 0.005}}`。
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub prices: BTreeMap<String, BTreeMap<String, f64>>,
    /// 清单的覆盖（说明、默认值、上限、确认方式、关掉），按工具名。
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub overrides: Overrides,
    /// 网页引擎的设置（`engine-web` 的 `docs/toolkit.md`「命令行」）。
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub web: Map<String, Value>,
    /// 音频引擎的设置（`engine-audio` 的 `docs/toolkit.md`「命令行」）。
    #[serde(default, skip_serializing_if = "Map::is_empty")]
    pub audio: Map<String, Value>,
}

impl Context {
    /// 账本这一项换成 [`Ledger`]。
    pub fn ledger(&self) -> Ledger {
        match self.ledger.as_deref() {
            None => Ledger::Shared,
            Some("off") => Ledger::Off,
            Some(dir) => Ledger::At(PathBuf::from(dir)),
        }
    }

    /// 供命令行管理子命令按 context 的文件权限解析路径。
    pub fn allowed_path(&self, path: &str) -> Result<PathBuf, ToolError> {
        Host::new(self, false).allowed(path)
    }

    pub fn app(&self) -> &str {
        self.app.as_deref().unwrap_or("命令行")
    }

    /// 清单的覆盖里属于这几个工具的那些。
    pub fn overrides_for(&self, manifest: &[ToolSpec]) -> Overrides {
        self.overrides
            .iter()
            .filter(|(name, _)| manifest.iter().any(|spec| &spec.name == *name))
            .map(|(name, change)| (name.clone(), change.clone()))
            .collect()
    }
}

/// 几个引擎的工具包。
pub type Kits<'a> = Vec<Box<dyn Kit + 'a>>;

/// `engine` 这个程序：名字、版本、编进去的 feature，和照 context 造工具包的办法。
pub struct Program<'a> {
    pub version: &'a str,
    /// 编进去的可选能力（如 `{"pdfium": true, "render": true}`），`version`、`tools` 里交出去。
    pub features: Value,
    /// 照 context 造各引擎的工具包。覆盖里有未知工具名、或覆盖不合规时交 `Err`（一句中文）。
    pub kits: &'a dyn Fn(&Context) -> Result<Kits<'a>, String>,
    /// 默认开关规则。`None` 时不启用开关和日志。
    pub rules: Option<&'a [Rule<'a>]>,
}

/// 只装一个工具包跑一次命令（各引擎的命令行测试、示范引擎用）：不交 context、不读标准输入、不能取消。
pub fn run_kit(kit: &dyn Kit, args: &[&str], stdout: &mut dyn Write, stderr: &mut dyn Write) -> u8 {
    struct Borrowed<'k>(&'k dyn Kit);
    impl Kit for Borrowed<'_> {
        fn manifest(&self) -> &[ToolSpec] {
            self.0.manifest()
        }
        fn prepare(
            &self,
            name: &str,
            args: &Value,
            ctx: &Ctx<'_>,
        ) -> Result<crate::call::Prepared, ToolError> {
            self.0.prepare(name, args, ctx)
        }
        fn run(&self, prepared: crate::call::Prepared, ctx: &Ctx<'_>) -> Result<Output, ToolError> {
            self.0.run(prepared, ctx)
        }
    }
    let kits = |_: &Context| -> Result<Kits<'_>, String> { Ok(vec![Box::new(Borrowed(kit))]) };
    let program = Program {
        version: crate::VERSION,
        features: json!({}),
        kits: &kits,
        rules: None,
    };
    let args: Vec<OsString> = args.iter().map(OsString::from).collect();
    run(
        &program,
        &args,
        &mut io::empty(),
        stdout,
        stderr,
        &Cancel::new(),
    )
}

/// 跑一次命令。`args` 不含程序名；`stdin` 只在 `--context -` 时读。交回退出码：0 成功，1 工具出错，
/// 2 命令行用错，3 要先问用户（报价）。
pub fn run(
    program: &Program<'_>,
    args: &[OsString],
    stdin: &mut dyn Read,
    stdout: &mut dyn Write,
    stderr: &mut dyn Write,
    cancel: &Cancel,
) -> u8 {
    let started = Instant::now();
    let args: Vec<String> = match args.iter().map(|a| a.clone().into_string()).collect() {
        Ok(args) => args,
        Err(_) => return usage(stderr, "参数不是有效的 UTF-8。", program.rules.is_some()),
    };
    let mut parsed = match Parsed::from(&args) {
        Ok(parsed) => parsed,
        Err(message) => return usage(stderr, &message, program.rules.is_some()),
    };
    let context = match parsed.context.take() {
        None => Context::default(),
        Some(source) => match read_context(&source, stdin) {
            Ok(context) => context,
            Err(message) => {
                return finish(
                    stdout,
                    parsed.json,
                    2,
                    &Reply::Error(ToolError::new(
                        "bad_args",
                        message,
                        "context 是一个 JSON 对象，字段见 engine-core 的 docs/design.md「命令行」。",
                        false,
                    )),
                );
            }
        },
    };
    let command = parsed.command.as_slice();
    let ledger = context.ledger();
    if let Some(rules) = program.rules
        && let [cmd, rest @ ..] = command
        && (cmd == "callers" || cmd == "usage")
    {
        return manage(program, rules, cmd, rest, &ledger, parsed.json, stdout);
    }
    let caller = match callers::identify(context.caller.as_deref(), context.app()) {
        Ok(caller) => caller,
        Err(message) => {
            return finish(
                stdout,
                parsed.json,
                2,
                &Reply::Error(ToolError::new(
                    "bad_args",
                    message,
                    "检查 context 的 caller 字段。",
                    false,
                )),
            );
        }
    };
    let disabled = |kits: &Kits<'_>| {
        program.rules.map_or_else(BTreeSet::new, |rules| {
            Switches::load(&ledger).disabled(
                caller,
                kits.iter().flat_map(|kit| kit.manifest()),
                rules,
            )
        })
    };
    match command {
        [cmd] if cmd == "help" => usage(stderr, "", program.rules.is_some()),
        [cmd] if cmd == "version" => {
            let value = json!({"name": "agent-engine", "version": program.version, "features": program.features});
            if parsed.json {
                write_line(stdout, &value.to_string())
            } else {
                write_line(stdout, &format!("engine {}", program.version))
            }
        }
        [cmd] if cmd == "tools" || cmd == "list" => {
            let kits = match (program.kits)(&context) {
                Ok(kits) => kits,
                Err(message) => return bad_context(stdout, parsed.json, message),
            };
            let disabled = disabled(&kits);
            let specs: Vec<_> = kits
                .iter()
                .flat_map(|kit| kit.manifest())
                .filter(|spec| !disabled.contains(spec.name.as_str()))
                .collect();
            if cmd == "tools" && parsed.index {
                let sections = specs
                    .chunk_by(|a, b| engine_of(&a.name) == engine_of(&b.name))
                    .map(|group| {
                        format!(
                            "{}\n{}",
                            engine_of(&group[0].name),
                            crate::tool::index(group.iter().copied())
                        )
                    })
                    .collect::<Vec<_>>();
                write_line(stdout, &sections.join("\n\n"))
            } else if cmd == "tools" {
                let detail = if parsed.full {
                    Detail::Full
                } else {
                    Detail::Brief
                };
                let tools = specs
                    .into_iter()
                    .map(|spec| {
                        let mut value = json!(spec.render(detail));
                        value["engine"] = json!(engine_of(&spec.name));
                        value
                    })
                    .collect::<Vec<_>>();
                let value = json!({
                    "name": "agent-engine", "version": program.version,
                    "features": program.features, "tools": tools,
                });
                write_line(stdout, &value.to_string())
            } else {
                let lines = specs
                    .into_iter()
                    .map(|spec| {
                        let effect = match spec.effects.writes {
                            Writes::None => "只看",
                            Writes::NewBytes => "改",
                        };
                        let mut line = format!("{}  {}  {effect}", spec.name, spec.title);
                        if let Cost::Metered { service, .. } = &spec.cost {
                            let mut services = vec![service.as_str()];
                            for rate in &spec.rates {
                                if !services.contains(&rate.service.as_str()) {
                                    services.push(&rate.service);
                                }
                            }
                            line +=
                                &format!("  （用 {} 时花钱，要调用方给密钥）", services.join("、"));
                        }
                        line
                    })
                    .collect::<Vec<_>>();
                write_line(stdout, &lines.join("\n"))
            }
        }
        [cmd, name] if cmd == "describe" => {
            let kits = match (program.kits)(&context) {
                Ok(kits) => kits,
                Err(message) => return bad_context(stdout, parsed.json, message),
            };
            if disabled(&kits).contains(name.as_str()) {
                return finish(
                    stdout,
                    parsed.json,
                    1,
                    &Reply::Error(ToolError::common("disabled")),
                );
            }
            match kits
                .iter()
                .flat_map(|kit| kit.manifest())
                .find(|spec| &spec.name == name)
            {
                Some(spec) => write_line(stdout, &json!(spec.render(Detail::Full)).to_string()),
                None => finish(
                    stdout,
                    parsed.json,
                    2,
                    &Reply::Error(ToolError::unknown_tool(name)),
                ),
            }
        }
        [cmd, name, raw] if cmd == "call" => {
            let params = if program.rules.is_none() {
                match read_args(raw) {
                    Ok(params) => Some(params),
                    Err(error) => return finish(stdout, parsed.json, 2, &Reply::Error(error)),
                }
            } else {
                None
            };
            let kits = match (program.kits)(&context) {
                Ok(kits) => kits,
                Err(message) => return bad_context(stdout, parsed.json, message),
            };
            let Some(kit) = kits
                .iter()
                .find(|kit| kit.manifest().iter().any(|spec| &spec.name == name))
            else {
                return finish(
                    stdout,
                    parsed.json,
                    2,
                    &Reply::Error(ToolError::unknown_tool(name)),
                );
            };
            let out = parsed.out.clone().or_else(|| context.out.clone());
            let max_inline = parsed.max_inline.or((!parsed.json).then_some(MAX_INLINE));
            let (code, reply) = if disabled(&kits).contains(name.as_str()) {
                (1, Reply::Error(ToolError::common("disabled")))
            } else {
                match params.map_or_else(|| read_args(raw), Ok) {
                    Ok(params) => call(
                        kit.as_ref(),
                        name,
                        &params,
                        &context,
                        &Options {
                            yes: parsed.yes,
                            quote_only: parsed.quote_only,
                            max_usd: parsed.max_usd,
                            out: out.as_deref(),
                            max_inline,
                            progress: parsed.progress,
                        },
                        cancel,
                    ),
                    Err(error) => (2, Reply::Error(error)),
                }
            };
            if program.rules.is_some() {
                let (outcome, usd) = match &reply {
                    Reply::Done { output, .. } => (
                        "ok",
                        output
                            .usage
                            .iter()
                            .chain(&output.extra_usage)
                            .map(|u| u.usd)
                            .sum(),
                    ),
                    Reply::Quote { .. } | Reply::Quoted { .. } => ("quote", 0.0),
                    Reply::Error(error) => (
                        error.kind.as_str(),
                        error
                            .usage
                            .as_deref()
                            .into_iter()
                            .chain(&error.extra_usage)
                            .map(|u| u.usd)
                            .sum(),
                    ),
                };
                let now = SystemTime::now();
                CallEntry {
                    t: callers::utc_timestamp(now),
                    caller: caller.into(),
                    app: context.app().into(),
                    tool: name.clone(),
                    outcome: outcome.into(),
                    ms: started.elapsed().as_millis() as u64,
                    usd,
                }
                .record(&ledger, now);
            }
            finish(stdout, parsed.json, code, &reply)
        }
        _ => usage(stderr, "命令不对。", program.rules.is_some()),
    }
}

fn manage(
    program: &Program<'_>,
    rules: &[Rule<'_>],
    command: &str,
    args: &[String],
    ledger: &Ledger,
    json: bool,
    stdout: &mut dyn Write,
) -> u8 {
    let bad = |stdout: &mut dyn Write, message: &str| {
        finish(
            stdout,
            json,
            2,
            &Reply::Error(ToolError::new(
                "bad_args",
                message,
                "用 engine help 看命令用法。",
                false,
            )),
        )
    };
    let kits = match (program.kits)(&Context::default()) {
        Ok(kits) => kits,
        Err(message) => return bad(stdout, &message),
    };
    let tools = kits.iter().flat_map(|kit| kit.manifest());
    if command == "usage" {
        if !args.is_empty() {
            return bad(stdout, "engine usage 不接位置参数。");
        }
        let report = UsageReport::read(ledger, tools, SystemTime::now());
        if json {
            return write_line(stdout, &json!(report).to_string());
        }
        let mut lines = vec![
            "对象\t最近 24 小时（次数 / 出错 / 美元）\t最近 30 天（次数 / 出错 / 美元）".into(),
        ];
        let mut row = |name: &str, windows: &callers::Windows| {
            let day = windows.last_24h;
            let month = windows.last_30d;
            lines.push(format!(
                "{name}\t{} / {} / {:.4}\t{} / {} / {:.4}",
                day.calls, day.errors, day.usd, month.calls, month.errors, month.usd
            ));
        };
        for (caller, windows) in &report.callers {
            row(caller, windows);
        }
        for (name, tool) in &report.tools {
            row(name, &tool.total);
            for (caller, windows) in &tool.callers {
                if windows.last_30d.calls > 0 {
                    row(&format!("{name} / {caller}"), windows);
                }
            }
        }
        if !report.services.is_empty() {
            lines.push("\n引擎 / 服务\t最近 24 小时（美元）\t单次门槛\t24 小时门槛".into());
            for service in &report.services {
                lines.push(format!(
                    "{} / {}\t{:.4}\t{:.2}\t{:.2}",
                    service.engine,
                    service.service,
                    service.last_24h_usd,
                    service.ask_above_usd,
                    service.day_limit_usd
                ));
            }
        }
        return write_line(stdout, &lines.join("\n"));
    }

    let switches = match args {
        [] => Ok(Switches::load(ledger)),
        [verb, id, target, state] if verb == "set" => {
            let caller = match callers::identify(Some(id), "") {
                Ok(caller) => caller,
                Err(message) => return bad(stdout, message),
            };
            let on = match state.as_str() {
                "on" => true,
                "off" => false,
                _ => return bad(stdout, "开关值要写 on 或 off。"),
            };
            let selected: Vec<_> = tools
                .clone()
                .filter(|tool| {
                    target == "all" || target == &tool.name || target == engine_of(&tool.name)
                })
                .collect();
            if selected.is_empty() {
                return bad(stdout, "不认得这个工具或引擎。");
            }
            Switches::update(ledger, |switches| {
                for tool in selected {
                    switches.set(caller, tool, on, rules);
                }
            })
        }
        [verb, caller @ ..] if verb == "reset" && caller.len() <= 1 => {
            let caller = caller
                .first()
                .map(|id| callers::identify(Some(id), ""))
                .transpose();
            match caller {
                Ok(caller) => Switches::update(ledger, |switches| switches.reset(caller)),
                Err(message) => Err(message),
            }
        }
        _ => Err("engine callers 的参数不对。"),
    };
    let report = match switches {
        Ok(switches) => switches.report(tools, rules),
        Err(message) => return bad(stdout, message),
    };
    if json {
        return write_line(stdout, &json!(report).to_string());
    }
    let mut lines = Vec::new();
    if let Some(warning) = report.warning {
        lines.push(warning);
    }
    lines.push("带 * 的开关与默认值不同。".into());
    let mut header = vec!["引擎", "工具", "短名", "操作", "费用", "联网"];
    header.extend(report.callers.iter().map(|caller| caller.id.as_str()));
    lines.push(header.join("\t"));
    for tool in &report.tools {
        let operation = if tool.writes == Writes::NewBytes {
            "改"
        } else {
            "只看"
        };
        let cost = match &tool.cost {
            Cost::Free => "免费".into(),
            Cost::Local { .. } => "本机".into(),
            Cost::Metered {
                service,
                unit,
                usd_per_unit,
            } => format!("{service} ${usd_per_unit}/{unit}"),
        };
        let network = if tool.network { "是" } else { "否" };
        let mut row = vec![
            tool.engine.as_str(),
            &tool.name,
            &tool.title,
            operation,
            &cost,
            network,
        ];
        row.extend(report.callers.iter().map(|caller| {
            let cell = tool.callers[&caller.id];
            match (cell.on, cell.default) {
                (true, true) => "开",
                (false, false) => "关",
                (true, false) => "开*",
                (false, true) => "关*",
            }
        }));
        lines.push(row.join("\t"));
    }
    write_line(stdout, &lines.join("\n"))
}

struct Options<'a> {
    yes: bool,
    quote_only: bool,
    max_usd: Option<f64>,
    out: Option<&'a Path>,
    max_inline: Option<usize>,
    progress: bool,
}

enum Reply {
    Done {
        tool: String,
        output: Output,
        attachments: Vec<Value>,
        full_text: Option<String>,
    },
    Quote {
        tool: String,
        quote: Option<Quote>,
        why: Option<String>,
    },
    Quoted {
        tool: String,
        quote: Option<Quote>,
        why: Option<String>,
        confirm: bool,
    },
    Error(ToolError),
}

fn call(
    kit: &dyn Kit,
    name: &str,
    params: &Value,
    context: &Context,
    options: &Options<'_>,
    cancel: &Cancel,
) -> (u8, Reply) {
    let host = Host::new(context, options.yes);
    let mut prices = Prices::new();
    for (service, units) in &context.prices {
        for (unit, usd) in units {
            prices.set(service, unit, *usd);
        }
    }
    let report = |p: Progress| {
        if options.progress {
            // 进度写在标准错误上，一行一个 JSON
            let line = json!({"progress": {"completed": p.completed, "total": p.total, "message": p.message}});
            eprintln!("{line}");
        }
    };
    let ctx = Ctx {
        cancel,
        keys: &host,
        files: &host,
        approve: &host,
        prices: &prices,
        progress: &report,
    };
    let prepared = match kit.prepare(name, params, &ctx) {
        Ok(prepared) => prepared,
        Err(error) => return (code_of(&error), Reply::Error(error)),
    };
    const MAX_USD_EPS: f64 = 1e-9;
    let over_max = options
        .max_usd
        .zip(prepared.quote())
        .filter(|&(max, quote)| quote.usd > max + MAX_USD_EPS)
        .map(|(max, quote)| format!("这一次预计 ${:.4}，超过同意的 ${:.4}。", quote.usd, max));
    if options.quote_only {
        let (confirm, why) = match over_max {
            Some(reason) => (true, Some(reason)),
            None => (
                prepared.needs_confirm(),
                prepared.why().map(ToString::to_string),
            ),
        };
        return (
            0,
            Reply::Quoted {
                tool: name.to_owned(),
                quote: prepared.quote().cloned(),
                why,
                confirm,
            },
        );
    }
    if let Some(reason) = over_max {
        return (
            3,
            Reply::Quote {
                tool: name.to_owned(),
                quote: prepared.quote().cloned(),
                why: Some(reason),
            },
        );
    }
    if prepared.needs_confirm() && !options.yes {
        return (
            3,
            Reply::Quote {
                tool: name.to_owned(),
                quote: prepared.quote().cloned(),
                why: prepared.why().map(ToString::to_string),
            },
        );
    }
    let mut output = match kit.run(prepared.approve(), &ctx) {
        Ok(output) => output,
        Err(error) => return (code_of(&error), Reply::Error(error)),
    };
    // 太长的全文当成一个附件写出去，只留开头
    let mut full_text = None;
    if let Some(max) = options.max_inline
        && output.text.chars().count() > max
    {
        let cut = output
            .text
            .char_indices()
            .nth(max)
            .map_or(output.text.len(), |(i, _)| i);
        let filename = format!("{name}-全文.md");
        output.attachments.push(Attachment {
            filename: filename.clone(),
            mime_type: "text/markdown".into(),
            content: AttachmentContent::Bytes(output.text.clone().into_bytes()),
        });
        output.text.truncate(cut);
        full_text = Some(filename);
    }
    let attachments = if output.attachments.is_empty() {
        Vec::new()
    } else {
        match write_attachments(&output.attachments, options.out) {
            Ok(saved) => saved,
            Err(_) => {
                let mut error = ToolError::new(
                    "file",
                    "附件写不出去。",
                    "检查附件文件夹（--out 或 context 的 out）能不能写、有没有同名文件。",
                    false,
                )
                .with_usage(output.usage);
                error.extra_usage = output.extra_usage;
                return (1, Reply::Error(error));
            }
        }
    };
    let full_text = full_text.and_then(|filename| {
        attachments
            .iter()
            .find(|a| a["path"].as_str().is_some_and(|p| p.ends_with(&filename)))
            .and_then(|a| a["path"].as_str().map(ToOwned::to_owned))
    });
    output.attachments.clear();
    (
        0,
        Reply::Done {
            tool: name.to_owned(),
            output,
            attachments,
            full_text,
        },
    )
}

fn finish(stdout: &mut dyn Write, json: bool, code: u8, reply: &Reply) -> u8 {
    let text = if json {
        reply_json(reply).to_string()
    } else {
        reply_text(reply)
    };
    match write_line(stdout, &text) {
        0 => code,
        failed => failed,
    }
}

fn reply_json(reply: &Reply) -> Value {
    match reply {
        Reply::Done {
            output,
            attachments,
            full_text,
            ..
        } => {
            let mut value = json!({
                "text": output.text, "data": output.data, "usage": output.usage, "next": output.next,
            });
            if !output.extra_usage.is_empty() {
                value["extra_usage"] = json!(output.extra_usage);
            }
            if !attachments.is_empty() {
                value["attachments"] = json!(attachments);
            }
            if let Some(path) = full_text {
                value["text_file"] = json!(path);
            }
            value
        }
        Reply::Quote { tool, quote, why } => json!({
            "tool": tool, "quote": quote, "why": why,
            "hint": format!("要先问用户：用户同意了再加 {} 调一次。", consent(quote.as_ref())),
        }),
        Reply::Quoted {
            tool,
            quote,
            why,
            confirm,
        } => json!({
            "tool": tool, "quote": quote, "why": why, "confirm": confirm,
        }),
        Reply::Error(error) => json!({"error": error}),
    }
}

/// 同意以后要加的选项。上限往上取整到 0.0001，照抄不会被自己的零头挡住。
fn consent(quote: Option<&Quote>) -> String {
    match quote {
        Some(q) if q.usd > 0.0 => {
            format!("--yes --max-usd {:.4}", (q.usd * 1e4 - 1e-6).ceil() / 1e4)
        }
        _ => "--yes".into(),
    }
}

fn reply_text(reply: &Reply) -> String {
    match reply {
        Reply::Done {
            tool,
            output,
            attachments,
            full_text,
        } => {
            let mut text = output.text.trim_end().to_owned();
            if let Some(path) = full_text {
                text += &format!("\n\n……（太长，只印了开头。全文在 {path}）");
            }
            let mut tail = Vec::new();
            if let Some(next) = &output.next {
                tail.push(format!("接着取（{tool} 的 next）：{next}"));
            }
            for attachment in attachments {
                let path = attachment["path"].as_str().unwrap_or_default();
                if Some(path) != full_text.as_deref() {
                    tail.push(format!(
                        "附件：{path}（{}）",
                        attachment["mime_type"].as_str().unwrap_or_default()
                    ));
                }
            }
            for usage in output.usage.iter().chain(&output.extra_usage) {
                if usage.usd > 0.0 {
                    tail.push(format!(
                        "花了 ${:.4}（{} {} {}）",
                        usage.usd, usage.service, usage.units, usage.unit
                    ));
                }
            }
            if !tail.is_empty() {
                text += "\n\n";
                text += &tail.join("\n");
            }
            text
        }
        Reply::Quote { tool, quote, why } => {
            let price = quote.as_ref().map_or(String::new(), |q| {
                format!(
                    "报价 ${:.4}（{} {} {}）。",
                    q.usd, q.service, q.units, q.unit
                )
            });
            format!(
                "{tool} 要先问用户：{}{price}用户同意了再加 {} 调一次。",
                why.as_deref().unwrap_or(""),
                consent(quote.as_ref())
            )
        }
        Reply::Quoted {
            quote,
            why,
            confirm,
            ..
        } => {
            let mut text = match quote {
                Some(q) => format!("报价 ${:.4}（{} {} {}）", q.usd, q.service, q.units, q.unit),
                None => "不花钱".to_owned(),
            };
            if *confirm {
                text.push('。');
                if let Some(why) = why {
                    text.push_str(why);
                }
                text.push_str("要先问用户。");
            }
            text
        }
        Reply::Error(error) => {
            let mut text = format!("出错（{}）：{}", error.kind, error.message);
            if !error.hint.is_empty() {
                text += &format!("\n建议：{}", error.hint);
            }
            text
        }
    }
}

/// 调用方给的东西：密钥、允许读的文件、同不同意。
struct Host {
    yes: bool,
    keys: BTreeMap<String, Zeroizing<String>>,
    read: Option<Vec<PathBuf>>,
    names: BTreeMap<String, PathBuf>,
}

impl Host {
    fn new(context: &Context, yes: bool) -> Self {
        let read = context.read.as_ref().map(|paths| {
            paths
                .iter()
                .filter_map(|path| fs::canonicalize(path).ok())
                .collect()
        });
        Self {
            yes,
            keys: context
                .keys
                .iter()
                .filter(|(_, value)| !value.trim().is_empty())
                .map(|(key, value)| (key.clone(), value.clone()))
                .collect(),
            read,
            names: context.names.clone(),
        }
    }

    fn allowed(&self, path: &str) -> Result<PathBuf, ToolError> {
        // 调用方按名字交的文件：名字就是许可，不再查 `read`
        if let Some(real) = self.names.get(path) {
            return fs::canonicalize(real).map_err(|_| ToolError::of("file"));
        }
        let Some(read) = &self.read else {
            return Ok(PathBuf::from(path));
        };
        let real = fs::canonicalize(path).map_err(|_| ToolError::of("file"))?;
        if read.iter().any(|allowed| real.starts_with(allowed)) {
            Ok(real)
        } else {
            Err(ToolError::new(
                "file",
                "这份文件不在调用方允许读的范围里。",
                "只用调用方给的文件。",
                false,
            ))
        }
    }
}

impl Files for Host {
    fn read(&self, path: &str) -> Result<Vec<u8>, ToolError> {
        let path = self.allowed(path)?;
        fs::read(path).map_err(|_| ToolError::of("file"))
    }

    fn local_path(&self, path: &str) -> Option<PathBuf> {
        self.allowed(path).ok()
    }
}

impl Keys for Host {
    fn get(&self, name: &str) -> Option<Zeroizing<String>> {
        self.keys.get(name).cloned()
    }

    fn contains(&self, name: &str) -> bool {
        self.keys.contains_key(name)
    }
}

impl Approve for Host {
    fn ask(&self, _: &ToolSpec, _: Option<&Quote>) -> bool {
        self.yes
    }
}

/// 命令行拆开的样子。程序自己接的管理命令（`engine transcripts`）也照这一份解析。
#[derive(Default)]
pub struct Parsed {
    /// 不算选项的词；写了 `--help` 时只剩 `help`。
    pub command: Vec<String>,
    pub context: Option<String>,
    out: Option<PathBuf>,
    pub yes: bool,
    quote_only: bool,
    max_usd: Option<f64>,
    pub json: bool,
    /// `transcripts clear --older-than <天>`。
    pub older_than: Option<u64>,
    progress: bool,
    max_inline: Option<usize>,
    /// `engine tools --full`：交长版说明（§1.1）。
    full: bool,
    index: bool,
}

impl Parsed {
    pub fn from(args: &[String]) -> Result<Self, String> {
        let mut parsed = Self::default();
        let mut args = args.iter();
        while let Some(arg) = args.next() {
            let mut value = |flag: &str| {
                args.next()
                    .filter(|v| !v.is_empty())
                    .cloned()
                    .ok_or_else(|| format!("{flag} 后面要跟一个值。"))
            };
            match arg.as_str() {
                "--version" | "-V" => parsed.command = vec!["version".into()],
                "--yes" => parsed.yes = true,
                "--quote-only" => parsed.quote_only = true,
                "--max-usd" => {
                    let raw = value("--max-usd")?;
                    let n: f64 = raw
                        .parse()
                        .map_err(|_| "--max-usd 后面要跟一个不小于 0 的数字。".to_owned())?;
                    if !n.is_finite() || n < 0.0 {
                        return Err("--max-usd 后面要跟一个不小于 0 的数字。".to_owned());
                    }
                    parsed.max_usd = Some(if n == 0.0 { 0.0 } else { n });
                }
                "--json" => parsed.json = true,
                "--progress" => parsed.progress = true,
                "--full" => parsed.full = true,
                "--index" => parsed.index = true,
                "--context" => parsed.context = Some(value("--context")?),
                "--older-than" => {
                    parsed.older_than = Some(
                        value("--older-than")?
                            .parse()
                            .map_err(|_| "--older-than 后面要跟一个非负整数天数。".to_owned())?,
                    );
                }
                "--out" => parsed.out = Some(PathBuf::from(value("--out")?)),
                "--max-inline" => {
                    parsed.max_inline = Some(
                        value("--max-inline")?
                            .parse()
                            .map_err(|_| "--max-inline 后面要跟一个字数。".to_owned())?,
                    );
                }
                "--help" | "-h" => parsed.command = vec!["help".into()],
                flag if flag.starts_with("--") => return Err(format!("不认得 {flag}。")),
                _ => parsed.command.push(arg.clone()),
            }
        }
        let first = parsed.command.first().map(String::as_str);
        if (parsed.quote_only || parsed.max_usd.is_some())
            && !matches!(first, Some("call" | "help"))
        {
            return Err("--quote-only、--max-usd 只用于 engine call。".into());
        }
        if parsed.older_than.is_some()
            && !matches!(first, Some("help"))
            && !parsed
                .command
                .starts_with(&["transcripts".into(), "clear".into()])
        {
            return Err("--older-than 只用于 engine transcripts clear。".into());
        }
        if first == Some("transcripts")
            && (parsed.out.is_some()
                || parsed.progress
                || parsed.full
                || parsed.index
                || parsed.max_inline.is_some())
        {
            return Err("engine transcripts 不认这个选项。".into());
        }
        if parsed.quote_only && parsed.yes {
            return Err("--quote-only 不能和 --yes 一起用。".into());
        }
        if parsed.index && (parsed.full || parsed.command != ["tools"]) {
            return Err("--index 只用于 engine tools，不能和 --full 一起用。".into());
        }
        Ok(parsed)
    }
}

pub fn read_context(source: &str, stdin: &mut dyn Read) -> Result<Context, String> {
    // 里面有密钥：用完清零
    let mut raw = Zeroizing::new(String::new());
    if source == "-" {
        stdin
            .read_to_string(&mut raw)
            .map_err(|_| "标准输入里的 context 读不了。".to_owned())?;
    } else {
        *raw = fs::read_to_string(source).map_err(|_| format!("context 文件读不了：{source}"))?;
    }
    serde_json::from_str(&raw).map_err(|e| format!("context 不合规：{e}"))
}

/// 参数：一段 JSON，或 `@文件`（从文件读 JSON，长参数用）。
fn read_args(raw: &str) -> Result<Value, ToolError> {
    let bad = |message: String| {
        ToolError::new(
            "bad_args",
            message,
            "参数是一个 JSON 对象，或者 @文件。",
            false,
        )
    };
    let text = match raw.strip_prefix('@') {
        Some(path) => {
            fs::read_to_string(path).map_err(|_| bad(format!("参数文件读不了：{path}")))?
        }
        None => raw.to_owned(),
    };
    serde_json::from_str(&text).map_err(|_| bad("参数不是有效的 JSON。".into()))
}

fn code_of(error: &ToolError) -> u8 {
    if error.kind == "bad_args" { 2 } else { 1 }
}

fn bad_context(stdout: &mut dyn Write, json: bool, message: String) -> u8 {
    finish(
        stdout,
        json,
        2,
        &Reply::Error(ToolError::new(
            "bad_args",
            message,
            "改 context 里的 overrides。",
            false,
        )),
    )
}

fn usage(stderr: &mut dyn Write, problem: &str, switches: bool) -> u8 {
    let management = if switches {
        "\n  engine callers [--json]            查看工具开关\n  engine callers set <调用方> <工具|引擎|all> on|off [--json]\n  engine callers reset [<调用方>] [--json]\n  engine usage [--json]              调用次数、出错和费用\n  engine transcripts list|forget <录音文件>|clear [--older-than <天>] [--yes] [--json]\n      callers、usage 和 transcripts 可带 --context <文件>|- 设置存放目录"
    } else {
        ""
    };
    let text = format!(
        "{problem}\n用法：\n  engine list                       有哪些工具\n  engine describe <工具>            一个工具的长说明和参数（JSON）\n  engine call <工具> '<JSON>'       调一个工具（参数也可以写 @文件）\n      [--yes] [--out <文件夹>] [--json] [--context <文件>|-] [--progress] [--max-inline <字数>]\n      --quote-only                  只报价不执行（不能和 --yes 同用）\n      --max-usd <美元>              报价超过这个上限就不执行\n  engine tools [--full]             全部清单（JSON，App 用；默认短说明）\n  engine tools --index             按引擎列可用工具目录\n  engine version{management}"
    );
    let _ = writeln!(stderr, "{text}");
    if problem.is_empty() { 0 } else { 2 }
}

fn write_line(stdout: &mut dyn Write, text: &str) -> u8 {
    match writeln!(stdout, "{text}") {
        Ok(()) => 0,
        Err(_) => 1,
    }
}

/// 把附件写进 `out`（不给就是一个 `engine-cli-` 开头的临时文件夹，`engine-clean` 一天后清），交回每个的路径和类型。
pub fn write_attachments(attachments: &[Attachment], out: Option<&Path>) -> io::Result<Vec<Value>> {
    let mut names = BTreeSet::new();
    for attachment in attachments {
        let name = &attachment.filename;
        if name.contains(['/', '\\'])
            || Path::new(name).file_name() != Some(OsStr::new(name))
            || !names.insert(name)
        {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "附件文件名无效或重复",
            ));
        }
    }

    // 留给调用者的临时目录带前缀，`engine-clean` 认得出、过一天清掉。
    let temporary = out
        .is_none()
        .then(|| tempfile::Builder::new().prefix("engine-cli-").tempdir())
        .transpose()?;
    let directory = match (&temporary, out) {
        (Some(temporary), _) => temporary.path().to_owned(),
        (_, Some(out)) => {
            let path = std::path::absolute(out)?;
            fs::create_dir_all(&path)?;
            path
        }
        _ => unreachable!(),
    };
    let mut staged = Vec::new();
    for attachment in attachments {
        let mut file = tempfile::NamedTempFile::new_in(&directory)?;
        match &attachment.content {
            AttachmentContent::Bytes(bytes) => file.write_all(bytes)?,
            AttachmentContent::TempFile(source) => {
                io::copy(&mut source.reopen()?, &mut file)?;
            }
        }
        staged.push((
            file,
            directory.join(&attachment.filename),
            &attachment.mime_type,
        ));
    }
    let mut saved = Vec::new();
    for (mut file, wanted, mime_type) in staged {
        // 文件夹里已经有同名的（同一个 `--out` 调了两次）：名字后面加 -2、-3……，不盖掉旧的，也不让这一次白跑
        let mut path = wanted.clone();
        let mut n = 1;
        loop {
            match file.persist_noclobber(&path) {
                Ok(_) => break,
                Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists && n < 1000 => {
                    file = error.file;
                    n += 1;
                    path = numbered(&wanted, n);
                }
                Err(error) => {
                    for (path, _) in saved {
                        let _ = fs::remove_file(path);
                    }
                    return Err(error.error);
                }
            }
        }
        saved.push((path, mime_type));
    }
    if let Some(temporary) = temporary {
        let _ = temporary.keep();
    }
    Ok(saved
        .into_iter()
        .map(|(path, mime_type)| {
            json!({
                "path": path.to_string_lossy(), "mime_type": mime_type,
            })
        })
        .collect())
}

/// `页图.png` → `页图-2.png`。
fn numbered(path: &Path, n: u32) -> std::path::PathBuf {
    let stem = path.file_stem().and_then(|s| s.to_str()).unwrap_or("附件");
    let name = match path.extension().and_then(|e| e.to_str()) {
        Some(ext) => format!("{stem}-{n}.{ext}"),
        None => format!("{stem}-{n}"),
    };
    path.with_file_name(name)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::call::Usage;

    #[test]
    fn reply_text_prints_primary_and_extra_usage() {
        let output = Output {
            text: "正文内容".into(),
            usage: Some(Usage {
                service: "parallel".into(),
                unit: "url".into(),
                units: 1.0,
                usd: 0.001,
                estimated: false,
            }),
            extra_usage: vec![
                Usage {
                    service: "noop".into(),
                    unit: "request".into(),
                    units: 0.0,
                    usd: 0.0,
                    estimated: false,
                },
                Usage {
                    service: "deepseek".into(),
                    unit: "request".into(),
                    units: 1.0,
                    usd: 0.00075,
                    estimated: false,
                },
            ],
            ..Output::default()
        };
        let rendered = reply_text(&Reply::Done {
            tool: "web_fetch".into(),
            output,
            attachments: Vec::new(),
            full_text: None,
        });
        assert!(
            rendered.contains("花了 $0.0010（parallel 1 url）"),
            "{rendered}"
        );
        assert!(
            rendered.contains("花了 $0.0008（deepseek 1 request）"),
            "{rendered}"
        );
        assert!(!rendered.contains("noop"), "{rendered}");
    }
}

#[cfg(test)]
mod consent_tests {
    use super::*;

    #[test]
    fn the_suggested_cap_never_blocks_its_own_quote() {
        for usd in [0.02, 0.000_01, 0.123_45, 3.000_04, 12.0] {
            let quote = Quote {
                service: "demo".into(),
                unit: "项".into(),
                units: 1.0,
                usd,
            };
            let text = consent(Some(&quote));
            let cap: f64 = text.rsplit(' ').next().unwrap().parse().unwrap();
            assert!(cap + 1e-9 >= usd && cap - usd < 1.001e-4, "{usd} -> {text}");
        }
        assert_eq!(consent(None), "--yes");
    }
}
