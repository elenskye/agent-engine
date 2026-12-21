use serde_json::{Number, Value};
use std::cmp::Ordering;
use std::collections::BTreeSet;

pub(crate) fn check(schema: &Value, path: &str) -> Result<(), String> {
    check_at(schema, path, false)
}

fn check_at(schema: &Value, path: &str, property: bool) -> Result<(), String> {
    let kind = schema["type"]
        .as_str()
        .ok_or_else(|| format!("{path} 缺少有效的 type"))?;
    let applicable = match kind {
        "object" => &["properties", "required", "additionalProperties"][..],
        "array" => &["items", "maxItems"],
        "integer" | "number" => &["minimum", "maximum"],
        "string" | "boolean" | "null" => &[],
        _ => return Err(format!("{path} 的 type 不受支持")),
    };
    for key in schema.as_object().unwrap().keys() {
        if !(["type", "description", "details", "default", "enum"].contains(&key.as_str())
            || applicable.contains(&key.as_str())
            || property && key == "host_only")
        {
            return Err(format!("{path} 不支持关键字 {key}"));
        }
    }
    if schema.get("host_only").is_some_and(|v| !v.is_boolean()) {
        return Err(format!("{path}.host_only 必须是布尔值"));
    }
    if schema.get("description").is_some_and(|v| !v.is_string()) {
        return Err(format!("{path}.description 必须是字符串"));
    }
    if schema
        .get("details")
        .is_some_and(|v| v.as_str().is_none_or(|s| s.trim().is_empty()))
    {
        return Err(format!("{path}.details 必须是不空的字符串"));
    }
    if let Some(properties) = schema.get("properties") {
        for (name, child) in properties
            .as_object()
            .ok_or_else(|| format!("{path}.properties 必须是对象"))?
        {
            check_at(child, &format!("{path}.{name}"), true)?;
        }
    }
    if schema
        .get("additionalProperties")
        .is_some_and(|v| !v.is_boolean())
    {
        return Err(format!("{path}.additionalProperties 必须是布尔值"));
    }
    if let Some(required) = schema.get("required") {
        let mut seen = BTreeSet::new();
        for name in required
            .as_array()
            .ok_or_else(|| format!("{path}.required 必须是数组"))?
        {
            let name = name
                .as_str()
                .ok_or_else(|| format!("{path}.required 必须列出参数名"))?;
            if schema["properties"].get(name).is_none() || !seen.insert(name) {
                return Err(format!("{path}.required 含未声明或重复的字段 {name}"));
            }
        }
    }
    if let Some(items) = schema.get("items") {
        check(items, &format!("{path}.items"))?;
    }
    if schema.get("maxItems").is_some_and(|max| !max.is_u64()) {
        return Err(format!("{path}.maxItems 必须是非负整数"));
    }
    for key in ["minimum", "maximum"] {
        if schema.get(key).is_some_and(|value| !value.is_number()) {
            return Err(format!("{path}.{key} 必须是数字"));
        }
    }
    if let (Some(min), Some(max)) = (schema["minimum"].as_number(), schema["maximum"].as_number())
        && compare(min, max).is_gt()
    {
        return Err(format!("{path} 的最小值超过最大值"));
    }
    if let Some(values) = schema.get("enum") {
        let values = values
            .as_array()
            .filter(|values| !values.is_empty())
            .ok_or_else(|| format!("{path}.enum 必须是非空数组"))?;
        for (i, value) in values.iter().enumerate() {
            if values[..i].iter().any(|other| equal(value, other)) {
                return Err(format!("{path}.enum 含重复的值"));
            }
            validate(schema, &mut value.clone(), &format!("{path}.enum"), false)?;
        }
    }
    if let Some(default) = schema.get("default") {
        validate(
            schema,
            &mut default.clone(),
            &format!("{path}.default"),
            false,
        )?;
    }
    Ok(())
}

/// 参数的说明是短的（§1.1）：每个 `description` 不超过 `max` 字。schema 已由 `check` 校验。
pub(crate) fn check_descriptions(schema: &Value, path: &str, max: usize) -> Result<(), String> {
    if let Some(text) = schema["description"].as_str()
        && text.chars().count() > max
    {
        return Err(format!(
            "{path}.description 超过 {max} 字，细节挪进 details"
        ));
    }
    if let Some(properties) = schema["properties"].as_object() {
        for (name, child) in properties {
            check_descriptions(child, &format!("{path}.{name}"), max)?;
        }
    }
    if let Some(items) = schema.get("items") {
        check_descriptions(items, &format!("{path}.items"), max)?;
    }
    Ok(())
}

