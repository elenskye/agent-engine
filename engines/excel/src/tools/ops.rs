//! 平铺的工具改动单转换为原 Rust 请求，同时保留原下标。
use super::with_sheet;
use crate::edit::{EditResult, Status};
use engine_core::call::{Output, ToolError};
use serde_json::{Value, json};
use std::collections::{HashMap, VecDeque};

struct Action {
    name: &'static str,
    group: &'static str,
    required: &'static str,
    optional: &'static str,
    limit: usize,
    rename: &'static [(&'static str, &'static str)],
}

const EDIT: &[Action] = &[
    Action {
        name: "set_cell",
        group: "changes",
        required: "cell value",
        optional: "sheet",
        limit: usize::MAX,
        rename: &[],
    },
    Action {
        name: "replace",
        group: "replace",
        required: "find with",
        optional: "sheet range within match_case whole_cell",
        limit: 100,
        rename: &[],
    },
    Action {
        name: "fill",
        group: "fill",
        required: "range",
        optional: "sheet direction",
        limit: 1000,
        rename: &[],
    },
    Action {
        name: "sort",
        group: "sort",
        required: "range by",
        optional: "sheet header",
        limit: 100,
        rename: &[],
    },
    Action {
        name: "set_note",
        group: "notes",
        required: "cell text",
        optional: "sheet author",
        limit: 1000,
        rename: &[],
    },
    Action {
        name: "set_link",
        group: "links",
        required: "cell",
        optional: "sheet url to text tip",
        limit: 1000,
        rename: &[],
    },
    Action {
        name: "add_rows",
        group: "add_rows",
        required: "after_row data",
        optional: "sheet",
        limit: usize::MAX,
        rename: &[("after_row", "after"), ("data", "rows")],
    },
    Action {
        name: "delete_rows",
        group: "delete_rows",
        required: "row_numbers",
        optional: "sheet",
        limit: usize::MAX,
        rename: &[("row_numbers", "rows")],
    },
    Action {
        name: "add_cols",
        group: "add_cols",
        required: "after_col data",
        optional: "sheet from_row",
        limit: usize::MAX,
        rename: &[("after_col", "after"), ("data", "cols")],
    },
    Action {
        name: "delete_cols",
        group: "delete_cols",
        required: "columns",
        optional: "sheet",
        limit: usize::MAX,
        rename: &[("columns", "cols")],
    },
];
const FORMAT: &[Action] = &[
    Action {
        name: "format_cells",
        group: "cells",
        required: "range",
        optional: "sheet number_format bold italic underline font_size font_color fill align valign wrap border",
        limit: 1000,
        rename: &[],
    },
    Action {
        name: "set_column_width",
        group: "columns",
        required: "range width",
        optional: "sheet",
        limit: 1000,
        rename: &[("range", "cols")],
    },
    Action {
        name: "set_row_height",
        group: "rows",
        required: "range height",
        optional: "sheet",
        limit: 1000,
        rename: &[("range", "rows")],
    },
    Action {
        name: "freeze",
        group: "freeze",
        required: "range",
        optional: "sheet",
        limit: 1000,
        rename: &[("range", "cell")],
    },
    Action {
        name: "merge",
        group: "merge",
        required: "range",
        optional: "sheet",
        limit: 1000,
        rename: &[],
    },
    Action {
        name: "unmerge",
        group: "unmerge",
        required: "range",
        optional: "sheet",
        limit: 1000,
        rename: &[],
    },
    Action {
        name: "filter",
        group: "filter",
        required: "range",
        optional: "sheet where",
        limit: 255,
        rename: &[],
    },
];
const TABLE: &[Action] = &[
    Action {
        name: "add_table",
        group: "add_tables",
        required: "range",
        optional: "sheet name header style totals_row totals",
        limit: 50,
        rename: &[],
    },
    Action {
        name: "edit_table",
        group: "edit_tables",
        required: "id",
        optional: "range name style totals_row totals",
        limit: 50,
        rename: &[("id", "table"), ("name", "to")],
    },
    Action {
        name: "delete_table",
        group: "delete_tables",
        required: "id",
        optional: "",
        limit: 50,
        rename: &[],
    },
    Action {
        name: "edit_pivot",
        group: "edit_pivots",
        required: "id",
        optional: "sheet name pivot",
        limit: 50,
        rename: &[("name", "to")],
    },
    Action {
        name: "delete_pivot",
        group: "delete_pivots",
        required: "id",
        optional: "sheet",
        limit: 50,
        rename: &[("id", "pivot")],
    },
];
const IMAGE: &[Action] = &[
    Action {
        name: "add",
        group: "add",
        required: "path at",
        optional: "sheet width height size name alt",
        limit: 20,
        rename: &[],
    },
    Action {
        name: "replace",
        group: "replace",
        required: "image path",
        optional: "sheet fit",
        limit: 20,
        rename: &[],
    },
    Action {
        name: "delete",
        group: "delete",
        required: "image",
        optional: "sheet",
        limit: 50,
        rename: &[],
    },
];

