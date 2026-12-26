//! 借本机 Excel（engine-core 的槽位，`core/docs/design.md` §13；本引擎的用法见 `docs/design.md` §10）：
//! 把一份副本全量重算后另存成 .xlsx（读回算好的值），或按表导出 PDF（出页图）。原文件不改。
//!
//! 交给 Excel 的副本先处理过（`docs/decisions.md`「借本机 Excel」）：.xlsx、.xlsm 去掉 VBA 工程（只要值和版式，宏从不运行）、
//! 去掉计算链、要求打开时全量重算（坏了的计算链会让 Excel 弹修复框），外部链接不更新、数据连接不刷新；
//! 外链图片这类改指不存在的文件（`office::without_remote`，.xlsb 也做）；.xls、.ods 原样交。有 Excel 4.0 宏表、对话框表的，带 VBA 的 .xls、.xlsb 不借。
//! CSV、Numbers、Excel 2003 XML 不借。

#[cfg(feature = "samples")]
mod fake;

use crate::pkg::{CONTENT_TYPES, Package, Repack, rels_of, repack};
use crate::{Error, Format, Open, Result, sniff};
use std::borrow::Cow;

/// 借谁：本机的 Excel，或测试用的假 Excel（只会数字、格子、四则和 SUM；每张表排一页）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Office {
    #[default]
    Excel,
    #[cfg(feature = "samples")]
    Fake,
}

/// 全量重算一份副本，交回 Excel 另存的 .xlsx 字节（算好的值在里面）。`fresh` 是这一批引擎新建或改过、
/// 要 Excel 刷新的透视缓存部件（`fresh_caches`）；别的缓存一律不刷新。
pub(crate) fn recalc(
    office: Office,
    bytes: &[u8],
    open: &Open<'_>,
    fresh: &[String],
) -> Result<Vec<u8>> {
    let (ext, copy) = prepared(bytes, open, false, fresh)?;
    match office {
        Office::Excel => excel::recalc(ext, &copy, open),
        #[cfg(feature = "samples")]
        Office::Fake => fake::recalc(&copy, open),
    }
}

/// 先重算，再把 `sheets` 里每张表各导出一份 PDF（照它自己的打印设置）。没导出来的表交 `None`
/// （空表也是这样；是不是导出失败由调用方按表里有没有东西判断）。找不到表、写出的读不回来直接报错。
pub(crate) fn print(
    office: Office,
    bytes: &[u8],
    open: &Open<'_>,
    sheets: &[String],
) -> Result<Vec<Option<Vec<u8>>>> {
    let (ext, copy) = prepared(bytes, open, true, &[])?;
    match office {
        Office::Excel => excel::print(ext, &copy, open, sheets),
        #[cfg(feature = "samples")]
        Office::Fake => fake::print(&copy, open, sheets),
    }
}

/// 只给验收用（`tests/office_xlsm.rs`、`tests/office_wrap.rs`，`docs/decisions.md`「借本机 Excel」）：副本原样（不去掉宏、不去计算链）交给
/// 本机 Excel 打开，在原处存一遍，交回存过的字节。宏照槽位的规矩强制禁用；要修复、弹提示时 Excel 卡在框上，
/// 到时限（两分钟）报错。
#[cfg(feature = "samples")]
pub fn saved_as_is(bytes: &[u8], ext: &str) -> Result<Vec<u8>> {
    excel::saved_as_is(ext, bytes)
}

/// 借不了 Excel 的格式先挡掉（在读整份之前：Numbers 读一次要开 Numbers）。
pub(crate) fn check_format(bytes: &[u8], open: &Open<'_>, pages: bool) -> Result<()> {
    match sniff(bytes, open.name)? {
        Format::Csv | Format::Numbers | Format::Xml2003 => Err(if pages {
            Error::NoPages
        } else {
            Error::NoFormulas
        }),
        _ => Ok(()),
    }
}

/// 交给 Excel 的扩展名和字节。带着交给 Excel 会运行或弹提示的宏的不借（`Error::Macros`）。
fn prepared<'a>(
    bytes: &'a [u8],
    open: &Open<'_>,
    pages: bool,
    fresh: &[String],
) -> Result<(&'static str, Cow<'a, [u8]>)> {
    check_format(bytes, open, pages)?;
    let format = sniff(bytes, open.name)?;
    let ext = match format {
        Format::Xlsx | Format::Xlsm => {
            return Ok(("xlsx", Cow::Owned(for_excel(bytes, open, pages, fresh)?)));
        }
        Format::Xls => "xls",
        Format::Xlsb => "xlsb",
        _ => "ods",
    };
    // .xls、.xlsb 是二进制的，去不掉宏：带宏的不借。.ods 的宏（StarBasic）Excel 不认
    if old_macros(bytes, format, open)? {
        return Err(Error::Macros { pages });
    }
    if format == Format::Xlsb {
        let pkg = Package::open(bytes, open.limits.max_part)?;
        let mut job = Repack::default();
        without_remote(&pkg, &mut job)?;
        if !job.replaced.is_empty() {
            return Ok((ext, Cow::Owned(repack(bytes, job, open.cancel)?)));
        }
    }
    Ok((ext, Cow::Borrowed(bytes)))
}

/// 交给 Excel 的副本不去取外面的东西：各份关系部件里的外链图片这类改指不存在的文件。
fn without_remote(pkg: &Package<'_>, job: &mut Repack) -> Result<()> {
    for name in &pkg.names {
        if !name.to_ascii_lowercase().ends_with(".rels") {
            continue;
        }
        let xml = match job.replaced.get(name) {
            Some(xml) => xml.clone(),
            None => pkg.read(name)?.ok_or_else(crate::pkg::damaged)?,
        };
        if let Some(xml) = engine_core::office::without_remote(&xml) {
            job.replaced.insert(name.clone(), xml);
        }
    }
    Ok(())
}

