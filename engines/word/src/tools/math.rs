//! `word_math`（公式读成 LaTeX）、`word_math_edit`（LaTeX 写成公式）的工具外壳。

use std::fmt::Write as _;

use engine_core::call::{Ctx, Output, Quote, ToolError};
use serde_json::{Value, json};

use super::{
    DATA_NOTE, edited_name, manifest_hint, open_docx, tool_error, tool_error_in, usize_arg,
};
use crate::find;

/// 公式读成 LaTeX（`word_math`；写公式是 `word_math_edit`）
pub(super) fn word_math(
    _: &(),
    args: &Value,
    ctx: &Ctx<'_>,
    _: Option<&Quote>,
) -> Result<Output, ToolError> {
    use crate::math::{self, Kind};
    let ranges = match args["paras"].as_str().map(str::trim) {
        Some(s) if !s.is_empty() => Some(find::paras(s).map_err(tool_error)?),
        _ => None,
    };
    let from = usize_arg(args, "from", 1).max(1);
    let max = usize_arg(args, "max", 200).clamp(1, 2000);
    let (doc, _) = open_docx(args, ctx, "读")?;
    let all = math::list(&doc).map_err(tool_error)?;
    ctx.cancel.check()?;
    let picked: Vec<&math::Formula> = all
        .iter()
        .filter(|f| {
            ranges
                .as_ref()
                .is_none_or(|r| r.iter().any(|(a, b)| (*a..=*b).contains(&f.para)))
        })
        .collect();
    let total = picked.len();
    // from 是全文的公式编号（和每行的「公式 N」一样），paras 范围里从它起列
    let rest: Vec<&math::Formula> = picked.iter().filter(|f| f.index >= from).copied().collect();
    let shown: Vec<&math::Formula> = rest.iter().take(max).copied().collect();
    let ole = picked.iter().filter(|f| f.kind == Kind::Ole).count();
    let scope = if ranges.is_some() {
        "这几段里"
    } else {
        "全文"
    };
    let mut text = if total == 0 {
        format!("{scope}没有公式。")
    } else if ole > 0 {
        format!(
            "{scope}一共 {total} 个公式（Word 公式 {} 个，嵌入对象 {ole} 个）：",
            total - ole
        )
    } else {
        format!("{scope}一共 {total} 个公式：")
    };
    for f in &shown {
        let mut place = vec![f.label.clone()];
        place.push(if f.display { "独立" } else { "行内" }.to_string());
        if let Some(n) = &f.number {
            place.push(format!("编号{n}"));
        }
        let body = match f.kind {
            Kind::Omml => format!("`${}$`", f.latex),
            Kind::Ole => format!(
                "{} 对象，读不出 LaTeX（要看请用户在 Word 里打开，或看页图）",
                f.program.as_deref().unwrap_or("公式")
            ),
        };
        let _ = write!(text, "\n公式 {}（{}）：{body}", f.index, place.join("，"));
        if !f.unsure.is_empty() {
            let _ = write!(text, "　读不准：{}", f.unsure.join("、"));
        }
    }
    if total > 0 && shown.is_empty() {
        let _ = write!(
            text,
            "\n从公式 {from} 起没有了（最后一个是公式 {}）。",
            picked[total - 1].index
        );
    }
    let next = (rest.len() > shown.len())
        .then(|| shown.last().map(|f| json!({ "from": f.index + 1 })))
        .flatten();
    if let Some(n) = &next {
        let _ = write!(text, "\n\n没列完。接着列：word_math 加参数 {n}");
    }
    if !shown.is_empty() {
        let _ = write!(text, "\n\n{DATA_NOTE}");
    }
    let mut data = json!({ "total": total, "items": shown });
    if let Some(n) = &next {
        data["next"] = n.clone();
    }
    Ok(Output {
        text,
        data,
        next,
        ..Output::default()
    })
}

