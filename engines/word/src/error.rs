//! 错误。App 按种类分辨（`kind()`，和工具清单里的错误种类同名）；`Display` 是一句简短中文，不带文件路径。

use std::fmt;

use serde::Serialize;

/// 认出来的文件格式（`sniff`）。只看文件头和压缩包里的部件名，不保证文件完好。JSON 里是 `docx`、`pages`……
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Format {
    /// Word 2007 起的格式：.docx，也包括 .docm、.dotx、.dotm
    Docx,
    /// 加了打开密码的 Word 文件（加密后是 OLE 复合文档，里面是 `EncryptedPackage`）
    Encrypted,
    /// Word 97–2003 的 .doc
    Doc,
    Rtf,
    /// OpenDocument 文字（.odt）
    Odt,
    /// Pages 文稿（单个文件的那种）
    Pages,
    /// 别的压缩包（Excel、PowerPoint、EPUB……）
    OtherZip,
    /// 认不出，包括坏得认不出的压缩包
    Unknown,
}

impl Format {
    /// 给人看的名字
    pub fn label(self) -> &'static str {
        match self {
            Format::Docx => "Word 文档",
            Format::Encrypted => "加了密码的 Word 文件",
            Format::Doc => ".doc（Word 97–2003）",
            Format::Rtf => "RTF",
            Format::Odt => ".odt（OpenDocument 文字）",
            Format::Pages => "Pages 文稿",
            Format::OtherZip => "别的压缩包",
            Format::Unknown => "认不出的文件",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
#[non_exhaustive]
pub enum Error {
    /// 不是 Word 文件（.docx）；`found` 是认出来的格式，旧格式只能读文字
    NotDocx { found: Format },
    /// 压缩包或其中的 XML 坏了。`part` 是包里的部件名（不是文件路径），`detail` 是解析器的原话，只进日志
    Damaged {
        part: Option<String>,
        detail: String,
    },
    /// 加了打开密码
    Locked,
    /// 读不了 App 给的本机文件（不存在、没权限）；内容是系统的原话，只进日志
    File(String),
    /// 文档缺少要用的部件（包内路径）
    Missing(String),
    /// 排版规范、计划或要改的样式不合格（计划要的样式文档里没有、也建不了；`word_style` 找不到样式）；内容是一句中文说明
    BadSpec(String),
    /// 这个版本或这台机器做不到；内容是一句中文说明
    Unsupported(String),
    /// 要借的 App 这台 Mac 没装（如读 Pages 文稿要 Pages）
    AppMissing(&'static str),
    /// 用户没给控制那个 App 的权限（系统设置 → 隐私与安全性 → 自动化）
    AutomationDenied(&'static str),
    /// 借系统或别的 App 做的事没在时限内做完；内容是做的什么
    Timeout(&'static str),
    /// 两次等 Word 打开副本都超时。
    WordOpenTimeout,
    /// 段落编号超出、范围写法不对；内容是一句中文说明（「没有第 900 段：正文一共 655 段」）
    BadRange(String),
    /// 中性文档或 Markdown 不合格：引用的图片没给、图片格式认不出、标题级别不对……；内容是一句中文说明
    BadDoc(String),
    /// 写出的文件独立核对不过，没有交出文件；内容是哪里不对，只进日志
    VerifyFailed(String),
    /// 润色：段落编号处的开头和交来的 `starts_with` 对不上；内容是一句中文说明
    ParaMismatch(String),
    /// 润色：这一段（或这一处）不能改；内容是一句中文说明，写清原因
    NotEditable(String),
    /// LaTeX 写不成 Word 公式：`at` 是出错处在输入里第几个字（Unicode 字符，从 0 起；自查读回对不上时没有），
    /// `what` 是一句中文
    BadLatex { at: Option<usize>, what: String },
    /// 参数不对（修订的作者太长、有控制字符，时间写法不对）；内容是一句中文说明
    BadArgs(String),
    /// 要接受、拒绝修订，可文档里没有修订
    NoRevisions,
    /// 图片用不了（`word_image`）：认不出、坏了、太大，或是转不了的（EMF、WMF、PDF，非 Mac 上的 HEIC、AVIF）；
    /// 内容是一句中文说明
    BadImage(String),
    /// 借本机 Word 没成功（`docs/decisions.md`「借本机 Word 和 Pages」）：一直被别的调用占着（`word_busy`）、卡在对话框上没做完
    /// （`word_stuck`）、打不开这份副本或没导出来（`word_failed`）。没装、没权限、取消照 `AppMissing`、`AutomationDenied`、`Cancelled` 报
    Word(engine_core::office::Error),
    /// 读回两份文件时受影响的那一份。
    ReadbackInput {
        role: &'static str,
        source: Box<Error>,
    },
    /// App 取消了
    Cancelled,
    /// 引擎自己的错（写内存里的压缩包失败之类），不该出现
    Internal(String),
}

impl Error {
    /// 错误种类，和工具清单里 `errors[].kind` 同名
    pub fn kind(&self) -> &'static str {
        match self {
            Error::NotDocx { .. } => "not_docx",
            Error::Damaged { .. } | Error::Missing(_) => "damaged",
            Error::Locked => "locked",
            Error::File(_) => "file",
            Error::BadSpec(_) => "bad_spec",
            Error::Unsupported(_) => "unsupported",
            Error::AppMissing(_) => "app_missing",
            Error::AutomationDenied(_) => "automation_denied",
            Error::Timeout(_) => "timeout",
            Error::WordOpenTimeout => "word_stuck",
            Error::BadRange(_) => "bad_range",
            Error::BadDoc(_) => "bad_doc",
            Error::VerifyFailed(_) => "verify_failed",
            Error::ParaMismatch(_) => "para_mismatch",
            Error::NotEditable(_) => "not_editable",
            Error::BadLatex { .. } => "bad_latex",
            Error::BadArgs(_) => "bad_args",
            Error::NoRevisions => "no_revisions",
            Error::BadImage(_) => "bad_image",
            Error::Word(e) => match e {
                engine_core::office::Error::Busy(_) => "word_busy",
                engine_core::office::Error::Stuck(_) => "word_stuck",
                _ => "word_failed",
            },
            Error::ReadbackInput { source, .. } => source.kind(),
            Error::Cancelled => "cancelled",
            Error::Internal(_) => "internal",
        }
    }

    /// 给模型的下一步（工具包交出错误时用；工具清单里的 `errors[].hint` 是同一件事的通用说法）
    pub fn hint(&self) -> &'static str {
        match self {
            Error::NotDocx { .. } => {
                "这不是 Word 文件：PDF 用 pdf_read，表格用 excel_read，幻灯片请用户导出成 PDF 再用 pdf_read，网页用 web_extract，别的文字文件用 txt_read。"
            }
            Error::Damaged { .. } | Error::Missing(_) => {
                "告诉用户文件坏了，请在 Word 里打开、另存一份再给你。"
            }
            Error::Locked => "请用户在 Word 里去掉打开密码、另存一份再给你。",
            Error::File(_) => "确认路径对、文件还在、App 允许读它。",
            Error::BadSpec(_) => {
                "照出错处改规范、计划或样式；字段表见 engine describe word_format（或 word_style），段落编号对不上就重新 word_read 那一段。"
            }
            Error::Unsupported(_) => "请在 Word 里另存为普通 .docx 再改。",
            Error::AppMissing(_) => "请用户在 Pages 里把文稿导出成 Word（.docx）再给你。",
            Error::AutomationDenied(_) => {
                "请用户在「系统设置 → 隐私与安全性 → 自动化」里允许，再试一次。"
            }
            Error::Timeout(_) => {
                "请用户看一眼那个 App 是不是弹了对话框（比如要密码），关掉后再试。"
            }
            Error::BadRange(_) => "先用 word_outline 看一共几段、几条，再照它改范围。",
            Error::BadDoc(_) => {
                "照出错处改 markdown 或 doc；doc 的写法见 engine describe word_create，拿不准就改用 markdown。"
            }
            Error::VerifyFailed(_) => {
                "告诉用户引擎没能写出核对得过的文件，这次没有交出文件；可以换个写法再试。"
            }
            Error::ParaMismatch(_) => {
                "文件变了或编号记错了：重新 word_read 那几段，照新的编号和开头再改。"
            }
            Error::NotEditable(_) => {
                "换一段改，或者把不能动的那几个字（引文、域、制表符、换行）原样留着再改；实在要改请用户在 Word 里改。"
            }
            Error::BadLatex { .. } => {
                "照出错处改 LaTeX 再试：只认论文常见的写法（\\frac、\\sqrt、上下标、\\sum、\\int、\\left…\\right、matrix、cases、aligned……），不认的命令换成认的，正文用 \\text{…}。"
            }
            Error::BadArgs(_) => "照说明改参数再试。",
            Error::NoRevisions => "文档里没有修订，不用接受或拒绝；要改字用 word_edit。",
            Error::BadImage(_) => "照原因换一张图，或先另存成 PNG 再交来。",
            Error::Word(engine_core::office::Error::Busy(_)) => "过一会儿再试。",
            Error::WordOpenTimeout | Error::Word(engine_core::office::Error::Stuck(_)) => {
                "请用户切到 Word 看看，有对话框就关掉再试；文档很大时多等一会儿再试，别连着重试。"
            }
            Error::Word(_) => {
                "照错误里的原因处理：Word 打不开这份文件时请用户在 Word 里打开看看（可能要修复、要密码）；别的过一会儿再试。"
            }
            Error::ReadbackInput { source, .. } => source.hint(),
            Error::Cancelled => "用户取消了，不用重试。",
            Error::Internal(_) => "告诉用户引擎出了错，可以再试一次。",
        }
    }

    /// 换个参数、稍后再试有没有用
    pub fn retry(&self) -> bool {
        if let Error::ReadbackInput { source, .. } = self {
            return source.retry();
        }
        matches!(
            self,
            Error::BadRange(_)
                | Error::BadDoc(_)
                | Error::ParaMismatch(_)
                | Error::NotEditable(_)
                | Error::BadLatex { .. }
                | Error::BadArgs(_)
                | Error::AutomationDenied(_)
                | Error::Timeout(_)
                | Error::WordOpenTimeout
                | Error::Word(_)
                | Error::Internal(_)
        )
    }

    /// 解析器或系统的原话（`Damaged`、`File`、`Internal` 有），写日志用，不给用户看
    pub fn detail(&self) -> Option<&str> {
        match self {
            Error::Damaged { detail, .. }
            | Error::Internal(detail)
            | Error::File(detail)
            | Error::VerifyFailed(detail) => Some(detail),
            Error::ReadbackInput { source, .. } => source.detail(),
            _ => None,
        }
    }

    pub(crate) fn damaged(detail: impl fmt::Display) -> Self {
        Error::Damaged {
            part: None,
            detail: detail.to_string(),
        }
    }

    /// 给还没写部件名的 `Damaged` 补上部件名
    pub fn in_part(self, name: &str) -> Self {
        match self {
            Error::Damaged { part: None, detail } => Error::Damaged {
                part: Some(name.to_string()),
                detail,
            },
            e => e,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::NotDocx { found } => f.write_str(match found {
                Format::Doc => "这是旧版 Word 文件（.doc），只能读文字",
                Format::Rtf => "这是 RTF 文件，只能读文字",
                Format::Odt => "这是 OpenDocument 文字文件（.odt），只能读文字",
                Format::Pages => "这是 Pages 文稿，只能读文字",
                Format::OtherZip => "不是 Word 文件：压缩包里没有 Word 正文",
                _ => "不是 Word 文件（.docx）",
            }),
            Error::Damaged { part: Some(p), .. } => write!(f, "文件损坏：{p} 读不出来"),
            Error::Damaged { part: None, .. } => f.write_str("文件损坏：压缩包读不出来"),
            Error::Locked => f.write_str("这份 Word 文件加了打开密码，打不开"),
            Error::File(_) => f.write_str("读不了这个文件：不存在，或者没有权限"),
            Error::Missing(p) => write!(f, "文档缺少部件：{p}"),
            Error::BadSpec(why) => write!(f, "排版设置有误：{why}"),
            Error::Unsupported(why) => f.write_str(why),
            Error::AppMissing(app) => write!(f, "这台 Mac 没装 {app}"),
            Error::AutomationDenied(app) => write!(
                f,
                "没有控制 {app} 的权限：请在「系统设置 → 隐私与安全性 → 自动化」里允许"
            ),
            Error::Timeout(what) => write!(f, "{what}没在时限内做完"),
            Error::WordOpenTimeout => f.write_str("Word 一分钟内没打开副本（可能停在对话框上）"),
            Error::BadRange(what) => f.write_str(what),
            Error::BadDoc(why) => write!(f, "文档内容不对：{why}"),
            Error::VerifyFailed(_) => f.write_str("写出的文件核对不过，没有交出文件"),
            Error::ParaMismatch(why) | Error::NotEditable(why) => f.write_str(why),
            Error::BadLatex { at: Some(at), what } => {
                write!(f, "LaTeX 写不成公式：第 {} 个字，{what}", at + 1)
            }
            Error::BadLatex { at: None, what } => write!(f, "LaTeX 写不成公式：{what}"),
            Error::BadArgs(why) => f.write_str(why),
            Error::NoRevisions => f.write_str("文档里没有修订"),
            Error::BadImage(why) => f.write_str(why),
            Error::Word(e) => f.write_str(e.to_string().trim_end_matches('。')),
            Error::ReadbackInput { role, source } => match source.as_ref() {
                Error::Damaged { .. } | Error::Missing(_) => write!(f, "{role}损坏，读不出来"),
                _ => write!(f, "{role}读不出来，{source}"),
            },
            Error::Cancelled => f.write_str("取消了"),
            Error::Internal(_) => f.write_str("引擎内部出错"),
        }
    }
}

impl std::error::Error for Error {}

/// serde 读 JSON 参数出错的原文，去掉「at line … column …」（交给模型的只要哪个字段、错在哪）
pub fn json_why(error: &serde_json::Error) -> String {
    let mut text = error.to_string();
    if error.line() > 0
        && let Some(at) = text.rfind(" at line ")
    {
        text.truncate(at);
    }
    text
}

impl From<engine_core::Cancelled> for Error {
    fn from(_: engine_core::Cancelled) -> Error {
        Error::Cancelled
    }
}

pub type Result<T> = std::result::Result<T, Error>;
