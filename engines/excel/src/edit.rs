//! Excel 与 CSV 的改动使用原文件的物理行号和列字母。一次请求全部通过才交付新文件。

use crate::{Cancel, Error, Format, Limits, Open, Result, csv_edit, ooxml_edit, sniff, verify};
use serde::Deserialize;

#[derive(Debug, Clone, Deserialize)]
pub struct Change {
    #[serde(default)]
    pub sheet: String,
    pub cell: String,
    pub value: String,
}

#[derive(Debug, Clone, Deserialize)]
pub struct AddRows {
    #[serde(default)]
    pub sheet: String,
    /// 0 表示在第一行之前插入。
    pub after: u32,
    pub rows: Vec<Vec<String>>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct DeleteRows {
    #[serde(default)]
    pub sheet: String,
    pub rows: Vec<u32>,
}

/// 在某列后插入几列。`cols` 的每一项是一列，从 `from_row` 行往下的值。
#[derive(Debug, Clone, Deserialize)]
pub struct AddCols {
    #[serde(default)]
    pub sheet: String,
    /// 改之前的列字母，在这一列后插入；空字符串表示在 A 列前。
    pub after: String,
    pub cols: Vec<Vec<String>>,
    #[serde(default = "first_row")]
    pub from_row: u32,
}

fn first_row() -> u32 {
    1
}

#[derive(Debug, Clone, Deserialize)]
pub struct DeleteCols {
    #[serde(default)]
    pub sheet: String,
    /// 改之前的列字母。
    pub cols: Vec<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default)]
pub struct Edit {
    pub changes: Vec<Change>,
    pub add_rows: Vec<AddRows>,
    pub delete_rows: Vec<DeleteRows>,
    pub add_cols: Vec<AddCols>,
    pub delete_cols: Vec<DeleteCols>,
    pub check_only: bool,
}

#[derive(Debug, Clone, Deserialize)]
pub struct NewSheet {
    pub name: String,
    pub rows: Vec<Vec<String>>,
}

#[derive(Debug, Default)]
pub struct EditResult {
    pub preview: Vec<String>,
    pub rejected: Vec<String>,
    pub warnings: Vec<String>,
    /// 预览或任何一项被拒绝时为空。
    pub bytes: Option<Vec<u8>>,
}

/// 预览或执行整批改动。只读输入；预览和真写走同样的生成和核对，预览只是不交字节。
pub fn edit(bytes: &[u8], open: &Open<'_>, request: &Edit) -> Result<EditResult> {
    if let Some(cancel) = open.cancel {
        cancel.check()?;
    }
    if request.changes.is_empty()
        && request.add_rows.is_empty()
        && request.delete_rows.is_empty()
        && request.add_cols.is_empty()
        && request.delete_cols.is_empty()
    {
        return Err(Error::InvalidEdit("没有指定改动"));
    }
    if bytes.len() as u64 > open.limits.max_file {
        return Err(Error::TooLarge {
            limit_mb: open.limits.max_file / (1024 * 1024),
        });
    }
    match sniff(bytes, open.name)? {
        Format::Csv => csv_edit::edit(bytes, open, request),
        Format::Xlsx | Format::Xlsm => {
            // ZIP 头里写的大小先挡一道；真解压时再按实际字节数卡（ooxml_edit::read_part）。
            let mut archive = zip::ZipArchive::new(std::io::Cursor::new(bytes))
                .map_err(|_| Error::Damaged { part: "工作簿" })?;
            for index in 0..archive.len() {
                if let Some(cancel) = open.cancel {
                    cancel.check()?;
                }
                let entry = archive
                    .by_index_raw(index)
                    .map_err(|_| Error::Damaged { part: "ZIP 部件" })?;
                if entry.size() > open.limits.max_part {
                    return Err(Error::TooLarge {
                        limit_mb: open.limits.max_part / (1024 * 1024),
                    });
                }
            }
            let mut result = ooxml_edit::edit(bytes, request, open)?;
            if let Some(output) = result.bytes.as_deref() {
                if output.len() as u64 > open.limits.max_file {
                    return Err(Error::TooLarge {
                        limit_mb: open.limits.max_file / (1024 * 1024),
                    });
                }
                verify::compare(bytes, output, request, open)?;
            }
            if request.check_only {
                result.bytes = None;
            }
            Ok(result)
        }
        _ => Err(Error::ReadOnlyFormat),
    }
}

/// 新建有样式的 .xlsx 工作簿，包含规范化后的表名和内容预览。上限用默认的 `Limits`。
pub fn create(sheets: &[NewSheet], cancel: Option<&Cancel>) -> Result<EditResult> {
    create_limited(sheets, &Limits::default(), cancel)
}

/// 同 [`create`]，按调用方的上限：某张表的 XML 超过 `max_part`、整份文件超过 `max_file` 时报 `TooLarge`。
pub fn create_limited(
    sheets: &[NewSheet],
    limits: &Limits,
    cancel: Option<&Cancel>,
) -> Result<EditResult> {
    if let Some(cancel) = cancel {
        cancel.check()?;
    }
    ooxml_edit::create(sheets, limits, cancel)
}
