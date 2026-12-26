//! 规范、计划的 JSON Schema（`tools/schemas/format-spec.json`、`format-plan.json`）和代码（`Spec`、`Plan`）对得上：
//! - 仓库里所有规范、计划（样本、Pith 测试里抄来的、带 null 的模型写法）照 Schema 核对都过，代码也读得进；
//! - 每个字段都写上的「满的」规范、计划：代码读得进、写回来照 Schema 核对都过，并且 Schema 里每一层的字段
//!   和它一一对应（Schema 不多写、不漏写）；
//! - 不认得的字段、取值不对的，Schema 和代码都不收。
//!
//! 核对只认这两份 Schema 用到的关键字（$ref、type、properties、required、additionalProperties、
//! unevaluatedProperties、oneOf、enum、items、minimum、maximum、exclusiveMinimum、pattern）。

use engine_word::plan::Plan;
use engine_word::spec::Spec;
use regex::Regex;
use serde_json::{Value, json};

fn schema(name: &str) -> Value {
    let text = match name {
        "spec" => include_str!("../tools/schemas/format-spec.json"),
        _ => include_str!("../tools/schemas/format-plan.json"),
    };
    serde_json::from_str(text).unwrap()
}

fn resolve<'a>(root: &'a Value, r: &str) -> &'a Value {
    &root["$defs"][r.trim_start_matches("#/$defs/")]
}

/// 这一层认的字段：自己的 properties，加上 $ref 过去的那一层的
fn known(root: &Value, s: &Value) -> Vec<String> {
    let mut out: Vec<String> = s["properties"]
        .as_object()
        .map(|p| p.keys().cloned().collect())
        .unwrap_or_default();
    if let Some(r) = s["$ref"].as_str() {
        out.extend(known(root, resolve(root, r)));
    }
    out
}

fn errors(root: &Value, s: &Value, v: &Value, path: &str, out: &mut Vec<String>) {
    if let Some(r) = s["$ref"].as_str() {
        // 引过去的那一层照样核对，但「多出来的字段」留给这一层的 unevaluatedProperties 判断
        let mut base = resolve(root, r).clone();
        if s.get("unevaluatedProperties").is_some() {
            base.as_object_mut().unwrap().remove("additionalProperties");
        }
        errors(root, &base, v, path, out);
    }
    if let Some(opts) = s["oneOf"].as_array() {
        let ok = opts
            .iter()
            .filter(|o| {
                let mut e = Vec::new();
                errors(root, o, v, path, &mut e);
                e.is_empty()
            })
            .count();
        if ok != 1 {
            out.push(format!("{path}：oneOf 对上 {ok} 个"));
        }
    }
    if let Some(e) = s["enum"].as_array()
        && !e.contains(v)
    {
        out.push(format!("{path}：{v} 不在 {e:?}"));
    }
    let types: Vec<&str> = match &s["type"] {
        Value::String(t) => vec![t.as_str()],
        Value::Array(a) => a.iter().filter_map(Value::as_str).collect(),
        _ => vec![],
    };
    if !types.is_empty() {
        let fits = |t: &str| match t {
            "object" => v.is_object(),
            "array" => v.is_array(),
            "string" => v.is_string(),
            "boolean" => v.is_boolean(),
            "integer" => v.is_u64() || v.is_i64(),
            "number" => v.is_number(),
            "null" => v.is_null(),
            _ => false,
        };
        if !types.iter().any(|t| fits(t)) {
            out.push(format!("{path}：{v} 不是 {types:?}"));
            return;
        }
    }
    if let Some(n) = v.as_f64() {
        if s["minimum"].as_f64().is_some_and(|m| n < m) {
            out.push(format!("{path}：{n} 小于 minimum"));
        }
        if s["maximum"].as_f64().is_some_and(|m| n > m) {
            out.push(format!("{path}：{n} 大于 maximum"));
        }
        if s["exclusiveMinimum"].as_f64().is_some_and(|m| n <= m) {
            out.push(format!("{path}：{n} 不大于 exclusiveMinimum"));
        }
    }
    if let (Some(p), Some(t)) = (s["pattern"].as_str(), v.as_str())
        && !Regex::new(p).unwrap().is_match(t)
    {
        out.push(format!("{path}：{t} 对不上 {p}"));
    }
    if let Some(obj) = v.as_object() {
        for r in s["required"].as_array().into_iter().flatten() {
            if !obj.contains_key(r.as_str().unwrap()) {
                out.push(format!("{path}：缺 {r}"));
            }
        }
        let names = known(root, s);
        for (k, x) in obj {
            match s["properties"].get(k) {
                Some(ps) => errors(root, ps, x, &format!("{path}.{k}"), out),
                None => {
                    let closed = s["additionalProperties"] == json!(false)
                        || s["unevaluatedProperties"] == json!(false);
                    if let Some(ap) = s["additionalProperties"].as_object() {
                        errors(
                            root,
                            &Value::Object(ap.clone()),
                            x,
                            &format!("{path}.{k}"),
                            out,
                        );
                    } else if closed && !names.contains(k) {
                        out.push(format!("{path}：不收 {k}"));
                    }
                }
            }
        }
    }
    if let (Some(items), Some(arr)) = (s.get("items"), v.as_array()) {
        for (i, x) in arr.iter().enumerate() {
            errors(root, items, x, &format!("{path}[{i}]"), out);
        }
    }
}

