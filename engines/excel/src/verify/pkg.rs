//! 核对自己的一份包读法：按真解压的字节卡上限读部件（名字不分大小写）、读关系、找工作簿和每张表的部件。
//! 写入器用 `crate::pkg`；核对不用它（`tests/rules.rs` 守着），路径换算错了不会两边一起错。

use crate::error::{Error, Result};
use crate::xml::attr;
use quick_xml::Reader;
use quick_xml::events::Event;
use std::cell::RefCell;
use std::collections::HashSet;
use std::io::{Cursor, Read};

/// 解压时数着字节，超过上限交 `TooLarge`（ZIP 头里写的大小可能是假的）。
fn read_limited(r: impl Read, max: u64) -> Result<Vec<u8>> {
    let mut out = vec![];
    r.take(max.saturating_add(1))
        .read_to_end(&mut out)
        .map_err(|_| Error::VerifyFailed)?;
    if out.len() as u64 > max {
        return Err(Error::TooLarge {
            limit_mb: max / (1024 * 1024),
        });
    }
    Ok(out)
}

/// 一条包里的关系（外部的不要）：编号、类型的最后一段（`worksheet`、`table`…）、包里的路径。
#[derive(Debug, Clone)]
pub(super) struct Rel {
    pub id: String,
    pub kind: String,
    pub target: String,
}

/// 关系部件里的关系，目标相对 `base`（关系所属部件的目录，带不带结尾的 `/` 都行）解开。
pub(super) fn relations(xml: &str, base: &str) -> Vec<Rel> {
    let mut out = vec![];
    let mut r = Reader::from_str(xml);
    loop {
        match r.read_event() {
            Ok(Event::Empty(e) | Event::Start(e)) if e.local_name().as_ref() == "Relationship" => {
                if attr(&e, "TargetMode").as_deref() == Some("External") {
                    continue;
                }
                if let (Some(id), Some(ty), Some(target)) =
                    (attr(&e, "Id"), attr(&e, "Type"), attr(&e, "Target"))
                {
                    out.push(Rel {
                        id,
                        kind: ty.rsplit('/').next().unwrap_or("").to_string(),
                        target: join(base, &target),
                    });
                }
            }
            Ok(Event::Eof) | Err(_) => return out,
            _ => {}
        }
    }
}

/// 目标 → 包里的路径：`/` 开头从根算，别的接在 `base` 后面，`..` 往上。
pub(super) fn join(base: &str, target: &str) -> String {
    if let Some(abs) = target.strip_prefix('/') {
        return abs.to_string();
    }
    let mut parts: Vec<&str> = base.split('/').filter(|p| !p.is_empty()).collect();
    for p in target.split('/') {
        match p {
            ".." => {
                parts.pop();
            }
            "." | "" => {}
            p => parts.push(p),
        }
    }
    parts.join("/")
}

/// 部件 → 它的关系部件（根的关系 `""` 是 `_rels/.rels`）。
pub(super) fn rels_name(part: &str) -> String {
    match part.rsplit_once('/') {
        Some((dir, file)) => format!("{dir}/_rels/{file}.rels"),
        None => format!("_rels/{part}.rels"),
    }
}

/// 关系部件 `a/_rels/b.xml.rels` 是谁的：`a/b.xml`（包的 `_rels/.rels` 是空串）。`rels_name` 反过来。
pub(super) fn owner_of(rels: &str) -> String {
    let (dir, file) = rels.rsplit_once('/').unwrap_or(("", rels));
    let dir = dir
        .strip_suffix("_rels")
        .unwrap_or(dir)
        .trim_end_matches('/');
    let file = file.strip_suffix(".rels").unwrap_or(file);
    if dir.is_empty() {
        file.to_string()
    } else {
        format!("{dir}/{file}")
    }
}

/// 部件所在的目录（不带结尾的 `/`）。
fn dir(part: &str) -> &str {
    part.rsplit_once('/').map_or("", |(d, _)| d)
}

/// 打开的包。
pub(super) struct Zip<'a> {
    zip: RefCell<zip::ZipArchive<Cursor<&'a [u8]>>>,
    /// 包里的名字，照原来的先后。
    pub names: Vec<String>,
    max: u64,
    data: &'a [u8],
}

