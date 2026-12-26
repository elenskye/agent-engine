//! 写工具 `ops` 每项的字段自查：在读成 Rust 请求之前，按原样的 JSON 查每一项
//! 写的字段这种 op 用不用得上。
//!
//! - 这种 op 用得上的放过；清单里有默认值、值正好是默认值的（工具包把默认值填进了每一项）去掉，不算多写。
//! - 用不上的报 `bad_args`，一句话说清对的写法：先看点名的提示（[`Spec::hints`]，如「replace 不收 caption：…」），
//!   再看改了名的（[`Spec::renamed`]），是别的 op 的字段就说它归谁、这种 op 写哪些，都不是就说不认识。
//! - op 名本身写错（含改了名的旧名）由清单的枚举挡在前面（engine-core 报 `bad_args`，建议里指到 `ops[k].op`）。
//!
//! 交回去掉了默认值的 `ops`，再交 serde（各 op 结构加了 `deny_unknown_fields`，兜底）。

use serde_json::{Map, Value};

/// 一个写工具的 ops 字段表
pub(crate) struct Spec {
    pub tool: &'static str,
    /// 每种 op 收哪些字段（不含 `op`）
    pub ops: &'static [(&'static str, &'static [&'static str])],
    /// 改了名的字段：（旧名, 新名）；只在这种 op 不收旧名时提示
    pub renamed: &'static [(&'static str, &'static str)],
    /// 点名的提示：（op，空串是每种；字段；整句话）
    pub hints: &'static [(&'static str, &'static str, &'static str)],
}

/// 查 `ops`（原样的 JSON 数组），交回去掉默认值以后的；不对交一句原因（`bad_args`）
pub(crate) fn clean(ops: &Value, spec: &Spec) -> std::result::Result<Value, String> {
    let Some(list) = ops.as_array() else {
        return Ok(ops.clone());
    };
    let defaults = defaults_of(spec.tool);
    let mut out = Vec::with_capacity(list.len());
    for (k, item) in list.iter().enumerate() {
        let Some(map) = item.as_object() else {
            out.push(item.clone());
            continue;
        };
        let at = format!("第 {} 处", k + 1);
        let Some(op) = map.get("op").and_then(Value::as_str) else {
            out.push(item.clone());
            continue;
        };
        let Some((_, allowed)) = spec.ops.iter().find(|(name, _)| *name == op) else {
            let names: Vec<&str> = spec.ops.iter().map(|(n, _)| *n).collect();
            return Err(format!("{at}：op「{op}」不认识，只有 {}", names.join("、")));
        };
        let mut kept = Map::new();
        for (key, value) in map {
            if key == "op" || allowed.contains(&key.as_str()) {
                kept.insert(key.clone(), value.clone());
                continue;
            }
            if defaults.get(key).is_some_and(|d| d == value) {
                continue;
            }
            return Err(why(spec, &at, op, key, allowed));
        }
        out.push(Value::Object(kept));
    }
    Ok(Value::Array(out))
}

/// 这一项多写了 `key`：说清对的写法
fn why(spec: &Spec, at: &str, op: &str, key: &str, allowed: &[&str]) -> String {
    let fields = if allowed.is_empty() {
        "不收别的字段".to_string()
    } else {
        format!("写 {}", allowed.join("、"))
    };
    if let Some((_, _, says)) = spec
        .hints
        .iter()
        .find(|(o, f, _)| *f == key && (o.is_empty() || *o == op))
    {
        return format!("{at}（{op}）{says}");
    }
    if let Some((_, new)) = spec.renamed.iter().find(|(old, _)| *old == key) {
        return format!("{at}（{op}）的 {key} 改名叫 {new} 了；{op} {fields}");
    }
    let owners: Vec<&str> = spec
        .ops
        .iter()
        .filter(|(_, f)| f.contains(&key))
        .map(|(n, _)| *n)
        .collect();
    if owners.is_empty() {
        format!("{at}（{op}）不认识字段 {key}；{op} {fields}")
    } else {
        format!(
            "{at}（{op}）不收 {key}（{} 才用）；{op} {fields}",
            owners.join("、")
        )
    }
}

/// 清单里 `ops` 每项各字段的默认值
fn defaults_of(tool: &str) -> Map<String, Value> {
    let mut out = Map::new();
    let specs = crate::tools::manifest();
    let Some(t) = specs.iter().find(|t| t.name == tool) else {
        return out;
    };
    if let Some(props) = t.params["properties"]["ops"]["items"]["properties"].as_object() {
        for (k, v) in props {
            if let Some(d) = v.get("default") {
                out.insert(k.clone(), d.clone());
            }
        }
    }
    out
}