/// 拼好一版说明：去掉每层的 `details`，长版时拼在 `description` 后面（没有 `description` 的就用它）。
pub(crate) fn render(schema: &mut Value, detail: crate::tool::Detail) {
    let Some(object) = schema.as_object_mut() else {
        return;
    };
    if let Some(Value::String(details)) = object.remove("details")
        && detail == crate::tool::Detail::Full
    {
        let text = match object.get("description").and_then(Value::as_str) {
            Some(short) => format!("{short} {details}"),
            None => details,
        };
        object.insert("description".into(), Value::String(text));
    }
    if let Some(Value::Object(properties)) = object.get_mut("properties") {
        for child in properties.values_mut() {
            render(child, detail);
        }
    }
    if let Some(items) = object.get_mut("items") {
        render(items, detail);
    }
}

/// 导出时隐藏调用方专用属性，连同 required 中对应的名字。
pub(crate) fn hide_host_only(schema: &mut Value) {
    let Some(object) = schema.as_object_mut() else {
        return;
    };
    object.remove("host_only");
    if let Some(Value::Object(properties)) = object.get_mut("properties") {
        let mut hidden = BTreeSet::new();
        properties.retain(|name, child| {
            if child["host_only"] == true {
                hidden.insert(name.clone());
                false
            } else {
                hide_host_only(child);
                true
            }
        });
        if let Some(Value::Array(required)) = object.get_mut("required") {
            required.retain(|name| name.as_str().is_none_or(|name| !hidden.contains(name)));
        }
    }
    if let Some(items) = object.get_mut("items") {
        hide_host_only(items);
    }
}

/// 只给模型的 Schema 去掉冗余；校验仍用原清单。
pub fn slim(params: &mut Value) {
    fn walk(schema: &mut Value, seen: &mut BTreeSet<(String, String)>) {
        let Some(object) = schema.as_object_mut() else {
            return;
        };
        if object.get("default").is_some_and(|value| {
            value.as_array().is_some_and(Vec::is_empty) || value.as_str() == Some("")
        }) {
            object.remove("default");
        }
        for key in ["maximum", "maxItems"] {
            if object
                .get(key)
                .and_then(Value::as_f64)
                .is_some_and(|value| value >= 16384.0)
            {
                object.remove(key);
            }
        }
        if let Some(Value::Object(properties)) = object.get_mut("properties") {
            for (name, child) in properties {
                if let Some(description) = child["description"].as_str()
                    && !seen.insert((name.clone(), description.to_owned()))
                {
                    child.as_object_mut().unwrap().remove("description");
                }
                walk(child, seen);
            }
        }
        if let Some(items) = object.get_mut("items") {
            walk(items, seen);
        }
    }
    hide_host_only(params);
    walk(params, &mut BTreeSet::new());
}

// schema 已由 check 校验，validate 只检查传入数据。
pub(crate) fn validate(
    schema: &Value,
    value: &mut Value,
    path: &str,
    fill_defaults: bool,
) -> Result<(), String> {
    let kind = schema["type"].as_str().expect("schema 已自检");
    let type_matches = match kind {
        "object" => value.is_object(),
        "array" => value.is_array(),
        "string" => value.is_string(),
        "boolean" => value.is_boolean(),
        "integer" => value
            .as_number()
            .is_some_and(|n| integer(n).is_some() || n.as_f64().is_some_and(|f| f.fract() == 0.0)),
        "number" => value.is_number(),
        "null" => value.is_null(),
        _ => unreachable!("schema 已自检"),
    };
    if !type_matches {
        return Err(format!("{path} 类型应为 {kind}"));
    }
    if fill_defaults && kind == "integer" {
        let number = value.as_number().unwrap();
        if let Some(decimal) = number.as_f64().filter(|_| integer(number).is_none()) {
            let whole = decimal as i128;
            *value = if let Ok(signed) = i64::try_from(whole) {
                signed.into()
            } else if let Ok(unsigned) = u64::try_from(whole) {
                unsigned.into()
            } else {
                return Err(format!("{path} 超过可表示的整数范围"));
            };
        }
    }
    if let Some(object) = value.as_object_mut() {
        if let Some(properties) = schema["properties"].as_object() {
            // 只有准备调用参数时启用，结果和清单的值仍按原规则校验。
            if fill_defaults
                && schema["additionalProperties"] != true
                && let Some(name) = object.keys().find(|name| !properties.contains_key(*name))
            {
                let (location, owner) = if path == "参数" {
                    ("", "这个工具")
                } else {
                    (path, "这个对象")
                };
                let location = if location.is_empty() {
                    String::new()
                } else {
                    format!("{location} ")
                };
                let names = properties.keys().map(String::as_str).collect::<Vec<_>>();
                let allowed = if names.is_empty() {
                    "无".into()
                } else {
                    names.join("、")
                };
                return Err(format!(
                    "{location}不认识的参数：{name}。{owner}的参数有：{allowed}"
                ));
            }
            for (name, child) in properties {
                if fill_defaults
                    && !object.contains_key(name)
                    && let Some(default) = child.get("default")
                {
                    object.insert(name.clone(), default.clone());
                }
                if let Some(value) = object.get_mut(name) {
                    validate(child, value, &format!("{path}.{name}"), fill_defaults)?;
                }
            }
        }
        if let Some(required) = schema["required"].as_array() {
            for name in required.iter().filter_map(Value::as_str) {
                if !object.contains_key(name) {
                    return Err(format!("{path} 缺少必填字段 {name}"));
                }
            }
        }
    }
    if let Some(array) = value.as_array_mut() {
        if schema["maxItems"]
            .as_u64()
            .is_some_and(|max| array.len() as u64 > max)
        {
            return Err(format!("{path} 的数组长度超过上限"));
        }
        if let Some(items) = schema.get("items") {
            for (i, value) in array.iter_mut().enumerate() {
                validate(items, value, &format!("{path}[{i}]"), fill_defaults)?;
            }
        }
    }
    if let Some(number) = value.as_number() {
        if schema["minimum"]
            .as_number()
            .is_some_and(|min| compare(number, min).is_lt())
        {
            return Err(format!("{path} 低于最小值"));
        }
        if schema["maximum"]
            .as_number()
            .is_some_and(|max| compare(number, max).is_gt())
        {
            return Err(format!("{path} 超过最大值"));
        }
    }
    if let Some(values) = schema["enum"].as_array()
        && !values.iter().any(|allowed| equal(allowed, value))
    {
        return Err(format!("{path} 不是允许的值，只能是 {}", allowed(values)));
    }
    Ok(())
}