impl<'a> Zip<'a> {
    pub(super) fn open(data: &'a [u8], max: u64) -> Result<Zip<'a>> {
        let zip = zip::ZipArchive::new(Cursor::new(data)).map_err(|_| Error::VerifyFailed)?;
        let names = zip
            .file_names()
            .filter_map(|n| n.ok().map(|n| n.into_owned()))
            .collect();
        Ok(Zip {
            zip: RefCell::new(zip),
            names,
            max,
            data,
        })
    }

    /// 一个部件压缩后的样子：(压缩方法, CRC, 解压后的大小, 压缩后的字节)。名字照包里精确的写法；读不到交 `None`。
    fn raw(&self, name: &str) -> Option<(zip::CompressionMethod, u32, u64, &'a [u8])> {
        let mut zip = self.zip.borrow_mut();
        let f = zip.by_name_raw(name.as_bytes()).ok()?;
        let start = usize::try_from(f.data_start()?).ok()?;
        let end = start.checked_add(usize::try_from(f.compressed_size()).ok()?)?;
        Some((
            f.compression(),
            f.crc32(),
            f.size(),
            self.data.get(start..end)?,
        ))
    }

    /// 两份包里这个部件（名字照包里精确的写法）的压缩方法、CRC、大小和压缩后的字节都一样：写入器按原压缩字节
    /// 复制的，解压出来一定一样，核对不用再解压读它（`docs/design.md` §9「没动的跳过」）。
    pub(super) fn same_raw(&self, other: &Zip<'_>, name: &str) -> bool {
        match (self.raw(name), other.raw(name)) {
            (Some(a), Some(b)) => a == b,
            _ => false,
        }
    }

    /// 包里的真名字：先精确，再不分大小写（OPC 的部件名不分大小写）。
    pub(super) fn name(&self, want: &str) -> Option<&str> {
        let want = want.trim_start_matches('/');
        self.names
            .iter()
            .find(|n| *n == want)
            .or_else(|| self.names.iter().find(|n| n.eq_ignore_ascii_case(want)))
            .map(String::as_str)
    }

    pub(super) fn bytes(&self, want: &str) -> Result<Option<Vec<u8>>> {
        let Some(name) = self.name(want).map(String::from) else {
            return Ok(None);
        };
        let mut zip = self.zip.borrow_mut();
        let f = zip.by_name(&name).map_err(|_| Error::VerifyFailed)?;
        read_limited(f, self.max).map(Some)
    }

    /// 工作表在 `sheetData` 前面的那一段（列宽这些）：边解压边找，找到就停，大表不用整份解压。没有
    /// `sheetData` 的交整份。
    pub(super) fn head(&self, want: &str) -> Result<Option<String>> {
        let Some(name) = self.name(want).map(String::from) else {
            return Ok(None);
        };
        let mut zip = self.zip.borrow_mut();
        let mut f = zip.by_name(&name).map_err(|_| Error::VerifyFailed)?;
        let mut out: Vec<u8> = vec![];
        let mut chunk = [0u8; 64 * 1024];
        loop {
            let n = f.read(&mut chunk).map_err(|_| Error::VerifyFailed)?;
            if n == 0 {
                break;
            }
            let from = out.len().saturating_sub(16);
            out.extend_from_slice(&chunk[..n]);
            if out.len() as u64 > self.max {
                return Err(Error::TooLarge {
                    limit_mb: self.max / (1024 * 1024),
                });
            }
            if let Some(i) = memchr::memmem::find(&out[from..], b"sheetData") {
                let at = from + i;
                let lt = out[..at].iter().rposition(|&b| b == b'<').unwrap_or(at);
                out.truncate(lt);
                break;
            }
        }
        String::from_utf8(out)
            .map(Some)
            .map_err(|_| Error::VerifyFailed)
    }

    /// 部件的文字；不是 UTF-8 算核对不过。
    pub(super) fn text(&self, name: &str) -> Result<Option<String>> {
        match self.bytes(name)? {
            Some(b) => String::from_utf8(b)
                .map(Some)
                .map_err(|_| Error::VerifyFailed),
            None => Ok(None),
        }
    }

    /// 部件的关系（外部的不要）。
    pub(super) fn rels(&self, part: &str) -> Result<Vec<Rel>> {
        Ok(self
            .text(&rels_name(part))?
            .map(|xml| relations(&xml, dir(part)))
            .unwrap_or_default())
    }

    /// 工作簿的路径：根关系里的 `officeDocument`，没有就是 `xl/workbook.xml`。
    pub(super) fn workbook(&self) -> Result<String> {
        Ok(self
            .rels("")?
            .into_iter()
            .find(|r| r.kind == "officeDocument")
            .map_or_else(|| "xl/workbook.xml".into(), |r| r.target))
    }

    /// 工作簿里的每张表，照先后：(名字, 指着它的关系)。
    pub(super) fn sheets(&self) -> Result<Vec<(String, Option<Rel>)>> {
        let wb = self.workbook()?;
        let rels = self.rels(&wb)?;
        let xml = self.text(&wb)?.ok_or(Error::VerifyFailed)?;
        let mut out = vec![];
        let mut r = Reader::from_str(&xml);
        loop {
            match r.read_event() {
                Ok(Event::Empty(e) | Event::Start(e)) if e.local_name().as_ref() == "sheet" => {
                    let id = attr(&e, "id");
                    let rel = rels.iter().find(|r| Some(&r.id) == id.as_ref()).cloned();
                    out.push((attr(&e, "name").unwrap_or_default(), rel));
                }
                Ok(Event::Eof) => return Ok(out),
                Err(_) => return Err(Error::VerifyFailed),
                _ => {}
            }
        }
    }
}

/// 新旧两份里读出来一定一样的工作表（`docs/design.md` §9「没动的跳过」）：同名的表指着同一个部件，
/// 部件按原压缩字节复制，共享字符串和样式表要么也没动，要么原有的条目（`si`；`numFmt`、`cellXfs` 的 `xf`）
/// 一条不差地排在前面，工作簿的日期系统也没变。calamine 读一张表的值只看这几处，这样的表核对不用再读；
/// 别的情况照旧全读。
pub(super) struct Kept {
    /// 小写的表名。
    sheets: HashSet<String>,
    /// 共享字符串、样式和日期系统：原有的都没变。
    stable: bool,
}

impl Kept {
    pub(super) fn read(before: &[u8], after: &[u8], max: u64) -> Result<Kept> {
        let (old, new) = (Zip::open(before, max)?, Zip::open(after, max)?);
        Kept::of(&old, &new)
    }

