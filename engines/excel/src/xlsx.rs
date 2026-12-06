//! 读 .xlsx / .xlsm（只用 zip + quick-xml，照 Pomelo `youzi/excel.rs` 的读法），流式（`docs/decisions/0003`）。
//!
//! 打开时只读工作簿、关系、样式和共享字符串；每张表的格子要用时才从压缩包里边解压边读，读到要的那一行就停，
//! 不把整张表留在内存里。和 Pomelo 不同的：工作簿、共享字符串、样式按关系找（不写死路径）；图表页、宏表认得出；
//! 共享公式的主格总在子格前面，读到子格时就平移出它的写法；`t="d"` 的 ISO 日期、`_x000D_` 这类转义、1900 年的
//! 闰年错照 Excel 显示；只读，不留原 XML（v0.3 改文件时另走一套保原样的读法）。

use crate::addr::{Area, parse_cell};
use crate::book::{Fixed, Frame, Row, SheetInfo, SheetKind, Visibility};
use crate::cancel::Cancel;
use crate::error::{Error, Result};
use crate::formula::{no_prefix, translate};
use crate::scan::{Flow, Scanned};
use crate::value::{Cell, NumKind, OFFSET_1904, Value, builtin_kind, code_kind, parse_date};
use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};
use std::collections::HashMap;
use std::io::{BufRead, BufReader, Cursor, Read};
use std::sync::Arc;

type Zip = zip::ZipArchive<Cursor<Arc<[u8]>>>;

// ---------- 包 ----------

/// 读进来的 .xlsx：包的目录、共享字符串、样式和各表在包里的位置。格子不在这里，要用时 `scan`。
pub(crate) struct Xlsx {
    zip: Zip,
    /// 小写的名字 → 包里的名字（有的程序写的关系和包里的名字大小写不一样）。
    lower: HashMap<String, String>,
    max_part: u64,
    strings: Vec<String>,
    styles: Styles,
    pub(crate) date1904: bool,
    pub(crate) recalc: bool,
    pub(crate) sheets: Vec<XSheet>,
}

pub(crate) struct XSheet {
    pub(crate) info: SheetInfo,
    /// 工作表部件；图表页、找不到关系的是 `None`（没有格子）。
    path: Option<String>,
    /// 从这张表的关系里看出来的：透视表、批注。
    rel_fixed: Vec<Fixed>,
    /// 这张表上的表格对象、透视表（`tables.rs`）。
    pub(crate) tables: Vec<crate::tables::TableInfo>,
    pub(crate) pivots: Vec<crate::tables::PivotInfo>,
}

/// 解压出来的部件超过上限（放在 io 错误里带出来）。
#[derive(Debug)]
struct PartTooLarge;

impl std::fmt::Display for PartTooLarge {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "part too large")
    }
}

impl std::error::Error for PartTooLarge {}

/// 解压时数着字节，超过上限就报错（防压缩炸弹：声明的大小可能是假的）。
pub(crate) struct Limited<R> {
    pub(crate) inner: R,
    pub(crate) left: u64,
}

impl<R: Read> Read for Limited<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        if n as u64 > self.left {
            return Err(std::io::Error::other(PartTooLarge));
        }
        self.left -= n as u64;
        Ok(n)
    }
}

pub(crate) fn is_too_large(e: &std::io::Error) -> bool {
    e.get_ref().is_some_and(|x| x.is::<PartTooLarge>())
}

/// quick-xml 的错误 → 本引擎的：解压超过上限的是 `TooLarge`，别的都是这一部分坏了。
fn xml_error(e: quick_xml::Error, part: &'static str, max_part: u64) -> Error {
    match &e {
        quick_xml::Error::Io(io) if is_too_large(io) => Error::TooLarge {
            limit_mb: max_part / (1024 * 1024),
        },
        _ => Error::Damaged { part },
    }
}

fn index(zip: &Zip) -> HashMap<String, String> {
    zip.file_names()
        .flatten()
        .map(|n| (n.to_lowercase(), n.to_string()))
        .collect()
}

/// 包里的实际名字：先精确，再不分大小写，再把 `%20` 这类换回字。
fn actual(zip: &Zip, lower: &HashMap<String, String>, name: &str) -> Option<String> {
    let name = name.trim_start_matches('/');
    if zip.index_for_name(name).is_some() {
        return Some(name.to_string());
    }
    lower
        .get(&name.to_lowercase())
        .or_else(|| lower.get(&percent_decoded(name).to_lowercase()))
        .cloned()
}

/// 边解压边交给 `f` 读一个部件；没有这个部件交 `None`。UTF-16 的部件（有 BOM）先整份换成 UTF-8。
fn with_part<T>(
    zip: &Zip,
    lower: &HashMap<String, String>,
    max_part: u64,
    name: &str,
    part: &'static str,
    f: impl FnOnce(&mut dyn BufRead) -> Result<T>,
) -> Result<Option<T>> {
    let Some(actual) = actual(zip, lower, name) else {
        return Ok(None);
    };
    let too_large = || Error::TooLarge {
        limit_mb: max_part / (1024 * 1024),
    };
    let mut zip = zip.clone();
    let file = zip.by_name(&actual).map_err(|_| Error::Damaged { part })?;
    if file.size() > max_part {
        return Err(too_large());
    }
    let mut br = BufReader::with_capacity(
        64 * 1024,
        Limited {
            inner: file,
            left: max_part,
        },
    );
    let head = br.fill_buf().map_err(|e| {
        if is_too_large(&e) {
            too_large()
        } else {
            Error::Damaged { part }
        }
    })?;
    if head.starts_with(&[0xFF, 0xFE]) || head.starts_with(&[0xFE, 0xFF]) {
        let mut all = vec![];
        br.read_to_end(&mut all).map_err(|e| {
            if is_too_large(&e) {
                too_large()
            } else {
                Error::Damaged { part }
            }
        })?;
        let mut c = Cursor::new(xml_text(all).into_bytes());
        return f(&mut c).map(Some);
    }
    if head.starts_with(&[0xEF, 0xBB, 0xBF]) {
        br.consume(3);
    }
    f(&mut br).map(Some)
}

