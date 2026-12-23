//! 工具清单、参数校验和自检。

use crate::{
    call::COMMON_ERRORS,
    find::{DEFAULT_CONTEXT, DEFAULT_MAX_HITS},
    schema,
};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value};
use std::{collections::BTreeSet, fmt};

pub(crate) mod file_params;

fn is_common_error(kind: &str) -> bool {
    COMMON_ERRORS.iter().any(|(common, ..)| *common == kind)
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ToolSpec {
    pub name: String,
    pub title: String,
    /// 目录里的一行，写什么时候用这件工具。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    /// 短说明：一两句，一定发给模型（`docs/design.md` §1.1）。
    pub description: String,
    /// 长说明的其余部分：只在要长版时拼在 `description` 后面。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub details: Option<String>,
    pub params: Value,
    pub result: String,
    pub result_schema: Value,
    pub errors: Vec<ErrorSpec>,
    pub cost: Cost,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub rates: Vec<Rate>,
    pub confirm: Confirm,
    pub effects: Effects,
    /// 交回的新文件是哪个参数那份文件改过的版本（参数名，如 `file`）；新建的、拼出来的不写（`docs/design.md` §1.2）。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revises: Option<String>,
    /// 哪些参数是要读的本机文件，写成路径（`file`、`files[]`、`ops[].path`、`doc.**.src`），主文件在最前
    /// （`docs/design.md` §1.3）。调用方用 [`ToolSpec::file_args`] 取。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    pub examples: Vec<Example>,
}

/// 交给模型的说明要哪一版（`docs/design.md` §1.1）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Detail {
    /// 短版：只有 `description`（工具和每个参数的），`details` 都去掉。
    #[default]
    Brief,
    /// 长版：`details` 拼在 `description` 后面。
    Full,
}

/// 目录行的 summary 最多几个字（按字符数）。
pub const MAX_SUMMARY: usize = 30;
/// 工具 `description` 最多几个字（按字符数）。
pub const MAX_DESCRIPTION: usize = 150;
/// 参数 `description` 最多几个字。
pub const MAX_PARAM_DESCRIPTION: usize = 60;

impl ToolSpec {
    /// 给模型的一版：拼好说明，隐藏调用方专用参数。
    pub fn render(&self, detail: Detail) -> ToolSpec {
        let mut spec = self.clone();
        if let (Detail::Full, Some(details)) = (detail, spec.details.take()) {
            spec.description = format!("{}\n\n{details}", spec.description);
        }
        spec.details = None;
        schema::hide_host_only(&mut spec.params);
        schema::render(&mut spec.params, detail);
        spec
    }

    /// 校验参数并给缺失字段补默认值。App 可以在调工具前预览结果。
    pub fn prepare_args(&self, args: &Value) -> Result<Value, SpecError> {
        schema::check(&self.params, "params").map_err(|detail| self.invalid(detail))?;
        if self.params["type"] != "object" {
            return Err(self.invalid("params 最外层必须是 object"));
        }
        self.prepare_checked_args(args)
            .map_err(|detail| self.invalid(detail))
    }

    /// 参数里每个写了文件的位置：清单里的那条路径，和那个字符串（调用方换成真路径、放进允许读的）。
    /// 照 `files` 的先后；没写、空白或不是字符串的跳过。参数不用先校验过。
    pub fn file_args<'v>(&self, args: &'v mut Value) -> Vec<(&str, &'v mut Value)> {
        file_params::find(&self.files, args)
    }

    pub(crate) fn prepare_checked_args(&self, args: &Value) -> Result<Value, String> {
        let mut args = args.clone();
        schema::validate(&self.params, &mut args, "参数", true)?;
        Ok(args)
    }

    pub(crate) fn invalid(&self, detail: impl Into<String>) -> SpecError {
        SpecError::InvalidSpec {
            tool: self.name.clone(),
            detail: detail.into(),
        }
    }
}