/// .xls、.xlsb 里有没有宏：VBA 工程，或 Excel 4.0 宏表、对话框表。
fn old_macros(bytes: &[u8], format: Format, open: &Open<'_>) -> Result<bool> {
    let vba = match format {
        // OLE 目录里 VBA 工程的名字（UTF-16LE）
        Format::Xls => {
            let name: Vec<u8> = "_VBA_PROJECT_CUR"
                .encode_utf16()
                .flat_map(u16::to_le_bytes)
                .collect();
            bytes.windows(name.len()).any(|w| w == name.as_slice())
        }
        Format::Xlsb => zip::ZipArchive::new(std::io::Cursor::new(bytes))
            .map(|z| {
                z.file_names()
                    .any(|n| n.is_ok_and(|n| n.to_ascii_lowercase().ends_with("vbaproject.bin")))
            })
            .unwrap_or(false),
        _ => return Ok(false),
    };
    if vba {
        return Ok(true);
    }
    let book = crate::Book::open(bytes, open)?;
    Ok(book
        .sheets
        .iter()
        .any(|s| matches!(s.kind, crate::SheetKind::Macro | crate::SheetKind::Dialog)))
}

const PLAIN_MAIN: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml";
/// 带宏的、模板的主部件类型：副本一律存成 .xlsx，改成普通工作簿的（模板会被 Excel 当成新文档打开，名字对不上）。
const OTHER_MAINS: [&str; 3] = [
    "application/vnd.ms-excel.sheet.macroEnabled.main+xml",
    "application/vnd.openxmlformats-officedocument.spreadsheetml.template.main+xml",
    "application/vnd.ms-excel.template.macroEnabled.main+xml",
];

/// .xlsx、.xlsm 的副本：去掉计算链、打开时全量重算；去掉 VBA 工程，主部件改成普通工作簿的类型；
/// 外部链接不更新、数据连接和透视缓存打开时不刷新（不联网、不弹提示）；只有 `fresh` 里、数据源在本工作簿的
/// 透视缓存留着刷新。有 Excel 4.0 宏表、对话框表的不借。
fn for_excel(bytes: &[u8], open: &Open<'_>, pages: bool, fresh: &[String]) -> Result<Vec<u8>> {
    let pkg = Package::open(bytes, open.limits.max_part)?;
    if pkg.names.iter().any(|n| {
        let low = n.to_ascii_lowercase();
        low.contains("macrosheets/") || low.contains("dialogsheets/")
    }) {
        return Err(Error::Macros { pages });
    }
    let wb = pkg.workbook_path()?;
    let wb_rels = rels_of(&wb);
    let mut job = Repack::default();
    let rels = pkg.rels(&wb)?;
    let original = pkg.read(&wb)?.ok_or_else(crate::pkg::damaged)?;
    let mut workbook = without_file_sharing(&crate::edit::ooxml::recalc(&original));
    if rels.iter().any(|r| r.kind == "externalLink") {
        workbook = links_never_update(&workbook);
    }
    job.replaced.insert(wb.clone(), workbook);
    let gone: Vec<_> = rels
        .iter()
        .filter(|r| !r.external && matches!(r.kind.as_str(), "calcChain" | "vbaProject"))
        .collect();
    if !gone.is_empty() {
        let xml = pkg.read(&wb_rels)?.ok_or_else(crate::pkg::damaged)?;
        let xml = without_tags(&xml, "Relationship", "Id", |id| {
            gone.iter().any(|r| r.id == id)
        });
        job.replaced.insert(wb_rels.clone(), xml);
        for r in &gone {
            for part in [r.target.clone(), rels_of(&r.target)] {
                if let Some(name) = pkg.actual(&part) {
                    job.removed.insert(name);
                }
            }
        }
    }
    for name in &pkg.names {
        let low = name.to_ascii_lowercase();
        // 没挂在关系上的宏部件也去掉（Excel 按名字认得出）
        if low.ends_with("vbaproject.bin") || low.ends_with("vbaprojectsignature.bin") {
            job.removed.insert(name.clone());
        } else if low.ends_with("connections.xml")
            || low.contains("querytables/")
            || low.contains("pivotcachedefinition")
        {
            if job.replaced.contains_key(name) {
                continue;
            }
            if let Some(xml) = pkg.read(name)? {
                // 这一批新建、改过的透视缓存，数据源在本工作簿里的留着「打开时刷新」：只在本机算，`recalc`
                // 才读得到刷新后的透视表。原来就设着刷新的照旧关掉：刷新出来更大会弹「是否替换」框
                if low.contains("pivotcachedefinition")
                    && fresh.iter().any(|f| f.eq_ignore_ascii_case(name))
                    && local_pivot_cache(&xml, &original)
                {
                    continue;
                }
                let quiet = no_refresh_on_load(&xml);
                if quiet != xml {
                    job.replaced.insert(name.clone(), quiet);
                }
            }
        }
    }
    without_remote(&pkg, &mut job)?;
    let mut types = pkg.content_types()?;
    for main in OTHER_MAINS {
        types = types.replace(main, PLAIN_MAIN);
    }
    let removed = &job.removed;
    types = without_tags(&types, "Override", "PartName", |part| {
        let part = part.trim_start_matches('/');
        removed.iter().any(|r| r.eq_ignore_ascii_case(part))
    });
    job.replaced.insert(CONTENT_TYPES.into(), types);
    repack(bytes, job, open.cancel)
}

/// `<name` 元素开头的位置（`<Relationships` 这类更长的名字不算）。
fn find_tag(xml: &str, name: &str, from: usize) -> Option<usize> {
    let open = format!("<{name}");
    let mut at = from;
    while let Some(i) = xml[at..].find(&open) {
        let i = at + i;
        let next = xml[i + open.len()..].chars().next();
        if next.is_some_and(|c| c.is_whitespace() || c == '/' || c == '>') {
            return Some(i);
        }
        at = i + open.len();
    }
    None
}

/// 开始标签里一个属性的值（单双引号都认）。
fn value_of<'a>(tag: &'a str, attr: &str) -> Option<&'a str> {
    let mut from = 0;
    while let Some(i) = tag[from..].find(attr) {
        let i = from + i;
        from = i + attr.len();
        if !tag[..i].ends_with(char::is_whitespace) {
            continue;
        }
        let Some(rest) = tag[from..].trim_start().strip_prefix('=') else {
            continue;
        };
        let rest = rest.trim_start();
        let q = rest.chars().next()?;
        if q == '"' || q == '\'' {
            let body = &rest[1..];
            return body.find(q).map(|e| &body[..e]);
        }
    }
    None
}

