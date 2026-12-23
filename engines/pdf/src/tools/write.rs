use std::cell::Cell;

use serde_json::{Value, json};

use crate::compose::{Assembly, ImageSource};
use crate::edit::{Lock, Permissions, Plan, Save};
use crate::{Document, Error, compose, edit, mathpix};

use super::{
    Ctx, Output, Quote, ToolError, attachment, bad_args, decode, file, languages, open, open_main,
    report, secret, selected,
};

/// 平铺以后什么都不写也能过清单校验；空的一次不交回原样的副本。
/// 空列表、空的 `info` 也是什么都没写；只有 `outline: []` 是删掉目录。
fn asks_for_change(args: &Value) -> bool {
    ["pages", "objects", "info", "marks", "fields"]
        .iter()
        .any(|key| match &args[*key] {
            Value::Array(items) => !items.is_empty(),
            Value::Object(fields) => !fields.is_empty(),
            _ => false,
        })
        || args["outline"].is_array()
        || args["flatten"] == true
        || args["password_action"]
            .as_str()
            .is_some_and(|action| action != "none")
}

/// 工具的平铺改动单转成各调用方共用的 Rust Plan。
fn plan(args: &Value) -> Result<Plan, ToolError> {
    let mut plan = Plan {
        pages: decode(&args["pages"], "请按来源指定输出页序。")?,
        objects: args
            .get("objects")
            .map(|v| decode(v, "move 要 dx、dy，delete 只要页码和 id。"))
            .transpose()?
            .unwrap_or_default(),
        info: decode(&args["info"], "请提供有效的 PDF 元数据。")?,
        ..Plan::default()
    };
    if let Some(marks) = args["marks"].as_array() {
        for (index, item) in marks.iter().enumerate() {
            let kind = item["kind"].as_str().unwrap_or_default();
            let invalid = |message: String| {
                ToolError::new(
                    "bad_args",
                    format!("marks 第 {} 项写得不对：{message}", index + 1),
                    mark_needs(kind),
                    false,
                )
            };
            if kind == "remove" {
                if item.as_object().unwrap().len() != 4 {
                    return Err(invalid("remove 只写 kind、source、page、index。".into()));
                }
                if plan.remove.len() == 100 {
                    return Err(invalid("最多删除 100 项标注。".into()));
                }
                let mut item = item.clone();
                item.as_object_mut().unwrap().remove("kind");
                plan.remove
                    .push(serde_json::from_value(item).map_err(|e| invalid(e.to_string()))?);
            } else {
                if plan.add.len() == 100 {
                    return Err(invalid("最多新增 100 项标注。".into()));
                }
                plan.add.push(mark(item).map_err(invalid)?);
            }
        }
    }
    if let Some(fields) = args["fields"].as_array() {
        for (index, field) in fields.iter().enumerate() {
            let value = match (field["text"].as_str(), field["checked"].as_bool()) {
                (Some(text), None) => edit::FieldValue::Text(text.to_owned()),
                (None, Some(checked)) => edit::FieldValue::Checked(checked),
                _ => {
                    return Err(bad_args(&format!(
                        "fields 第 {} 项必须恰好填写 text 或 checked。",
                        index + 1
                    )));
                }
            };
            plan.fill.push(edit::Fill {
                name: field["name"].as_str().unwrap().to_owned(),
                value,
            });
        }
    }
    if let Some(items) = args["outline"].as_array() {
        // 每层暂存未完成的最后一项，回退层级时接回父项。
        let mut roots = Vec::new();
        let mut stack: Vec<edit::OutlineItem> = Vec::new();
        for (index, item) in items.iter().enumerate() {
            let invalid = |message: &str| {
                ToolError::new(
                    "bad_args",
                    format!("outline 第 {} 项写得不对：{message}", index + 1),
                    "首项 depth=0，每项至多深一级，最大 depth=64；根及各根直属子项各最多100项。",
                    false,
                )
            };
            let depth = item["depth"].as_u64().unwrap() as usize;
            if depth > 64 || depth > stack.len() {
                return Err(invalid("depth 超出范围或跳级。"));
            }
            while stack.len() > depth {
                let node = stack.pop().unwrap();
                if let Some(parent) = stack.last_mut() {
                    parent.children.push(node);
                } else {
                    roots.push(node);
                }
            }
            if (depth == 0 && roots.len() == 100) || (depth == 1 && stack[0].children.len() == 100)
            {
                return Err(invalid("这一层的直属项超过 100。"));
            }
            let target = serde_json::from_value(item["target"].clone())
                .map_err(|e| invalid(&e.to_string()))?;
            stack.push(edit::OutlineItem {
                title: item["title"].as_str().unwrap().to_owned(),
                target,
                children: Vec::new(),
            });
        }
        while let Some(node) = stack.pop() {
            if let Some(parent) = stack.last_mut() {
                parent.children.push(node);
            } else {
                roots.push(node);
            }
        }
        plan.outline = Some(roots);
    }
    Ok(plan)
}

