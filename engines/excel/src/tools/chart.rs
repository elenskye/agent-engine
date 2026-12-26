//! 图表工具的改动单。先验字段，再用原图所在的表和编号合并样式、数据两项。
use super::{
    ops::{Origins, bad},
    tool_error,
};
use crate::Open;
use crate::chart::{self, ChartRequest, EditMode};
use engine_core::call::ToolError;
use serde_json::{Value, json};

pub(super) struct ChartOps {
    edits: Vec<(&'static str, Value, EditMode)>,
    check_only: bool,
}

impl ChartOps {
    pub(super) fn parse(args: &Value) -> Result<Self, ToolError> {
        let mut edits = vec![];
        for (index, item) in args["edits"].as_array().into_iter().flatten().enumerate() {
            let action = item["action"].as_str().unwrap_or_default();
            let at = format!("edits[{index}] {action}");
            let (name, required, optional, chart_required, chart_allowed) = match action {
                "add" => (
                    "add",
                    "chart",
                    "sheet at size",
                    "type data",
                    "type data series_in title legend axes series labels subtotals binning",
                ),
                "replace" => (
                    "replace",
                    "id chart",
                    "sheet",
                    "type data",
                    "type data series_in title legend axes series labels subtotals binning",
                ),
                "set_data" => (
                    "set_data",
                    "id chart",
                    "sheet",
                    "data",
                    "data series_in series_match",
                ),
                "edit" => (
                    "edit",
                    "id chart",
                    "sheet",
                    "",
                    "type title legend axes series labels subtotals binning",
                ),
                "delete" => ("delete", "id", "sheet", "", ""),
                _ => return Err(bad(&at, "未知 action")),
            };
            if edits.iter().filter(|(a, _, _)| *a == name).count() >= 50 {
                return Err(bad(&at, "此动作最多 50 项"));
            }
            for key in required.split_whitespace() {
                if item.get(key).is_none() {
                    return Err(bad(&at, format!("缺少 {key}")));
                }
            }
            for key in item.as_object().unwrap().keys() {
                if key != "action"
                    && !required
                        .split_whitespace()
                        .chain(optional.split_whitespace())
                        .any(|k| k == key)
                {
                    return Err(bad(&at, format!("多余字段 {key}")));
                }
            }
            let mut value = item.clone();
            let map = value.as_object_mut().unwrap();
            map.remove("action");
            if map
                .get("sheet")
                .and_then(Value::as_str)
                .is_none_or(|s| s.trim().is_empty())
                && let Some(sheet) = args["sheet"].as_str()
            {
                map.insert("sheet".into(), json!(sheet));
            }
            let id = map.remove("id");
            let mut mode = EditMode::Position;
            if name != "delete" {
                let mut chart = map.remove("chart").unwrap();
                chart::part::check_open(&chart).map_err(|e| bad(&at, e))?;
                let fields = chart.as_object_mut().unwrap();
                for k in chart_required.split_whitespace() {
                    if !fields.contains_key(k) {
                        return Err(bad(&at, format!("chart 缺少 {k}")));
                    }
                }
                for k in fields.keys() {
                    if !chart_allowed.split_whitespace().any(|x| x == k) {
                        return Err(bad(&at, format!("chart 多余字段 {k}")));
                    }
                }
                if fields.is_empty() {
                    return Err(bad(&at, "chart 至少给一项"));
                }
                if name == "set_data" {
                    mode = if fields
                        .remove("series_match")
                        .as_ref()
                        .and_then(Value::as_str)
                        == Some("position")
                    {
                        EditMode::Position
                    } else {
                        EditMode::Name
                    };
                } else if name == "replace" {
                    mode = EditMode::Replace;
                }
                if let Some(axes) = fields.remove("axes") {
                    let mut old = serde_json::Map::new();
                    for axis in axes.as_array().unwrap() {
                        let mut a = axis.as_object().unwrap().clone();
                        let axis = a.remove("axis").unwrap().as_str().unwrap().to_owned();
                        if old.insert(axis.clone(), Value::Object(a)).is_some() {
                            return Err(bad(&at, format!("重复轴 {axis}")));
                        }
                    }
                    fields.insert("axes".into(), Value::Object(old));
                }
                let mut series = fields
                    .remove("series")
                    .and_then(|s| s.as_array().cloned())
                    .unwrap_or_default();
                if let Some(labels) = fields.remove("labels") {
                    for l in labels.as_array().unwrap() {
                        let mut label = l.as_object().unwrap().clone();
                        if let Some(sel) = label.remove("series") {
                            series.push(json!({"name":sel,"data_labels":label}));
                        } else if fields
                            .insert("data_labels".into(), Value::Object(label))
                            .is_some()
                        {
                            return Err(bad(&at, "重复整图标签"));
                        }
                    }
                }
                // 编号优先。名字仍交给规划按最终数据的系列选择。
                for s in &mut series {
                    let pick = s["name"].as_str().unwrap_or_default().trim();
                    if let Some(n) = pick
                        .strip_prefix('#')
                        .and_then(|n| n.parse::<u32>().ok())
                        .filter(|n| *n > 0)
                    {
                        s.as_object_mut().unwrap().remove("name");
                        s["index"] = json!(n);
                    }
                }
                if !series.is_empty() {
                    fields.insert("series".into(), json!(series));
                }
                map.append(fields);
            }
            if let Some(id) = id {
                map.insert("chart".into(), id);
            }
            edits.push((name, value, mode));
        }
        if edits.is_empty() {
            return Err(bad("edits", "至少给一项"));
        }
        Ok(Self {
            edits,
            check_only: args["check_only"].as_bool().unwrap_or(false),
        })
    }