// ---------- 各工具的字段表 ----------

pub(crate) const COMMENT: Spec = Spec {
    tool: "word_comment",
    ops: &[
        (
            "add",
            &[
                "in",
                "note",
                "id",
                "para",
                "starts_with",
                "quote",
                "occurrence",
                "text",
            ],
        ),
        ("reply", &["comment", "was", "text"]),
        ("resolve", &["comment", "was", "done"]),
        ("delete", &["comment", "was"]),
    ],
    renamed: &[],
    hints: &[
        (
            "",
            "author",
            "不收 author：批注的作者写在顶层（ops 外面），这一次的批注都用它",
        ),
        (
            "add",
            "comment",
            "不收 comment：add 是加新批注，回复已有的「批注 N」用 reply",
        ),
    ],
};

pub(crate) const MATH: Spec = Spec {
    tool: "word_math_edit",
    ops: &[
        (
            "insert",
            &[
                "latex",
                "para",
                "starts_with",
                "display",
                "number",
                "number_mode",
                "after",
                "before",
                "occurrence",
            ],
        ),
        ("replace", &["math", "was", "latex"]),
        ("delete", &["math", "was"]),
        ("number", &["math", "was", "number", "number_mode"]),
    ],
    renamed: &[("index", "math")],
    hints: &[(
        "replace",
        "number",
        "不收 number：replace 只换公式本身、编号留着；改编号另写一处 number",
    )],
};

pub(crate) const IMAGE: Spec = Spec {
    tool: "word_image",
    ops: &[
        (
            "replace",
            &["image", "was", "src", "fit", "width_cm", "alt"],
        ),
        (
            "insert",
            &[
                "in",
                "note",
                "id",
                "section",
                "kind",
                "para",
                "starts_with",
                "src",
                "width_cm",
                "alt",
                "caption",
                "caption_style",
                "float",
            ],
        ),
        ("delete", &["image", "was", "with_caption"]),
    ],
    renamed: &[("index", "image")],
    hints: &[
        (
            "replace",
            "caption",
            "不收 caption：图题只在 insert 时写，已有的图补题注用 word_ref（add_caption 写 image）",
        ),
        (
            "replace",
            "caption_style",
            "不收 caption_style：图题只在 insert 时写，已有的图补题注用 word_ref（add_caption 写 image）",
        ),
        (
            "insert",
            "fit",
            "不收 fit：新插的图宽写 width_cm，不写照原大、宽过版心缩到版心宽",
        ),
    ],
};

pub(crate) const NOTE: Spec = Spec {
    tool: "word_note",
    ops: &[
        (
            "add",
            &[
                "in",
                "para",
                "starts_with",
                "after",
                "before",
                "occurrence",
                "text",
            ],
        ),
        ("edit", &["in", "note", "was", "text"]),
        ("delete", &["in", "note", "was"]),
    ],
    renamed: &[],
    hints: &[(
        "",
        "kind",
        "不收 kind：脚注还是尾注写 in（footnote、endnote），和 word_edit 一样",
    )],
};

pub(crate) const TABLE: Spec = Spec {
    tool: "word_table",
    ops: &[
        ("insert_rows", &["table", "was", "after_row", "rows"]),
        ("delete_rows", &["table", "was", "which"]),
        (
            "insert_columns",
            &["table", "was", "after_col", "texts", "width_cm"],
        ),
        ("delete_columns", &["table", "was", "which"]),
        ("set_cells", &["table", "was", "cells"]),
        (
            "create",
            &[
                "in",
                "note",
                "id",
                "section",
                "kind",
                "para",
                "starts_with",
                "head",
                "rows",
                "look",
                "caption",
                "caption_style",
                "widths_cm",
            ],
        ),
        ("delete", &["table", "was"]),
    ],
    renamed: &[],
    hints: &[
        (
            "insert_rows",
            "after",
            "的 after 改名叫 after_row 了（第几行后面，0 = 最前）",
        ),
        (
            "insert_columns",
            "after",
            "的 after 改名叫 after_col 了（第几列后面，0 = 最左）",
        ),
        (
            "create",
            "style",
            "不收 style：表格的样子写 look（three_line、grid、plain 或文档里的表格样式名），表题的段落样式写 caption_style",
        ),
        (
            "create",
            "table",
            "不收 table：新表格放在哪写 para、starts_with",
        ),
        (
            "",
            "caption",
            "不收 caption：表题只在 create 时写，已有的表补表题用 word_ref（add_caption 写 table）",
        ),
    ],
};

