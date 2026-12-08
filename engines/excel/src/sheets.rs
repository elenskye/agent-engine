//! 工作表的增、删、改名、挪动、隐藏 / 取消隐藏、复制，和定义的名称（`excel_sheet`）。一批里的表名都是改之前的名字，
//! 先后规则见 [`SheetEdit`]；只交回核对过的新文件。写入在 `sheets/`，独立核对在 `verify::compare_sheets`。

mod copy;
mod layout;
pub(crate) mod names;
pub(crate) mod refs;
pub(crate) mod scan;
mod write;

use crate::edit::EditResult;
use crate::{Error, Open, Result, verify};
use serde::{Deserialize, Serialize};

/// 新建一张表。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct AddSheet {
    pub name: String,
    /// 放在哪张表后面（改之前的名字）；`None` 放在最后。
    #[serde(default)]
    pub after: Option<String>,
    /// 初始内容，值的认法同 `excel_edit`；第一行不加粗。
    #[serde(default)]
    pub rows: Vec<Vec<String>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RenameSheet {
    pub sheet: String,
    pub to: String,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct MoveSheet {
    pub sheet: String,
    /// 改完以后在第几个，从 1 数。
    pub to: u32,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CopySheet {
    pub sheet: String,
    pub name: String,
    /// 放在哪张表后面（改之前的名字）；`None` 放在原表后面。
    #[serde(default)]
    pub after: Option<String>,
}

/// 定义的名称的一项改动。写 `refers_to` 是新加或改指向；写 `to` 是改名；`delete` 删掉；只写 `comment` 改备注。
/// `sheet` 写了是那张表（改之前的名字）的局部名称。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct NameEdit {
    pub name: String,
    /// 指向，`=` 开头（`=预算!$B$2:$B$9`、`=0.13`）；表名、名称写改之前的。
    pub refers_to: Option<String>,
    /// 局部名称所在的表；`None` 或空串是整份的。
    pub sheet: Option<String>,
    /// 改成的新名字。
    pub to: Option<String>,
    pub delete: bool,
    /// 名称的备注；空串去掉。
    pub comment: Option<String>,
}

/// 一批工作表的改动。表名都是改之前的名字。先后：先删；再在 `after` 那张后面放复制的和新建的（同一张后面的
/// 按 `copy`、`add` 的先后）；最后照 `moves` 把点名的表放到第 `to` 个，别的表保持原来的先后。
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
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
    /// 定义的名称：新加、改指向、改名、删除。不能和 `delete`、`copy` 同一批。
    pub names: Vec<NameEdit>,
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
            && self.names.is_empty()
    }
}

/// 预览或执行一批工作表的改动。预览也生成文件并核对，只是不交字节。
/// 新建几张空表（`excel_table` 放新透视表用）：只写，不核对（调用方自己核对整批）。
pub(crate) fn add_blank(bytes: &[u8], open: &Open<'_>, add: Vec<AddSheet>) -> Result<EditResult> {
    let req = SheetEdit {
        add,
        ..SheetEdit::default()
    };
    write::apply(bytes, &req, open)
}

pub fn edit(bytes: &[u8], open: &Open<'_>, request: &SheetEdit) -> Result<EditResult> {
    if let Some(cancel) = open.cancel {
        cancel.check()?;
    }
    if request.is_empty() {
        return Err(Error::InvalidEdit("没有指定工作表的改动"));
    }
    crate::edit::guarded(
        bytes,
        open,
        request.check_only,
        || {
            Ok(EditResult {
            rejected: vec![
                "CSV、TSV 只有一张表，没有工作表可以增删、改名、挪动；改内容用 excel_edit，要好几张表请用户另存成 .xlsx".into(),
            ],
            ..EditResult::default()
            })
        },
        || write::apply(bytes, request, open),
        |before, output| verify::compare_sheets(before, output, request, open),
    )
}