/// 枚举允许的值，用顿号连起来；超过 12 个只列前 12 个，后面写「等 N 个」
fn allowed(values: &[Value]) -> String {
    const SHOWN: usize = 12;
    let mut out = values
        .iter()
        .take(SHOWN)
        .map(|v| match v {
            Value::String(s) => s.clone(),
            other => other.to_string(),
        })
        .collect::<Vec<_>>()
        .join("、");
    if values.len() > SHOWN {
        out.push_str(&format!(" 等 {} 个", values.len()));
    }
    out
}

fn integer(number: &Number) -> Option<i128> {
    number
        .as_i64()
        .map(i128::from)
        .or_else(|| number.as_u64().map(i128::from))
}

pub(crate) fn compare(left: &Number, right: &Number) -> Ordering {
    // 整数保持精确。混合比较先比整数部分，再比小数，避免大整数被舍入。
    let compare_float = |int: i128, float: f64| {
        int.cmp(&(float as i128))
            .then_with(|| 0.0_f64.partial_cmp(&float.fract()).unwrap())
    };
    match (integer(left), integer(right)) {
        (Some(l), Some(r)) => l.cmp(&r),
        (Some(l), None) => compare_float(l, right.as_f64().unwrap()),
        (None, Some(r)) => compare_float(r, left.as_f64().unwrap()).reverse(),
        (None, None) => left
            .as_f64()
            .unwrap()
            .partial_cmp(&right.as_f64().unwrap())
            .unwrap(),
    }
}

pub(crate) fn equal(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Number(left), Value::Number(right)) => compare(left, right).is_eq(),
        (Value::Array(left), Value::Array(right)) => {
            left.len() == right.len() && left.iter().zip(right).all(|(l, r)| equal(l, r))
        }
        (Value::Object(left), Value::Object(right)) => {
            left.len() == right.len()
                && left
                    .iter()
                    .all(|(key, value)| right.get(key).is_some_and(|r| equal(value, r)))
        }
        _ => left == right,
    }
}

#[cfg(test)]
mod tests {
    use super::validate;
    use serde_json::json;

    #[test]
    fn unknown_keys_are_checked_only_for_declared_argument_objects() {
        let schema = json!({
            "type": "object",
            "properties": {
                "ops": {"type": "array", "items": {"type": "object", "properties": {
                    "name": {"type": "string"}
                }}},
                "open": {"type": "object", "properties": {}, "additionalProperties": true},
                "map": {"type": "object"}
            }
        });
        let mut args =
            json!({"ops": [{"name": "a", "to": "b"}], "open": {"x": 1}, "map": {"y": 2}});
        assert_eq!(
            validate(&schema, &mut args, "参数", true).unwrap_err(),
            "参数.ops[0] 不认识的参数：to。这个对象的参数有：name"
        );
        assert!(validate(&schema, &mut args, "结果", false).is_ok());
        args["ops"][0].as_object_mut().unwrap().remove("to");
        assert!(validate(&schema, &mut args, "参数", true).is_ok());
        args["overwrite"] = json!(true);
        assert_eq!(
            validate(&schema, &mut args, "参数", true).unwrap_err(),
            "不认识的参数：overwrite。这个工具的参数有：map、open、ops"
        );
        assert!(super::check(&schema, "params").is_ok());
    }

