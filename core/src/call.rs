//! 工具注册、调用上下文、报价确认和结果。

use crate::{
    cancel::{Cancel, Cancelled},
    overrides::{self, Overrides},
    schema,
    spend::{Book, Hold, Ledger, Why},
    tool::{Confirm, Cost, Detail, Expect, SpecError, ToolSpec, check_all, file_params},
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{any::Any, cell::Cell, collections::BTreeMap, env, fmt, fs, path::PathBuf, sync::Arc};
pub use tempfile::{Builder as TempFileBuilder, NamedTempFile};
pub use zeroize::Zeroizing;

/// 全家通用的错误种类：种类、说明、给模型的建议、能否重试。各工具清单不用再列。
pub(crate) const COMMON_ERRORS: &[(&str, &str, &str, bool)] = &[
    (
        "bad_args",
        "工具参数不合规。",
        "原样再调没用：照工具说明改好参数再调用。",
        false,
    ),
    (
        "denied",
        "用户没有确认执行。",
        "请先问用户，或换不花钱的做法。",
        false,
    ),
    (
        "disabled",
        "站主在设置里关掉了这个工具。",
        "别换别的工具或办法去做同一件事；要用就告诉站主，请他在 Pith 设置 › 引擎工具里打开。",
        false,
    ),
    ("cancelled", "工具调用已取消。", "需要时可重新调用。", true),
    ("unsupported", "这项操作不受支持。", "请换一种做法。", false),
    (
        "file",
        "文件读不了。",
        "请检查路径和权限，或换一份文件。",
        false,
    ),
    ("too_large", "内容太大。", "请缩小范围后重试。", false),
    ("network", "网络连接失败。", "稍后重试。", true),
    ("timeout", "请求超时。", "稍后重试，或缩小范围。", true),
    ("rate_limited", "请求太频繁。", "稍等片刻再试。", true),
    (
        "auth",
        "密钥缺失或无效。",
        "请用户在设置里检查密钥。",
        false,
    ),
    (
        "quota",
        "额度已用完。",
        "请用户检查服务额度或费用上限。",
        false,
    ),
    ("service", "服务出错。", "稍后重试。", true),
    (
        "internal",
        "引擎内部出错。",
        "请换个做法，或告诉用户。",
        false,
    ),
];

pub struct Toolkit<S> {
    state: S,
    manifest: Vec<ToolSpec>,
    handlers: BTreeMap<String, Handler<S>>,
    ledger: Ledger,
    declared_errors: bool,
}

impl<S> Toolkit<S> {
    pub fn new<'a>(
        state: S,
        manifest: Vec<ToolSpec>,
        handlers: impl IntoIterator<Item = (&'a str, Handler<S>)>,
    ) -> Result<Self, SpecError> {
        let handlers = handlers.into_iter().collect::<Vec<_>>();
        check_all(
            &manifest,
            &handlers.iter().map(|(name, _)| *name).collect::<Vec<_>>(),
        )?;
        let handlers: BTreeMap<_, _> = handlers
            .into_iter()
            .map(|(name, handler)| (name.to_owned(), handler))
            .collect();
        for spec in &manifest {
            let handler = &handlers[&spec.name];
            let quotes = [
                handler.quote.is_some(),
                handler.route.is_some(),
                handler.held.is_some(),
            ];
            let quotes = quotes.into_iter().filter(|q| *q).count();
            if quotes != usize::from(matches!(spec.cost, Cost::Metered { .. })) {
                return Err(spec.invalid("计费工具必须注册本地报价函数，其他工具不注册"));
            }
        }
        Ok(Self {
            state,
            manifest,
            handlers,
            ledger: Ledger::Shared,
            declared_errors: false,
        })
    }

    /// 每个工具登记一项：清单（`tools/*.json` 的原文）和它的实现；工具名取清单里的，先后就是清单的先后。
    pub fn from_tools(
        state: S,
        tools: impl IntoIterator<Item = (&'static str, Handler<S>)>,
    ) -> Result<Self, SpecError> {
        let (manifest, handlers): (Vec<ToolSpec>, Vec<_>) = tools
            .into_iter()
            .map(|(json, handler)| {
                let spec = serde_json::from_str(json).expect("tools/*.json 是合法的清单");
                (spec, handler)
            })
            .unzip();
        let names: Vec<_> = manifest.iter().map(|spec| spec.name.clone()).collect();
        Self::new(
            state,
            manifest,
            names.iter().map(String::as_str).zip(handlers),
        )
    }

    /// 同 [`Toolkit::from_tools`]，全是免费工具的：只写实现函数。
    pub fn from_free_tools<const N: usize>(
        state: S,
        tools: [(&'static str, Run<S>); N],
    ) -> Result<Self, SpecError> {
        Self::from_tools(state, tools.map(|(json, run)| (json, Handler::new(run))))
    }

    /// 花钱的规矩查哪份账本（`spend`）：默认所有 App 共用的；App 的开发版、测试换成 `At` 或 `Off`。
    /// 引擎记账用的是自己状态里的那份，两边应当一样。
    pub fn with_ledger(mut self, ledger: Ledger) -> Self {
        self.ledger = ledger;
        self
    }

    /// 出错时的建议和能否重试一律照这个工具自己的清单（[`ToolError::declared_by`]）。错误自己带具体建议的引擎不开。
    pub fn with_declared_errors(mut self) -> Self {
        self.declared_errors = true;
        self
    }

    pub fn ledger(&self) -> &Ledger {
        &self.ledger
    }

    /// 在交给 App 或 CLI 之前应用覆盖。
    pub fn with_overrides(mut self, overrides: &Overrides) -> Result<Self, SpecError> {
        self.manifest = overrides::apply(&self.manifest, overrides)?;
        Ok(self)
    }

    /// 清单原样（带 `details`）。交给模型的用 [`Toolkit::manifest_for`]。
    pub fn manifest(&self) -> &[ToolSpec] {
        &self.manifest
    }

    /// 拼好的一版（短版或长版，`docs/design.md` §1.1）。
    pub fn manifest_for(&self, detail: Detail) -> Vec<ToolSpec> {
        self.manifest
            .iter()
            .map(|spec| spec.render(detail))
            .collect()
    }

    /// 一次调完：准备 → 要确认就问 `ctx.approve` → 执行。
    pub fn call(&self, name: &str, args: &Value, ctx: &Ctx<'_>) -> Result<Output, ToolError> {
        let mut prepared = self.prepare(name, args, ctx)?;
        let ask = |prepared: &Prepared| {
            let spec = self.spec(&prepared.tool)?;
            if ctx.approve.ask(spec, prepared.quote.as_ref()) {
                Ok(())
            } else {
                Err(ToolError::common("denied"))
            }
        };
        if prepared.confirm {
            ask(&prepared)?;
        }
        prepared.approved = true;
        let hold = match self.hold(&prepared) {
            Ok(hold) => hold,
            // 准备以后别的调用占掉了额度：这时才要问
            Err(_) => {
                ask(&prepared)?;
                prepared.confirm = true;
                self.hold(&prepared).ok().flatten()
            }
        };
        self.run_held(prepared, ctx, hold)
    }

    /// 第一步：校验参数、补默认值、本地报价，判断要不要用户确认。不执行工具。
    /// App 可以先拿报价弹确认，用户同意后再 `run`。
    pub fn prepare(&self, name: &str, args: &Value, ctx: &Ctx<'_>) -> Result<Prepared, ToolError> {
        ctx.cancel.check()?;
        let spec = self.spec(name)?;
        let args = spec
            .prepare_checked_args(args)
            .map_err(|detail| ToolError::new("bad_args", "工具参数不合规。", detail, false))?;
        let handler = &self.handlers[name];
        let mut bound = Binding(None);
        let quote = match &spec.cost {
            Cost::Metered {
                service,
                unit,
                usd_per_unit,
            } => {
                let mut total = None;
                let selected = if let Some((_, route)) = handler.held {
                    route(&self.state, &args, ctx).map(|(quote, binding)| {
                        bound = Binding(binding);
                        total = Some(quote.usd);
                        Some(Units {
                            service: quote.service,
                            unit: quote.unit,
                            units: quote.units,
                        })
                    })
                } else {
                    handler
                        .route
                        .map(|route| route(&self.state, &args, ctx))
                        .transpose()
                }
                .map_err(|error| error.with_defaults(spec))?;
                let (service, unit, units, rate) = if let Some(selected) = selected {
                    let rate = if selected.service == *service && selected.unit == *unit {
                        *usd_per_unit
                    } else {
                        spec.rates
                            .iter()
                            .find(|r| r.service == selected.service && r.unit == selected.unit)
                            .ok_or_else(|| {
                                ToolError::new(
                                    "internal",
                                    "报价选了清单里没有的档位。",
                                    "请检查工具清单和报价函数。",
                                    false,
                                )
                            })?
                            .usd_per_unit
                    };
                    (selected.service, selected.unit, selected.units, rate)
                } else {
                    let count = handler.quote.expect("计费工具需要报价函数");
                    let units = count(&self.state, &args, ctx.files, ctx.cancel)
                        .map_err(|error| error.with_defaults(spec))?;
                    (service.clone(), unit.clone(), units, *usd_per_unit)
                };
                let price = ctx.prices.get(&service, &unit).unwrap_or(rate);
                let usd = total.unwrap_or(units * price);
                if !units.is_finite()
                    || units < 0.0
                    || !price.is_finite()
                    || price < 0.0
                    || !usd.is_finite()
                    || usd < 0.0
                {
                    return Err(ToolError::new(
                        "internal",
                        "计费报价无效。",
                        "请检查报价和单价设置。",
                        false,
                    ));
                }
                Some(Quote {
                    service,
                    unit,
                    units,
                    usd,
                })
            }
            _ => None,
        };
        // 花钱的规矩（spend）：引擎按共用账本定；清单和 App 的确认方式只能在这之上更严。
        let why = quote.as_ref().and_then(|quote| {
            let engine = spec.name.split_once('_').map_or("", |(engine, _)| engine);
            self.ledger
                .book(engine, &quote.service)
                .approval(Some(quote.usd))
        });
        let confirm = why.is_some()
            || match (spec.confirm, &quote) {
                (_, Some(quote)) if quote.usd == 0.0 => false,
                (Confirm::Always, _) => true,
                (Confirm::AboveUsd { usd }, Some(quote)) => quote.usd > usd,
                _ => false,
            };
        ctx.cancel.check()?;
        Ok(Prepared {
            tool: spec.name.clone(),
            args,
            quote,
            confirm,
            why,
            approved: false,
            max_usd: None,
            bound,
        })
    }

    /// 第二步：执行准备好的调用。要确认的（`needs_confirm`）得先 `approve()`（用户同意了），否则报 `denied`、
    /// 什么都不做：不同意就一个请求都不发，由引擎保证。`call` 问过 `ctx.approve` 会自己 `approve`。
    ///
    /// 花钱的先预占（`spend`）：准备以后别的调用可能已经在花同一个服务的钱，没问过用户的这时才发现要问，
    /// 也报 `denied`、不执行，调用方重新 `prepare`（这回会要确认）、问过再来。
    pub fn run(&self, prepared: Prepared, ctx: &Ctx<'_>) -> Result<Output, ToolError> {
        let hold = self.hold(&prepared).map_err(|why| {
            ToolError::new(
                "denied",
                "这一次要先问用户。",
                format!("{why}请先问用户，同意了再调一次。"),
                false,
            )
        })?;
        self.run_held(prepared, ctx, hold)
    }

    /// 预占这一次的报价，占到调用结束。问过用户的（`confirm`）只占；没问过的连别人正占着的再判一次。
    fn hold(&self, prepared: &Prepared) -> Result<Option<Hold>, Why> {
        match &prepared.quote {
            Some(quote) if quote.usd > 0.0 && (!prepared.confirm || prepared.approved) => {
                let engine = prepared
                    .tool
                    .split_once('_')
                    .map_or("", |(engine, _)| engine);
                self.ledger
                    .book(engine, &quote.service)
                    .hold(quote.usd, prepared.confirm)
                    .map(Some)
            }
            _ => Ok(None),
        }
    }

    fn run_held(
        &self,
        prepared: Prepared,
        ctx: &Ctx<'_>,
        hold: Option<Hold>,
    ) -> Result<Output, ToolError> {
        if prepared.confirm && !prepared.approved {
            return Err(ToolError::common("denied"));
        }
        ctx.cancel.check()?;
        let spec = self.spec(&prepared.tool)?;
        let handler = &self.handlers[&prepared.tool];
        let _guard = ConfirmGuard::set(spec.confirm, prepared.max_usd);
        let mut hold = hold.unwrap_or_else(Hold::off);
        let mut output = if let Some((run, _)) = handler.held {
            run(
                &self.state,
                &prepared.args,
                ctx,
                prepared.quote.as_ref(),
                prepared.bound.0.as_ref(),
                &mut hold,
            )
        } else {
            (handler.run)(&self.state, &prepared.args, ctx, prepared.quote.as_ref())
        }
        .map_err(|error| match self.declared_errors {
            true => error.declared_by(spec),
            false => error,
        })
        .map_err(|error| error.with_defaults(spec))?;
        if let Err(detail) = schema::validate(&spec.result_schema, &mut output.data, "结果", false)
        {
            let mut error = ToolError::new("internal", "工具结果不符合清单。", detail, false);
            error.usage = output.usage.map(Box::new);
            error.extra_usage = output.extra_usage;
            return Err(error);
        }
        Ok(output)
    }

    /// 跑清单里的每个例子，各引擎在测试里调。`ctx` 的确认应一律同意；没过的逐条列出。
    /// 顺带核对清单的 `files`：例子读到的文件都要是它标出来的参数。
    pub fn check_examples(&self, ctx: &Ctx<'_>) -> Result<(), String> {
        let failures: Vec<_> = self
            .manifest
            .iter()
            .flat_map(|spec| {
                spec.examples.iter().enumerate().filter_map(|(i, example)| {
                    let files = file_params::Declared::new(spec, &example.args, ctx.files);
                    let result = self.call(
                        &spec.name,
                        &example.args,
                        &Ctx {
                            files: &files,
                            ..*ctx
                        },
                    );
                    files
                        .undeclared()
                        .or_else(|| unmet(&example.expect, result))
                        .map(|problem| format!("{} 示例 {}：{problem}", spec.name, i + 1))
                })
            })
            .collect();
        if failures.is_empty() {
            Ok(())
        } else {
            Err(failures.join("\n"))
        }
    }

    fn spec(&self, name: &str) -> Result<&ToolSpec, ToolError> {
        self.manifest
            .iter()
            .find(|spec| spec.name == name)
            .ok_or_else(|| ToolError::unknown_tool(name))
    }
}

/// 不管状态类型的一套工具：`engine` 命令把几个引擎的工具包放在一起，按工具名找到它所在的那一套。
pub trait Kit {
    fn manifest(&self) -> &[ToolSpec];
    fn prepare(&self, name: &str, args: &Value, ctx: &Ctx<'_>) -> Result<Prepared, ToolError>;
    fn run(&self, prepared: Prepared, ctx: &Ctx<'_>) -> Result<Output, ToolError>;
}

impl<S> Kit for Toolkit<S> {
    fn manifest(&self) -> &[ToolSpec] {
        Toolkit::manifest(self)
    }

    fn prepare(&self, name: &str, args: &Value, ctx: &Ctx<'_>) -> Result<Prepared, ToolError> {
        Toolkit::prepare(self, name, args, ctx)
    }

    fn run(&self, prepared: Prepared, ctx: &Ctx<'_>) -> Result<Output, ToolError> {
        Toolkit::run(self, prepared, ctx)
    }
}

/// 准备好的一次调用：参数已校验并补了默认值，报价已算好。执行时用的就是这份。
#[derive(Clone, Debug, PartialEq)]
pub struct Prepared {
    tool: String,
    args: Value,
    quote: Option<Quote>,
    confirm: bool,
    why: Option<Why>,
    approved: bool,
    max_usd: Option<f64>,
    bound: Binding,
}

/// 同一份才算相等：里面是引擎自己的类型，比不了内容。
#[derive(Clone, Debug)]
struct Binding(Option<Bound>);

impl PartialEq for Binding {
    fn eq(&self, other: &Self) -> bool {
        match (&self.0, &other.0) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        }
    }
}

impl Prepared {
    pub fn tool(&self) -> &str {
        &self.tool
    }

    /// 补过默认值的参数。
    pub fn args(&self) -> &Value {
        &self.args
    }

    /// 计费工具的报价；其他工具为 `None`。
    pub fn quote(&self) -> Option<&Quote> {
        self.quote.as_ref()
    }

    /// 这一次要不要先问用户：花钱的规矩要问，或工具的确认方式（App 的覆盖）要问。
    pub fn needs_confirm(&self) -> bool {
        self.confirm
    }

    /// 花钱的规矩为什么要问（超过单次、算不出、超过 24 小时合计）；规矩不用问时为 `None`。
    /// 问用户时把它和报价一起给用户看。
    pub fn why(&self) -> Option<&Why> {
        self.why.as_ref()
    }

    /// 用户同意了：App 弹过自己的卡片、用户点了「是」以后调，再交给 `Toolkit::run`。
    pub fn approve(mut self) -> Self {
        self.approved = true;
        self
    }

    /// 用户同意的上限：执行中换用另一个付费服务也不能超（`fallback_hold`）。报价本身超没超由调用方先比。
    pub fn cap(mut self, max_usd: Option<f64>) -> Self {
        self.max_usd = max_usd;
        self
    }
}

/// 例子没过的原因。
fn unmet(expect: &Expect, result: Result<Output, ToolError>) -> Option<String> {
    match (&expect.error, result) {
        (Some(kind), Err(error)) if error.kind == *kind => None,
        (Some(kind), Err(error)) => Some(format!(
            "预期错误 {kind}，实际 {}：{}",
            error.kind, error.message
        )),
        (Some(kind), Ok(_)) => Some(format!("预期错误 {kind}，实际成功")),
        (None, Err(error)) => Some(format!(
            "实际出错 {}：{}（{}）",
            error.kind, error.message, error.hint
        )),
        (None, Ok(output)) => {
            if let Some(text) = expect.contains.as_deref()
                && !output.text.contains(text)
            {
                return Some(format!("text 里没有「{text}」"));
            }
            expect.data.iter().flatten().find_map(|(key, expected)| {
                let actual = output.data.get(key);
                (!actual.is_some_and(|actual| schema::equal(actual, expected)))
                    .then(|| format!("data.{key} 预期 {expected}，实际 {actual:?}"))
            })
        }
    }
}

fn common(kind: &str) -> Option<(&'static str, &'static str, bool)> {
    COMMON_ERRORS
        .iter()
        .find(|(common, ..)| *common == kind)
        .map(|&(_, message, hint, retry)| (message, hint, retry))
}

type Run<S> = fn(&S, &Value, &Ctx<'_>, Option<&Quote>) -> Result<Output, ToolError>;
/// 报价时绑在这一次调用上的东西（如录音指纹、计划），执行时原样交回：先后报几次价也不会拿错。
pub type Bound = Arc<dyn Any + Send + Sync>;
pub type RunHeld<S> = fn(
    &S,
    &Value,
    &Ctx<'_>,
    Option<&Quote>,
    Option<&Bound>,
    &mut Hold,
) -> Result<Output, ToolError>;
/// 金额由引擎算好：长任务可能按几种单价收费，不只是数量乘单价。
pub type RouteHeld<S> = fn(&S, &Value, &Ctx<'_>) -> Result<(Quote, Option<Bound>), ToolError>;
type CountUnits<S> = fn(&S, &Value, &dyn Files, &Cancel) -> Result<f64, ToolError>;
pub type Route<S> = fn(&S, &Value, &Ctx<'_>) -> Result<Units, ToolError>;

pub struct Units {
    pub service: String,
    pub unit: String,
    pub units: f64,
}

pub struct Handler<S> {
    pub run: Run<S>,
    /// 需要借用预占把手的执行函数和它的报价（[`Handler::held`] 注册）。
    pub held: Option<(RunHeld<S>, RouteHeld<S>)>,
    /// 只做本地核算。返回本次预计使用量。
    pub quote: Option<CountUnits<S>>,
    /// 按参数和密钥名选档，本地核算用量。
    pub route: Option<Route<S>>,
}

impl<S> Handler<S> {
    /// 免费或只花本机时间的工具。
    pub fn new(run: Run<S>) -> Self {
        Self {
            run,
            held: None,
            quote: None,
            route: None,
        }
    }

    /// 计费工具：`quote` 在本地数出这次要用多少单位，Toolkit 照单价算钱。
    pub fn metered(run: Run<S>, quote: CountUnits<S>) -> Self {
        Self {
            run,
            held: None,
            quote: Some(quote),
            route: None,
        }
    }

    pub fn routed(run: Run<S>, route: Route<S>) -> Self {
        Self {
            run,
            held: None,
            quote: None,
            route: Some(route),
        }
    }

    /// 长任务计费工具：按参数选档报价，执行时借出本次预占的 [`Hold`] 把手。
    pub fn held(run: RunHeld<S>, route: RouteHeld<S>) -> Self {
        Self {
            run: |_, _, _, _| unreachable!("Handler::held 经 held 执行"),
            held: Some((run, route)),
            quote: None,
            route: None,
        }
    }
}

pub struct Ctx<'a> {
    pub cancel: &'a Cancel,
    pub keys: &'a dyn Keys,
    pub files: &'a dyn Files,
    pub approve: &'a dyn Approve,
    pub prices: &'a Prices,
    pub progress: &'a dyn Fn(Progress),
}

/// 比上限时的容差。
pub(crate) const MAX_USD_EPS: f64 = 1e-9;

thread_local! {
    static EFFECTIVE_CONFIRM: Cell<Confirm> = const { Cell::new(Confirm::Never) };
    /// 用户同意的上限（`Prepared::cap`）。
    static MAX_USD: Cell<Option<f64>> = const { Cell::new(None) };
}

struct ConfirmGuard(Confirm, Option<f64>);

impl ConfirmGuard {
    fn set(confirm: Confirm, max_usd: Option<f64>) -> Self {
        Self(EFFECTIVE_CONFIRM.replace(confirm), MAX_USD.replace(max_usd))
    }
}

impl Drop for ConfirmGuard {
    fn drop(&mut self) {
        EFFECTIVE_CONFIRM.set(self.0);
        MAX_USD.set(self.1);
    }
}

/// 当前正在执行的工具生效的确认方式（含调用方覆盖）；不在 [`Toolkit::run`] 内时为 [`Confirm::Never`]。
pub fn effective_confirm() -> Confirm {
    EFFECTIVE_CONFIRM.get()
}

/// 换用另一付费服务前的确认检查：先查这一次同意的上限（`Prepared::cap`，`spent` 是这次调用已经花的，知道实际
/// 用量就给实际的）和共用账本的 $3 / $20 门槛，再叠当前工具生效的确认方式（含调用方覆盖）。
/// 不用问就预占这一笔，交回的 [`Hold`] 留到那家记完账；要问时交回一句中文原因，不占。
pub fn fallback_hold(book: &Book, spent: f64, usd: f64) -> Result<Hold, String> {
    if let Some(max) = MAX_USD.get()
        && usd > 0.0
        && spent + usd > max + MAX_USD_EPS
    {
        return Err(format!(
            "加上这一笔预计共 ${:.4}，超过同意的 ${max:.4}。",
            spent + usd
        ));
    }
    let hold = book.hold(usd, false).map_err(|why| why.to_string())?;
    match EFFECTIVE_CONFIRM.get() {
        Confirm::Always if usd > 0.0 => Err("调用方要求每次花钱前都先问用户。".into()),
        Confirm::AboveUsd { usd: limit } if usd > 0.0 && usd > limit => Err(format!(
            "这一次预计 ${usd:.4}，超过调用方设定的 ${limit} 确认门槛。"
        )),
        _ => Ok(hold),
    }
}

/// 同 [`fallback_hold`]，只问要不要确认，不留预占：不需要问时返回 `None`。真要发请求的用 `fallback_hold`。
pub fn fallback_approval(book: &Book, spent: f64, usd: f64) -> Option<String> {
    fallback_hold(book, spent, usd).err()
}

pub trait Keys {
    fn get(&self, name: &str) -> Option<Zeroizing<String>>;

    /// 报价只查密钥名。能直接查名的调用方可覆盖此方法，省去读取密钥值。
    fn contains(&self, name: &str) -> bool {
        self.get(name).is_some_and(|k| !k.trim().is_empty())
    }
}

pub trait Files {
    fn read(&self, path: &str) -> Result<Vec<u8>, ToolError>;

    fn local_path(&self, _path: &str) -> Option<PathBuf> {
        None
    }
}

/// 经 `files` 读 `path`，最多 `max` 字节：给得出本机路径的先看大小，超了不读进内存；给不出的读完再查。
/// 超了的说法归引擎，`too_large` 收到实际的字节数。
pub fn read_limited(
    files: &dyn Files,
    path: &str,
    max: u64,
    too_large: impl FnOnce(u64) -> ToolError,
) -> Result<Vec<u8>, ToolError> {
    let on_disk = files.local_path(path).and_then(|p| fs::metadata(p).ok());
    if let Some(meta) = on_disk.filter(|meta| meta.len() > max) {
        return Err(too_large(meta.len()));
    }
    let bytes = files.read(path)?;
    if bytes.len() as u64 > max {
        return Err(too_large(bytes.len() as u64));
    }
    Ok(bytes)
}

pub trait Approve {
    /// 普通免费、本机工具设置了每次确认时，quote 为 None。
    fn ask(&self, tool: &ToolSpec, quote: Option<&Quote>) -> bool;
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Progress {
    pub completed: u64,
    pub total: Option<u64>,
    pub message: String,
}

/// App 改过的单价，按服务和单位查；没改的用清单里的。
#[derive(Clone, Debug, Default)]
pub struct Prices(BTreeMap<String, BTreeMap<String, f64>>);

impl Prices {
    pub const fn new() -> Self {
        Self(BTreeMap::new())
    }

    pub fn set(&mut self, service: impl Into<String>, unit: impl Into<String>, usd_per_unit: f64) {
        self.0
            .entry(service.into())
            .or_default()
            .insert(unit.into(), usd_per_unit);
    }

    pub fn get(&self, service: &str, unit: &str) -> Option<f64> {
        self.0.get(service)?.get(unit).copied()
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct Quote {
    pub service: String,
    pub unit: String,
    pub units: f64,
    pub usd: f64,
}

impl Quote {
    /// 照报价记用量。按实际计量的服务改 `units`、`usd`，并把 `estimated` 设为 false。
    pub fn usage(&self, estimated: bool) -> Usage {
        Usage {
            service: self.service.clone(),
            unit: self.unit.clone(),
            units: self.units,
            usd: self.usd,
            estimated,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
pub struct Usage {
    pub service: String,
    pub unit: String,
    pub units: f64,
    pub usd: f64,
    pub estimated: bool,
}

#[derive(Debug, Default)]
pub struct Output {
    pub text: String,
    pub data: Value,
    pub attachments: Vec<Attachment>,
    pub usage: Option<Usage>,
    pub extra_usage: Vec<Usage>,
    pub next: Option<Value>,
}

#[derive(Debug)]
pub struct Attachment {
    pub filename: String,
    pub mime_type: String,
    pub content: AttachmentContent,
}

#[derive(Debug)]
pub enum AttachmentContent {
    Bytes(Vec<u8>),
    TempFile(NamedTempFile),
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
pub struct ToolError {
    pub kind: String,
    pub message: String,
    pub hint: String,
    pub retry: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub usage: Option<Box<Usage>>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub extra_usage: Vec<Usage>,
}

impl ToolError {
    pub fn new(
        kind: impl Into<String>,
        message: impl Into<String>,
        hint: impl Into<String>,
        retry: bool,
    ) -> Self {
        Self {
            kind: kind.into(),
            message: message.into(),
            hint: hint.into(),
            retry,
            ..Default::default()
        }
    }

    /// 只给种类。经 Toolkit 交出时，照这个工具清单的 `errors`（或通用种类）补上说明、建议和能否重试。
    pub fn of(kind: impl Into<String>) -> Self {
        Self::new(kind, "", "", false)
    }

    /// 附上这次已经产生的用量（请求发出后失败也要记）。
    pub fn with_usage(mut self, usage: Option<Usage>) -> Self {
        self.usage = usage.map(Box::new);
        self
    }

    /// 建议和能否重试换成 `spec` 给这个种类写的，说明保留；清单没列的种类原样。
    pub fn declared_by(mut self, spec: &ToolSpec) -> Self {
        if let Some(declared) = spec.errors.iter().find(|d| d.kind == self.kind) {
            self.hint.clone_from(&declared.hint);
            self.retry = declared.retry;
        }
        self
    }

    /// 照工具清单或通用种类补齐说明和建议。只给种类时同时补上能否重试。
    pub fn with_defaults(mut self, spec: &ToolSpec) -> Self {
        if !self.message.is_empty() && !self.hint.is_empty() {
            return self;
        }
        let (message, hint, retry) = spec
            .errors
            .iter()
            .find(|declared| declared.kind == self.kind)
            .map(|declared| {
                (
                    declared.message.as_str(),
                    declared.hint.as_str(),
                    declared.retry,
                )
            })
            .or_else(|| common(&self.kind))
            .unwrap_or_else(|| common("internal").unwrap());
        if self.message.is_empty() {
            self.message = message.into();
            self.retry = retry;
        }
        if self.hint.is_empty() {
            self.hint = hint.into();
        }
        self
    }

    pub(crate) fn unknown_tool(name: &str) -> Self {
        let hint = crate::tool::RENAMED
            .iter()
            .find(|(old, _)| *old == name)
            .map_or_else(
                || "用 engine list 看有哪些工具。".into(),
                |(_, new)| format!("已改名 {new}，参数不变"),
            );
        Self::new("bad_args", "没有这个工具。", hint, false)
    }

    pub(crate) fn common(kind: &str) -> Self {
        let (message, hint, retry) = common(kind).expect("通用错误种类");
        Self::new(kind, message, hint, retry)
    }
}

impl From<Cancelled> for ToolError {
    fn from(_: Cancelled) -> Self {
        Self::common("cancelled")
    }
}

impl fmt::Display for ToolError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.message)
    }
}

impl std::error::Error for ToolError {}

/// 本机宿主：**只给测试和示范用**（`engine` 命令用自己的宿主，照 context 管文件和密钥）。文件按本机路径只读；密钥从环境变量
/// `ENGINE_KEY_<名字大写>` 取；`yes` 为真时一律同意确认。花钱的规矩照 `Toolkit` 的账本
/// （默认所有 App 共用的那份，测试可以用 `ENGINE_LEDGER_DIR` 换底）。
#[derive(Clone, Copy, Debug, Default)]
pub struct LocalHost {
    pub yes: bool,
}

impl LocalHost {
    /// 用清单单价、不报进度的调用上下文。
    pub fn ctx<'a>(&'a self, cancel: &'a Cancel) -> Ctx<'a> {
        static PRICES: Prices = Prices::new();
        Ctx {
            cancel,
            keys: self,
            files: self,
            approve: self,
            prices: &PRICES,
            progress: &|_| {},
        }
    }
}

impl Approve for LocalHost {
    fn ask(&self, _: &ToolSpec, _: Option<&Quote>) -> bool {
        self.yes
    }
}

impl Files for LocalHost {
    fn read(&self, path: &str) -> Result<Vec<u8>, ToolError> {
        fs::read(path).map_err(|_| ToolError::of("file"))
    }

    fn local_path(&self, path: &str) -> Option<PathBuf> {
        Some(PathBuf::from(path))
    }
}

impl Keys for LocalHost {
    fn get(&self, name: &str) -> Option<Zeroizing<String>> {
        env::var(format!("ENGINE_KEY_{}", name.to_ascii_uppercase()))
            .ok()
            .map(Zeroizing::new)
    }

    fn contains(&self, name: &str) -> bool {
        env::var(format!("ENGINE_KEY_{}", name.to_ascii_uppercase()))
            .is_ok_and(|value| !value.trim().is_empty())
    }
}