/// 去掉 `name` 元素里属性 `attr` 的值让 `drop` 说要去掉的那几条（关系、内容类型的一条）。
/// 自闭合的、带结束标签的都认。
fn without_tags(xml: &str, name: &str, attr: &str, drop: impl Fn(&str) -> bool) -> String {
    let close = format!("</{name}>");
    let mut out = String::with_capacity(xml.len());
    let mut done = 0;
    while let Some(at) = find_tag(xml, name, done) {
        let Some(gt) = xml[at..].find('>').map(|g| at + g) else {
            break;
        };
        let start = &xml[at..=gt];
        let end = if start.ends_with("/>") {
            gt + 1
        } else {
            xml[gt..]
                .find(&close)
                .map_or(gt + 1, |c| gt + c + close.len())
        };
        out.push_str(&xml[done..at]);
        if !value_of(start, attr).is_some_and(&drop) {
            out.push_str(&xml[at..end]);
        }
        done = end;
    }
    out.push_str(&xml[done..]);
    out
}

/// 去掉 `fileSharing`（修改权限密码、建议只读）：Excel 打开时会为它弹框问密码或问只读。只动交给 Excel 的副本。
/// 带命名空间前缀的（`<x:fileSharing`）也认。
fn without_file_sharing(xml: &str) -> String {
    let mut from = 0;
    while let Some(i) = xml[from..].find("fileSharing") {
        let i = from + i;
        from = i + "fileSharing".len();
        let Some(lt) = xml[..i].rfind('<') else {
            continue;
        };
        let prefix = &xml[lt + 1..i];
        if !(prefix.is_empty()
            || prefix.strip_suffix(':').is_some_and(|p| {
                !p.is_empty() && !p.contains(|c: char| c.is_whitespace() || c == '/' || c == '>')
            }))
        {
            continue;
        }
        if !xml[from..].starts_with(|c: char| c.is_whitespace() || c == '/' || c == '>') {
            continue;
        }
        let Some(gt) = xml[i..].find('>').map(|g| i + g) else {
            break;
        };
        let end = if xml[..=gt].ends_with("/>") {
            gt + 1
        } else {
            let close = format!("</{prefix}fileSharing>");
            match xml[gt..].find(&close) {
                Some(c) => gt + c + close.len(),
                None => break,
            }
        };
        return format!("{}{}", &xml[..lt], &xml[end..]);
    }
    xml.to_string()
}

/// 工作簿打开时不更新外部链接（`workbookPr` 的 `updateLinks="never"`）：不联网、不弹「更新链接」。
fn links_never_update(xml: &str) -> String {
    if let Some(at) = find_tag(xml, "workbookPr", 0) {
        let Some(gt) = xml[at..].find('>').map(|g| at + g) else {
            return xml.to_string();
        };
        let tag = &xml[at..=gt];
        let tag = match value_of(tag, "updateLinks") {
            Some(v) => tag
                .replacen(&format!("updateLinks=\"{v}\""), "updateLinks=\"never\"", 1)
                .replacen(&format!("updateLinks='{v}'"), "updateLinks=\"never\"", 1),
            None => tag.replacen("<workbookPr", "<workbookPr updateLinks=\"never\"", 1),
        };
        return format!("{}{tag}{}", &xml[..at], &xml[gt + 1..]);
    }
    // 没有 workbookPr：照 CT_Workbook 的先后，放在 fileVersion、fileSharing 后面
    let after = |name: &str| -> Option<usize> {
        let at = find_tag(xml, name, 0)?;
        let gt = at + xml[at..].find('>')?;
        if xml[..=gt].ends_with("/>") {
            Some(gt + 1)
        } else {
            let close = format!("</{name}>");
            xml[gt..].find(&close).map(|c| gt + c + close.len())
        }
    };
    let Some(at) = after("fileSharing")
        .or_else(|| after("fileVersion"))
        .or_else(|| {
            find_tag(xml, "workbook", 0).and_then(|a| xml[a..].find('>').map(|g| a + g + 1))
        })
    else {
        return xml.to_string();
    };
    format!(
        "{}<workbookPr updateLinks=\"never\"/>{}",
        &xml[..at],
        &xml[at..]
    )
}

/// 透视缓存的数据源是本工作簿里的格子（`cacheSource type="worksheet"`，`worksheetSource` 不指外部的工作簿；
/// 数据源是定义的名称时，名称的公式里没有外部引用 `[1]表!…`）。`workbook` 是工作簿部件。
fn local_pivot_cache(xml: &str, workbook: &str) -> bool {
    let Some(root) = crate::xml::patch::parse(xml) else {
        return false;
    };
    let Some(src) = root.child("cacheSource") else {
        return false;
    };
    let Some(w) = src.child("worksheetSource") else {
        return false;
    };
    if src.attr("type").unwrap_or("worksheet") != "worksheet"
        || w.attrs.iter().any(|(k, _)| k.ends_with(":id") || k == "id")
    {
        return false;
    }
    match w.attr("name") {
        Some(n) => !defined_formulas(workbook, n)
            .iter()
            .any(|f| f.contains('[')),
        None => true,
    }
}

/// 工作簿里叫 `name` 的定义的名称的公式（不分大小写）。
fn defined_formulas(workbook: &str, name: &str) -> Vec<String> {
    let Some(root) = crate::xml::patch::parse(workbook) else {
        return vec![];
    };
    root.child("definedNames")
        .map(|d| {
            d.kids("definedName")
                .filter(|x| {
                    x.attr("name")
                        .is_some_and(|n| n.to_lowercase() == name.to_lowercase())
                })
                .map(|x| x.text(workbook))
                .collect()
        })
        .unwrap_or_default()
}