fn check(which: &str, v: &Value) -> Vec<String> {
    let root = schema(which);
    let mut out = Vec::new();
    errors(&root, &root, v, which, &mut out);
    out
}

/// Schema 里每一层的字段都在「满的」那份里出现过（Schema 不多写）
fn covered(root: &Value, s: &Value, v: &Value, path: &str, out: &mut Vec<String>) {
    if let Some(r) = s["$ref"].as_str() {
        covered(root, resolve(root, r), v, path, out);
    }
    if let Some(opts) = s["oneOf"].as_array() {
        for o in opts {
            covered(root, o, v, path, out);
        }
    }
    if let Some(items) = s.get("items")
        && let Some(first) = v.as_array().and_then(|a| a.first())
    {
        covered(root, items, first, &format!("{path}[0]"), out);
    }
    if let (Some(props), Some(obj)) = (s["properties"].as_object(), v.as_object()) {
        for (k, ps) in props {
            match obj.get(k) {
                Some(x) if !x.is_null() => covered(root, ps, x, &format!("{path}.{k}"), out),
                _ => out.push(format!("{path}.{k}")),
            }
        }
    }
    if let (Some(ap), Some(obj)) = (s["additionalProperties"].as_object(), v.as_object())
        && let Some(x) = obj.values().next()
    {
        covered(
            root,
            &Value::Object(ap.clone()),
            x,
            &format!("{path}.*"),
            out,
        );
    }
}

fn full_text_style(extra: Value) -> Value {
    let mut v = json!({
        "font_latin": "Times New Roman", "font_east_asia": "宋体", "size_pt": 12, "bold": false, "italic": true,
        "color": "000000", "align": "both", "line_spacing": 1.5, "space_before_pt": 0, "space_after_pt": 6,
        "first_line_indent_chars": 2, "page_break_before": false
    });
    v.as_object_mut()
        .unwrap()
        .extend(extra.as_object().unwrap().clone());
    v
}

fn full_spec() -> Value {
    let ts = || full_text_style(json!({}));
    json!({
        "name": "满的规范",
        "page": { "paper": "A4", "margins_cm": { "top": 3, "bottom": 2.5, "left": 2.5, "right": 2.5 }, "header_cm": 1.6, "footer_cm": 1.5, "gutter_cm": 1, "mirror_margins": true },
        "body": full_text_style(json!({ "line_spacing": null, "line_spacing_exact_pt": 20 })),
        "headings": [ full_text_style(json!({ "level": 1 })) ],
        "caption": ts(), "table_text": ts(), "figure": ts(), "footnote": ts(), "bibliography": ts(),
        "header_footer": ts(), "toc": [ full_text_style(json!({ "level": 1 })) ], "table_note": ts(),
        "code": full_text_style(json!({ "style_names": ["代码"] })),
        "direct_formatting": { "strip_fonts": true, "strip_sizes": true, "strip_colors": false, "strip_paragraph_spacing": true, "keep_fonts": ["黑体"] },
        "update_fields_on_open": true,
        "structure": {
            "header": { "single": { "left": "某某大学", "center": "x", "right": "{章名}" }, "odd": { "left": "a", "center": "{章名}", "right": "b" }, "even": { "left": "a", "center": "某某大学", "right": "b" }, "rule": true },
            "page_numbers": { "align": "center", "front_format": "upper_roman", "body_format": "decimal" },
            "body_on_odd_page": true, "three_line_tables": true,
            "footnote_numbering": { "format": "circled", "restart": "each_page" },
            "tight_headings": [2], "duplex_from_pages": 30,
            "toc": { "depth": 3, "title": "目  录", "lang": "en" }, "equation_numbers": true,
            "four_line_tables": true, "footnote_separator": { "length_cm": 4, "length_ratio": null, "width_pt": 0.75, "continuation": false },
            "four_line_rule_pt": 0.5
        },
        "abstract_zh_chars_method": "word"
    })
}