pub(crate) const REF: Spec = Spec {
    tool: "word_ref",
    ops: &[
        (
            "add_caption",
            &[
                "table",
                "image",
                "title",
                "label",
                "position",
                "caption_style",
            ],
        ),
        (
            "delete_caption",
            &["in", "note", "id", "section", "kind", "para", "starts_with"],
        ),
        (
            "add_bookmark",
            &[
                "in",
                "note",
                "id",
                "section",
                "kind",
                "para",
                "starts_with",
                "bookmark",
                "quote",
                "occurrence",
            ],
        ),
        ("delete_bookmark", &["bookmark"]),
        (
            "add_cross_ref",
            &[
                "in",
                "note",
                "id",
                "section",
                "kind",
                "para",
                "starts_with",
                "after",
                "before",
                "occurrence",
                "to",
                "show",
                "hyperlink",
            ],
        ),
        (
            "add_link",
            &[
                "in",
                "note",
                "id",
                "section",
                "kind",
                "para",
                "starts_with",
                "quote",
                "occurrence",
                "url",
                "bookmark",
                "tooltip",
            ],
        ),
        ("edit_link", &["link", "url", "bookmark", "text", "tooltip"]),
        ("delete_link", &["link", "keep_text"]),
    ],
    renamed: &[("style", "caption_style")],
    hints: &[
        (
            "add_bookmark",
            "text",
            "不收 text：段里原样的几个字改叫 quote 了（不写包整段）",
        ),
        (
            "add_link",
            "text",
            "不收 text：要变成链接的、段里原样的几个字改叫 quote 了",
        ),
        ("add_bookmark", "name", "不收 name：书签名改叫 bookmark 了"),
        (
            "delete_bookmark",
            "name",
            "不收 name：书签名改叫 bookmark 了",
        ),
        (
            "delete_caption",
            "was",
            "不收 was：题注段开头的几个字改叫 starts_with 了",
        ),
        (
            "add_cross_ref",
            "quote",
            "不收 quote：插在段里哪几个字后面写 after，前面写 before",
        ),
    ],
};

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn defaults_are_dropped_and_extras_named() {
        let ops = json!([{"op": "replace", "image": 1, "src": "a.png", "fit": "box", "with_caption": true}]);
        let got = clean(&ops, &IMAGE).unwrap();
        assert_eq!(
            got,
            json!([{"op": "replace", "image": 1, "src": "a.png", "fit": "box"}])
        );
        let bad = json!([{"op": "replace", "image": 1, "src": "a.png", "caption": "x"}]);
        let why = clean(&bad, &IMAGE).unwrap_err();
        assert!(
            why.contains("（replace）不收 caption") && why.contains("word_ref"),
            "{why}"
        );
        let old = json!([{"op": "delete", "index": 2}]);
        assert!(
            clean(&old, &IMAGE)
                .unwrap_err()
                .contains("index 改名叫 image")
        );
        let other = json!([{"op": "delete", "image": 1, "src": "a.png"}]);
        let why = clean(&other, &IMAGE).unwrap_err();
        assert!(why.contains("不收 src（replace、insert 才用）"), "{why}");
        let unknown = json!([{"op": "delete", "image": 1, "zzz": 1}]);
        assert!(
            clean(&unknown, &IMAGE)
                .unwrap_err()
                .contains("不认识字段 zzz")
        );
    }

    #[test]
    fn every_listed_field_is_in_the_manifest() {
        for spec in [&COMMENT, &MATH, &IMAGE, &NOTE, &TABLE, &REF] {
            let specs = crate::tools::manifest();
            let t = specs.iter().find(|t| t.name == spec.tool).unwrap();
            let item = &t.params["properties"]["ops"]["items"]["properties"];
            let names: Vec<&str> = item["op"]["enum"]
                .as_array()
                .unwrap()
                .iter()
                .filter_map(Value::as_str)
                .collect();
            let ours: Vec<&str> = spec.ops.iter().map(|(n, _)| *n).collect();
            assert_eq!(names, ours, "{}", spec.tool);
            let mut used: Vec<&str> = spec
                .ops
                .iter()
                .flat_map(|(_, f)| f.iter().copied())
                .collect();
            used.sort();
            used.dedup();
            let mut listed: Vec<&str> = item
                .as_object()
                .unwrap()
                .keys()
                .map(String::as_str)
                .filter(|k| *k != "op")
                .collect();
            listed.sort();
            assert_eq!(used, listed, "{}", spec.tool);
        }
    }
}