/// 新文件里这一批引擎新建或改过、设成打开时刷新的透视缓存部件：原文件里没有，或字节变了；缓存没变、
/// 用它的透视表变了也算（刚建好还没刷新过的，再改时缓存本来就是「打开时刷新」）。
pub(crate) fn fresh_caches(old: &[u8], new: &[u8], open: &Open<'_>) -> Vec<String> {
    let max = open.limits.max_part;
    let (Ok(a), Ok(b)) = (Package::open(old, max), Package::open(new, max)) else {
        return vec![];
    };
    let changed = |n: &str, now: &str| a.read(n).ok().flatten().is_none_or(|was| was != now);
    let mut used = std::collections::HashSet::new();
    for n in &b.names {
        let low = n.to_ascii_lowercase();
        if !low.contains("pivottables/") || low.contains("_rels") {
            continue;
        }
        let now = b.read(n).ok().flatten().unwrap_or_default();
        if changed(n, &now) {
            let rels = b.rels(n).unwrap_or_default();
            used.extend(
                rels.iter()
                    .filter(|r| r.kind == "pivotCacheDefinition" && !r.external)
                    .map(|r| r.target.to_ascii_lowercase()),
            );
        }
    }
    b.names
        .iter()
        .filter(|n| {
            let low = n.to_ascii_lowercase();
            low.contains("pivotcachedefinition") && !low.contains("_rels")
        })
        .filter(|n| {
            let now = b.read(n).ok().flatten().unwrap_or_default();
            let flag = crate::xml::patch::parse(&now)
                .is_some_and(|r| matches!(r.attr("refreshOnLoad"), Some("1" | "true")));
            flag && (changed(n, &now) || used.contains(&n.to_ascii_lowercase()))
        })
        .cloned()
        .collect()
}

fn no_refresh_on_load(xml: &str) -> String {
    xml.replace("refreshOnLoad=\"1\"", "refreshOnLoad=\"0\"")
        .replace("refreshOnLoad=\"true\"", "refreshOnLoad=\"0\"")
        .replace("refreshOnLoad='1'", "refreshOnLoad=\"0\"")
        .replace("refreshOnLoad='true'", "refreshOnLoad=\"0\"")
}

/// 借不成的错误：取消照引擎自己的。
#[cfg(target_os = "macos")]
fn borrowed(e: engine_core::office::Error) -> Error {
    match e {
        engine_core::office::Error::Cancelled => Error::Cancelled,
        e => Error::Excel(e),
    }
}

#[cfg(target_os = "macos")]
mod excel {
    use super::borrowed;
    use crate::{Error, Open, Result};
    use engine_core::{Cancel, office};
    use std::time::Duration;

    /// 每段脚本的时限（脚本里的 `with timeout` 比它短一点）。
    const LIMIT: Duration = Duration::from_secs(300);

    /// 等这份副本出现在 Excel 里（最多一分钟），刷新要刷新的透视表，每张工作表算两遍（跨表引用按先后算不全时补一遍）。
    /// 打开时已经全量重算（.xlsx 要求了），.xls 这类靠这两遍。
    // 脚本打开的工作簿不照 refreshOnLoad 刷新透视表：这里逐张 `refresh table`，只刷缓存带「打开时刷新」的
    // （副本里只有这一轮新建、改过且数据源在本工作簿的留着它，见 `for_excel`）；不用 `refresh all`，免得连外部数据。
    const READY: &str = r#"on run argv
set bookName to item 1 of argv
tell application "Microsoft Excel"
with timeout of 280 seconds
repeat 300 times
if exists workbook bookName then exit repeat
delay 0.2
end repeat
if not (exists workbook bookName) then return "missing"
set b to workbook bookName
set n to count of worksheets of b
repeat with i from 1 to n
set k to count of pivot tables of worksheet i of b
repeat with j from 1 to k
set p to pivot table j of worksheet i of b
try
if refresh on file open of (pivot cache of p) then refresh table p
end try
end repeat
end repeat
repeat 2 times
repeat with i from 1 to n
calculate (worksheet i of b)
end repeat
end repeat
end timeout
end tell
return "ok"
end run"#;

    /// 另存成 .xlsx（Excel 里的这份随之改名），再按新名字不保存关掉。
    const SAVE: &str = r#"on run argv
set bookName to item 1 of argv
set outPath to item 2 of argv
set outName to item 3 of argv
tell application "Microsoft Excel"
with timeout of 280 seconds
save workbook as (workbook bookName) filename outPath file format workbook normal file format
close workbook outName saving no
end timeout
end tell
return "ok"
end run"#;

    /// 只留这一张表显示（隐藏的表不打印），整份导出 PDF。排不出页（空表）、导不出来都交 `failed`。
    // 只留这一张表看得见再存成 PDF（Excel 只导出看得见的表）。`visible` 是枚举，写 true / false 会报 -50；
    // 表要按序号取，`repeat with s in sheets` 拿到的引用同样会 -50。图表页在 `chart sheets` 里，另排一遍。
    const PRINT: &str = r#"on run argv
set bookName to item 1 of argv
set sheetName to item 2 of argv
set outPath to item 3 of argv
tell application "Microsoft Excel"
with timeout of 280 seconds
set b to workbook bookName
set n to count of sheets of b
set m to count of chart sheets of b
set found to false
repeat with i from 1 to n
if name of sheet i of b is sheetName then
set visible of sheet i of b to sheet visible
set found to true
end if
end repeat
repeat with i from 1 to m
if name of chart sheet i of b is sheetName then
set visible of chart sheet i of b to sheet visible
set found to true
end if
end repeat
if not found then return "missing"
repeat with i from 1 to n
if name of sheet i of b is not sheetName then set visible of sheet i of b to sheet hidden
end repeat
repeat with i from 1 to m
if name of chart sheet i of b is not sheetName then set visible of chart sheet i of b to sheet hidden
end repeat
try
save workbook as b filename outPath file format PDF file format
on error
return "failed"
end try
end timeout
end tell
return "ok"
end run"#;