fn full_plan() -> Value {
    json!({
        "name": "满的计划",
        "style_map": { "Normal (Web)": "normal" },
        "paragraph_rules": [ { "pattern": "^图\\s*\\d", "max_chars": 40, "style": "caption" } ],
        "protect_sections": [1],
        "layout": {
            "front_start": { "paragraph": 3, "text": "摘要" },
            "body_start": { "paragraph": 8, "text": "1 引言" },
            "back_start": { "paragraph": 30, "text": "致谢" },
            "duplex": true, "skip_tables": [2],
            "toc_at": { "paragraph": 8, "text": "1 引言" }, "skip_equations": [12],
            "total_labels": ["合计"]
        }
    })
}

#[test]
fn every_spec_and_plan_we_have_fits_the_schema() {
    let root = env!("CARGO_MANIFEST_DIR");
    let read = |p: &str| -> Value {
        serde_json::from_str(&std::fs::read_to_string(format!("{root}/{p}")).unwrap()).unwrap()
    };
    for p in [
        "samples/spec/thesis-sample.json",
        "tests/fixtures/baseline/v0.4/plan-test.spec.json",
        "tests/fixtures/baseline/v0.4/structure.spec.json",
        "tests/fixtures/baseline/v0.4/w5.spec.json",
    ] {
        let v = read(p);
        assert_eq!(check("spec", &v), Vec::<String>::new(), "{p}");
        Spec::from_json(&v.to_string()).unwrap_or_else(|e| panic!("{p}：{e}"));
    }
    for p in [
        "tests/fixtures/baseline/v0.4/plan-test.plan.json",
        "tests/fixtures/baseline/v0.4/structure-single.plan.json",
        "tests/fixtures/baseline/v0.4/structure-double.plan.json",
    ] {
        let v = read(p);
        assert_eq!(check("plan", &v), Vec::<String>::new(), "{p}");
        Plan::from_json(&v.to_string()).unwrap_or_else(|e| panic!("{p}：{e}"));
    }
    // Pith 存下的、模型提炼的规范：不写的项写成 null
    let with_nulls = json!({
        "name": "x", "page": { "paper": "A4", "margins_cm": { "top": 3, "bottom": null, "left": null, "right": null }, "header_cm": null, "footer_cm": null, "gutter_cm": null },
        "body": { "font_latin": null, "font_east_asia": "宋体", "size_pt": null, "bold": null, "color": null, "align": null, "line_spacing": null, "line_spacing_exact_pt": 20, "space_before_pt": null, "space_after_pt": null, "first_line_indent_chars": null, "page_break_before": null },
        "headings": [], "caption": null, "table_text": null, "figure": null, "footnote": null, "bibliography": null, "header_footer": null, "toc": null, "code": null,
        "structure": { "header": null, "page_numbers": { "align": null, "front_format": "upper_roman", "body_format": null }, "body_on_odd_page": null, "three_line_tables": true, "footnote_numbering": null, "tight_headings": [], "duplex_from_pages": null }
    });
    assert_eq!(check("spec", &with_nulls), Vec::<String>::new());
    Spec::from_json(&with_nulls.to_string()).unwrap();
    // 旧写法的目录（一个样子管 toc 1–3）照收
    let old_toc = json!({ "name": "x", "toc": full_text_style(json!({})) });
    assert_eq!(check("spec", &old_toc), Vec::<String>::new());
    Spec::from_json(&old_toc.to_string()).unwrap();
}