fn numbers<const N: usize>(value: &Value, field: &str) -> Result<[f64; N], String>
where
    [f64; N]: serde::de::DeserializeOwned,
{
    serde_json::from_value(value.clone()).map_err(|_| format!("{field} 必须恰好有 {N} 个数。"))
}

fn mark(item: &Value) -> Result<edit::Mark, String> {
    let kind = item["kind"].as_str().unwrap_or_default();
    let fields = match kind {
        "highlight" | "underline" | "strikeout" => &["rects", "quads", "color"][..],
        "note" => &["color"],
        "textBox" => &["text", "font_size", "color", "line_width", "line_color"],
        "ink" => &["strokes", "line_width", "line_color"],
        "shape" => &["shape", "start", "end", "line_width", "line_color", "fill"],
        "image" => &["format", "bytes"],
        "link" => &["target"],
        _ => return Err("未知标注种类。".into()),
    };
    for key in item.as_object().unwrap().keys() {
        if !["source", "page", "kind", "rect", "author", "contents"].contains(&key.as_str())
            && !fields.contains(&key.as_str())
        {
            return Err(format!("{kind} 不收 {key}。"));
        }
    }
    let mut mark = item.clone();
    if matches!(kind, "highlight" | "underline" | "strikeout")
        && item.get("rects").is_none()
        && item.get("quads").is_none()
    {
        return Err("缺少 rects。".into());
    }
    if let Some(rects) = mark.as_object_mut().unwrap().remove("rects") {
        if item.get("quads").is_some() {
            return Err("rects、quads 只能填一个。".into());
        }
        let rects: Vec<edit::Rect> =
            serde_json::from_value(rects).map_err(|_| "rects 必须是坐标框数组。")?;
        let Some(first) = rects.first() else {
            return Err("rects 至少要有一个框。".into());
        };
        let (mut left, mut bottom, mut right, mut top) = (
            first.x,
            first.y,
            first.x + first.width,
            first.y + first.height,
        );
        let mut quads = Vec::with_capacity(rects.len());
        for rect in rects {
            let edit::Rect {
                x,
                y,
                width,
                height,
            } = rect;
            if width < 0.0 || height < 0.0 {
                return Err("rects 宽高必须非负。".into());
            }
            left = left.min(x);
            bottom = bottom.min(y);
            right = right.max(x + width);
            top = top.max(y + height);
            quads.push(json!({
                "topLeft":{"x":x,"y":y+height}, "topRight":{"x":x+width,"y":y+height},
                "bottomLeft":{"x":x,"y":y}, "bottomRight":{"x":x+width,"y":y}
            }));
        }
        mark["quads"] = json!(quads);
        if item.get("rect").is_none() {
            mark["rect"] = json!([left, bottom, right - left, top - bottom]);
        }
    }
    let [x, y, width, height] = numbers(&mark["rect"], "rect")?;
    if width < 0.0 || height < 0.0 {
        return Err("rect 宽高必须非负。".into());
    }
    mark["rect"] = json!({"x":x, "y":y, "width":width, "height":height});
    for key in ["color", "fill", "line_color"] {
        if let Some(value) = item.get(key) {
            let hex = value
                .as_str()
                .and_then(|s| s.strip_prefix('#'))
                .filter(|s| matches!(s.len(), 6 | 8) && s.bytes().all(|b| b.is_ascii_hexdigit()))
                .ok_or_else(|| format!("{key} 必须是 #RRGGBB 或 #RRGGBBAA。"))?;
            let component =
                |start| f64::from(u8::from_str_radix(&hex[start..start + 2], 16).unwrap()) / 255.0;
            mark[key] = json!({
                "red": component(0), "green": component(2), "blue": component(4),
                "alpha": if hex.len() == 8 { component(6) } else { 1.0 }
            });
        }
    }
    if let Some(quads) = item["quads"].as_array() {
        let mut converted = Vec::new();
        for quad in quads {
            let [lx, ly, rx, ry, blx, bly, brx, bry] = numbers(quad, "quads")?;
            converted.push(json!({
                "topLeft":{"x":lx,"y":ly}, "topRight":{"x":rx,"y":ry},
                "bottomLeft":{"x":blx,"y":bly}, "bottomRight":{"x":brx,"y":bry}
            }));
        }
        mark["quads"] = json!(converted);
    }
    if let Some(strokes) = item["strokes"].as_array() {
        let mut converted = Vec::new();
        for stroke in strokes {
            let mut points = Vec::new();
            for point in stroke.as_array().unwrap() {
                let [x, y] = numbers(point, "strokes")?;
                points.push(json!({"x":x,"y":y}));
            }
            converted.push(points);
        }
        mark["strokes"] = json!(converted);
    }
    let map = mark.as_object_mut().unwrap();
    match (map.remove("line_width"), map.remove("line_color")) {
        (Some(width), Some(color)) => {
            map.insert(
                if kind == "textBox" {
                    "border"
                } else {
                    "stroke"
                }
                .into(),
                json!({"width":width,"color":color}),
            );
        }
        (None, None) if !matches!(kind, "ink" | "shape") => {}
        _ => return Err("line_width、line_color 必须成对填写。".into()),
    }
    if let Some(size) = map.remove("font_size") {
        map.insert("fontSize".into(), size);
    }
    if let Some(shape) = map.remove("shape") {
        let mut converted = json!({"kind":shape});
        for key in ["start", "end"] {
            let point = map.remove(key);
            if matches!(shape.as_str(), Some("line" | "arrow")) {
                let [x, y] = numbers(&point.unwrap_or(Value::Null), key)?;
                converted[key] = json!({"x":x,"y":y});
            } else if point.is_some() {
                return Err(format!("只有直线、箭头填写 {key}。"));
            }
        }
        map.insert("shape".into(), converted);
    }
    if item["target"]["kind"] == "none" {
        return Err("链接目标只能是 page 或 url。".into());
    }
    serde_json::from_value(mark).map_err(|e| e.to_string())
}