    pub(super) fn resolve(
        self,
        bytes: &[u8],
        open: &Open<'_>,
    ) -> Result<(ChartRequest, Vec<EditMode>, Origins), ToolError> {
        // 仅需要合并改已有图的项时解析原图位置，其他格式仍由旧入口处理。
        let charts = if self
            .edits
            .iter()
            .any(|(a, _, _)| *a == "edit" || *a == "set_data")
            && matches!(
                crate::sniff(bytes, open.name).map_err(tool_error)?,
                crate::Format::Xlsx | crate::Format::Xlsm
            ) {
            chart::list(bytes, open, "").map_err(tool_error)?
        } else {
            vec![]
        };
        let mut names: Vec<&str> = charts.iter().map(|c| c.sheet.as_str()).collect();
        names.sort_unstable();
        names.dedup();
        let mut request = json!({"add":[],"edit":[],"delete":[],"check_only":self.check_only});
        let mut modes = Vec::new();
        let mut origins = Origins::default();
        let mut paired: Vec<(usize, &'static str, String, u64)> = vec![];
        for (index, (action, mut item, mode)) in self.edits.into_iter().enumerate() {
            let group = match action {
                "add" => "add",
                "delete" => "delete",
                _ => "edit",
            };
            let list = request[group].as_array_mut().unwrap();
            let sheet = item["sheet"].as_str().unwrap_or_default().trim();
            let resolved = if sheet.is_empty() {
                (names.len() == 1).then(|| names[0])
            } else {
                crate::book::pick_sheet(names.iter().copied(), sheet).map(|i| names[i])
            };
            let id = item["chart"].as_u64().unwrap_or_default();
            if let Some(sheet) = resolved.filter(|_| matches!(action, "edit" | "set_data")) {
                item["sheet"] = json!(sheet);
                if let Some(&(slot, other, _, _)) =
                    paired.iter().find(|(_, _, s, n)| s == sheet && *n == id)
                {
                    if other == action || other == "both" {
                        return Err(bad(
                            &format!("edits[{index}] {action}"),
                            "同图的同一动作重复",
                        ));
                    }
                    list[slot]
                        .as_object_mut()
                        .unwrap()
                        .append(item.as_object_mut().unwrap());
                    if action == "set_data" {
                        modes[slot] = mode;
                    }
                    origins.share(group, slot, action, index);
                    paired.iter_mut().find(|p| p.0 == slot).unwrap().1 = "both";
                    continue;
                }
                paired.push((list.len(), action, sheet.into(), id));
            }
            if list.len() >= 50 {
                return Err(bad(
                    &format!("edits[{index}] {action}"),
                    "每组最多 50 项（同图 edit/set_data 合计一次）",
                ));
            }
            if group == "edit" {
                modes.push(mode);
            }
            origins.push(group, action, index);
            list.push(item);
        }
        Ok((
            serde_json::from_value(request).map_err(|_| ToolError::of("bad_args"))?,
            modes,
            origins,
        ))
    }
}
