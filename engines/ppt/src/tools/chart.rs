use super::written::{edited, element_line, refused};
use crate::{
    Limits,
    edit::{ChartEdits, chart},
};
use engine_core::call::{Ctx, Output, Quote, ToolError};
use serde_json::{Value, json};

pub(super) fn run(
    limits: &Limits,
    args: &Value,
    ctx: &Ctx<'_>,
    _: Option<&Quote>,
) -> Result<Output, ToolError> {
    let file = args["file"].as_str().unwrap_or_default();
    for (i, item) in args["edits"].as_array().into_iter().flatten().enumerate() {
        engine_excel::chart::part::check_open(&item["chart"]).map_err(|e| {
            ToolError::new(
                "bad_args",
                format!("edits[{i}]：{e}"),
                "照参数说明改参数后重试。",
                true,
            )
        })?;
    }
    let spec: ChartEdits = serde_json::from_value(json!({"edits": args["edits"]}))
        .map_err(|_| ToolError::of("bad_args"))?;
    let bytes = super::read_file(limits, ctx, file)?;
    let made = chart(&bytes, &spec, *limits, ctx.cancel).map_err(refused)?;
    ctx.cancel.check()?;
    Ok(edited(args, made, element_line))
}