    pub(super) fn of(old: &Zip<'_>, new: &Zip<'_>) -> Result<Kept> {
        let mut sheets = HashSet::new();
        let (wb_old, wb_new) = (old.workbook()?, new.workbook()?);
        let shared = |kind: &str| -> Result<bool> {
            let find = |z: &Zip<'_>, wb: &str| -> Result<Option<String>> {
                Ok(z.rels(wb)?
                    .into_iter()
                    .find(|r| r.kind == kind)
                    .and_then(|r| z.name(&r.target).map(String::from)))
            };
            let lists: &[(&str, &str)] = if kind == "sharedStrings" {
                &[("sst", "si")]
            } else {
                &[("numFmts", "numFmt"), ("cellXfs", "xf")]
            };
            match (find(old, &wb_old)?, find(new, &wb_new)?) {
                (None, None) => Ok(true),
                (Some(a), Some(b)) if a == b && new.same_raw(old, &a) => Ok(true),
                (Some(a), Some(b)) => {
                    let (Some(x), Some(y)) = (old.text(&a)?, new.text(&b)?) else {
                        return Ok(false);
                    };
                    Ok(lists.iter().all(|(parent, child)| {
                        match (children(&x, parent, child), children(&y, parent, child)) {
                            (Some(p), Some(q)) => q.len() >= p.len() && q[..p.len()] == p[..],
                            _ => false,
                        }
                    }))
                }
                _ => Ok(false),
            }
        };
        // 日期系统也决定读出来的值（1904 的序号差 1462 天）。
        let date1904 = |z: &Zip<'_>, wb: &str| -> Result<Option<bool>> {
            Ok(z.text(wb)?.map(|xml| uses_1904(&xml)))
        };
        if !(shared("sharedStrings")? && shared("styles")?)
            || date1904(old, &wb_old)? != date1904(new, &wb_new)?
        {
            return Ok(Kept {
                sheets,
                stable: false,
            });
        }
        let now = new.sheets()?;
        for (name, rel) in old.sheets()? {
            let Some(rel) = rel else { continue };
            let same_part = now
                .iter()
                .any(|(n, r)| *n == name && r.as_ref().is_some_and(|r| r.target == rel.target));
            if same_part && old.name(&rel.target).is_some_and(|p| new.same_raw(old, p)) {
                sheets.insert(name.to_lowercase());
            }
        }
        Ok(Kept {
            sheets,
            stable: true,
        })
    }

    /// 一样的字节在新旧两份里读出来一定一样（共享字符串、样式、日期系统没变或只往后加）。
    pub(super) fn stable(&self) -> bool {
        self.stable
    }

    /// 这张表（表名不分大小写）新旧读出来一定一样。
    pub(super) fn sheet(&self, name: &str) -> bool {
        self.sheets.contains(&name.to_lowercase())
    }
}

