//! 工作表的增、删、改名、挪动、隐藏 / 取消隐藏、复制（`excel_sheet`）。一批里的表名都是改之前的名字，
//! 先后规则见 [`SheetEdit`]；只交回核对过的新文件。写入在 `sheets/`，独立核对在 `verify::compare_sheets`。

mod layout;
mod package;
mod refs;
mod scan;
mod write;

use crate::edit::EditResult;
use crate::{Error, Format, Open, Result, sniff, verify};
use serde::Deserialize;

/// 新建一张表。
#[derive(Debug, Clone, Deserialize)]
pub struct AddSheet {
    pub name: String,
    /// 放在哪张表后面（改之前的名字）；`None` 放在最后。
    #[serde(default)]
    pub after: Option<String>,
    /// 初始内容，值的认法同 `excel_edit`；第一行不加粗。
    #[serde(default)]
    pub rows: Vec<Vec<String>>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct RenameSheet {
    pub sheet: String,
    pub to: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct MoveSheet {
    pub sheet: String,
    /// 改完以后在第几个，从 1 数。
    pub to: u32,
}

#[derive(Debug, Clone, Deserialize)]
pub struct CopySheet {
    pub sheet: String,
    pub name: String,
    /// 放在哪张表后面（改之前的名字）；`None` 放在原表后面。
    #[serde(default)]
    pub after: Option<String>,
}

/// 一批工作表的改动。表名都是改之前的名字。先后：先删；再在 `after` 那张后面放复制的和新建的（同一张后面的
/// 按 `copy`、`add` 的先后）；最后照 `moves` 把点名的表放到第 `to` 个，别的表保持原来的先后。
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct SheetEdit {
    pub add: Vec<AddSheet>,
    pub delete: Vec<String>,
    pub rename: Vec<RenameSheet>,
    #[serde(rename = "move")]
    pub moves: Vec<MoveSheet>,
    pub hide: Vec<String>,
    pub show: Vec<String>,
    pub copy: Vec<CopySheet>,
    pub check_only: bool,
}

impl SheetEdit {
    fn is_empty(&self) -> bool {
        self.add.is_empty()
            && self.delete.is_empty()
            && self.rename.is_empty()
            && self.moves.is_empty()
            && self.hide.is_empty()
            && self.show.is_empty()
            && self.copy.is_empty()
    }
}

/// 预览或执行一批工作表的改动。预览也生成文件并核对，只是不交字节。
pub fn edit(bytes: &[u8], open: &Open<'_>, request: &SheetEdit) -> Result<EditResult> {
    if let Some(cancel) = open.cancel {
        cancel.check()?;
    }
    if request.is_empty() {
        return Err(Error::InvalidEdit("没有指定工作表的改动"));
    }
    if bytes.len() as u64 > open.limits.max_file {
        return Err(Error::TooLarge {
            limit_mb: open.limits.max_file / (1024 * 1024),
        });
    }
    match sniff(bytes, open.name)? {
        Format::Csv => Ok(EditResult {
            rejected: vec![
                "CSV、TSV 只有一张表，没有工作表可以增删、改名、挪动；改内容用 excel_edit，要好几张表请用户另存成 .xlsx".into(),
            ],
            ..EditResult::default()
        }),
        Format::Xlsx | Format::Xlsm => {
            let mut result = write::apply(bytes, request, open)?;
            if let Some(output) = result.bytes.as_deref() {
                if output.len() as u64 > open.limits.max_file {
                    return Err(Error::TooLarge {
                        limit_mb: open.limits.max_file / (1024 * 1024),
                    });
                }
                verify::compare_sheets(bytes, output, request, open)?;
            }
            if request.check_only {
                result.bytes = None;
            }
            Ok(result)
        }
        _ => Err(Error::ReadOnlyFormat),
    }
}