    #[test]
    fn enum_error_lists_allowed_values() {
        let schema = json!({ "type": "string", "enum": ["add_caption", "add_cross_ref"] });
        let e = validate(&schema, &mut json!("caption"), "ops[0].op", false).unwrap_err();
        assert_eq!(
            e,
            "ops[0].op 不是允许的值，只能是 add_caption、add_cross_ref"
        );
        let many: Vec<_> = (1..=14).collect();
        let schema = json!({ "type": "integer", "enum": many });
        let e = validate(&schema, &mut json!(99), "n", false).unwrap_err();
        assert_eq!(
            e,
            "n 不是允许的值，只能是 1、2、3、4、5、6、7、8、9、10、11、12 等 14 个"
        );
        assert!(validate(&schema, &mut json!(3), "n", false).is_ok());
    }
}

#[cfg(test)]
mod slim_tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn host_only_is_hidden_recursively_but_still_validated() {
        let schema = json!({"type":"object","properties":{
            "internal":{"type":"integer","host_only":true},
            "items":{"type":"array","items":{"type":"object","properties":{
                "visible":{"type":"string","host_only":false},
                "payload":{"type":"string","host_only":true}
            },"required":["visible","payload"]}}
        },"required":["internal","items"]});
        check(&schema, "params").unwrap();
        let mut exported = schema.clone();
        slim(&mut exported);
        assert_eq!(
            exported,
            json!({"type":"object","properties":{
            "items":{"type":"array","items":{"type":"object","properties":{
                "visible":{"type":"string"}
            },"required":["visible"]}}
        },"required":["items"]})
        );
        let mut args = json!({"internal":1,"items":[{"visible":"yes","payload":"abc"}]});
        validate(&schema, &mut args, "参数", true).unwrap();
        args["items"][0].as_object_mut().unwrap().remove("payload");
        assert!(validate(&schema, &mut args, "参数", true).is_err());
        args["items"] = json!([{"visible":"yes","payload":"abc"}]);
        args.as_object_mut().unwrap().remove("internal");
        assert!(validate(&schema, &mut args, "参数", true).is_err());
        for invalid in [
            json!({"type":"string","host_only":true}),
            json!({"type":"array","items":{"type":"string","host_only":true}}),
            json!({"type":"object","properties":{"x":{"type":"string","host_only":"true"}}}),
        ] {
            assert!(check(&invalid, "params").is_err(), "{invalid}");
        }
    }

    #[test]
    fn slim_defaults_limits_and_repeated_descriptions() {
        let mut schema = json!({
            "type":"object",
            "properties":{
                "a":{"type":"array","default":[],"maxItems":16384,"items":{
                    "type":"object","properties":{
                        "same":{"type":"string","description":"重复","default":""},
                        "other":{"type":"string","description":"重复"}
                    }
                }},
                "b":{"type":"object","properties":{
                    "same":{"type":"string","description":"重复","default":"保留"},
                    "different":{"type":"integer","minimum":16384,"maximum":16385,"default":16384}
                }},
                "c":{"type":"object","properties":{
                    "same":{"type":"string","description":"另一句"}
                }},
                "d":{"type":"object","properties":{
                    "same":{"type":"string","description":"另一句"}
                }},
                "e":{"type":"array","maxItems":16383,"default":[1],"items":{"type":"integer","maximum":16383}},
                "f":{"type":"boolean","default":false},
                "g":{"type":"null","default":null}
            }
        });
        check(&schema, "params").unwrap();
        slim(&mut schema);
        let props = &schema["properties"];
        assert!(props["a"].get("default").is_none());
        assert!(props["a"].get("maxItems").is_none());
        let first = &props["a"]["items"]["properties"];
        assert!(first["same"].get("default").is_none());
        assert_eq!(first["same"]["description"], "重复");
        assert_eq!(first["other"]["description"], "重复");
        let second = &props["b"]["properties"];
        assert!(second["same"].get("description").is_none());
        assert_eq!(second["same"]["default"], "保留");
        assert!(second["different"].get("maximum").is_none());
        assert_eq!(second["different"]["minimum"], 16384);
        assert_eq!(second["different"]["default"], 16384);
        assert_eq!(props["c"]["properties"]["same"]["description"], "另一句");
        assert!(
            props["d"]["properties"]["same"]
                .get("description")
                .is_none()
        );
        assert_eq!(props["e"]["maxItems"], 16383);
        assert_eq!(props["e"]["items"]["maximum"], 16383);
        assert_eq!(props["e"]["default"], json!([1]));
        assert_eq!(props["f"]["default"], false);
        assert_eq!(props["g"].get("default"), Some(&Value::Null));
        check(&schema, "params").unwrap();
        let once = schema.clone();
        slim(&mut schema);
        assert_eq!(schema, once);
    }
}