/// 工作簿的 `workbookPr` 写了 `date1904` 吗。
fn uses_1904(workbook: &str) -> bool {
    let mut r = Reader::from_str(workbook);
    loop {
        match r.read_event() {
            Ok(Event::Start(e) | Event::Empty(e)) if e.local_name().as_ref() == "workbookPr" => {
                return matches!(attr(&e, "date1904").as_deref(), Some("1" | "true"));
            }
            Ok(Event::Eof) | Err(_) => return false,
            _ => {}
        }
    }
}

/// 所有叫 `parent` 的元素下面一层叫 `child` 的元素的原文，照先后。读不懂交 `None`。
fn children<'x>(xml: &'x str, parent: &str, child: &str) -> Option<Vec<&'x str>> {
    let mut r = Reader::from_str(xml);
    let mut out = vec![];
    let mut depth = 0usize;
    let mut inside: Option<usize> = None;
    loop {
        let at = r.buffer_position() as usize;
        match r.read_event().ok()? {
            Event::Start(e) => {
                let local = e.local_name();
                if inside == Some(depth) && local.as_ref() == child {
                    let end = e.to_end().into_owned();
                    r.read_to_end(end.name()).ok()?;
                    out.push(&xml[at..r.buffer_position() as usize]);
                    continue;
                }
                depth += 1;
                if inside.is_none() && local.as_ref() == parent {
                    inside = Some(depth);
                }
            }
            Event::Empty(e) => {
                if inside == Some(depth) && e.local_name().as_ref() == child {
                    out.push(&xml[at..r.buffer_position() as usize]);
                }
            }
            Event::End(_) => {
                if inside == Some(depth) {
                    inside = None;
                }
                depth = depth.checked_sub(1)?;
            }
            Event::Eof => return Some(out),
            _ => {}
        }
    }
}

/// XML 1.0 的字（§2.2）：Tab、换行、回车，和 U+0020 起除 U+FFFE、U+FFFF 以外的。核对自己的一份。
fn legal(c: char) -> bool {
    matches!(c, '\u{9}' | '\u{A}' | '\u{D}')
        || (c >= '\u{20}' && !matches!(c, '\u{FFFE}' | '\u{FFFF}'))
}

/// 转义（`&amp;`、`&#10;`）认得、换出来的字 XML 能存。
fn entities_ok(text: &str) -> bool {
    quick_xml::escape::unescape(text).is_ok_and(|t| t.chars().all(legal))
}

/// 整段的字都是 XML 能存的（同 `legal`，按字节查：大表几十 MB，逐字解码慢）：除 Tab、换行、回车以外没有
/// U+0020 以下的，也没有 U+FFFE、U+FFFF（UTF-8 是 EF BF BE、EF BF BF）。
fn all_legal(text: &str) -> bool {
    let b = text.as_bytes();
    b.iter()
        .all(|&x| x >= 0x20 || matches!(x, b'\t' | b'\n' | b'\r'))
        && memchr::memmem::find(b, "\u{FFFE}".as_bytes()).is_none()
        && memchr::memmem::find(b, "\u{FFFF}".as_bytes()).is_none()
}

/// 严格读一遍：只有 XML 能存的字（含 `&#1;` 这样转义写的）、一个根元素、开始结束成对、属性不重复、转义都认得。
fn sound(xml: &str) -> bool {
    if !all_legal(xml) {
        return false;
    }
    let mut r = Reader::from_str(xml);
    r.config_mut().check_end_names = true;
    let (mut depth, mut roots) = (0usize, 0usize);
    let attrs_ok = |e: &quick_xml::events::BytesStart| {
        // 原文的字上面查过了，没有 `&` 的不用再反转义。
        e.attributes()
            .all(|a| a.is_ok_and(|a| !a.value.contains('&') || entities_ok(&a.value)))
    };
    loop {
        match r.read_event() {
            Ok(Event::Start(e)) => {
                if depth == 0 {
                    roots += 1;
                }
                if !attrs_ok(&e) {
                    return false;
                }
                depth += 1;
            }
            Ok(Event::Empty(e)) => {
                if depth == 0 {
                    roots += 1;
                }
                if !attrs_ok(&e) {
                    return false;
                }
            }
            Ok(Event::End(_)) => match depth.checked_sub(1) {
                Some(d) => depth = d,
                None => return false,
            },
            Ok(Event::Text(t)) => {
                if depth == 0 && !t.trim().is_empty() {
                    return false;
                }
            }
            Ok(Event::GeneralRef(g)) => {
                if depth == 0 || !entities_ok(&format!("&{};", &*g)) {
                    return false;
                }
            }
            Ok(Event::Eof) => return depth == 0 && roots == 1,
            Err(_) => return false,
            _ => {}
        }
    }
}