fn mark_needs(kind: &str) -> &'static str {
    match kind {
        "highlight" | "underline" | "strikeout" => {
            "要 rects（原样填 pdf_find 的 location.rects）和 color；rect 可省略。"
        }
        "note" => "note 要 rect、color，正文写 contents。",
        "textBox" => "textBox 要 rect、text、font_size、color，可选成对 line_width、line_color。",
        "ink" => "ink 要 rect、strokes、line_width、line_color。",
        "shape" => {
            "shape 要 rect、shape、line_width、line_color，可选 fill；直线、箭头另给 start、end。"
        }
        "image" => "image 要 rect，图片由调用方提供。",
        "link" => "link 要 rect 和 target（page 或 url）。",
        "remove" => "remove 要 source、page（从 1 起）、index（从 0 起，照 pdf_annotations）。",
        _ => "请查看 engine describe pdf_edit。",
    }
}

fn pdf_output(bytes: Vec<u8>, save: &Save, ctx: &Ctx<'_>) -> Result<Output, ToolError> {
    ctx.cancel.check()?;
    let doc = match &save.lock {
        Some(lock) => Document::from_bytes_with_password(&bytes, &lock.owner)?,
        None => Document::from_bytes(&bytes)?,
    };
    let count = doc.page_count();
    Ok(Output {
        text: format!("已生成 {count} 页 PDF，见附件 `output.pdf`。"),
        data: json!({"page_count":count, "attachment":"output.pdf"}),
        attachments: vec![attachment("output.pdf", "application/pdf", bytes)],
        ..Output::default()
    })
}