/// 按传入顺序列目录，每件一行；旧清单用 title。
pub fn index<'a>(specs: impl IntoIterator<Item = &'a ToolSpec>) -> String {
    specs
        .into_iter()
        .map(|spec| {
            format!(
                "{}：{}",
                spec.name,
                spec.summary.as_deref().unwrap_or(&spec.title)
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// 三家共用的 token 估算口径：非 ASCII 字符每个 1，ASCII 每 3 个 1（向上取整）；粗估，不做真实分词。
pub fn estimate(text: &str) -> usize {
    let ascii = text.bytes().filter(u8::is_ascii).count();
    text.chars().count() - ascii + ascii.div_ceil(3)
}

/// 估算已经拼好说明、压过参数的工具定义。
pub fn definition_estimate(spec: &ToolSpec) -> usize {
    estimate(
        &serde_json::json!({
            "name": spec.name,
            "description": spec.description,
            "parameters": spec.params,
        })
        .to_string(),
    )
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct ErrorSpec {
    pub kind: String,
    pub message: String,
    pub hint: String,
    pub retry: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Cost {
    Free,
    Local {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        typical_ms: Option<u64>,
    },
    Metered {
        service: String,
        unit: String,
        usd_per_unit: f64,
    },
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Rate {
    pub service: String,
    pub unit: String,
    pub usd_per_unit: f64,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Confirm {
    Never,
    Always,
    AboveUsd { usd: f64 },
}

impl Confirm {
    pub(crate) fn is_valid(self) -> bool {
        match self {
            Self::AboveUsd { usd } => usd.is_finite() && usd >= 0.0,
            _ => true,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Effects {
    pub network: bool,
    pub writes: Writes,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Writes {
    None,
    NewBytes,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Example {
    pub args: Value,
    pub expect: Expect,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct Expect {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contains: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub data: Option<Map<String, Value>>,
}

#[derive(Debug, PartialEq, Eq)]
pub enum SpecError {
    InvalidName(String),
    DuplicateName(String),
    DuplicateImplementation(String),
    MissingImplementation(String),
    MissingSpec(String),
    InvalidSpec { tool: String, detail: String },
}

impl fmt::Display for SpecError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidName(name) => write!(f, "工具名不合法：{name}"),
            Self::DuplicateName(name) => write!(f, "工具清单重名：{name}"),
            Self::DuplicateImplementation(name) => write!(f, "工具实现重名：{name}"),
            Self::MissingImplementation(name) => write!(f, "工具缺少实现：{name}"),
            Self::MissingSpec(name) => write!(f, "工具实现缺少清单：{name}"),
            Self::InvalidSpec { tool, detail } => write!(f, "{tool}：{detail}"),
        }
    }
}

impl std::error::Error for SpecError {}

/// 检查清单、示例输入及实现名是否一一对应。
pub fn check_all(specs: &[ToolSpec], implementations: &[&str]) -> Result<(), SpecError> {
    let mut names = BTreeSet::new();
    for spec in specs {
        if spec.name.len() > 64 || !spec.name.contains('_') || !valid_id(&spec.name) {
            return Err(SpecError::InvalidName(spec.name.clone()));
        }
        if !names.insert(spec.name.as_str()) {
            return Err(SpecError::DuplicateName(spec.name.clone()));
        }
        check_spec(spec).map_err(|detail| spec.invalid(detail))?;
    }
    let mut registered = BTreeSet::new();
    for name in implementations {
        if !registered.insert(*name) {
            return Err(SpecError::DuplicateImplementation((*name).into()));
        }
        if !names.contains(name) {
            return Err(SpecError::MissingSpec((*name).into()));
        }
    }
    if let Some(name) = names.difference(&registered).next() {
        return Err(SpecError::MissingImplementation((*name).into()));
    }
    Ok(())
}

fn check_spec(spec: &ToolSpec) -> Result<(), String> {
    for (key, value) in [
        ("title", &spec.title),
        ("description", &spec.description),
        ("result", &spec.result),
    ] {
        if value.trim().is_empty() {
            return Err(format!("{key} 不能为空"));
        }
    }
    if let Some(summary) = &spec.summary
        && (summary.trim().is_empty()
            || summary.contains(['\r', '\n'])
            || summary.chars().count() > MAX_SUMMARY)
    {
        return Err(format!("summary 必须是非空单行，不超过 {MAX_SUMMARY} 字"));
    }
    if spec.description.chars().count() > MAX_DESCRIPTION {
        return Err(format!(
            "description 超过 {MAX_DESCRIPTION} 字，细节挪进 details"
        ));
    }
    if spec.details.as_deref().is_some_and(|d| d.trim().is_empty()) {
        return Err("details 不能是空的（没有就不写）".into());
    }
    schema::check(&spec.params, "params")?;
    if spec.params["type"] != "object" {
        return Err("params 最外层必须是 object".into());
    }
    schema::check_descriptions(&spec.params, "params", MAX_PARAM_DESCRIPTION)?;
    schema::check(&spec.result_schema, "result_schema")?;
    if !spec.confirm.is_valid() {
        return Err("确认门槛必须是有限的非负金额".into());
    }
    if let Some(param) = &spec.revises {
        if spec.effects.writes != Writes::NewBytes {
            return Err("revises 只给交回新文件的工具写".into());
        }
        if spec.params["properties"][param.as_str()]["type"] != "string" {
            return Err(format!("revises 指的参数 {param} 要是 string"));
        }
    }
    file_params::check(spec)?;
    if let Cost::Metered {
        service,
        unit,
        usd_per_unit,
    } = &spec.cost
    {
        let mut pairs = BTreeSet::new();
        for (service, unit, price) in std::iter::once((service, unit, *usd_per_unit)).chain(
            spec.rates
                .iter()
                .map(|rate| (&rate.service, &rate.unit, rate.usd_per_unit)),
        ) {
            if service.trim().is_empty() || unit.trim().is_empty() {
                return Err("计费服务名和单位不能为空".into());
            }
            if !price.is_finite() || price < 0.0 {
                return Err("单价必须是有限的非负金额".into());
            }
            if !pairs.insert((service, unit)) {
                return Err("计费服务和单位的组合不能重复".into());
            }
        }
    } else if !spec.rates.is_empty() {
        return Err("rates 只给计费工具写".into());
    }

    if spec.name.ends_with("_find") {
        check_find(spec)?;
    }

    let mut errors = BTreeSet::new();
    for error in &spec.errors {
        if !valid_id(&error.kind)
            || is_common_error(&error.kind)
            || !errors.insert(error.kind.as_str())
        {
            return Err(format!(
                "错误种类不合法、重复或与通用种类冲突：{}",
                error.kind
            ));
        }
        if error.message.trim().is_empty() || error.hint.trim().is_empty() {
            return Err(format!("错误 {} 缺少说明或建议", error.kind));
        }
    }

    if spec.examples.is_empty() {
        return Err("至少需要一个示例".into());
    }
    for (i, example) in spec.examples.iter().enumerate() {
        let expect = &example.expect;
        let example_label = format!("示例 {}", i + 1);
        if let Some(kind) = &expect.error {
            if expect.contains.is_some() || expect.data.is_some() {
                return Err(format!("{example_label} 的错误和成功预期不能并用"));
            }
            if !errors.contains(kind.as_str()) && !is_common_error(kind) {
                return Err(format!("{example_label} 的错误种类未声明"));
            }
        } else if expect.contains.as_deref().is_none_or(str::is_empty)
            && expect.data.as_ref().is_none_or(Map::is_empty)
        {
            return Err(format!("{example_label} 缺少可核对的预期"));
        }
        if expect.error.as_deref() != Some("bad_args") {
            spec.prepare_checked_args(&example.args)
                .map_err(|detail| format!("{example_label}：{detail}"))?;
        }
    }
    Ok(())
}

/// 各引擎的 `<短名>_find` 同一种问法、同一种答法（`find::Query`、`find::Found`）。
fn check_find(spec: &ToolSpec) -> Result<(), String> {
    let params = &spec.params["properties"];
    let required = |schema: &Value, name: &str| {
        schema["required"]
            .as_array()
            .is_some_and(|names| names.iter().any(|n| n == name))
    };
    if params["query"]["type"] != "string" || !required(&spec.params, "query") {
        return Err("find 工具要有必填的 query（string）".into());
    }
    for (name, default) in [("max_hits", DEFAULT_MAX_HITS), ("context", DEFAULT_CONTEXT)] {
        if params[name]["type"] != "integer" || params[name]["default"] != default {
            return Err(format!("find 工具的 {name} 要是 integer，默认 {default}"));
        }
    }
    let result = &spec.result_schema;
    for (name, kind) in [
        ("hits", "array"),
        ("total", "integer"),
        ("truncated", "boolean"),
    ] {
        if result["properties"][name]["type"] != kind || !required(result, name) {
            return Err(format!("find 工具的结果要有必填的 {name}（{kind}）"));
        }
    }
    Ok(())
}

fn valid_id(name: &str) -> bool {
    name.as_bytes().first().is_some_and(u8::is_ascii_lowercase)
        && name.split('_').all(|part| {
            !part.is_empty()
                && part
                    .bytes()
                    .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit())
        })
}

/// 已改名的工具；旧名只用于提示和读取已有开关。
pub(crate) const RENAMED: &[(&str, &str)] = &[("word_check", "word_count")];