/// 一个部件的文字（整份读进来；只用在工作簿、关系、样式这些小部件上）。
fn part_text(
    zip: &Zip,
    lower: &HashMap<String, String>,
    max_part: u64,
    name: &str,
    part: &'static str,
) -> Result<Option<String>> {
    with_part(zip, lower, max_part, name, part, |r| {
        let mut bytes = vec![];
        r.read_to_end(&mut bytes).map_err(|e| {
            if is_too_large(&e) {
                Error::TooLarge {
                    limit_mb: max_part / (1024 * 1024),
                }
            } else {
                Error::Damaged { part }
            }
        })?;
        Ok(String::from_utf8(bytes)
            .unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned()))
    })
}

/// XML 的字节 → 文字：UTF-8（去掉 BOM），UTF-16 有 BOM 的照 BOM。
fn xml_text(bytes: Vec<u8>) -> String {
    if let Some((enc, bom)) = encoding_rs::Encoding::for_bom(&bytes) {
        return enc
            .decode_without_bom_handling(&bytes[bom..])
            .0
            .into_owned();
    }
    String::from_utf8(bytes).unwrap_or_else(|e| String::from_utf8_lossy(e.as_bytes()).into_owned())
}

fn percent_decoded(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        if b[i] == b'%'
            && i + 2 < b.len()
            && b[i + 1].is_ascii_hexdigit()
            && b[i + 2].is_ascii_hexdigit()
        {
            let hex = |x: u8| (x as char).to_digit(16).unwrap_or(0) as u8;
            out.push(hex(b[i + 1]) * 16 + hex(b[i + 2]));
            i += 3;
            continue;
        }
        out.push(b[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// 部件所在的目录（带结尾的 `/`）。
fn dir_of(part: &str) -> &str {
    part.rfind('/').map_or("", |i| &part[..=i])
}

/// 关系里的 Target → 包里的路径（相对 `base` 目录；`/` 开头的从根算；`..` 往上）。
fn resolve(base: &str, target: &str) -> String {
    let joined = if let Some(abs) = target.strip_prefix('/') {
        abs.to_string()
    } else {
        format!("{base}{target}")
    };
    let mut parts: Vec<&str> = vec![];
    for p in joined.split('/') {
        match p {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    parts.join("/")
}

fn rels_of(part: &str) -> String {
    let (dir, file) = part.rsplit_once('/').unwrap_or(("", part));
    if dir.is_empty() {
        format!("_rels/{file}.rels")
    } else {
        format!("{dir}/_rels/{file}.rels")
    }
}

struct Rel {
    id: String,
    /// 类型 URL 的最后一段：`worksheet`、`sharedStrings`…
    kind: String,
    target: String,
    external: bool,
}

fn parse_rels(xml: &str, base: &str) -> Vec<Rel> {
    let mut out = vec![];
    let mut r = Reader::from_str(xml);
    loop {
        match r.read_event() {
            Ok(Event::Empty(e) | Event::Start(e)) if e.local_name().as_ref() == "Relationship" => {
                let (Some(id), Some(ty), Some(target)) =
                    (attr(&e, "Id"), attr(&e, "Type"), attr(&e, "Target"))
                else {
                    continue;
                };
                let external = attr(&e, "TargetMode").is_some_and(|m| m == "External");
                let kind = ty.rsplit('/').next().unwrap_or("").to_string();
                let target = if external {
                    target
                } else {
                    resolve(base, &target)
                };
                out.push(Rel {
                    id,
                    kind,
                    target,
                    external,
                });
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    out
}

/// 属性值（按本地名找，`r:id` 写 `id`），反转义过。
pub(crate) fn attr(e: &BytesStart, key: &str) -> Option<String> {
    e.attributes()
        .flatten()
        .find(|a| AsRef::<str>::as_ref(&a.key.local_name()) == key)
        .and_then(|a| {
            quick_xml::escape::unescape(&a.value)
                .ok()
                .map(|v| v.into_owned())
        })
}

/// 写进 XML 元素的字：转义 `&`、`<`、`>`（写入、新建、样本共用）。
pub(crate) fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

/// 写进 XML 属性的字：再转义 `"`。
pub(crate) fn esc_attr(s: &str) -> String {
    esc(s).replace('"', "&quot;")
}

/// 元素里的字：先照 XML 的规矩把原样的换行（`\r\n`、`\r`）统一成 `\n`，再反转义（`&#13;` 这样写的回车留着）。
/// Excel 会把格子里的换行原样写成 `\r\n`。
fn unesc(s: &str) -> String {
    let s = if s.contains('\r') {
        std::borrow::Cow::Owned(s.replace("\r\n", "\n").replace('\r', "\n"))
    } else {
        std::borrow::Cow::Borrowed(s)
    };
    quick_xml::escape::unescape(&s).map_or_else(|_| s.to_string(), |c| c.into_owned())
}

/// OOXML 字符串里的 `_xHHHH_`（一个 UTF-16 单元，如 `_x000D_` 是回车）换回字；`_x005F_` 是字面的下划线。
pub(crate) fn ooxml_unescape(s: &str) -> String {
    if !s.contains("_x") {
        return s.to_string();
    }
    let b = s.as_bytes();
    let mut out = String::with_capacity(s.len());
    let mut units: Vec<u16> = vec![];
    let mut i = 0;
    let flush = |units: &mut Vec<u16>, out: &mut String| {
        if !units.is_empty() {
            out.push_str(&String::from_utf16_lossy(units));
            units.clear();
        }
    };
    while i < b.len() {
        if b[i] == b'_'
            && i + 7 <= b.len()
            && b[i + 1] == b'x'
            && b[i + 6] == b'_'
            && b[i + 2..i + 6].iter().all(u8::is_ascii_hexdigit)
        {
            let unit = u16::from_str_radix(&s[i + 2..i + 6], 16).unwrap_or(0xFFFD);
            units.push(unit);
            i += 7;
            continue;
        }
        flush(&mut units, &mut out);
        let ch = s[i..].chars().next().unwrap_or('\u{FFFD}');
        out.push(ch);
        i += ch.len_utf8().max(1);
    }
    flush(&mut units, &mut out);
    out
}

/// 一段字符串 XML 里 `<t>` 的字（富文本各段拼起来，注音 `rPh` 不算）。
pub(crate) fn t_text(xml: &str) -> String {
    let mut r = Reader::from_str(xml);
    let mut out = String::new();
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) if e.local_name().as_ref() == "t" => {
                let end = e.to_end().into_owned();
                if let Ok(span) = r.read_to_end(end.name()) {
                    out.push_str(&unesc(&xml[span.start as usize..span.end as usize]));
                }
            }
            Ok(Event::Start(e)) if e.local_name().as_ref() == "rPh" => {
                let end = e.to_end().into_owned();
                let _ = r.read_to_end(end.name());
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    ooxml_unescape(&out)
}

// ---------- 共享字符串、样式 ----------

/// 边解压边读共享字符串（真实文件里能有几十 MB，不先整份读成文字）。
fn parse_strings(
    src: &mut dyn BufRead,
    max_part: u64,
    cancel: Option<&Cancel>,
) -> Result<Vec<String>> {
    const PART: &str = "共享字符串";
    let mut out = vec![];
    let mut r = Reader::from_reader(src);
    let (mut buf, mut inner) = (vec![], vec![]);
    loop {
        buf.clear();
        match r.read_event_into(&mut buf) {
            Ok(Event::Start(e)) if e.local_name().as_ref() == "si" => {
                let end = e.to_end().into_owned();
                inner.clear();
                let xml = r
                    .read_text_into(end.name(), &mut inner)
                    .map_err(|e| xml_error(e, PART, max_part))?;
                out.push(t_text(&xml));
                if out.len() % 4096 == 0
                    && let Some(c) = cancel
                {
                    c.check()?;
                }
            }
            Ok(Event::Empty(e)) if e.local_name().as_ref() == "si" => out.push(String::new()),
            Ok(Event::Eof) => break,
            Err(e) => return Err(xml_error(e, PART, max_part)),
            _ => {}
        }
    }
    Ok(out)
}

/// 每种格子格式（`cellXfs` 里的第几个）是哪类数字格式。
#[derive(Default)]
struct Styles {
    kinds: Vec<NumKind>,
}

impl Styles {
    fn parse(xml: &str) -> Styles {
        let mut custom: HashMap<u32, String> = HashMap::new();
        let mut ids = vec![];
        let mut r = Reader::from_str(xml);
        // 只认 <numFmts> 里的：<dxfs>（条件格式、表格样式的差异格式）里也有 numFmt，可能把 14 号重定义成别的
        let (mut in_xfs, mut in_fmts) = (false, false);
        loop {
            match r.read_event() {
                Ok(Event::Start(e)) if e.local_name().as_ref() == "cellXfs" => in_xfs = true,
                Ok(Event::End(e)) if e.local_name().as_ref() == "cellXfs" => in_xfs = false,
                Ok(Event::Start(e)) if e.local_name().as_ref() == "numFmts" => in_fmts = true,
                Ok(Event::End(e)) if e.local_name().as_ref() == "numFmts" => in_fmts = false,
                Ok(Event::Empty(e) | Event::Start(e))
                    if in_fmts && e.local_name().as_ref() == "numFmt" =>
                {
                    if let (Some(id), Some(code)) = (
                        attr(&e, "numFmtId").and_then(|v| v.parse().ok()),
                        attr(&e, "formatCode"),
                    ) {
                        custom.insert(id, code);
                    }
                }
                Ok(Event::Empty(e) | Event::Start(e))
                    if in_xfs && e.local_name().as_ref() == "xf" =>
                {
                    ids.push(
                        attr(&e, "numFmtId")
                            .and_then(|v| v.parse::<u32>().ok())
                            .unwrap_or(0),
                    );
                }
                Ok(Event::Eof) | Err(_) => break,
                _ => {}
            }
        }
        let kinds = ids
            .iter()
            .map(|id| {
                custom
                    .get(id)
                    .map_or_else(|| builtin_kind(*id), |code| code_kind(code))
            })
            .collect();
        Styles { kinds }
    }

    fn kind(&self, s: u32) -> NumKind {
        self.kinds
            .get(s as usize)
            .copied()
            .unwrap_or(NumKind::Plain)
    }
}

// ---------- 工作簿 ----------

struct Entry {
    name: String,
    rid: String,
    visibility: Visibility,
}

impl Xlsx {
    pub(crate) fn open(bytes: &[u8], max_part: u64, cancel: Option<&Cancel>) -> Result<Xlsx> {
        let data: Arc<[u8]> = Arc::from(bytes);
        let zip = Zip::new(Cursor::new(data)).map_err(|_| Error::Damaged { part: "压缩包" })?;
        let lower = index(&zip);
        let text = |name: &str, part| part_text(&zip, &lower, max_part, name, part);
        let root = text("_rels/.rels", "包的关系")?.unwrap_or_default();
        let wb_path = parse_rels(&root, "")
            .into_iter()
            .find(|r| r.kind == "officeDocument")
            .map_or_else(|| "xl/workbook.xml".to_string(), |r| r.target);
        let workbook = text(&wb_path, "工作簿")?.ok_or(Error::Damaged { part: "工作簿" })?;
        let base = dir_of(&wb_path).to_string();
        let rels = parse_rels(
            &text(&rels_of(&wb_path), "工作簿的关系")?.unwrap_or_default(),
            &base,
        );

        let (mut entries, mut date1904, mut recalc) = (vec![], false, false);
        let mut r = Reader::from_str(&workbook);
        loop {
            match r.read_event() {
                Ok(Event::Empty(e) | Event::Start(e)) => match e.local_name().as_ref() {
                    "workbookPr" => {
                        date1904 = matches!(attr(&e, "date1904").as_deref(), Some("1" | "true"))
                    }
                    "calcPr" => {
                        recalc = matches!(attr(&e, "fullCalcOnLoad").as_deref(), Some("1" | "true"))
                    }
                    "sheet" => {
                        if let (Some(name), Some(rid)) = (attr(&e, "name"), attr(&e, "id")) {
                            let visibility = match attr(&e, "state").as_deref() {
                                Some("hidden") => Visibility::Hidden,
                                Some("veryHidden") => Visibility::VeryHidden,
                                _ => Visibility::Visible,
                            };
                            entries.push(Entry {
                                name,
                                rid,
                                visibility,
                            });
                        }
                    }
                    _ => {}
                },
                Ok(Event::Eof) => break,
                Err(_) => return Err(Error::Damaged { part: "工作簿" }),
                _ => {}
            }
        }
        if entries.is_empty() {
            return Err(Error::Damaged { part: "工作簿" });
        }
        let find = |kind: &str, default: &str| {
            rels.iter()
                .find(|r| r.kind == kind && !r.external)
                .map_or_else(|| format!("{base}{default}"), |r| r.target.clone())
        };
        let strings = with_part(
            &zip,
            &lower,
            max_part,
            &find("sharedStrings", "sharedStrings.xml"),
            "共享字符串",
            |r| parse_strings(r, max_part, cancel),
        )?
        .unwrap_or_default();
        let styles = text(&find("styles", "styles.xml"), "样式")?
            .map(|x| Styles::parse(&x))
            .unwrap_or_default();

        let mut sheets = vec![];
        for e in entries {
            if let Some(c) = cancel {
                c.check()?;
            }
            let rel = rels.iter().find(|r| r.id == e.rid);
            let kind = match rel.map(|r| r.kind.as_str()) {
                Some("chartsheet") => SheetKind::Chart,
                Some("xlMacrosheet" | "macrosheet" | "xlIntlMacrosheet") => SheetKind::Macro,
                Some("dialogsheet") => SheetKind::Dialog,
                _ => SheetKind::Worksheet,
            };
            let info = SheetInfo {
                name: e.name,
                kind,
                visibility: e.visibility,
            };
            let path = rel
                .filter(|r| kind != SheetKind::Chart && !r.external)
                .map(|r| r.target.clone());
            let mut rel_fixed = vec![];
            let (mut tables, mut pivots) = (vec![], vec![]);
            if let Some(p) = &path {
                if actual(&zip, &lower, p).is_none() {
                    return Err(Error::Damaged { part: "工作表" });
                }
                let srels = parse_rels(
                    &text(&rels_of(p), "工作表的关系")?.unwrap_or_default(),
                    dir_of(p),
                );
                if srels.iter().any(|r| r.kind == "pivotTable") {
                    rel_fixed.push(Fixed::Pivot);
                }
                if srels.iter().any(|r| r.kind == "comments") {
                    rel_fixed.push(Fixed::Comments);
                }
                let pairs = |rels: Vec<Rel>| -> Vec<(String, String)> {
                    rels.into_iter()
                        .filter(|r| !r.external)
                        .map(|r| (r.kind, r.target))
                        .collect()
                };
                (tables, pivots) = crate::tables::of_sheet(
                    &info.name,
                    &pairs(srels),
                    &|part| text(part, "表格对象").ok().flatten(),
                    &|part| {
                        let xml = text(&rels_of(part), "关系").ok().flatten();
                        pairs(parse_rels(&xml.unwrap_or_default(), dir_of(part)))
                    },
                );
            }
            sheets.push(XSheet {
                info,
                path,
                rel_fixed,
                tables,
                pivots,
            });
        }
        Ok(Xlsx {
            zip,
            lower,
            max_part,
            strings,
            styles,
            date1904,
            recalc,
            sheets,
        })
    }

    /// 从头一行一行读第 `idx` 张表，每行（有内容的）交给 `visit`；`visit` 说停就停。停了以后 `want_frame`
    /// 时再跳过余下的行，读完表尾的合并格、保护这些（不建格子，只解压）。`from` 前面的行不建格子、不交给
    /// `visit`，只记下共享公式的主格。
    pub(crate) fn scan(
        &self,
        idx: usize,
        cancel: Option<&Cancel>,
        want_frame: bool,
        from: u32,
        visit: &mut dyn FnMut(Row) -> Flow,
    ) -> Result<Scanned> {
        let s = &self.sheets[idx];
        let Some(path) = &s.path else {
            return Ok(Scanned {
                frame: Some(Frame::default()),
                arrays: vec![],
                complete: true,
                last_row: 0,
            });
        };
        let ctx = Ctx {
            strings: &self.strings,
            styles: &self.styles,
            date1904: self.date1904,
            recalc: self.recalc,
            cancel,
            max_part: self.max_part,
        };
        let mut out = with_part(
            &self.zip,
            &self.lower,
            self.max_part,
            path,
            "工作表",
            |r| parse_sheet(r, &ctx, want_frame, from, visit),
        )?
        .ok_or(Error::Damaged { part: "工作表" })?;
        if let Some(f) = &mut out.frame {
            for x in &s.rel_fixed {
                if !f.fixed.contains(x) {
                    f.fixed.push(*x);
                }
            }
        }
        Ok(out)
    }
}

// ---------- 工作表 ----------

struct Ctx<'a> {
    strings: &'a [String],
    styles: &'a Styles,
    date1904: bool,
    recalc: bool,
    cancel: Option<&'a Cancel>,
    max_part: u64,
}

const SHEET: &str = "工作表";

/// 一格读出来的原料。
#[derive(Default)]
struct RawCell {
    col: u32,
    s: u32,
    t: Option<String>,
    v: Option<String>,
    inline: Option<String>,
    f: Option<RawFormula>,
}

struct RawFormula {
    kind: Option<String>,
    text: String,
    si: Option<u32>,
    reference: Option<String>,
}

/// 读的时候反复用的缓冲。
#[derive(Default)]
struct Bufs {
    event: Vec<u8>,
    child: Vec<u8>,
    inner: Vec<u8>,
}

/// 读一张表时一路记着的。
struct State {
    frame: Frame,
    arrays: Vec<Area>,
    /// 共享公式：si → (主格的列, 行, 写法)。主格是这组的左上角，总在子格前面
    masters: HashMap<u32, (u32, u32, String)>,
    depth: usize,
    in_data: bool,
    last_row: u32,
    /// 这一行前面的只略读。
    from: u32,
    /// 有内容的最后一行。
    last_content: u32,
}

fn parse_sheet(
    src: &mut dyn BufRead,
    ctx: &Ctx,
    want_frame: bool,
    from: u32,
    visit: &mut dyn FnMut(Row) -> Flow,
) -> Result<Scanned> {
    let mut st = State {
        frame: Frame::default(),
        arrays: vec![],
        masters: HashMap::new(),
        depth: 0,
        in_data: false,
        last_row: 0,
        from,
        last_content: 0,
    };
    let stopped = {
        let mut r = Reader::from_reader(&mut *src);
        run(&mut r, &mut st, ctx, visit)?
    };
    if !stopped {
        return Ok(Scanned {
            frame: Some(st.frame),
            arrays: st.arrays,
            complete: true,
            last_row: st.last_content,
        });
    }
    if !want_frame {
        return Ok(Scanned {
            frame: None,
            arrays: st.arrays,
            complete: false,
            last_row: st.last_content,
        });
    }
    // 停在某一行后面：只解压、按字节找 </sheetData>，再读表尾
    if skip_rows(src).map_err(|e| io_error(e, SHEET, ctx.max_part))? {
        let mut r = Reader::from_reader(&mut *src);
        r.config_mut().allow_unmatched_ends = true;
        st.depth = 1;
        st.in_data = false;
        run(&mut r, &mut st, ctx, &mut |_| Flow::Stop)?;
    }
    Ok(Scanned {
        frame: Some(st.frame),
        arrays: st.arrays,
        complete: false,
        last_row: st.last_content,
    })
}

fn io_error(e: std::io::Error, part: &'static str, max_part: u64) -> Error {
    if is_too_large(&e) {
        Error::TooLarge {
            limit_mb: max_part / (1024 * 1024),
        }
    } else {
        Error::Damaged { part }
    }
}

/// 跳到 `</sheetData>`（或 `</x:sheetData>`）后面，交回找到了没有。格子里的字都是转义过的，不会有原样的 `</`；
/// Excel 也不写 CDATA。
fn skip_rows(src: &mut dyn BufRead) -> std::io::Result<bool> {
    const NEEDLE: &[u8] = b"sheetData>";
    const CARRY: usize = 64;
    let finder = memchr::memmem::Finder::new(NEEDLE);
    let mut window: Vec<u8> = Vec::with_capacity(64 * 1024 + CARRY);
    let mut carry: Vec<u8> = vec![];
    loop {
        let buf = src.fill_buf()?;
        if buf.is_empty() {
            return Ok(false);
        }
        let n = buf.len();
        window.clear();
        window.extend_from_slice(&carry);
        window.extend_from_slice(buf);
        let hit = finder
            .find_iter(&window)
            .filter(|&pos| pos + NEEDLE.len() > carry.len())
            .find(|&pos| is_end_tag(&window[..pos]));
        if let Some(pos) = hit {
            src.consume(pos + NEEDLE.len() - carry.len());
            return Ok(true);
        }
        carry.clear();
        carry.extend_from_slice(&window[window.len().saturating_sub(CARRY)..]);
        src.consume(n);
    }
}

/// `before` 以 `</` 或 `</前缀:` 结尾。
fn is_end_tag(before: &[u8]) -> bool {
    if before.ends_with(b"</") {
        return true;
    }
    let Some(rest) = before.strip_suffix(b":") else {
        return false;
    };
    let name = rest
        .iter()
        .rev()
        .take_while(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
        .count();
    name > 0 && rest[..rest.len() - name].ends_with(b"</")
}

/// 读事件直到这张表读完（交回 `false`）或 `visit` 说停（交回 `true`）。
fn run<R: BufRead>(
    r: &mut Reader<R>,
    st: &mut State,
    ctx: &Ctx,
    visit: &mut dyn FnMut(Row) -> Flow,
) -> Result<bool> {
    let bad = |e| xml_error(e, SHEET, ctx.max_part);
    let mut buf = vec![];
    let mut skip = vec![];
    let mut bufs = Bufs::default();
    loop {
        buf.clear();
        match r.read_event_into(&mut buf).map_err(bad)? {
            Event::Start(e) => {
                let name = e.local_name();
                let name = name.as_ref();
                if st.in_data && name == "row" {
                    let (row, hidden) = row_attrs(&e, st.last_row);
                    st.last_row = row;
                    if row < st.from {
                        if skim_row(r, &mut bufs, row, &mut st.masters, &mut st.arrays)
                            .map_err(bad)?
                        {
                            st.last_content = st.last_content.max(row);
                        }
                        if let Some(c) = ctx.cancel {
                            c.check()?;
                        }
                        continue;
                    }
                    let raw = read_row(r, &mut bufs).map_err(bad)?;
                    if let Some(c) = ctx.cancel {
                        c.check()?;
                    }
                    let cells = build_cells(row, raw, ctx, &mut st.masters, &mut st.arrays);
                    if cells.is_empty() {
                        continue;
                    }
                    st.last_content = st.last_content.max(row);
                    if visit(Row { row, hidden, cells }) == Flow::Stop {
                        return Ok(true);
                    }
                    continue;
                }
                if st.depth == 1 {
                    top_level(&mut st.frame, name);
                    if name == "extLst" {
                        let end = e.to_end().into_owned();
                        skip.clear();
                        r.read_to_end_into(end.name(), &mut skip).map_err(bad)?;
                        continue;
                    }
                }
                match name {
                    "sheetData" => st.in_data = true,
                    "mergeCell" => st
                        .frame
                        .merged
                        .extend(attr(&e, "ref").and_then(|v| Area::parse(&v))),
                    "sheetProtection" => st.frame.protected = protects(&e),
                    _ => {}
                }
                st.depth += 1;
            }
            Event::Empty(e) => {
                let name = e.local_name();
                let name = name.as_ref();
                if st.depth == 1 {
                    top_level(&mut st.frame, name);
                }
                match name {
                    "row" if st.in_data => st.last_row = row_attrs(&e, st.last_row).0,
                    "col" => {
                        let num = |k: &str| attr(&e, k).and_then(|v| v.parse::<u32>().ok());
                        if matches!(attr(&e, "hidden").as_deref(), Some("1" | "true"))
                            && let (Some(a), Some(b)) = (num("min"), num("max"))
                        {
                            st.frame.hidden_cols.push((a, b));
                        }
                    }
                    "mergeCell" => st
                        .frame
                        .merged
                        .extend(attr(&e, "ref").and_then(|v| Area::parse(&v))),
                    "sheetProtection" => st.frame.protected = protects(&e),
                    _ => {}
                }
            }
            Event::End(e) => {
                st.depth = st.depth.saturating_sub(1);
                if e.local_name().as_ref() == "sheetData" {
                    st.in_data = false;
                }
            }
            Event::Eof => return Ok(false),
            _ => {}
        }
    }
}

fn protects(e: &BytesStart) -> bool {
    matches!(attr(e, "sheet").as_deref(), Some("1" | "true"))
}

/// 工作表直属的元素里，让表只能改格子的那几种。图表和图片（`drawing`）跟着增删行列移，不算。
fn top_level(frame: &mut Frame, name: &str) {
    let fixed = match name {
        "legacyDrawing" => Fixed::Comments,
        "extLst" => Fixed::Extension,
        _ => return,
    };
    if !frame.fixed.contains(&fixed) {
        frame.fixed.push(fixed);
    }
}

/// 属性的原样（不反转义、不分配）：只给 `r`、`s`、`t`、`hidden` 这些不会有实体的短属性用，每格都要读，要快。
fn raw_attr<'a>(e: &'a BytesStart, key: &str) -> Option<std::borrow::Cow<'a, str>> {
    e.attributes()
        .with_checks(false)
        .flatten()
        .find(|a| AsRef::<str>::as_ref(&a.key.local_name()) == key)
        .map(|a| a.value)
}

fn row_attrs(e: &BytesStart, last: u32) -> (u32, bool) {
    let row = raw_attr(e, "r")
        .and_then(|v| v.trim().parse().ok())
        .unwrap_or(last + 1);
    (
        row,
        matches!(raw_attr(e, "hidden").as_deref(), Some("1" | "true")),
    )
}

type XmlResult<T> = std::result::Result<T, quick_xml::Error>;

fn eof() -> quick_xml::Error {
    quick_xml::Error::Syntax(quick_xml::errors::SyntaxError::UnclosedTag)
}

/// 读到 `</row>`，交回这一行的格子原料。
fn read_row<R: BufRead>(r: &mut Reader<R>, bufs: &mut Bufs) -> XmlResult<Vec<RawCell>> {
    let mut cells: Vec<RawCell> = vec![];
    loop {
        bufs.event.clear();
        match r.read_event_into(&mut bufs.event)? {
            Event::Start(e) if e.local_name().as_ref() == "c" => {
                let mut c = cell_attrs(&e, cells.last());
                read_children(r, &mut bufs.child, &mut bufs.inner, &mut c)?;
                cells.push(c);
            }
            Event::Empty(e) if e.local_name().as_ref() == "c" => {
                let c = cell_attrs(&e, cells.last());
                cells.push(c);
            }
            Event::End(e) if e.local_name().as_ref() == "row" => return Ok(cells),
            Event::Eof => return Err(eof()),
            _ => {}
        }
    }
}

/// 略读一行（在要读的范围前面）：不建格子，只记下共享公式的主格和数组公式的范围，后面的行用得着。交回这一行
/// 有没有值或公式。
fn skim_row<R: BufRead>(
    r: &mut Reader<R>,
    bufs: &mut Bufs,
    row: u32,
    masters: &mut HashMap<u32, (u32, u32, String)>,
    arrays: &mut Vec<Area>,
) -> XmlResult<bool> {
    let mut col = 0u32;
    let mut content = false;
    loop {
        bufs.event.clear();
        match r.read_event_into(&mut bufs.event)? {
            Event::Start(e) | Event::Empty(e) if e.local_name().as_ref() == "c" => {
                col = raw_attr(&e, "r")
                    .and_then(|v| col_of(&v))
                    .unwrap_or(col + 1);
            }
            Event::Start(e) if e.local_name().as_ref() == "f" => {
                let f = formula_attrs(&e);
                let end = e.to_end().into_owned();
                bufs.inner.clear();
                let text = r.read_text_into(end.name(), &mut bufs.inner)?;
                content = true;
                match (f.kind.as_deref(), f.si) {
                    (Some("shared"), Some(si)) if !text.trim().is_empty() => {
                        masters.entry(si).or_insert((col, row, unesc(&text)));
                    }
                    (Some("array"), _) => {
                        arrays.extend(f.reference.as_deref().and_then(Area::parse))
                    }
                    _ => {}
                }
            }
            Event::Empty(e) if e.local_name().as_ref() == "f" => {
                let f = formula_attrs(&e);
                content = true;
                if f.kind.as_deref() == Some("array") {
                    arrays.extend(f.reference.as_deref().and_then(Area::parse));
                }
            }
            Event::Start(e) if e.local_name().as_ref() != "c" => {
                let end = e.to_end().into_owned();
                bufs.child.clear();
                let span = r.read_to_end_into(end.name(), &mut bufs.child)?;
                content |= span.end > span.start;
            }
            Event::End(e) if e.local_name().as_ref() == "row" => return Ok(content),
            Event::Eof => return Err(eof()),
            _ => {}
        }
    }
}

fn cell_attrs(e: &BytesStart, prev: Option<&RawCell>) -> RawCell {
    let (mut col, mut s, mut t) = (None, 0, None);
    for a in e.attributes().with_checks(false).flatten() {
        match AsRef::<str>::as_ref(&a.key.local_name()) {
            "r" => col = col_of(&a.value),
            "s" => s = a.value.trim().parse().unwrap_or(0),
            "t" => t = Some(a.value.into_owned()),
            _ => {}
        }
    }
    RawCell {
        col: col.unwrap_or_else(|| prev.map_or(1, |c| c.col + 1)),
        s,
        t,
        ..RawCell::default()
    }
}

/// `B12` 的列号（只看字母，大小写都认）。
fn col_of(at: &str) -> Option<u32> {
    let letters = at.trim().trim_start_matches('$');
    let end = letters
        .find(|c: char| !c.is_ascii_alphabetic())
        .unwrap_or(letters.len());
    if end == 0 || end > 3 {
        return parse_cell(at).map(|(c, _)| c);
    }
    let mut n = 0u32;
    for b in letters[..end].bytes() {
        n = n * 26 + (b.to_ascii_uppercase() - b'A' + 1) as u32;
    }
    (n <= crate::addr::MAX_COL).then_some(n)
}

fn read_children<R: BufRead>(
    r: &mut Reader<R>,
    buf: &mut Vec<u8>,
    inner: &mut Vec<u8>,
    c: &mut RawCell,
) -> XmlResult<()> {
    loop {
        buf.clear();
        match r.read_event_into(buf)? {
            Event::Start(e) => {
                #[derive(PartialEq)]
                enum Child {
                    F,
                    V,
                    Is,
                    Other,
                }
                let child = match e.local_name().as_ref() {
                    "f" => Child::F,
                    "v" => Child::V,
                    "is" => Child::Is,
                    _ => Child::Other,
                };
                let f = (child == Child::F).then(|| formula_attrs(&e));
                let end = e.to_end().into_owned();
                inner.clear();
                let text = r.read_text_into(end.name(), inner)?;
                match child {
                    Child::F => {
                        c.f = f.map(|mut x| {
                            x.text = unesc(&text);
                            x
                        })
                    }
                    Child::V => c.v = Some(unesc(&text)),
                    Child::Is => c.inline = Some(t_text(&text)),
                    Child::Other => {}
                }
            }
            Event::Empty(e) => match e.local_name().as_ref() {
                "f" => c.f = Some(formula_attrs(&e)),
                "v" => c.v = Some(String::new()),
                "is" => c.inline = Some(String::new()),
                _ => {}
            },
            Event::End(e) if e.local_name().as_ref() == "c" => return Ok(()),
            Event::Eof => return Err(eof()),
            _ => {}
        }
    }
}

fn formula_attrs(e: &BytesStart) -> RawFormula {
    RawFormula {
        kind: attr(e, "t"),
        text: String::new(),
        si: attr(e, "si").and_then(|v| v.parse().ok()),
        reference: attr(e, "ref"),
    }
}

/// 原料 → 这一行的格子；空的（没值没公式）不留。共享公式的子格由主格平移；找不到主格的当没有公式。
fn build_cells(
    row: u32,
    mut raw: Vec<RawCell>,
    ctx: &Ctx,
    masters: &mut HashMap<u32, (u32, u32, String)>,
    arrays: &mut Vec<Area>,
) -> Vec<Cell> {
    // 照列排好（同一列写了两次的留第一个）
    raw.sort_by_key(|c| c.col);
    raw.dedup_by_key(|c| c.col);
    let mut cells: Vec<Cell> = Vec::with_capacity(raw.len());
    for c in raw {
        let value = value_of(&c, ctx);
        let mut formula = None;
        if let Some(f) = &c.f {
            match f.kind.as_deref() {
                Some("shared") => {
                    if let Some(si) = f.si {
                        if f.text.trim().is_empty() {
                            formula = masters.get(&si).map(|(mc, mr, text)| {
                                no_prefix(&translate(
                                    text,
                                    c.col as i64 - *mc as i64,
                                    row as i64 - *mr as i64,
                                ))
                            });
                        } else {
                            masters.entry(si).or_insert((c.col, row, f.text.clone()));
                            formula = Some(no_prefix(&f.text));
                        }
                    }
                }
                Some("array") => {
                    if let Some(a) = f.reference.as_deref().and_then(Area::parse) {
                        arrays.push(a);
                    }
                    formula = (!f.text.trim().is_empty()).then(|| no_prefix(&f.text));
                }
                // 模拟运算表：没有写法，当值读
                Some("dataTable") => {}
                _ => formula = (!f.text.trim().is_empty()).then(|| no_prefix(&f.text)),
            }
        }
        let stale = formula.is_some() && (ctx.recalc || c.v.is_none());
        let cell = Cell {
            col: c.col,
            value,
            formula,
            stale,
        };
        if cell.is_blank() {
            continue;
        }
        cells.push(cell);
    }
    cells
}

fn value_of(c: &RawCell, ctx: &Ctx) -> Value {
    let v = c.v.as_deref().unwrap_or("");
    match c.t.as_deref() {
        Some("s") => match v
            .trim()
            .parse::<usize>()
            .ok()
            .and_then(|i| ctx.strings.get(i))
        {
            Some(s) if !s.is_empty() => Value::Text(s.clone()),
            _ => Value::Empty,
        },
        Some("inlineStr") => match c.inline.as_deref() {
            Some(s) if !s.is_empty() => Value::Text(s.to_string()),
            _ if !v.is_empty() => Value::Text(ooxml_unescape(v)),
            _ => Value::Empty,
        },
        Some("str") => {
            if v.is_empty() {
                Value::Text(String::new())
            } else {
                Value::Text(ooxml_unescape(v))
            }
        }
        Some("e") => Value::Error(v.trim().to_string()),
        Some("b") => Value::Bool(matches!(v.trim(), "1" | "true" | "TRUE")),
        Some("d") => match parse_date(v) {
            Some(serial) => Value::Date {
                serial,
                time_only: matches!(ctx.styles.kind(c.s), NumKind::Date { time_only: true }),
            },
            None if v.trim().is_empty() => Value::Empty,
            None => Value::Text(v.trim().to_string()),
        },
        _ => {
            let raw = v.trim();
            if raw.is_empty() {
                return Value::Empty;
            }
            match raw.parse::<f64>() {
                Ok(x) => match ctx.styles.kind(c.s) {
                    NumKind::Date { time_only } => Value::Date {
                        serial: if ctx.date1904 { x + OFFSET_1904 } else { x },
                        time_only,
                    },
                    NumKind::Percent => Value::Percent(x),
                    NumKind::Plain => Value::Number(x),
                },
                Err(_) => Value::Text(raw.to_string()),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_and_paths() {
        assert_eq!(unesc("a\r\nb\rc&#13;&amp;"), "a\nb\nc\r&");
        assert_eq!(ooxml_unescape("a_x000D_b_x005F_x000D_"), "a\rb_x000D_");
        assert_eq!(ooxml_unescape("_xD83D__xDE00_!"), "😀!");
        assert_eq!(ooxml_unescape("no_x00escape"), "no_x00escape");
        assert_eq!(
            resolve("xl/", "worksheets/sheet1.xml"),
            "xl/worksheets/sheet1.xml"
        );
        assert_eq!(
            resolve("xl/worksheets/", "../drawings/d1.xml"),
            "xl/drawings/d1.xml"
        );
        assert_eq!(
            resolve("xl/", "/xl/strings/shared.xml"),
            "xl/strings/shared.xml"
        );
        assert_eq!(rels_of("xl/workbook.xml"), "xl/_rels/workbook.xml.rels");
        assert_eq!(rels_of("workbook.xml"), "_rels/workbook.xml.rels");
        assert_eq!(
            percent_decoded("worksheets/sheet%201.xml"),
            "worksheets/sheet 1.xml"
        );
        assert!(
            is_end_tag(b"<row/></")
                && is_end_tag(b"</x:")
                && !is_end_tag(b"<x:")
                && !is_end_tag(b"</:")
        );
    }
}