    /// 等这份出现在 Excel 里（最多一分钟），照原样另存（.xlsm 存成带宏的，别的存成 .xlsx；刚打开时 Excel 还接不住另存，报 -1708：
    /// 隔一秒再试，最多半分钟），按新名字不保存关掉。
    #[cfg(feature = "samples")]
    const SAVE_AS_IS: &str = r#"on run argv
set bookName to item 1 of argv
set outPath to item 2 of argv
set outName to item 3 of argv
set withMacros to (item 4 of argv is "xlsm")
tell application "Microsoft Excel"
with timeout of 110 seconds
set found to false
repeat 300 times
try
if exists workbook bookName then
set found to true
exit repeat
end if
end try
delay 0.2
end repeat
if not found then return "missing"
set done to false
repeat 30 times
try
if withMacros then
save workbook as (workbook bookName) filename outPath file format macro enabled XML file format
else
save workbook as (workbook bookName) filename outPath file format workbook normal file format
end if
set done to true
exit repeat
end try
delay 1
end repeat
if not done then return "unsaved"
close workbook outName saving no
end timeout
end tell
return "ok"
end run"#;

    #[cfg(feature = "samples")]
    pub(super) fn saved_as_is(ext: &str, bytes: &[u8]) -> Result<Vec<u8>> {
        let cancel = Cancel::new();
        let mut slot = office::Slot::take(office::App::Excel, &cancel).map_err(borrowed)?;
        let path = slot.put(ext, bytes).map_err(borrowed)?;
        slot.open(&path).map_err(borrowed)?;
        let name = office::Slot::name(&path);
        let out = slot.reserve(ext);
        slot.renamed(&out);
        let out_name = office::Slot::name(&out);
        let args = [
            name.as_str(),
            &out.to_string_lossy(),
            out_name.as_str(),
            ext,
        ];
        match slot
            .script(SAVE_AS_IS, &args, Duration::from_secs(120))
            .map_err(borrowed)?
            .as_str()
        {
            "ok" => slot.read(&out).map_err(borrowed),
            _ => Err(Error::Excel(office::Error::Script(
                "Excel 没能打开这份文件。".into(),
            ))),
        }
    }

    fn ready(slot: &mut office::Slot, name: &str) -> Result<()> {
        match slot
            .script(READY, &[name], LIMIT)
            .map_err(borrowed)?
            .as_str()
        {
            "ok" => Ok(()),
            _ => Err(Error::Excel(office::Error::Script(
                "Excel 没能打开这份文件（可能要修复，或格式不认）：请用户在 Excel 里打开、另存一份再试。".into(),
            ))),
        }
    }

    fn take(open: &Open<'_>) -> Result<(office::Slot, Cancel)> {
        let cancel = open.cancel.cloned().unwrap_or_else(Cancel::new);
        let slot = office::Slot::take(office::App::Excel, &cancel).map_err(borrowed)?;
        Ok((slot, cancel))
    }

    pub(super) fn recalc(ext: &str, copy: &[u8], open: &Open<'_>) -> Result<Vec<u8>> {
        let (mut slot, _) = take(open)?;
        let path = slot.put(ext, copy).map_err(borrowed)?;
        slot.open(&path).map_err(borrowed)?;
        let name = office::Slot::name(&path);
        ready(&mut slot, &name)?;
        let out = slot.reserve("xlsx");
        slot.renamed(&out);
        let out_name = office::Slot::name(&out);
        slot.script(
            SAVE,
            &[name.as_str(), &out.to_string_lossy(), out_name.as_str()],
            LIMIT,
        )
        .map_err(borrowed)?;
        slot.read(&out).map_err(borrowed)
    }

    pub(super) fn print(
        ext: &str,
        copy: &[u8],
        open: &Open<'_>,
        sheets: &[String],
    ) -> Result<Vec<Option<Vec<u8>>>> {
        let (mut slot, cancel) = take(open)?;
        let path = slot.put(ext, copy).map_err(borrowed)?;
        slot.open(&path).map_err(borrowed)?;
        let name = office::Slot::name(&path);
        ready(&mut slot, &name)?;
        let mut out = Vec::with_capacity(sheets.len());
        for sheet in sheets {
            cancel.check()?;
            let pdf = slot.reserve("pdf");
            let done = slot
                .script(
                    PRINT,
                    &[name.as_str(), sheet.as_str(), &pdf.to_string_lossy()],
                    LIMIT,
                )
                .map_err(borrowed)?;
            out.push(match done.as_str() {
                "ok" if pdf.exists() => {
                    Some(slot.read(&pdf).map_err(borrowed)?).filter(|b| !b.is_empty())
                }
                "ok" | "failed" => None,
                _ => {
                    return Err(Error::Excel(office::Error::Script(format!(
                        "Excel 打开的这份文件里找不到「{sheet}」。"
                    ))));
                }
            });
        }
        Ok(out)
    }
}

#[cfg(not(target_os = "macos"))]
mod excel {
    use crate::{Error, Open, Result};
    use engine_core::office;

    pub(super) fn recalc(_: &str, _: &[u8], _: &Open<'_>) -> Result<Vec<u8>> {
        Err(Error::Excel(office::Error::Unsupported))
    }

    #[cfg(feature = "samples")]
    pub(super) fn saved_as_is(_: &str, _: &[u8]) -> Result<Vec<u8>> {
        Err(Error::Excel(office::Error::Unsupported))
    }