#[test]
fn schema_and_code_have_the_same_fields() {
    for (which, full) in [("spec", full_spec()), ("plan", full_plan())] {
        // 代码读得进、写回来照 Schema 核对也过
        let back: Value = if which == "spec" {
            serde_json::to_value(Spec::from_json(&full.to_string()).unwrap()).unwrap()
        } else {
            serde_json::to_value(Plan::from_json(&full.to_string()).unwrap()).unwrap()
        };
        assert_eq!(check(which, &full), Vec::<String>::new(), "{which}");
        assert_eq!(
            check(which, &back),
            Vec::<String>::new(),
            "{which}（代码写回的）"
        );
        // Schema 的每个字段都在满的那份里（代码认的字段 Schema 都写了：满的那份代码读得进，且 deny_unknown_fields）
        let root = schema(which);
        let mut missing = Vec::new();
        covered(&root, &root, &full, which, &mut missing);
        // 两种行距只能写一个：满的那份里正文写固定值、别的写倍数。某处没写的那一种，只要别处写到了就算有
        let written = |key: &str| {
            full.to_string().contains(&format!("\"{key}\":{{")) || {
                let text = full.to_string();
                text.match_indices(&format!("\"{key}\":"))
                    .any(|(i, m)| !text[i + m.len()..].starts_with("null"))
            }
        };
        // 脚注分隔线的两种线长也只能写一个：满的那份写 length_cm
        missing.retain(|m| {
            let key = m.rsplit_once('.').unwrap().1;
            !(matches!(key, "line_spacing" | "line_spacing_exact_pt") && written(key))
                && !(key == "length_ratio" && written("length_cm"))
        });
        assert_eq!(missing, Vec::<String>::new(), "Schema 里有、满的那份没写到");
    }
    // 代码写回的满的规范，有值的字段和交进去的一样（代码没有 Schema 不知道的字段；没写的项代码写回成 null）
    let back = serde_json::to_value(Spec::from_json(&full_spec().to_string()).unwrap()).unwrap();
    fn keys(v: &Value, path: &str, out: &mut Vec<String>) {
        if let Some(o) = v.as_object() {
            for (k, x) in o.iter().filter(|(_, x)| !x.is_null()) {
                out.push(format!("{path}.{k}"));
                keys(x, &format!("{path}.{k}"), out);
            }
        }
    }
    let (mut a, mut b) = (Vec::new(), Vec::new());
    keys(&full_spec(), "", &mut a);
    keys(&back, "", &mut b);
    a.sort();
    b.sort();
    assert_eq!(a, b);
}

#[test]
fn unknown_fields_and_bad_values_are_refused_by_both() {
    for (bad, why) in [
        (json!({ "name": "x", "colour": "red" }), "多写的字段"),
        (
            json!({ "name": "x", "body": { "font": "宋体" } }),
            "段落样子里多写的字段",
        ),
        (
            json!({ "name": "x", "body": { "align": "middle" } }),
            "对齐方式",
        ),
        (
            json!({ "name": "x", "page": { "paper": "Letter" } }),
            "纸张",
        ),
        (
            json!({ "name": "x", "headings": [ { "level": 10 } ] }),
            "标题级别",
        ),
        (
            json!({ "name": "x", "structure": { "page_numbers": { "body_format": "roman" } } }),
            "页码形式",
        ),
        (json!({ "page": {} }), "没写名字"),
        (
            json!({ "name": "x", "structure": { "toc": { "depth": 0 } } }),
            "目录级数",
        ),
        (
            json!({ "name": "x", "toc": [ { "level": 1, "font": "黑体" } ] }),
            "分级目录里多写的字段",
        ),
    ] {
        assert!(!check("spec", &bad).is_empty(), "Schema 应不收：{why}");
        assert!(
            Spec::from_json(&bad.to_string()).is_err(),
            "代码应不收：{why}"
        );
    }
    for (bad, why) in [
        (json!({ "protect_section": [1] }), "多写的字段"),
        (
            json!({ "layout": { "body_start": { "paragraph": 0, "text": "x" } } }),
            "段落从 1 编号",
        ),
        (
            json!({ "paragraph_rules": [ { "style": "caption" } ] }),
            "没写 pattern",
        ),
    ] {
        assert!(!check("plan", &bad).is_empty(), "Schema 应不收：{why}");
        assert!(
            Plan::from_json(&bad.to_string()).is_err(),
            "代码应不收：{why}"
        );
    }
}