pub(super) fn edit(
    _: &mathpix::Options,
    args: &Value,
    ctx: &Ctx<'_>,
    _: Option<&Quote>,
) -> Result<Output, ToolError> {
    if !asks_for_change(args) {
        return Err(bad_args(
            "没写要改什么：至少给 pages、objects、info、marks、fields、outline、flatten、password_action 之一。",
        ));
    }
    let plan = plan(args)?;
    let main = open_main(args, ctx)?;
    let sources = args["sources"].as_array().expect("清单校验过的附加文件");
    let others = sources
        .iter()
        .enumerate()
        .map(|(index, value)| {
            let file = value.as_str().expect("清单校验过的文件标识");
            open(file, ctx, &format!("pdf_source_{}_password", index + 1))
        })
        .collect::<Result<Vec<_>, _>>()?;
    let others = others.iter().collect::<Vec<_>>();
    let save = Save {
        flatten: args["flatten"] == true,
        remove_password: args["password_action"] == "remove",
        lock: if args["password_action"] == "set" {
            let file = file(args);
            let owner = secret(
                ctx,
                file,
                "pdf_new_owner_password",
                "pdf_new_owner_password",
            )
            .ok_or_else(|| bad_args("请让用户从调用上下文提供新的 PDF 权限密码。"))?;
            let user = secret(ctx, file, "pdf_new_user_password", "pdf_new_user_password");
            let permissions = &args["permissions"];
            Some(Lock {
                owner,
                user,
                permissions: Permissions {
                    print: permissions["print"].as_bool().unwrap_or(true),
                    copy: permissions["copy"].as_bool().unwrap_or(true),
                    modify: permissions["modify"].as_bool().unwrap_or(true),
                    annotate: permissions["annotate"].as_bool().unwrap_or(true),
                },
            })
        } else if args.get("permissions").is_some() {
            return Err(bad_args("只在 password_action 为 set 时指定新权限。"));
        } else {
            None
        },
    };
    pdf_output(
        edit::apply(&main, &others, &plan, &save, ctx.cancel)?,
        &save,
        ctx,
    )
}

pub(super) fn redact(
    _: &mathpix::Options,
    args: &Value,
    ctx: &Ctx<'_>,
    _: Option<&Quote>,
) -> Result<Output, ToolError> {
    if !cfg!(feature = "pdfium") {
        return Err(Error::PdfiumUnavailable.into());
    }
    let areas: Vec<edit::Redaction> = decode(&args["areas"], "请为每个物理页提供有效的涂黑框。")?;
    if areas.is_empty() || areas.iter().any(|area| area.rects.is_empty()) {
        return Err(bad_args("请至少选择一个要永久涂黑的区域。"));
    }
    let doc = open_main(args, ctx)?;
    let plan = Plan {
        redact: areas,
        ..Plan::default()
    };
    let save = Save::default();
    pdf_output(
        edit::apply(&doc, &[], &plan, &save, ctx.cancel)?,
        &save,
        ctx,
    )
}

pub(super) fn searchable(
    _: &mathpix::Options,
    args: &Value,
    ctx: &Ctx<'_>,
    _: Option<&Quote>,
) -> Result<Output, ToolError> {
    let doc = open_main(args, ctx)?;
    let mut pages = selected(args)?;
    let mut seen = std::collections::HashSet::new();
    pages.retain(|page| seen.insert(*page));
    let count = Cell::new(0);
    let bytes = crate::searchable(&doc, &pages, &languages(args), ctx.cancel, &|page| {
        count.set(count.get() + 1);
        report(
            ctx,
            count.get(),
            pages.len(),
            format!("已处理第 {page} 页。"),
        );
    })?;
    pdf_output(bytes, &Save::default(), ctx)
}

pub(super) fn images(
    _: &mathpix::Options,
    args: &Value,
    ctx: &Ctx<'_>,
    _: Option<&Quote>,
) -> Result<Output, ToolError> {
    let files: Vec<String> = decode(&args["files"], "请按顺序提供已授权的图片文件。")?;
    let bytes = read_sources(&files, ctx)?;
    let images = bytes
        .iter()
        .map(|file| ImageSource::Bytes(file))
        .collect::<Vec<_>>();
    pdf_output(compose::images(&images, ctx.cancel)?, &Save::default(), ctx)
}

pub(super) fn assemble(
    _: &mathpix::Options,
    args: &Value,
    ctx: &Ctx<'_>,
    _: Option<&Quote>,
) -> Result<Output, ToolError> {
    let files: Vec<String> = decode(&args["files"], "请按顺序提供已授权的 PDF 文件。")?;
    let bytes = read_sources(&files, ctx)?;
    let parts = bytes.iter().map(Vec::as_slice).collect::<Vec<_>>();
    let how = Assembly {
        links: if let Some(links) = args.get("links") {
            decode(links, "请使用输出文件的物理页码指定链接位置和目标。")?
        } else {
            Vec::new()
        },
        outline: decode(&args["outline"], "请使用输出文件的物理页码指定目录目标。")?,
        info: decode(&args["info"], "请提供有效的 PDF 元数据。")?,
    };
    pdf_output(
        compose::assemble(&parts, &how, ctx.cancel)?,
        &Save::default(),
        ctx,
    )
}