/// 新文件里新写、改写过的 XML 部件（和原文件比字节不一样的，`.xml`、`.rels`、`.vml`）都要严格读得通、只有
/// XML 能存的字：写进控制字符、属性重复这类，Excel 打开会弹修复框。
pub(crate) fn rewritten_parts_sound(before: &[u8], after: &[u8], max: u64) -> Result<()> {
    let (old, new) = (Zip::open(before, max)?, Zip::open(after, max)?);
    for name in &new.names {
        let lower = name.to_ascii_lowercase();
        if !(lower.ends_with(".xml") || lower.ends_with(".rels") || lower.ends_with(".vml")) {
            continue;
        }
        if new.same_raw(&old, name) {
            continue;
        }
        let bytes = new.bytes(name)?.ok_or(Error::VerifyFailed)?;
        let same =
            old.names.iter().any(|n| n == name) && old.bytes(name)?.as_deref() == Some(&bytes[..]);
        if same {
            continue;
        }
        let text = String::from_utf8(bytes).map_err(|_| Error::VerifyFailed)?;
        if !sound(text.trim_start_matches('\u{FEFF}')) {
            return Err(Error::VerifyFailed);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strict_reading() {
        assert!(sound(
            "<?xml version=\"1.0\"?>\n<a x=\"1&#10;\"><b/>t &amp; u</a>"
        ));
        assert!(!sound("<a x=\"1\" x=\"2\"/>"));
        assert!(!sound("<a>\u{1}</a>"));
        assert!(!sound("<a><b></a>"));
        assert!(!sound("<a/><b/>"));
        assert!(!sound("<a>&bogus;</a>"));
        assert!(!sound("<a>"));
        assert!(!sound("<a>&#1;</a>"));
        assert!(!sound("<a x=\"&#11;\"/>"));
        assert!(!sound("<a>\u{FFFE}</a>"));
        assert!(!sound("<a x=\"\u{FFFF}\"/>"));
        assert!(sound("<a x=\"\u{FFFD}\">\u{10000}</a>"));
    }

    #[test]
    fn kept_lists_and_date_system() {
        let sst = "<sst><si><t>a</t></si><si><r><t>b</t></r></si></sst>";
        assert_eq!(
            children(sst, "sst", "si").unwrap(),
            ["<si><t>a</t></si>", "<si><r><t>b</t></r></si>"]
        );
        let styles = r#"<styleSheet><numFmts><numFmt numFmtId="164"/></numFmts><cellStyleXfs><xf/></cellStyleXfs><cellXfs><xf numFmtId="0"/><xf numFmtId="164"><alignment/></xf></cellXfs></styleSheet>"#;
        assert_eq!(
            children(styles, "cellXfs", "xf").unwrap(),
            [
                r#"<xf numFmtId="0"/>"#,
                r#"<xf numFmtId="164"><alignment/></xf>"#
            ]
        );
        assert_eq!(children("<a><b>", "a", "b"), None);
        assert!(uses_1904(
            r#"<workbook><workbookPr date1904="1"/></workbook>"#
        ));
        assert!(!uses_1904(r#"<workbook><workbookPr/></workbook>"#));
    }

    #[test]
    fn paths() {
        assert_eq!(
            join("xl", "worksheets/sheet1.xml"),
            "xl/worksheets/sheet1.xml"
        );
        assert_eq!(join("xl/worksheets/", "../tables/t.xml"), "xl/tables/t.xml");
        assert_eq!(join("xl", "/book/main.xml"), "book/main.xml");
        assert_eq!(rels_name("xl/workbook.xml"), "xl/_rels/workbook.xml.rels");
        assert_eq!(rels_name(""), "_rels/.rels");
    }
}
