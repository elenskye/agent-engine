use super::written::{edited, element_line, refused};
use crate::{
    Limits,
    edit::{ObjectEdits, change},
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
    let spec: ObjectEdits = serde_json::from_value(json!({"edits": args["edits"]}))
        .map_err(|_| ToolError::of("bad_args"))?;
    let bytes = super::read_file(limits, ctx, file)?;
    let images = |src: &str| super::read_image(ctx, src);
    let made = change(&bytes, &spec, &images, *limits, ctx.cancel).map_err(refused)?;
    ctx.cancel.check()?;
    Ok(edited(args, made, element_line))
}
