//! 错误：App 按种类分辨（`kind`），`Display` 是给人和模型看的一句中文，不带路径和文件里的原文。

use std::fmt;

/// 引擎的错误。种类见 `tools/*.json` 的 `errors`。
#[derive(Debug, Clone, PartialEq)]
#[non_exhaustive]
pub enum Error {
    /// 不是表格文件。
    NotSpreadsheet,
    /// 包或 XML 坏了；`part` 说是哪一部分（「工作簿」「工作表」「共享字符串」…）。
    Damaged { part: &'static str },
    /// 加了打开密码。
    Locked,
    /// 文件或解压后的某个部件超过上限（MB）。
    TooLarge { limit_mb: u64 },
    /// 没有这个名字的表；`have` 是有的表名。
    NoSheet { name: String, have: Vec<String> },
    /// 地址、行号范围、区域写错，或超出 Excel 的行列上限。
    BadAddress { text: String },
    /// 条件里的列名、列字母找不到；`have` 是表头里的列名。
    NoColumn { name: String, have: Vec<String> },
    /// 条件写得不对（比如 `>` 没写哪一列、没写和什么比）；`text` 说哪里不对。
    BadCondition { text: String },
    /// 认不出 CSV 的编码。
    UnknownEncoding,
    /// 指定的编码名不认识（`gbk`、`big5`、`utf-16le` 这样写）。
    BadEncodingName(String),
    /// 其实是网页（HTML、存成网页的 .mht），不是表格文件：交给读网页的引擎。
    WebPage,
    /// 要读 Numbers 文件，但这台 Mac 没装 Numbers。
    NumbersMissing,
    /// 借 Numbers 导出没成功；里面是一句原因（不带路径）。
    NumbersFailed(&'static str),
    /// 这一版还不支持，或这个平台上做不了。
    Unsupported { what: &'static str },
    /// 格式能读，不能写。
    ReadOnlyFormat,
    /// 改动参数的错误（如一项改动都没给）；里面是一句原因。
    InvalidEdit(&'static str),
    /// CSV 的引号没闭合或末尾的字符不完整，分不清格子的边界，保留原字节改不了。
    CsvBroken,
    /// 新文件与请求或原文件不一致。
    VerifyFailed,
    /// 被 `Cancel` 取消了。
    Cancelled,
    /// CSV、TSV 是纯文字，存不了格式。
    CsvNoFormat,
    /// 没有这个名字的表格对象或透视表；`have` 是有的（带所在的表），`many` 是几张表上有同名的透视表。
    NoTable {
        name: String,
        have: Vec<String>,
        many: bool,
    },
    /// 按表格对象、透视表读时（`table`）问的地方和它对不上：行、列在它外面，或它不在 `sheet` 那张表上。
    /// `kind` 沿用 `bad_address`、`no_column`、`no_table`；`text` 是给模型的一句话。
    TableScope { kind: &'static str, text: String },
    /// 借本机 Excel（重算、出页图）没成：没装、不在 Mac、被占着、停在对话框上、脚本出错。
    Excel(engine_core::office::Error),
    /// 这种文件没有公式（CSV、TSV、Numbers、Excel 2003 XML），不用借 Excel 重算。
    NoFormulas,
    /// 这种文件排不了打印页。
    NoPages,
    /// 带着交给 Excel 会运行或弹提示的宏（.xls、.xlsb 的 VBA，Excel 4.0 宏表、对话框表），不借 Excel。
    /// 种类沿用 `cannot_recalc_format`（重算）、`cannot_print_format`（`pages`）。
    Macros { pages: bool },
    /// 页码写错，或超出这张表排出的页数；`text` 是一句话。
    BadPages { text: String },
    /// Excel 导出的 PDF 画不成页图。
    RenderFailed,
}

impl Error {
    /// 超过上限（字节）的 `TooLarge`，报的是 MB。
    pub(crate) fn too_large(limit_bytes: u64) -> Error {
        Error::TooLarge {
            limit_mb: limit_bytes / (1024 * 1024),
        }
    }

    /// 种类（给 App 分辨，也是工具结果里的 `kind`）。
    pub fn kind(&self) -> &'static str {
        match self {
            Error::NotSpreadsheet => "not_spreadsheet",
            Error::Damaged { .. } => "damaged",
            Error::Locked => "locked",
            Error::TooLarge { .. } => "too_large",
            Error::NoSheet { .. } => "no_sheet",
            Error::BadAddress { .. } => "bad_address",
            Error::NoColumn { .. } => "no_column",
            Error::BadCondition { .. } => "bad_condition",
            Error::UnknownEncoding => "unknown_encoding",
            Error::BadEncodingName(_) => "bad_args",
            Error::WebPage => "web_page",
            Error::NumbersMissing => "numbers_missing",
            Error::NumbersFailed(_) => "numbers_failed",
            Error::Unsupported { .. } => "unsupported",
            Error::ReadOnlyFormat => "read_only_format",
            Error::InvalidEdit(_) => "bad_args",
            Error::CsvBroken => "damaged",
            Error::VerifyFailed => "verify_failed",
            Error::Cancelled => "cancelled",
            Error::CsvNoFormat => "csv_no_format",
            Error::NoTable { .. } => "no_table",
            Error::TableScope { kind, .. } => kind,
            Error::Excel(e) => {
                use engine_core::office::Error as O;
                match e {
                    O::Unsupported | O::NotInstalled(_) => "no_excel",
                    O::Busy(_) => "excel_busy",
                    O::Stuck(_) => "excel_stuck",
                    O::Cancelled => "cancelled",
                    O::Script(_) | O::Io(_) => "excel_failed",
                }
            }
            Error::NoFormulas => "cannot_recalc_format",
            Error::NoPages | Error::Macros { pages: true } => "cannot_print_format",
            Error::Macros { pages: false } => "cannot_recalc_format",
            Error::BadPages { .. } => "bad_pages",
            Error::RenderFailed => "render_failed",
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::NotSpreadsheet => write!(f, "这不是表格文件"),
            Error::Damaged { part } => write!(
                f,
                "表格文件坏了（{part}读不了），请在 Excel 里打开后另存一份"
            ),
            Error::Locked => write!(f, "这份表格加了打开密码，请先去掉密码"),
            Error::TooLarge { limit_mb } => write!(f, "表格文件太大（超过 {limit_mb} MB）"),
            // 好几张表时没写 sheet
            Error::NoSheet { name, have } if name.is_empty() && have.len() > 1 => {
                const SHOWN: usize = 10;
                write!(
                    f,
                    "有 {} 张表，写 sheet 指明哪一张（{}{}）",
                    have.len(),
                    have[..have.len().min(SHOWN)].join("、"),
                    if have.len() > SHOWN { "……" } else { "" }
                )
            }
            Error::NoSheet { name, have } => {
                write!(f, "没有叫「{name}」的表（有：{}）", have.join("、"))
            }
            Error::BadAddress { text } => write!(
                f,
                "「{text}」不是格子、行号或区域的写法（写 B3、3-200、A1:F200 这样的）"
            ),
            Error::NoColumn { name, have } => {
                if have.is_empty() {
                    write!(
                        f,
                        "没有「{name}」这一列（这张表猜不出表头，写列字母，或用 header_row 指定表头行）"
                    )
                } else {
                    write!(f, "没有「{name}」这一列（表头有：{}）", have.join("、"))
                }
            }
            Error::BadCondition { text } => write!(f, "条件写得不对：{text}"),
            Error::UnknownEncoding => {
                write!(f, "认不出 CSV 的文字编码，请指定编码（如 gbk、big5）")
            }
            Error::BadEncodingName(name) => {
                let name: String = name.chars().take(40).collect();
                write!(
                    f,
                    "不认识编码「{name}」（写 gbk、big5、utf-8、utf-16le 这样的）"
                )
            }
            Error::WebPage => write!(
                f,
                "这其实是网页（HTML），不是表格文件，请用读网页的工具读它，或在 Excel 里打开后另存成 .xlsx"
            ),
            Error::NumbersMissing => write!(
                f,
                "这台 Mac 没装 Numbers，读不了 .numbers 文件，请在 Numbers 里导出成 .xlsx"
            ),
            Error::NumbersFailed(why) => write!(
                f,
                "借 Numbers 把它导出成 .xlsx 没成功（{why}），请在 Numbers 里导出成 .xlsx"
            ),
            Error::Unsupported { what } => write!(f, "还不支持{what}"),
            Error::ReadOnlyFormat => write!(f, "这种表格只能读，请另存为 .xlsx 再改"),
            Error::InvalidEdit(reason) => write!(f, "改动参数有误（{reason}）"),
            Error::CsvBroken => write!(
                f,
                "CSV 有没闭合的引号或不完整的字符，分不清格子的边界，改不了；请在 Excel 里打开后另存一份"
            ),
            Error::VerifyFailed => write!(f, "新文件与预期改动不一致，未交付文件"),
            Error::Cancelled => write!(f, "已取消"),
            Error::CsvNoFormat => write!(
                f,
                "CSV、TSV 是纯文字，存不了格式（数字格式、字体、颜色、列宽、冻结）；请先另存成 .xlsx，或用 excel_create 建一份 .xlsx 再设格式"
            ),
            Error::TableScope { text, .. } => write!(f, "{text}"),
            Error::Excel(e) => {
                let e = e.to_string();
                write!(f, "{}", e.trim_end_matches('。'))
            }
            Error::NoFormulas => write!(
                f,
                "这种文件里没有公式（CSV、TSV 是纯文字），不用借 Excel 重算；Numbers 请先导出成 .xlsx"
            ),
            Error::NoPages => write!(
                f,
                "这种文件排不了打印页（认 .xlsx、.xlsm、.xls、.xlsb、.ods）"
            ),
            Error::Macros { .. } => write!(
                f,
                "这份文件带宏（VBA、Excel 4.0 宏表或对话框表），交给 Excel 会运行宏或弹提示，不借 Excel；请用户另存成不带宏的 .xlsx"
            ),
            Error::BadPages { text } => write!(f, "{text}"),
            Error::RenderFailed => write!(f, "Excel 导出的页画不出页图"),
            Error::NoTable { name, have, many } => {
                if *many {
                    write!(
                        f,
                        "几张表上都有叫「{name}」的透视表（{}），用 sheet 指定哪张表",
                        have.join("、")
                    )
                } else if have.is_empty() {
                    write!(
                        f,
                        "没有叫「{name}」的表格对象或透视表（这份表格里一个都没有）"
                    )
                } else {
                    write!(
                        f,
                        "没有叫「{name}」的表格对象或透视表（有：{}）",
                        have.join("、")
                    )
                }
            }
        }
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;