    pub(super) fn print(
        _: &str,
        _: &[u8],
        _: &Open<'_>,
        _: &[String],
    ) -> Result<Vec<Option<Vec<u8>>>> {
        Err(Error::Excel(office::Error::Unsupported))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Book;

    #[test]
    fn utf16_relationships_are_screened_in_original_encoding() {
        for endian in [None, Some(true), Some(false)] {
            let xml = r#"<?xml version="1.0" encoding="UTF-16"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="x/image" TargetMode="Extern&#97;l" Target="https://example.org/图.png"/></Relationships>"#;
            let encode = |s: &str| {
                let Some(little) = endian else {
                    return s.replace("UTF-16", "UTF-8").into_bytes();
                };
                let mut bytes = if little {
                    vec![0xff, 0xfe]
                } else {
                    vec![0xfe, 0xff]
                };
                bytes.extend(s.encode_utf16().flat_map(|u| {
                    if little {
                        u.to_le_bytes()
                    } else {
                        u.to_be_bytes()
                    }
                }));
                bytes
            };
            let src = std::fs::read("samples/fixed/kinds.xlsx").unwrap();
            let name = "xl/drawings/_rels/drawing99.xml.rels";
            let mut job = Repack::default();
            job.created
                .push((name.into(), crate::pkg::NewPart::Bytes(encode(xml))));
            // 已有的工作簿关系也会在去 calcChain 时改写，保持原编码。
            let workbook_rels = "xl/_rels/workbook.xml.rels";
            let original = Package::open(&src, u64::MAX)
                .unwrap()
                .read(workbook_rels)
                .unwrap()
                .unwrap();
            let original = original.replace("UTF-8", "UTF-16");
            job.removed.insert(workbook_rels.into());
            job.created.push((
                workbook_rels.into(),
                crate::pkg::NewPart::Bytes(encode(&original)),
            ));
            let bytes = repack(&src, job, None).unwrap();
            let out = for_excel(&bytes, &Open::new("k.xlsx"), false, &[]).unwrap();
            let pkg = Package::open(&out, u64::MAX).unwrap();
            assert_eq!(
                pkg.bytes(name).unwrap().unwrap(),
                encode(&xml.replace("https://example.org/图.png", engine_core::office::NOWHERE))
            );
            let rels = pkg.bytes(workbook_rels).unwrap().unwrap();
            let text = engine_core::office::relationship_text(&rels).unwrap();
            assert!(!text.contains("calcChain"));
            assert_eq!(rels, encode(&text));
        }
    }

    #[test]
    fn the_copy_drops_macros_and_the_calc_chain_and_recalcs_on_load() {
        #[cfg(feature = "samples")]
        {
            let xlsm = crate::samples::macro_xlsm();
            let out = for_excel(&xlsm, &Open::new("a.xlsm"), true, &[]).unwrap();
            assert_eq!(sniff(&out, "a.xlsx").unwrap(), Format::Xlsx);
            let pkg = Package::open(&out, u64::MAX).unwrap();
            assert!(pkg.actual("xl/vbaProject.bin").is_none());
            let rels = pkg.read("xl/_rels/workbook.xml.rels").unwrap().unwrap();
            assert!(!rels.contains("vbaProject"));
            assert!(
                pkg.read("xl/workbook.xml")
                    .unwrap()
                    .unwrap()
                    .contains("fullCalcOnLoad=\"1\"")
            );

            let budget = crate::samples::budget_xlsx();
            let out = for_excel(&budget, &Open::new("b.xlsx"), false, &[]).unwrap();
            let pkg = Package::open(&out, u64::MAX).unwrap();
            assert!(pkg.actual("xl/calcChain.xml").is_none());
            assert!(
                !pkg.read("xl/_rels/workbook.xml.rels")
                    .unwrap()
                    .unwrap()
                    .contains("calcChain")
            );
            assert!(!pkg.content_types().unwrap().contains("calcChain"));
        }
    }

    /// Excel 存过的表：副本只动工作簿、它的关系和内容类型，去掉计算链，别的部件一字不差。
    #[test]
    fn an_excel_saved_copy_changes_only_what_it_must() {
        let original = std::fs::read("samples/fixed/kinds.xlsx").unwrap();
        let out = for_excel(&original, &Open::new("kinds.xlsx"), false, &[]).unwrap();
        let read = |b: &[u8]| -> std::collections::BTreeMap<String, Vec<u8>> {
            let mut z = zip::ZipArchive::new(std::io::Cursor::new(b.to_vec())).unwrap();
            (0..z.len())
                .map(|i| {
                    let mut f = z.by_index(i).unwrap();
                    let mut v = vec![];
                    std::io::Read::read_to_end(&mut f, &mut v).unwrap();
                    (f.name().unwrap().to_string(), v)
                })
                .collect()
        };
        let (a, b) = (read(&original), read(&out));
        let changed: Vec<&String> = a.keys().filter(|k| b.get(*k) != a.get(*k)).collect();
        for k in &changed {
            assert!(
                [
                    "xl/workbook.xml",
                    "xl/_rels/workbook.xml.rels",
                    "[Content_Types].xml",
                    "xl/calcChain.xml"
                ]
                .contains(&k.as_str()),
                "{k} 不该动"
            );
        }
        assert!(!b.contains_key("xl/calcChain.xml"));
        let wb = String::from_utf8(b["xl/workbook.xml"].clone()).unwrap();
        assert!(wb.contains("fullCalcOnLoad=\"1\""));
        assert!(Book::open(&out, &Open::new("kinds.xlsx")).is_ok());
    }

    #[test]
    fn relationships_are_dropped_by_id() {
        let xml = r#"<Relationships><Relationship Id="rId1" Target="a"/><Relationship Id="rId10" Target="b"/><Relationship Id='rId2' Target="c"></Relationship><Relationship Id="rId3"/></Relationships>"#;
        assert_eq!(
            without_tags(xml, "Relationship", "Id", |id| id == "rId1" || id == "rId2"),
            r#"<Relationships><Relationship Id="rId10" Target="b"/><Relationship Id="rId3"/></Relationships>"#
        );
    }

    /// 审核第 8 条：只有这一批新建、改过的透视缓存留着打开时刷新；原来就设着刷新、这一批没动的关掉。
    #[cfg(feature = "samples")]
    #[test]
    fn only_fresh_pivot_caches_refresh_in_excel() {
        use crate::edit::{AddRows, Change, Edit, edit};
        let cache = "xl/pivotCache/pivotCacheDefinition1.xml";
        let open = Open::new("账.xlsx");
        // 原文件里按地区的缓存本来就设着刷新
        let mut z =
            zip::ZipArchive::new(std::io::Cursor::new(crate::samples::ledger_xlsx())).unwrap();
        let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for i in 0..z.len() {
            let mut f = z.by_index(i).unwrap();
            let name = f.name().unwrap().to_string();
            let mut text = vec![];
            std::io::Read::read_to_end(&mut f, &mut text).unwrap();
            if name == cache {
                text = String::from_utf8(text)
                    .unwrap()
                    .replacen("r:id=\"rId1\"", "r:id=\"rId1\" refreshOnLoad=\"1\"", 1)
                    .into_bytes();
            }
            w.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            std::io::Write::write_all(&mut w, &text).unwrap();
        }
        let old = w.finish().unwrap().into_inner();
        let flag = |bytes: &[u8], fresh: &[String]| -> String {
            let copy = for_excel(bytes, &open, false, fresh).unwrap();
            let pkg = Package::open(&copy, u64::MAX).unwrap();
            let xml = pkg.read(cache).unwrap().unwrap();
            crate::xml::patch::parse(&xml)
                .unwrap()
                .attr("refreshOnLoad")
                .unwrap_or_default()
                .to_string()
        };
        // 不碰数据源：哪份缓存都不算新的，原有的刷新关掉
        let request = Edit {
            changes: vec![Change {
                sheet: "汇总".into(),
                cell: "D1".into(),
                value: "x".into(),
            }],
            ..Edit::default()
        };
        let new = edit(&old, &open, &request).unwrap().bytes.unwrap();
        let fresh = fresh_caches(&old, &new, &open);
        assert!(fresh.is_empty(), "{fresh:?}");
        assert_eq!(flag(&new, &fresh), "0");
        // 数据源扩了一行：两份缓存都是这一批改的，留着刷新
        let request = Edit {
            add_rows: vec![AddRows {
                sheet: "流水".into(),
                after: 13,
                rows: vec![vec!["2026-05-02".into(), "华南".into()]],
            }],
            ..Edit::default()
        };
        let new = edit(&old, &open, &request).unwrap().bytes.unwrap();
        let fresh = fresh_caches(&old, &new, &open);
        assert_eq!(fresh.len(), 2, "{fresh:?}");
        assert_eq!(flag(&new, &fresh), "1");
        // 缓存没变、用它的透视表变了（刚建好没刷新过、又改）：也刷新，别的缓存不管
        let table = "xl/pivotTables/pivotTable1.xml";
        let mut z = zip::ZipArchive::new(std::io::Cursor::new(&old)).unwrap();
        let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
        for i in 0..z.len() {
            let mut f = z.by_index(i).unwrap();
            let name = f.name().unwrap().to_string();
            let mut text = vec![];
            std::io::Read::read_to_end(&mut f, &mut text).unwrap();
            if name == table {
                text.extend(b"<!-- -->");
            }
            w.start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            std::io::Write::write_all(&mut w, &text).unwrap();
        }
        let new = w.finish().unwrap().into_inner();
        assert_eq!(fresh_caches(&old, &new, &open), [cache]);
    }

    #[test]
    fn the_copy_drops_file_sharing() {
        assert_eq!(
            without_file_sharing(
                r#"<workbook><fileVersion appName="xl"/><fileSharing readOnlyRecommended="1" userName="甲" algorithmName="SHA-512" hashValue="x" saltValue="y" spinCount="100000"/><workbookPr/></workbook>"#
            ),
            r#"<workbook><fileVersion appName="xl"/><workbookPr/></workbook>"#
        );
        assert_eq!(
            without_file_sharing(
                r#"<x:workbook><x:fileSharing reservationPassword="CC3D"></x:fileSharing><x:workbookPr/></x:workbook>"#
            ),
            r#"<x:workbook><x:workbookPr/></x:workbook>"#
        );
        let plain = r#"<workbook><workbookPr/><definedNames><definedName name="fileSharing">1</definedName></definedNames></workbook>"#;
        assert_eq!(without_file_sharing(plain), plain);
        #[cfg(feature = "samples")]
        {
            let budget = crate::samples::budget_xlsx();
            let pkg = Package::open(&budget, u64::MAX).unwrap();
            let wb = pkg.read("xl/workbook.xml").unwrap().unwrap();
            let at = wb
                .find("<workbookPr")
                .or_else(|| wb.find("<sheets"))
                .unwrap();
            let shared = format!(
                "{}<fileSharing readOnlyRecommended=\"1\"/>{}",
                &wb[..at],
                &wb[at..]
            );
            let mut job = Repack::default();
            job.replaced.insert("xl/workbook.xml".into(), shared);
            let marked = repack(&budget, job, None).unwrap();
            let out = for_excel(&marked, &Open::new("b.xlsx"), false, &[]).unwrap();
            let pkg = Package::open(&out, u64::MAX).unwrap();
            assert!(
                !pkg.read("xl/workbook.xml")
                    .unwrap()
                    .unwrap()
                    .contains("fileSharing")
            );
            // 交回的文件不动：只有副本去掉
            let pkg = Package::open(&marked, u64::MAX).unwrap();
            assert!(
                pkg.read("xl/workbook.xml")
                    .unwrap()
                    .unwrap()
                    .contains("fileSharing")
            );
        }
    }

    /// 外链图片改指不存在的文件；超链接、外部工作簿的地址不动
    #[test]
    fn the_copy_fetches_nothing() {
        let base = std::fs::read("samples/fixed/gallery.xlsx").unwrap();
        let t = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
        let rel = |id: &str, kind: &str, to: &str| {
            format!(
                r#"<Relationship Id="{id}" Type="{t}/{kind}" Target="{to}" TargetMode="External"/>"#
            )
        };
        let part = "xl/drawings/_rels/far.xml.rels";
        let mut job = Repack::default();
        let rels = format!(
            r#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{}{}{}</Relationships>"#,
            rel("a", "image", "https://example.org/far.png"),
            rel("b", "hyperlink", "https://example.org/page"),
            rel("c", "externalLinkPath", "https://example.org/book.xlsx"),
        );
        job.created
            .push((part.into(), crate::pkg::NewPart::Text(rels)));
        let bytes = repack(&base, job, None).unwrap();
        let out = for_excel(&bytes, &Open::new("b.xlsx"), true, &[]).unwrap();
        let pkg = Package::open(&out, u64::MAX).unwrap();
        let after = pkg.read(part).unwrap().unwrap();
        assert!(!after.contains("far.png") && after.contains(engine_core::office::NOWHERE));
        assert!(after.contains("example.org/page") && after.contains("example.org/book.xlsx"));
    }

    #[test]
    fn external_links_are_never_updated() {
        assert_eq!(
            links_never_update(
                r#"<workbook><workbookPr date1904="0"/><workbookProtection/></workbook>"#
            ),
            r#"<workbook><workbookPr updateLinks="never" date1904="0"/><workbookProtection/></workbook>"#
        );
        assert_eq!(
            links_never_update(r#"<workbook><workbookPr updateLinks='always'/></workbook>"#),
            r#"<workbook><workbookPr updateLinks="never"/></workbook>"#
        );
        assert_eq!(
            links_never_update(
                r#"<workbook x="1"><fileVersion appName="xl"/><workbookProtection/></workbook>"#
            ),
            r#"<workbook x="1"><fileVersion appName="xl"/><workbookPr updateLinks="never"/><workbookProtection/></workbook>"#
        );
        assert_eq!(
            no_refresh_on_load(r#"<connection refreshOnLoad="1"/>"#),
            r#"<connection refreshOnLoad="0"/>"#
        );
        let cache = |src: &str| {
            format!(
                r#"<pivotCacheDefinition xmlns="m" xmlns:r="r" refreshOnLoad="1">{src}</pivotCacheDefinition>"#
            )
        };
        let wb = r#"<workbook><definedNames><definedName name="外面">[1]表!$A$1:$C$4</definedName><definedName name="里面">表!$A$1:$C$4</definedName></definedNames></workbook>"#;
        assert!(local_pivot_cache(
            &cache(
                r#"<cacheSource type="worksheet"><worksheetSource ref="A1:C4" sheet="数据"/></cacheSource>"#
            ),
            wb
        ));
        assert!(local_pivot_cache(
            &cache(r#"<cacheSource type="worksheet"><worksheetSource name="销售"/></cacheSource>"#),
            wb
        ));
        assert!(local_pivot_cache(
            &cache(r#"<cacheSource type="worksheet"><worksheetSource name="里面"/></cacheSource>"#),
            wb
        ));
        // 名称指着外部的工作簿：当外部
        assert!(!local_pivot_cache(
            &cache(r#"<cacheSource type="worksheet"><worksheetSource name="外面"/></cacheSource>"#),
            wb
        ));
        assert!(!local_pivot_cache(
            &cache(
                r#"<cacheSource type="worksheet"><worksheetSource ref="A1:C4" sheet="S" r:id="rId1"/></cacheSource>"#
            ),
            wb
        ));
        assert!(!local_pivot_cache(
            &cache(r#"<cacheSource type="external" connectionId="1"/>"#),
            wb
        ));
    }

    /// 带 Excel 4.0 宏表的不借；模板改成普通工作簿的类型。
    #[test]
    fn macro_sheets_are_refused_and_templates_become_workbooks() {
        let src = std::fs::read("samples/fixed/kinds.xlsx").unwrap();
        let with = |extra: &str, types: Option<(&str, &str)>| -> Vec<u8> {
            let mut z = zip::ZipArchive::new(std::io::Cursor::new(src.clone())).unwrap();
            let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
            let opts = zip::write::SimpleFileOptions::default();
            for i in 0..z.len() {
                let mut f = z.by_index(i).unwrap();
                let name = f.name().unwrap().to_string();
                let mut v = vec![];
                std::io::Read::read_to_end(&mut f, &mut v).unwrap();
                if let (Some((a, b)), "[Content_Types].xml") = (types, name.as_str()) {
                    v = String::from_utf8(v).unwrap().replace(a, b).into_bytes();
                }
                w.start_file(name, opts).unwrap();
                std::io::Write::write_all(&mut w, &v).unwrap();
            }
            if !extra.is_empty() {
                w.start_file(extra, opts).unwrap();
                std::io::Write::write_all(&mut w, b"<xm:macrosheet/>").unwrap();
            }
            w.finish().unwrap().into_inner()
        };
        let open = Open::new("k.xlsx");
        let macro_sheet = with("xl/macrosheets/sheet1.xml", None);
        let e = for_excel(&macro_sheet, &open, false, &[]).unwrap_err();
        assert_eq!(e.kind(), "cannot_recalc_format");
        assert_eq!(
            for_excel(&macro_sheet, &open, true, &[])
                .unwrap_err()
                .kind(),
            "cannot_print_format"
        );
        let template = with("", Some((PLAIN_MAIN, OTHER_MAINS[1])));
        let out = for_excel(&template, &open, false, &[]).unwrap();
        let types = Package::open(&out, u64::MAX)
            .unwrap()
            .content_types()
            .unwrap();
        assert!(types.contains(PLAIN_MAIN) && !types.contains(OTHER_MAINS[1]));
    }

    #[test]
    fn old_formats_with_macros_are_refused() {
        let mut xls = std::fs::read("samples/fixed/kinds.xls").unwrap();
        let open = Open::new("k.xls");
        assert!(prepared(&xls, &open, false, &[]).is_ok());
        // OLE 目录里出现 VBA 工程的名字
        let name: Vec<u8> = "_VBA_PROJECT_CUR"
            .encode_utf16()
            .flat_map(u16::to_le_bytes)
            .collect();
        xls.extend_from_slice(&name);
        assert_eq!(
            prepared(&xls, &open, false, &[]).unwrap_err().kind(),
            "cannot_recalc_format"
        );
    }

    #[test]
    fn csv_cannot_be_borrowed() {
        let csv = b"a,b\n1,2\n";
        let open = Open::new("a.csv");
        assert_eq!(
            recalc(Office::Excel, csv, &open, &[]).unwrap_err().kind(),
            "cannot_recalc_format"
        );
        assert_eq!(
            print(Office::Excel, csv, &open, &[]).unwrap_err().kind(),
            "cannot_print_format"
        );
    }
}
