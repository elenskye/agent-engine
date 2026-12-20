//! 读回正文的中文属性名、单位和前后值。
use super::Change;
use serde_json::{Value, json};
use std::collections::BTreeSet;

fn name(key: &str) -> &str {
    match key {
        "x" => "左",
        "y" => "上",
        "width" => "宽",
        "height" => "高",
        "rotation" => "旋转",
        "flip_h" => "水平翻转",
        "flip_v" => "垂直翻转",
        "name" => "名称",
        "alt" => "替代文字",
        "text" => "文字",
        "size" | "end_size" => "字号",
        "color" | "rgb" => "颜色",
        "bold" => "粗体",
        "italic" => "斜体",
        "underline" => "下划线",
        "strike" => "删除线",
        "latin" => "西文字体",
        "ea" => "东亚字体",
        "cs" => "复杂文字字体",
        "spacing" => "字距",
        "align" => "对齐",
        "anchor" => "垂直对齐",
        "line" => "行距",
        "before" => "段前",
        "after" => "段后",
        "level" => "级别",
        "bullet" => "项目符号",
        "char" => "字符项目符号",
        "number" => "编号",
        "autofit" => "缩放模式",
        "indent" => "缩进",
        "margin_left" => "左边距",
        "insets" => "内边距",
        "columns" => "列宽",
        "rows" => "行",
        "table_borders" => "表格边框",
        "fill" => "填充",
        "background" => "背景",
        "frame" | "own_frame" => "位置尺寸",
        "hidden" => "隐藏",
        "show_master_shapes" => "显示背景图形",
        "crop" => "裁切",
        "image" => "图片",
        "kind" => "种类",
        "page" => "页",
        "solid" => "纯色",
        "gradient" => "渐变",
        "element" => "元素",
        "site" => "接点",
        "chart_cache" => "图表缓存",
        "notes_master" => "备注母版",
        "notes_extra" => "备注页的其余内容",
        "table_styles" => "表格样式",
        "presentation" => "全稿设置",
        "show_settings" => "放映设置",
        "sections" => "节",
        "shows" => "自定义放映",
        "theme_extra" => "主题其余设置",
        "relations" => "附带的部件",
        "connection" => "连接点",
        "layout" => "版式",
        "link" => "链接",
        "order" => "顺序",
        "chart" => "图表",
        "chart_style" => "图表设置",
        "theme" => "主题",
        "styles" => "母版样式",
        "master_element" => "母版元素",
        "extra" => "其余属性",
        "notes" => "备注",
        "comments" => "批注",
        "children" => "元素",
        "row_count" => "行数",
        "column_count" => "列数",
        "resolved" => "已解决",
        "author" => "作者",
        "time" => "时间",
        "replies" => "回复",
        "quote" => "原话",
        "added" | "row_added" | "column_added" | "comment_added" => "新增",
        "deleted" | "row_deleted" | "column_deleted" | "comment_deleted" => "删除",
        "shape" => "形状",
        "text_box" => "文本框",
        "picture" => "图片",
        "table" => "表格",
        "connector" => "连接线",
        "group" => "组合",
        "smart_art" => "SmartArt",
        "title" => "标题",
        "center_title" => "居中标题",
        "body" => "正文",
        "object" => "内容",
        x => x,
    }
}
/// 页码连着的写成一段：1–5、8。
pub(super) fn page_list(pages: &[usize]) -> String {
    let mut runs: Vec<(usize, usize)> = Vec::new();
    for &p in pages {
        match runs.last_mut() {
            Some(last) if last.1 + 1 == p => last.1 = p,
            _ => runs.push((p, p)),
        }
    }
    runs.iter()
        .map(|&(a, b)| match b - a {
            0 => a.to_string(),
            1 => format!("{a}、{b}"),
            _ => format!("{a}–{b}"),
        })
        .collect::<Vec<_>>()
        .join("、")
}
/// 前后值。四舍五入以后看不出差别的，多写几位。
fn delta(before: &Value, after: &Value, key: &str) -> String {
    let (a, b) = (value(before, key), value(after, key));
    if a == b
        && let (Some(x), Some(y)) = (before.as_f64(), after.as_f64())
    {
        let unit = a.trim_start_matches(|c: char| c.is_ascii_digit() || "-.".contains(c));
        let scale = if unit.contains("厘米") {
            360_000.
        } else {
            1.
        };
        let from = format!("{:.4}{unit}", x / scale);
        let to = format!("{:.4}{unit}", y / scale);
        if from == to
            && scale == 360_000.
            && let (Some(x), Some(y)) = (before.as_i64(), after.as_i64())
        {
            return format!("{from}（{:+} EMU）", i128::from(y) - i128::from(x));
        }
        return format!("{from} → {to}");
    }
    format!("{a} → {b}")
}
/// XML 残项里常见的几样写成人话；整块加上、去掉的并成一句。
fn residual(a: &Value, b: &Value, paths: &[&String]) -> (Vec<String>, Vec<String>) {
    const BLOCKS: [(&str, &str); 9] = [
        ("/a:effectLst/a:outerShdw", "阴影"),
        ("/a:effectLst/a:innerShdw", "内阴影"),
        ("/a:effectLst/a:glow", "发光"),
        ("/a:effectLst/a:reflection", "倒影"),
        ("/a:effectLst/a:softEdge", "柔化边缘"),
        ("/a:scene3d", "三维场景"),
        ("/a:sp3d", "三维样式"),
        ("/p:transition", "切换效果"),
        ("/p:timing", "动画"),
    ];
    let mut lines = Vec::new();
    let mut said = Vec::new();
    for (mark, title) in BLOCKS {
        let mine: Vec<_> = paths
            .iter()
            .filter(|p| p.contains(mark) && !p.ends_with("/子项顺序"))
            .collect();
        if mine.is_empty() {
            continue;
        }
        let none = |v: &Value| mine.iter().all(|p| v[p.as_str()].is_null());
        let what = if none(a) {
            "加上了"
        } else if none(b) {
            "去掉了"
        } else {
            "改了"
        };
        let mut line = format!("{title}{what}");
        if mark == "/p:transition"
            && let Some(kind) = mine
                .iter()
                .find_map(|p| p.split("/p:transition/").nth(1)?.split(['/', ':']).nth(1))
        {
            line.push_str(&format!("（{kind}）"));
        } else if what == "改了" {
            line.push_str(&format!("（{} 处）", mine.len()));
        }
        lines.push(line);
        said.extend(mine.iter().map(|p| (**p).clone()));
    }
    (lines, said)
}
fn num(v: f64) -> String {
    if v.fract().abs() < 1e-8 {
        format!("{v:.0}")
    } else {
        format!("{v:.2}")
            .trim_end_matches('0')
            .trim_end_matches('.')
            .into()
    }
}
fn value(v: &Value, key: &str) -> String {
    if v.is_null() {
        return "（无）".into();
    }
    if let Some(b) = v.as_bool() {
        return if b { "是" } else { "否" }.into();
    }
    if let Some(n) = v.as_f64() {
        return match key {
            "size" | "end_size" | "spacing" => format!("{} 磅", num(n / 100.)),
            "x" | "y" | "width" | "height" | "indent" | "margin_left" => {
                format!("{} 厘米", crate::read::render::centimeters(n))
            }
            "rotation" => format!("{} 度", num(n / 60000.)),
            "crop" => format!("{}%", num(n / 1000.)),
            "line_width" => format!("{} 磅", num(n / 12700.)),
            _ => num(n),
        };
    }
    if key == "line_width"
        && let Some(n) = v.as_str().and_then(|s| s.parse::<f64>().ok())
    {
        return format!("{} 磅", num(n / 12700.));
    }
    if let Some(s) = v.as_str() {
        if s.is_empty() {
            return "（空）".into();
        }
        return match key {
            "align" => match s {
                "l" => "左对齐",
                "r" => "右对齐",
                "ctr" => "居中",
                "just" => "两端对齐",
                "dist" => "分散对齐",
                _ => s,
            },
            "anchor" => match s {
                "t" => "顶端对齐",
                "ctr" => "垂直居中",
                "b" => "底端对齐",
                _ => s,
            },
            "autofit" => match s {
                "grow" => "形状随文字调整",
                "shrink" => "缩小文字",
                "none" => "不自动调整",
                _ => s,
            },
            "bullet" => match s {
                "none" => "无",
                "picture" => "图片项目符号",
                _ => s,
            },
            "underline" => match s {
                "none" => "无",
                "sng" => "单线",
                "dbl" => "双线",
                _ => s,
            },
            "kind" | "slot" => name(s),
            _ => s,
        }
        .into();
    }
    if v.get("digest").is_some() {
        return match (v["width"].as_u64(), v["height"].as_u64()) {
            (Some(w), Some(h)) => format!("{w}×{h} 像素的图"),
            _ => "图".into(),
        };
    }
    if key == "layout" {
        return format!("「{}」", v["name"].as_str().unwrap_or(""));
    }
    if key == "link" {
        if let Some(url) = v["url"].as_str() {
            return url.into();
        }
        if let Some(page) = v["page"].as_u64() {
            return format!("跳到第 {page} 页");
        }
    }
    if let Some(rgb) = v.get("rgb").and_then(Value::as_str) {
        return match v["role"].as_str() {
            Some(role) => format!("{rgb}（{role}）"),
            None => rgb.into(),
        };
    }
    if let Some(font) = v
        .get("name")
        .and_then(Value::as_str)
        .filter(|_| v.get("role").is_some())
    {
        return font.into();
    }
    if let Some(n) = v["points"].as_f64() {
        return format!("{} 磅", num(n / 100.));
    }
    if let Some(n) = v["percent"].as_f64() {
        return format!("{}%", num(n / 1000.));
    }
    if let Some(values) = v.as_array() {
        return values
            .iter()
            .map(|v| value(v, key))
            .collect::<Vec<_>>()
            .join("、");
    }
    if let Some(obj) = v.as_object() {
        return obj
            .iter()
            .map(|(k, v)| format!("{} {}", name(k), value(v, k)))
            .collect::<Vec<_>>()
            .join("，");
    }
    String::new()
}
fn path_name(c: &Change, path: &str) -> String {
    let keys = path.split('/').collect::<Vec<_>>();
    if c.prop == "chart"
        && keys.starts_with(&["chart", "series"])
        && keys.len() >= 5
        && keys[3] == "values"
        && let (Ok(i), Ok(j)) = (keys[2].parse::<usize>(), keys[4].parse::<usize>())
    {
        let series = c.details["series"]
            .get(i.saturating_sub(1))
            .and_then(Value::as_str)
            .unwrap_or("");
        let category = c.details["series_categories"]
            .get(i.saturating_sub(1))
            .filter(|v| v.is_array())
            .unwrap_or(&c.details["categories"])
            .get(j.saturating_sub(1))
            .and_then(Value::as_str)
            .unwrap_or("");
        return format!("系列「{series}」{category}");
    }
    if c.prop == "crop" && keys.first() == Some(&"crop") {
        let side = match keys.last().copied() {
            Some("1") => "左",
            Some("2") => "上",
            Some("3") => "右",
            _ => "下",
        };
        return format!("{side}边裁掉");
    }
    if keys.len() == 3 && keys[1] == "colors" {
        return format!("主题色 {}", keys[2]);
    }
    if keys.len() == 3 && matches!(keys[1], "major" | "minor") {
        let which = if keys[1] == "major" {
            "标题"
        } else {
            "正文"
        };
        return format!("主题{which}{}", name(keys[2]));
    }
    if c.prop == "table_borders"
        && let Some((edge, line)) = path.split_once("/a:ln/")
    {
        let edge = edge.strip_prefix("table_borders/").unwrap_or(edge);
        let what = match line {
            "@w" => "粗细",
            "a:prstDash/@val" => "线型",
            "a:solidFill/a:srgbClr/@val" | "a:solidFill/a:schemeClr/@val" => "颜色",
            _ => line,
        };
        return format!("{edge}{what}");
    }
    if let Some((_, line)) = path.rsplit_once("p:spPr/a:ln/") {
        match line {
            "@w" => return "边线宽".into(),
            "a:prstDash/@val" => return "边线线型".into(),
            "a:headEnd/@type" => return "起点箭头".into(),
            "a:tailEnd/@type" => return "终点箭头".into(),
            "a:solidFill/a:srgbClr/@val" | "a:solidFill/a:schemeClr/@val" => {
                return "边线颜色".into();
            }
            _ => {}
        }
    }
    if path.ends_with("/子项顺序") && path.contains("/p:timing/") {
        return "动画顺序".into();
    }
    if path.contains('@') || path.contains(':') {
        return path.to_owned();
    }
    let key = keys.last().copied().unwrap_or("");
    if c.prop == "styles" && keys.len() >= 3 && matches!(keys[0], "title" | "body" | "other") {
        return format!("{}第 {} 级{}", name(keys[0]), keys[1], name(key));
    }
    if key.parse::<usize>().is_ok() {
        return keys
            .iter()
            .filter(|v| !matches!(**v, "chart" | "extra" | "theme" | "props" | "style"))
            .map(|v| name(v))
            .collect::<Vec<_>>()
            .join("/");
    }
    name(key).into()
}
/// 这条路径的值按哪种单位写。
fn unit_key<'a>(c: &Change, path: &'a str) -> &'a str {
    if c.prop == "crop" && path.starts_with("crop/") {
        return "crop";
    }
    if path.ends_with("a:ln/@w") {
        return "line_width";
    }
    path.rsplit('/').next().unwrap_or(path)
}
/// 表格的字：一行一段，格子之间用顿号。
fn table_text(rows: &Value) -> String {
    rows.as_array()
        .into_iter()
        .flatten()
        .map(|r| value(r, ""))
        .collect::<Vec<_>>()
        .join(" / ")
}
fn node_summary(node: &Value) -> String {
    let kind = node["kind"].as_str().unwrap_or("");
    let children = node["children"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    if kind == "page" {
        let title = children
            .iter()
            .find(|c| matches!(c["slot"].as_str(), Some("title" | "center_title")))
            .and_then(|c| c["text"].as_str())
            .unwrap_or("无标题");
        let mut lines = vec![format!("「{title}」")];
        for child in children {
            // 自动填的页脚、页码、日期不是这一页的内容。
            if matches!(child["slot"].as_str(), Some("footer" | "number" | "date")) {
                continue;
            }
            if let Some(text) = child["text"].as_str() {
                if text != title {
                    lines.push(text.into());
                }
            } else if child.get("rows").is_some() {
                lines.push(format!("表格 {}", table_text(&child["rows"])));
            } else if child.get("children").is_some() {
                lines.push(node_summary(child));
            }
        }
        if let Some(shows) = node["shows"].as_array() {
            lines.push(format!(
                "所属放映 {}",
                shows
                    .iter()
                    .filter_map(Value::as_str)
                    .collect::<Vec<_>>()
                    .join("、")
            ));
        }
        if let Some(notes) = node["notes"].as_str() {
            lines.push(format!("备注「{notes}」"));
        }
        for comment in node["comments"].as_array().into_iter().flatten() {
            lines.push(format!(
                "批注 {}「{}」",
                comment["author"].as_str().unwrap_or(""),
                comment["text"].as_str().unwrap_or("")
            ));
        }
        return lines.join("；");
    }
    let mut lines = vec![format!(
        "{}「{}」",
        name(kind),
        node["name"].as_str().unwrap_or("")
    )];
    if let Some(frame) = node["frame"].as_object() {
        lines.push(
            ["x", "y", "width", "height"]
                .iter()
                .filter_map(|k| {
                    frame
                        .get(*k)
                        .map(|v| format!("{} {}", name(k), value(v, k)))
                })
                .collect::<Vec<_>>()
                .join("，"),
        );
    }
    if let (Some(w), Some(h)) = (
        node["image_size"]["width"].as_u64(),
        node["image_size"]["height"].as_u64(),
    ) {
        lines.push(format!("图片 {w}×{h} 像素"));
    }
    if let Some(text) = node["text"].as_str() {
        lines.push(format!("文字「{text}」"));
    }
    if node.get("rows").is_some() {
        lines.push(format!(
            "{} 行 {} 列：{}",
            value(&node["row_count"], ""),
            value(&node["column_count"], ""),
            table_text(&node["rows"])
        ));
    }
    lines.extend(children.iter().map(node_summary));
    lines.join("；")
}
// 回答统一候选时把范围和分母一起显示，避免把重复当全稿。
fn uniform(c: &Change) -> Option<String> {
    let total = c.details["applicable"].as_u64()?;
    let hits = c.details["hits"].as_array()?;
    let pages = hits
        .iter()
        .filter_map(|v| v[0].as_u64())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .map(|n| n.to_string())
        .collect::<Vec<_>>()
        .join("、");
    let role = name(c.details["slot"].as_str().unwrap_or(""));
    let role = if matches!(role, "标题" | "居中标题") {
        role.to_owned()
    } else {
        format!(
            "{role}{}",
            c.details["level"]
                .as_u64()
                .map(|n| format!("第 {} 级", n + 1))
                .unwrap_or_default()
        )
    };
    let scope = c.details["scope"].as_str().unwrap_or("");
    let count = if hits.len() as u64 == total {
        format!("{total} 处全改")
    } else {
        format!("{total} 处中的 {} 处改", hits.len())
    };
    Some(format!(
        "{scope} {role} {} {} 的 {count}成 {}（第 {pages} 页）",
        name(&c.prop),
        value(&c.before, &c.prop),
        value(&c.after, &c.prop)
    ))
}
pub(crate) fn line(c: &Change) -> String {
    render(c).replace(['\n', '\r', '\t', '\u{b}', '\u{2028}', '\u{2029}'], " ")
}
fn render(c: &Change) -> String {
    if let Some(line) = uniform(c) {
        return line;
    }
    let context = if let Some(author) = c.details["author"].as_str() {
        let quote = c.details["anchor"]["quote"].as_str().unwrap_or("");
        let element = c.details["anchor_label"].as_str().unwrap_or("页面");
        format!(
            "{}（{author}，{element}{}）",
            c.label,
            if quote.is_empty() {
                String::new()
            } else {
                format!("，「{quote}」")
            }
        )
    } else {
        c.label.clone()
    };
    let context = if context.is_empty() {
        name(&c.prop).to_owned()
    } else {
        context
    };
    let label = &context;
    let prop = name(&c.prop);
    // 哪几样标签里已经说清，不再写属性名。
    let prop = if c.prop.starts_with("comment_") {
        ""
    } else {
        prop
    };
    if c.prop == "order" && c.after.is_number() {
        return format!("{label}，从第 {} 页挪来", value(&c.before, ""));
    }
    if matches!(c.prop.as_str(), "sections" | "shows") {
        let list = |v: &Value| {
            let items: Vec<_> = v
                .as_array()
                .into_iter()
                .flatten()
                .map(|s| {
                    let pages: Vec<_> = s["pages"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|p| p.as_u64().map(|n| n as usize))
                        .collect();
                    let name = s["name"].as_str().unwrap_or("");
                    if pages.is_empty() {
                        format!("「{name}」（没有页）")
                    } else {
                        format!("「{name}」第 {} 页", page_list(&pages))
                    }
                })
                .collect();
            if items.is_empty() {
                "（无）".to_owned()
            } else {
                items.join("、")
            }
        };
        return format!("{prop} {} → {}", list(&c.before), list(&c.after));
    }
    // 备注母版只管打印备注页的样子，逐处的前后值在 data 里。
    if c.prop == "notes_master"
        && let Some(items) = c.before.as_object()
        && items.len() > 1
    {
        return format!("{prop} 改了 {} 处", items.len());
    }
    if c.prop == "layout" {
        let mut line = format!("{label} 版式 {}", delta(&c.before, &c.after, "layout"));
        let added: Vec<_> = c.details["added_placeholders"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|n| {
                format!(
                    "「{}」（{}）",
                    n["name"].as_str().unwrap_or(""),
                    name(n["slot"].as_str().unwrap_or(""))
                )
            })
            .collect();
        if !added.is_empty() {
            line.push_str(&format!("；带来空占位符 {}", added.join("、")));
        }
        return line;
    }
    if c.prop == "image" {
        let (a, b) = (value(&c.before, "image"), value(&c.after, "image"));
        return if a == b {
            format!("{label} 换了一张图（{a}）")
        } else {
            format!("{label} 换了图 {a} → {b}")
        };
    }
    if c.prop == "order" && c.after.is_object() {
        let neighbor = c.after["below"]
            .get("name")
            .and_then(Value::as_str)
            .map(|s| format!("到「{s}」上面"))
            .or_else(|| {
                c.after["above"]["name"]
                    .as_str()
                    .map(|s| format!("到「{s}」下面"))
            })
            .unwrap_or_default();
        return format!("{label}{neighbor}");
    }
    if matches!(
        c.prop.as_str(),
        "added"
            | "deleted"
            | "row_added"
            | "row_deleted"
            | "column_added"
            | "column_deleted"
            | "comment_added"
            | "comment_deleted"
    ) {
        let content = if c.before.is_null() {
            &c.after
        } else {
            &c.before
        };
        if content.get("author").is_some() {
            let author = content["author"].as_str().unwrap_or("作者不明");
            let text = content["text"].as_str().unwrap_or("");
            let replies = content["replies"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|r| {
                    format!(
                        "回复 {}「{}」",
                        r["author"].as_str().unwrap_or(""),
                        r["text"].as_str().unwrap_or("")
                    )
                })
                .collect::<Vec<_>>()
                .join("；");
            return format!(
                "{label} {author}「{text}」{}",
                if replies.is_empty() {
                    String::new()
                } else {
                    format!("；{replies}")
                }
            );
        }
        if matches!(
            c.prop.as_str(),
            "row_added" | "row_deleted" | "column_added" | "column_deleted"
        ) {
            return format!(
                "{label} {prop}（{} 格）{}",
                content.as_array().map_or(0, Vec::len),
                value(content, "")
            );
        }
        // 整个版式、母版：说里面有哪几样，字和位置在 data 里。
        let reference = c.id.as_deref().or(c.old_id.as_deref());
        if c.details["layer"]
            .as_str()
            .is_some_and(|l| Some(l) == reference)
        {
            let parts: Vec<_> = content["children"]
                .as_array()
                .into_iter()
                .flatten()
                .map(|n| format!("「{}」", n["name"].as_str().unwrap_or("")))
                .collect();
            return format!("{label}；里面有 {}", parts.join("、"));
        }
        if content.get("kind").is_some() || content.get("children").is_some() {
            return format!("{label} {}", node_summary(content));
        }
        return format!("{label} {prop} {}", value(content, ""));
    }
    if c.prop == "connection"
        && let (Some(a), Some(b)) = (
            c.details["old_ends"].as_array(),
            c.details["new_ends"].as_array(),
        )
    {
        let endpoint = |e: &Value| {
            if e.is_null() {
                "断开".into()
            } else {
                format!(
                    "「{}」（{}）接点 {}",
                    e["name"].as_str().unwrap_or(""),
                    e["id"].as_str().unwrap_or(""),
                    value(&e["site"], "site")
                )
            }
        };
        let changes = a
            .iter()
            .zip(b)
            .enumerate()
            .filter(|(_, (x, y))| x != y)
            .map(|(i, (x, y))| {
                format!(
                    "{} {} → {}",
                    if i == 0 { "起点" } else { "终点" },
                    endpoint(x),
                    endpoint(y)
                )
            })
            .collect::<Vec<_>>()
            .join("；");
        return format!("{label} {changes}");
    }
    let delta = if let (Some(a), Some(b)) = (c.before.as_object(), c.after.as_object()) {
        // 窄化后的路径表；颜色、字体等单一值按属性输出。
        if a.contains_key("rgb")
            || a.contains_key("role") && a.contains_key("name")
            || a.contains_key("points")
            || a.contains_key("percent")
        {
            format!("{prop} {}", delta(&c.before, &c.after, &c.prop))
        } else {
            let paths: Vec<_> = a
                .keys()
                .chain(b.keys())
                .collect::<BTreeSet<_>>()
                .into_iter()
                .filter(|k| a.get(k.as_str()) != b.get(k.as_str()))
                .collect();
            let (mut lines, said) = residual(&c.before, &c.after, &paths);
            lines.extend(paths.iter().filter(|k| !said.contains(k)).map(|k| {
                format!(
                    "{} {}",
                    path_name(c, k),
                    delta(&c.before[k.as_str()], &c.after[k.as_str()], unit_key(c, k))
                )
            }));
            lines.join("；")
        }
    } else {
        let path = c.details["path"].as_str().unwrap_or("");
        let key = if path.is_empty() {
            if c.prop.contains("行高") {
                "height"
            } else if c.prop.contains("列宽") {
                "width"
            } else {
                c.prop.as_str()
            }
        } else {
            unit_key(c, path)
        };
        let title = if path.is_empty() {
            prop.into()
        } else {
            path_name(c, path)
        };
        let whole = path.to_owned();
        let (lines, _) = residual(&json!({path: c.before}), &json!({path: c.after}), &[&whole]);
        match lines.first() {
            Some(line) => line.clone(),
            None => format!("{title} {}", delta(&c.before, &c.after, key)),
        }
    };
    let suffix = if c.details["author"].is_string() && c.prop != "comment_text" {
        format!("，批注「{}」", c.details["text"].as_str().unwrap_or(""))
    } else {
        String::new()
    };
    format!("{label} {}{suffix}", delta.trim_start())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::readback::{diff::Place, narrow};

    #[test]
    fn f1_series_labels() {
        let old = json!({"chart":{"series":[{"name":"甲"},{"name":"乙","categories":["广州","深圳"],"values":["10"]}],"categories":["北京","上海"]}});
        let mut new = old.clone();
        new["chart"]["series"][1]["values"][0] = json!("12");
        let mut c = Place::default().change("", "chart", old, new);
        narrow::change(&mut c);
        assert!(line(&c).contains("广州"), "{}", line(&c));
    }

    #[test]
    fn f1_order_in_text() {
        let a = json!([
            "p:sld",
            {},
            "",
            [[
                "p:timing",
                {},
                "",
                [["p:set", {}, "", []], ["p:animEffect", {}, "", []]]
            ]]
        ]);
        let mut b = a.clone();
        b[3][0][3].as_array_mut().unwrap().reverse();
        let mut c = Place::default().change("", "extra", a, b);
        narrow::change(&mut c);
        assert!(
            line(&c).contains("p:set") && line(&c).contains("p:animEffect"),
            "{}",
            line(&c)
        );
    }

    #[test]
    fn f1_one_line() {
        for prop in ["row_added", "column_added", "row_deleted", "column_deleted"] {
            let mut c = Place::default().change("", prop, Value::Null, json!(["甲\n乙", "丙\r丁"]));
            if prop.ends_with("deleted") {
                std::mem::swap(&mut c.before, &mut c.after);
            }
            assert!(!line(&c).contains(['\n', '\r']));
            assert!(line(&c).contains("甲 乙"));
        }
    }

    #[test]
    fn f1_emu_delta() {
        for (a, b) in [(360000, 360001), (-360000, -360001)] {
            let text = delta(&json!(a), &json!(b), "x");
            assert!(text.contains("EMU") && text.contains('1'), "{text}");
        }
    }
}