fn read_sources(files: &[String], ctx: &Ctx<'_>) -> Result<Vec<Vec<u8>>, ToolError> {
    if files.is_empty() {
        return Err(bad_args("请至少选择一份输入文件。"));
    }
    files
        .iter()
        .map(|file| {
            ctx.cancel.check()?;
            ctx.files.read(file)
        })
        .collect()
}

pub(super) fn split(
    _: &mathpix::Options,
    args: &Value,
    ctx: &Ctx<'_>,
    _: Option<&Quote>,
) -> Result<Output, ToolError> {
    let doc = open_main(args, ctx)?;
    pdf_output(
        doc.split(&selected(args)?, ctx.cancel)?,
        &Save::default(),
        ctx,
    )
}

#[cfg(test)]
mod tests {
    use super::{asks_for_change, plan};
    use serde_json::json;

    #[test]
    fn an_empty_edit_is_refused() {
        assert!(!asks_for_change(&json!({"file":"a.pdf"})));
        assert!(!asks_for_change(
            &json!({"file":"a.pdf","sources":["b.pdf"],"flatten":false})
        ));
        assert!(!asks_for_change(
            &json!({"file":"a.pdf","password_action":"none"})
        ));
        assert!(asks_for_change(
            &json!({"file":"a.pdf","password_action":"remove"})
        ));
        assert!(asks_for_change(&json!({"file":"a.pdf","flatten":true})));
        assert!(asks_for_change(&json!({"file":"a.pdf","outline":[]})));
    }

    #[test]
    fn wrong_mark_says_what_its_kind_needs() {
        let error = plan(&json!({"marks": [
            {"source": 0, "page": 1, "rect": [1,1,5,5], "kind": "note", "color": "#FF0000"},
            {"source": 0, "page": 1, "rect": [1,1,5,5], "kind": "highlight", "color": "#FF0000"}
        ]}))
        .unwrap_err();
        assert_eq!(error.kind, "bad_args");
        assert!(
            error.message.starts_with("marks 第 2 项写得不对"),
            "{}",
            error.message
        );
        assert!(error.message.contains("rects"), "{}", error.message);
        assert!(error.hint.contains("rects") && error.hint.contains("color"));
    }

    #[test]
    fn outline_depth_and_limits() {
        let item = |depth| json!({"depth":depth,"title":"x","target":{"kind":"none"}});
        let mut items = vec![item(0), item(1)];
        items.extend((0..101).map(|_| item(2)));
        items.push(item(0));
        let converted = plan(&json!({"outline":items})).unwrap().outline.unwrap();
        assert_eq!(converted.len(), 2);
        assert_eq!(converted[0].children[0].children.len(), 101);
        let error = plan(&json!({"outline":[item(0),item(2)]})).unwrap_err();
        assert!(error.message.contains("第 2 项"));
        let deep: Vec<_> = (0..=64).map(item).collect();
        assert!(plan(&json!({"outline":deep})).is_ok());
        let deep: Vec<_> = (0..=65).map(item).collect();
        assert!(plan(&json!({"outline":deep})).is_err());
        assert!(plan(&json!({"outline": vec![item(0); 101]})).is_err());
        let mut children = vec![item(0)];
        children.extend(vec![item(1); 101]);
        assert!(plan(&json!({"outline":children})).is_err());
    }

    #[test]
    fn flat_marks_convert_to_original_types() {
        use crate::edit::{MarkKind, Point, Shape};
        let converted = plan(&json!({"marks":[
            {"source":0,"page":1,"kind":"remove","index":0},
            {"source":0,"page":1,"kind":"textBox","rect":[0,0,20,10],"text":"x","font_size":12,"color":"#000000","line_width":0.5,"line_color":"#FF000040"},
            {"source":0,"page":1,"kind":"shape","rect":[0,0,20,10],"shape":"arrow","start":[0,0],"end":[20,10],"line_width":1,"line_color":"#000000"},
            {"source":0,"page":1,"kind":"ink","rect":[0,0,20,10],"strokes":[[[0,0],[20,10]]],"line_width":1,"line_color":"#000000"}
        ]})).unwrap();
        assert_eq!(converted.remove[0].index, 0);
        assert!(
            matches!(&converted.add[0].kind, MarkKind::TextBox{font_size, border:Some(border), ..} if *font_size == 12.0 && border.width == 0.5 && border.color.alpha == 64.0 / 255.0)
        );
        assert!(
            matches!(&converted.add[1].kind, MarkKind::Shape{shape:Shape::Arrow{start,end}, ..} if *start == Point{x:0.0,y:0.0} && *end == Point{x:20.0,y:10.0})
        );
        assert!(
            matches!(&converted.add[2].kind, MarkKind::Ink{strokes,..} if strokes[0][1] == Point{x:20.0,y:10.0})
        );
    }