/// LaTeX 写成 Word 公式：插入、替换、删、改编号
pub(super) fn word_math_edit(
    _: &(),
    args: &Value,
    ctx: &Ctx<'_>,
    _: Option<&Quote>,
) -> Result<Output, ToolError> {
    use crate::math::edit::{self, MathOp};
    const HINT: &str = "insert 写 para、starts_with、latex（行内加 display: false 和 after 或 before）；replace 写 math、was、latex；delete 写 math、was；number 写 math、was、number。math 是 word_math 列的「公式 N」的 N（用户说的「式 (3.2)」是编号，先在 word_math 里对上）。";
    let raw = crate::op_fields::clean(&args["ops"], &crate::op_fields::MATH)
        .map_err(|why| ToolError::new("bad_args", why, HINT, true))?;
    let ops: Vec<MathOp> = serde_json::from_value(raw)
        .map_err(|e| ToolError::new("bad_args", format!("ops 的写法不对（{e}）"), HINT, true))?;
    edit::check(&ops).map_err(|why| ToolError::new("bad_args", why, HINT, true))?;
    let (doc, file) = open_docx(args, ctx, "改")?;
    let out = edit::apply_cancellable(&doc, &ops, ctx.cancel)
        .map_err(|e| tool_error_in("word_math_edit", e))?;
    ctx.cancel.check()?;
    let mut rejected_lines = String::new();
    for r in out.rejected.iter().take(30) {
        let _ = write!(
            rejected_lines,
            "\n- 第 {} 处（{}）：{}",
            r.op + 1,
            r.what,
            r.why
        );
    }
    if out.rejected.len() > 30 {
        let _ = write!(rejected_lines, "\n……还有 {} 处", out.rejected.len() - 30);
    }
    if out.changed.is_empty() {
        let kind = out.rejected.first().map_or("bad_range", |r| r.kind);
        let hint = manifest_hint("word_math_edit", kind).unwrap_or_default();
        return Err(ToolError::new(
            kind,
            format!(
                "一处都没做，没有交出新文件。没做的 {} 处：{rejected_lines}",
                out.rejected.len()
            ),
            hint,
            kind != "not_editable",
        ));
    }
    let (name, mime) = edited_name(args["name"].as_str(), &file);
    let count = |what: &str| out.changed.iter().filter(|c| c.what == what).count();
    let summary: Vec<String> = [
        ("insert", "插入"),
        ("replace", "换了"),
        ("delete", "删了"),
        ("number", "改编号"),
    ]
    .iter()
    .filter(|(k, _)| count(k) > 0)
    .map(|(k, zh)| format!("{zh} {} 个", count(k)))
    .collect();
    let mut text = format!("改好了「{name}」：{}。", summary.join("、"));
    for c in out.changed.iter().take(40) {
        let mut note = vec![if c.display { "独立" } else { "行内" }.to_string()];
        if let Some(n) = &c.number {
            note.push(format!("编号{n}"));
        }
        let _ = write!(
            text,
            "\n- 第 {} 处（{}）：{}，{}：`${}$`",
            c.op + 1,
            c.what,
            c.label,
            note.join("，"),
            c.latex
        );
    }
    if out.changed.len() > 40 {
        let _ = write!(text, "\n……还有 {} 处", out.changed.len() - 40);
    }
    if !out.rejected.is_empty() {
        let _ = write!(
            text,
            "\n没做的 {} 处（别的照做了）：{rejected_lines}",
            out.rejected.len()
        );
    }
    for w in &out.warnings {
        let _ = write!(text, "\n提醒：{w}");
    }
    if let Some(note) = crate::patch::shift_note(&out.shifts) {
        let _ = write!(text, "\n{note}");
    }
    text.push_str("\n核对过了：写进去的公式读回来和上面的 LaTeX 一样，别的段落一字不差、别的部件原样。公式编号（公式 N）按新文件重新 word_math。新文件在附件里，存到哪由用户定。");
    if let Some(s) = crate::fields::report(&out.fields) {
        text.push_str(&s);
    }
    let mut data = serde_json::to_value(&out).map_err(|_| ToolError::of("internal"))?;
    data["name"] = json!(name);
    let check_only = crate::preview::check_only(args);
    crate::preview::deliver(
        Some(&doc),
        out.bytes,
        name,
        mime,
        check_only,
        text,
        data,
        crate::origin::maths(&ops),
        ctx.cancel,
    )
}