pub(super) fn bad(at: &str, reason: impl std::fmt::Display) -> ToolError {
    ToolError::new(
        "bad_args",
        format!("{at}：{reason}"),
        "照 ops/edits 或独立数组的参数说明改后重试。",
        true,
    )
}

#[derive(Default)]
pub(super) struct Origins(HashMap<String, Vec<Vec<(&'static str, usize)>>>);

impl Origins {
    pub(super) fn push(&mut self, group: &str, action: &'static str, index: usize) {
        self.0
            .entry(group.into())
            .or_default()
            .push(vec![(action, index)]);
    }

    pub(super) fn share(&mut self, group: &str, slot: usize, action: &'static str, index: usize) {
        self.0.get_mut(group).unwrap()[slot].push((action, index));
    }

    /// 按原请求重排条目和逐条文字；独立数组排在统一列表之后。
    pub(super) fn order(&self, mut result: EditResult) -> EditResult {
        let key = |op: &str, index: usize| {
            let rank = match op {
                "conditional" => 1,
                "validation" => 2,
                "add_pivots" => 3,
                _ => 0,
            };
            let original = self
                .0
                .get(op)
                .and_then(|v| v.get(index))
                .map_or(index, |v| v[0].1);
            (rank, original)
        };
        for (lines, preview) in [
            (&mut result.preview, true),
            (&mut result.rejected, false),
            (&mut result.warnings, false),
        ] {
            let mut ranks: HashMap<&str, VecDeque<(usize, usize)>> = HashMap::new();
            for item in &result.items {
                let rank = key(&item.op, item.index);
                if preview {
                    if item.status != Status::Rejected {
                        ranks.entry(&item.text).or_default().push_back(rank);
                    }
                } else {
                    for note in &item.notes {
                        ranks.entry(note).or_default().push_back(rank);
                    }
                }
            }
            // 总结行跟着前一条预览；整批的拒绝和提醒排在逐条文字后面。
            let mut previous = (usize::MAX, 0);
            let mut keyed: Vec<_> = std::mem::take(lines)
                .into_iter()
                .map(|line| {
                    let rank = ranks.get_mut(line.as_str()).and_then(VecDeque::pop_front);
                    previous = rank.unwrap_or(if preview { previous } else { (usize::MAX, 0) });
                    (previous, line)
                })
                .collect();
            keyed.sort_by_key(|(rank, _)| *rank);
            *lines = keyed.into_iter().map(|(_, line)| line).collect();
        }
        result.items.sort_by_key(|item| key(&item.op, item.index));
        result
    }

    pub(super) fn remap(&self, mut output: Output) -> Output {
        if let Some(items) = output.data["items"].as_array_mut() {
            for item in items {
                let op = item["op"].as_str().unwrap_or_default();
                let index = item["index"].as_u64().unwrap_or_default() as usize;
                if let Some(origins) = self.0.get(op).and_then(|v| v.get(index)) {
                    let (action, original) = origins[0];
                    item["op"] = json!(action);
                    item["index"] = json!(original);
                    if origins.len() > 1 {
                        item["shared"] = json!(&origins[1..]);
                    }
                }
            }
        }
        output
    }
}

/// `edit_pivot` 的 `pivot`：按清单里 `add_pivots` 的同名参数查，不补默认值（没写的就是不动）。
fn pivot_changes(asked: &Value) -> Result<serde_json::Map<String, Value>, String> {
    const KEYS: &[&str] = &[
        "source",
        "rows",
        "columns",
        "values",
        "filters",
        "grand_totals",
        "sort",
    ];
    fn no_defaults(v: &mut Value) {
        match v {
            Value::Object(o) => {
                o.remove("default");
                o.values_mut().for_each(no_defaults);
            }
            Value::Array(a) => a.iter_mut().for_each(no_defaults),
            _ => {}
        }
    }
    let mut spec = super::manifest()
        .into_iter()
        .find(|s| s.name == "excel_table")
        .expect("清单里有 excel_table");
    let all = &spec.params["properties"]["add_pivots"]["items"]["properties"];
    let mut keep = serde_json::Map::new();
    for k in KEYS {
        keep.insert((*k).into(), all[*k].clone());
    }
    let mut params = json!({ "type": "object", "properties": { "pivot": {
        "type": "object", "properties": keep
    } } });
    no_defaults(&mut params);
    spec.params = params;
    let checked = spec
        .prepare_args(&json!({ "pivot": asked }))
        .map_err(|e| match e {
            engine_core::tool::SpecError::InvalidSpec { detail, .. } => {
                detail.replace("参数.pivot", "pivot")
            }
            e => e.to_string(),
        })?;
    match &checked["pivot"] {
        Value::Object(o) if !o.is_empty() => Ok(o.clone()),
        _ => Err(format!("pivot 至少写一样：{}", KEYS.join("、"))),
    }
}

pub(super) fn convert(tool: &str, args: &Value) -> Result<(Value, Origins), ToolError> {
    let actions = match tool {
        "edit" => EDIT,
        "format" => FORMAT,
        "table" => TABLE,
        "image" => IMAGE,
        _ => unreachable!(),
    };
    let mut request = args.clone();
    let ops = request.as_object_mut().unwrap().remove("ops");
    let mut origins = Origins::default();
    for (index, item) in ops
        .as_ref()
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .enumerate()
    {
        let action = item["action"].as_str().unwrap_or_default();
        let at = format!("ops[{index}] {action}");
        let spec = actions
            .iter()
            .find(|s| s.name == action)
            .ok_or_else(|| bad(&at, "未知 action"))?;
        for key in spec.required.split_whitespace() {
            if item.get(key).is_none() {
                return Err(bad(&at, format!("缺少 {key}")));
            }
        }
        for key in item.as_object().unwrap().keys() {
            if key != "action"
                && !spec
                    .required
                    .split_whitespace()
                    .chain(spec.optional.split_whitespace())
                    .any(|k| k == key)
            {
                return Err(bad(&at, format!("多余字段 {key}")));
            }
        }
        if action == "set_link" && (item.get("url").is_some() == item.get("to").is_some()) {
            return Err(bad(&at, "url 和 to 必须二选一"));
        }
        if tool == "image"
            && action == "add"
            && item.get("size").is_some()
            && (item.get("width").is_some() || item.get("height").is_some())
        {
            return Err(bad(&at, "size 与 width、height 二选一"));
        }
        if action == "add_rows"
            && item["data"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r.as_array().unwrap().len() > crate::addr::MAX_COL as usize)
        {
            return Err(bad(&at, "data 每行最多 16384 格"));
        }
        if action == "add_cols"
            && item["data"].as_array().unwrap().len() > crate::addr::MAX_COL as usize
        {
            return Err(bad(&at, "data 最多 16384 列"));
        }
        let list = request
            .as_object_mut()
            .unwrap()
            .entry(spec.group)
            .or_insert_with(|| json!([]))
            .as_array_mut()
            .unwrap();
        if list.len() == spec.limit {
            return Err(bad(&at, format!("此动作最多 {} 项", spec.limit)));
        }
        let mut value = item.clone();
        let map = value.as_object_mut().unwrap();
        map.remove("action");
        for &(from, to) in spec.rename {
            if let Some(v) = map.remove(from) {
                map.insert(to.into(), v);
            }
        }
        if action == "delete_table" {
            value = map.remove("id").unwrap();
        } else if action == "edit_pivot" {
            let id = map.remove("id").unwrap();
            let asked = map.remove("pivot");
            if asked.is_none() && !map.contains_key("to") {
                return Err(bad(&at, "name、pivot 至少一项"));
            }
            if let Some(asked) = asked {
                map.extend(pivot_changes(&asked).map_err(|why| bad(&at, why))?);
            }
            map.insert("pivot".into(), id);
        }
        list.push(value);
        origins.push(spec.group, spec.name, index);
    }
    for (group, action) in [
        ("conditional", "conditional"),
        ("validation", "validation"),
        ("add_pivots", "add_pivot"),
    ] {
        for (index, item) in args[group].as_array().into_iter().flatten().enumerate() {
            let at = format!("{group}[{index}] {action}");
            if group == "add_pivots" {
                if item.get("sheet").is_some() != item.get("cell").is_some() {
                    return Err(bad(&at, "sheet 和 cell 必须同写或同省略"));
                }
                if item.get("sheet").is_some() && item.get("new_sheet").is_some() {
                    return Err(bad(&at, "已有表的 sheet、cell 与 new_sheet 不能同写"));
                }
                if ["rows", "columns", "values"]
                    .iter()
                    .all(|k| item[*k].as_array().is_none_or(Vec::is_empty))
                {
                    return Err(bad(&at, "rows、columns、values 至少一项"));
                }
            }
            if group == "conditional" || group == "validation" {
                let cond = group == "conditional";
                let delete = item["delete"] == true;
                let rule = item.get("rule").is_some();
                let kind = item["type"].as_str();
                let required = if cond {
                    if delete {
                        "rule"
                    } else if !rule {
                        "range type"
                    } else {
                        ""
                    }
                } else if delete {
                    "range"
                } else {
                    "range type"
                };
                let (specific, needed) = match (cond, kind) {
                    (true, Some("cell")) => ("operator value value2", "operator value"),
                    (true, Some("text")) => ("text", "text"),
                    (true, Some("formula")) => ("formula", "formula"),
                    (true, Some("top" | "bottom")) => ("count percent", ""),
                    (true, Some("color_scale")) => ("colors", "colors"),
                    (true, Some("data_bar")) => ("color", "color"),
                    (true, Some(_)) => ("", ""),
                    (true, None) => (
                        "operator value value2 text formula count percent colors color",
                        "",
                    ),
                    (false, Some("list")) => ("list source", ""),
                    (false, Some("custom")) => ("formula", "formula"),
                    (false, Some(_)) => ("operator value value2", "value"),
                    (false, None) => ("", ""),
                };
                let base = if cond {
                    "sheet range rule type delete stop"
                } else {
                    "sheet range type delete allow_blank strict prompt error"
                };
                let style = if cond && !matches!(kind, Some("color_scale" | "data_bar")) {
                    "fill font_color bold"
                } else {
                    ""
                };
                let allowed = if delete {
                    if cond {
                        "sheet rule delete".to_string()
                    } else {
                        "sheet range delete".to_string()
                    }
                } else {
                    format!("{base} {style} {specific}")
                };
                for field in item.as_object().unwrap().keys() {
                    if !allowed.split_whitespace().any(|f| f == field) {
                        return Err(bad(&at, format!("多余字段 {field}")));
                    }
                }
                for field in required.split_whitespace().chain(needed.split_whitespace()) {
                    if item.get(field).is_none() {
                        return Err(bad(&at, format!("缺少 {field}")));
                    }
                }
                if !delete {
                    if !cond
                        && kind == Some("list")
                        && (item.get("list").is_some() == item.get("source").is_some())
                    {
                        return Err(bad(&at, "list 和 source 必须二选一"));
                    }
                    if kind.is_some() && specific.contains("value2") {
                        let op = item["operator"].as_str().unwrap_or("between");
                        if matches!(op, "between" | "not_between") != item.get("value2").is_some() {
                            return Err(bad(
                                &at,
                                if matches!(op, "between" | "not_between") {
                                    "缺少 value2"
                                } else {
                                    "多余字段 value2"
                                },
                            ));
                        }
                    }
                    if cond
                        && !rule
                        && !style.is_empty()
                        && style.split_whitespace().all(|k| item.get(k).is_none())
                    {
                        return Err(bad(&at, "fill、font_color、bold 至少一项"));
                    }
                }
            }
            origins.push(group, action, index);
        }
    }
    let lists = actions
        .iter()
        .filter(|a| {
            a.required
                .split_whitespace()
                .chain(a.optional.split_whitespace())
                .any(|f| f == "sheet")
        })
        .map(|a| a.group)
        .chain(["conditional", "validation"])
        .collect::<Vec<_>>();
    Ok((with_sheet(&request, &lists), origins))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 每类动作自己的上限（和整批的不一样时）要写在清单里，不然模型只能撞上了才知道。
    #[test]
    fn action_limits_are_in_the_manifest() {
        for (tool, actions) in [
            ("excel_edit", EDIT),
            ("excel_format", FORMAT),
            ("excel_table", TABLE),
            ("excel_image", IMAGE),
        ] {
            let manifest = crate::tools::manifest();
            let spec = manifest.iter().find(|s| s.name == tool).unwrap();
            let details = spec.params["properties"]["ops"]["details"]
                .as_str()
                .unwrap();
            for action in actions.iter().filter(|a| a.limit != usize::MAX) {
                let limit = format!(" {} 项", action.limit);
                assert!(details.contains(&limit), "{tool} {} {limit}", action.name);
            }
        }
    }
}