    #[test]
    fn hex_colors_and_rects_convert_to_original_types() {
        use crate::edit::{Color, MarkKind, Point, Rect};
        let converted = plan(&json!({"marks":[
            {"source":0,"page":1,"kind":"highlight","rects":[
                {"x":10,"y":20,"width":30,"height":5},
                {"x":5,"y":8,"width":15,"height":7}
            ],"color":"#aBcDeF"},
            {"source":0,"page":1,"kind":"note","rect":[1,2,3,4],"color":"#FF000080"},
            {"source":0,"page":1,"kind":"underline","rect":[0,0,20,20],
                "quads":[[0,20,20,19,0,10,20,9]],"color":"#000000"}
        ]}))
        .unwrap();
        assert_eq!(
            converted.add[0].rect,
            Rect {
                x: 5.0,
                y: 8.0,
                width: 35.0,
                height: 17.0
            }
        );
        let MarkKind::Highlight { quads, color } = &converted.add[0].kind else {
            panic!()
        };
        assert_eq!(
            *color,
            Color {
                red: 171.0 / 255.0,
                green: 205.0 / 255.0,
                blue: 239.0 / 255.0,
                alpha: 1.0
            }
        );
        assert_eq!(quads.len(), 2);
        assert_eq!(quads[0].top_left, Point { x: 10.0, y: 25.0 });
        assert_eq!(quads[0].top_right, Point { x: 40.0, y: 25.0 });
        assert_eq!(quads[0].bottom_left, Point { x: 10.0, y: 20.0 });
        assert_eq!(quads[0].bottom_right, Point { x: 40.0, y: 20.0 });
        assert_eq!(quads[1].bottom_left, Point { x: 5.0, y: 8.0 });
        assert!(
            matches!(&converted.add[1].kind, MarkKind::Note{color} if color.alpha == 128.0/255.0)
        );
        assert!(
            matches!(&converted.add[2].kind, MarkKind::Underline{quads,..} if quads[0].top_right == Point{x:20.0,y:19.0})
        );
        for color in [
            json!("ABCDEF"),
            json!("#123"),
            json!("#1234567"),
            json!("#GG0000"),
            json!("#１２３"),
            json!([1, 0, 0, 1]),
        ] {
            let error = plan(&json!({"marks":[{"source":0,"page":1,"kind":"note","rect":[1,2,3,4],"color":color}]})).unwrap_err();
            assert!(error.message.contains("#RRGGBB"), "{error:?}");
        }
    }

    #[test]
    fn rects_and_quads_are_mutually_exclusive() {
        let error = plan(&json!({"marks":[{"source":0,"page":1,"kind":"strikeout",
            "rect":[0,0,20,20],"rects":[{"x":0,"y":0,"width":20,"height":20}],
            "quads":[[0,20,20,20,0,0,20,0]],"color":"#000000"
        }]}))
        .unwrap_err();
        assert!(error.message.contains("rects、quads 只能填一个"));
        assert!(plan(&json!({"marks":[{"source":0,"page":1,"kind":"highlight","rects":[],"color":"#000000"}]})).is_err());
    }

    #[test]
    fn mark_arrays_and_pairs_are_checked() {
        for item in [
            json!({"kind":"note","rect":[1,2,3],"color":"#FF0000"}),
            json!({"kind":"note","rect":[1,2,-3,4],"color":"#FF0000"}),
            json!({"kind":"note","rect":[1,2,3,4],"color":[1,0,0]}),
            json!({"kind":"shape","rect":[1,2,3,4],"shape":"rectangle","line_width":1}),
            json!({"kind":"link","rect":[1,2,3,4],"target":{"kind":"none"}}),
            json!({"kind":"highlight","rect":[1,2,3,4],"color":"#FF0000","quads":[[1,2,3,4]]}),
        ] {
            let mut item = item;
            item["source"] = json!(0);
            item["page"] = json!(1);
            assert!(plan(&json!({"marks":[item]})).is_err(), "{item}");
        }
    }
}
