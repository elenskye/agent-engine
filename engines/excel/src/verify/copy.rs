//! 复制表带对象的核对（`docs/design.md` §9）：自己读新旧两份，复制出来的表的每条关系和原表的一一对上
//! （同一个关系号、同一类）；图片、背景图共用原来的部件，别的都是新部件（包里原来没有、内容类型和原来的一样）。
//! 各部件和原来的那份比，只差在自己算出来的地方：图表的 `c:f` 里原表换成新表（别的表不动）；表格对象的 `id`、名字
//! 和计算列、汇总行里的表名；VML 的块号和图形编号。另查表格对象的名字整份不重、不像格子地址，`id` 整份不重，
//! VML 用的块别的 VML 没用。复制出来的表的 `<cols>` 和原表一样（`verify/columns.rs`）。不调用写入器（`sheets::copy`）。

use super::fail;
use super::pkg::{Rel, Zip, owner_of};
use super::sheets::canon;
use super::structured::renamed_table;
use crate::error::{Error, Result};
use crate::sheets::SheetEdit;
use crate::xml::attr;
use quick_xml::Reader;
use quick_xml::events::Event;
use std::collections::{BTreeSet, HashMap, HashSet};

const SHARED: &[&str] = &["image", "hdphoto", "media", "video", "audio"];

fn low(s: &str) -> String {
    s.to_lowercase()
}

/// 部件的内容类型：Override，没有就按扩展名的 Default。
fn content_type(z: &Zip<'_>, part: &str) -> Result<Option<String>> {
    let xml = z.text("[Content_Types].xml")?.ok_or(Error::VerifyFailed)?;
    let want = low(part.trim_start_matches('/'));
    let ext = want.rsplit_once('.').map(|(_, e)| e.to_string());
    let mut by_ext = None;
    let mut r = Reader::from_str(&xml);
    loop {
        match r.read_event() {
            Ok(Event::Empty(e) | Event::Start(e)) => match e.local_name().as_ref() {
                "Override" => {
                    if attr(&e, "PartName").is_some_and(|p| low(p.trim_start_matches('/')) == want)
                    {
                        return Ok(attr(&e, "ContentType"));
                    }
                }
                "Default" if attr(&e, "Extension").map(|x| low(&x)) == ext => {
                    by_ext = attr(&e, "ContentType");
                }
                _ => {}
            },
            Ok(Event::Eof) => return Ok(by_ext),
            Err(_) => return fail(),
            _ => {}
        }
    }
}

/// 把这几种元素里的字挖掉：(剩下的 XML, 挖出来的字（反转义过），照先后)。
fn hollow(xml: &str, names: &[&str]) -> Result<(String, Vec<String>)> {
    let mut r = Reader::from_str(xml);
    r.config_mut().check_end_names = false;
    let mut out = String::with_capacity(xml.len());
    let mut texts = vec![];
    let mut last = 0;
    let mut open: Option<(String, usize)> = None;
    loop {
        let at = r.buffer_position() as usize;
        match r.read_event() {
            Ok(Event::Start(e)) if open.is_none() => {
                let name = e.local_name().as_ref().to_string();
                if names.contains(&name.as_str()) {
                    open = Some((name, r.buffer_position() as usize));
                }
            }
            Ok(Event::End(e)) => {
                if let Some((name, start)) = &open
                    && e.local_name().as_ref() == name.as_str()
                {
                    let raw = &xml[*start..at];
                    texts.push(
                        quick_xml::escape::unescape(raw)
                            .map_err(|_| Error::VerifyFailed)?
                            .into_owned(),
                    );
                    out.push_str(&xml[last..*start]);
                    last = at;
                    open = None;
                }
            }
            Ok(Event::Eof) => break,
            Err(_) => return fail(),
            _ => {}
        }
    }
    out.push_str(&xml[last..]);
    Ok((out, texts))
}

/// 根元素是 `table` 的开始标签里的属性：(全部属性（除了 `id`、`name`、`displayName`）, id, 名字)。
type TableHead = (Vec<(String, String)>, u32, String);

fn table_head(xml: &str) -> Result<(TableHead, usize)> {
    let mut r = Reader::from_str(xml);
    loop {
        match r.read_event() {
            Ok(Event::Start(e) | Event::Empty(e)) if e.local_name().as_ref() == "table" => {
                let mut rest = vec![];
                let (mut id, mut name, mut display) = (None, None, None);
                for a in e.attributes().flatten() {
                    let k: &str = a.key.as_ref();
                    let v = crate::xml::attr_value(&a.value).ok_or(Error::VerifyFailed)?;
                    match k {
                        "id" => id = v.parse::<u32>().ok(),
                        "name" => name = Some(v),
                        "displayName" => display = Some(v),
                        _ => rest.push((k.to_string(), v)),
                    }
                }
                let name = display.or(name).ok_or(Error::VerifyFailed)?;
                return Ok((
                    (rest, id.ok_or(Error::VerifyFailed)?, name),
                    r.buffer_position() as usize,
                ));
            }
            Ok(Event::Eof) | Err(_) => return fail(),
            _ => {}
        }
    }
}

/// 整份里的表格对象：(部件, id, 名字)。
fn all_tables(z: &Zip<'_>) -> Result<Vec<(String, u32, String)>> {
    let mut out = vec![];
    for name in z.names.clone() {
        let rels = name.to_lowercase();
        if !rels.ends_with(".rels") {
            continue;
        }
        let owner = owner_of(&name);
        for rel in z.rels(&owner)? {
            if rel.kind == "table"
                && !out.iter().any(|(p, _, _)| *p == rel.target)
                && let Some(xml) = z.text(&rel.target)?
            {
                let ((_, id, n), _) = table_head(&xml)?;
                out.push((rel.target, id, n));
            }
        }
    }
    Ok(out)
}

/// 定义的名称（小写）。
fn defined_names(z: &Zip<'_>) -> Result<Vec<String>> {
    let wb = z.workbook()?;
    let xml = z.text(&wb)?.ok_or(Error::VerifyFailed)?;
    let mut out = vec![];
    let mut r = Reader::from_str(&xml);
    loop {
        match r.read_event() {
            Ok(Event::Start(e) | Event::Empty(e)) if e.local_name().as_ref() == "definedName" => {
                out.extend(attr(&e, "name").map(|n| low(&n)));
            }
            Ok(Event::Eof) => return Ok(out),
            Err(_) => return fail(),
            _ => {}
        }
    }
}

/// VML 用的块：`o:idmap` 写的和图形编号落的块。
fn vml_blocks(xml: &str) -> BTreeSet<u32> {
    let mut out = BTreeSet::new();
    let mut r = Reader::from_str(xml);
    r.config_mut().check_end_names = false;
    loop {
        match r.read_event() {
            Ok(Event::Start(e) | Event::Empty(e)) => {
                if e.local_name().as_ref() == "idmap"
                    && let Some(d) = attr(&e, "data")
                {
                    out.extend(d.split(',').filter_map(|x| x.trim().parse::<u32>().ok()));
                }
                for key in ["id", "spid"] {
                    if let Some(n) = attr(&e, key).and_then(|v| {
                        v.strip_prefix("_x0000_s")
                            .and_then(|n| n.parse::<u32>().ok())
                    }) {
                        out.insert(n / 1024);
                    }
                }
            }
            Ok(Event::Eof) | Err(_) => return out,
            _ => {}
        }
    }
}

/// VML 去掉块号和图形编号以后的样子，和每个图形编号照先后（块内的号）。
fn vml_shape(xml: &str) -> (String, Vec<u32>) {
    let mut out = String::with_capacity(xml.len());
    let mut nums = vec![];
    let mut rest = xml;
    loop {
        let a = rest.find("_x0000_s");
        let b = rest.find("data=\"");
        match (a, b) {
            (Some(i), b) if b.is_none_or(|j| i < j) => {
                out.push_str(&rest[..i + 8]);
                let tail = &rest[i + 8..];
                let n = tail
                    .find(|c: char| !c.is_ascii_digit())
                    .unwrap_or(tail.len());
                if let Ok(v) = tail[..n].parse::<u32>() {
                    nums.push(v % 1024);
                }
                out.push('#');
                rest = &tail[n..];
            }
            (_, Some(j)) => {
                out.push_str(&rest[..j + 6]);
                let tail = &rest[j + 6..];
                let n = tail.find('"').unwrap_or(tail.len());
                // 只有 idmap 的 data 是块号；别的 data 照原样比
                let tag = &out[out.rfind('<').unwrap_or(0)..];
                if tag.contains("idmap") {
                    out.push('#');
                } else {
                    out.push_str(&tail[..n]);
                }
                rest = &tail[n..];
            }
            _ => {
                out.push_str(rest);
                return (out, nums);
            }
        }
    }
}

/// 比一对部件（原来的、复制出来的）和它们下面的关系。
struct Check<'z, 'a> {
    old: &'z Zip<'z>,
    new: &'z Zip<'z>,
    /// 原表、新表的名字（图表 `c:f` 里换的）。
    from: String,
    to: String,
    /// 这一项里表格对象的 (原名, 新名)。
    tables: Vec<(String, String)>,
    /// 新部件不该重复（两处复制落到同一个部件）。
    seen: HashSet<String>,
    hidden: &'a mut HashMap<String, String>,
    originals: &'a HashMap<String, String>,
}

impl Check<'_, '_> {
    fn rels(&mut self, old_part: &str, new_part: &str) -> Result<()> {
        let mut a: Vec<Rel> = self.old.rels(old_part)?;
        let mut b: Vec<Rel> = self.new.rels(new_part)?;
        a.sort_by(|x, y| x.id.cmp(&y.id));
        b.sort_by(|x, y| x.id.cmp(&y.id));
        if a.len() != b.len() {
            return fail();
        }
        for (o, n) in a.iter().zip(&b) {
            // 图形上跳到工作簿里某处的超链接（`#表!A1`）不是部件：照抄
            if o.kind == "hyperlink" && o.id == n.id && n.kind == "hyperlink" {
                if o.target != n.target {
                    return fail();
                }
                continue;
            }
            if o.id != n.id || o.kind != n.kind || self.new.name(&n.target).is_none() {
                return fail();
            }
            if SHARED.contains(&o.kind.as_str()) {
                if low(&o.target) != low(&n.target) {
                    return fail();
                }
                continue;
            }
            if self.old.name(&n.target).is_some() || !self.seen.insert(low(&n.target)) {
                return fail();
            }
            if content_type(self.old, &o.target)? != content_type(self.new, &n.target)? {
                return fail();
            }
            self.part(&o.kind, &o.target, &n.target)?;
        }
        Ok(())
    }

    fn part(&mut self, kind: &str, old_part: &str, new_part: &str) -> Result<()> {
        let ob = self.old.bytes(old_part)?.ok_or(Error::VerifyFailed)?;
        let nb = self.new.bytes(new_part)?.ok_or(Error::VerifyFailed)?;
        match kind {
            "chart" | "chartEx" => {
                let text = |b: Vec<u8>| String::from_utf8(b).map_err(|_| Error::VerifyFailed);
                let (ot, nt) = (text(ob)?, text(nb)?);
                // 元素树上除 `f` 外逐字一样（和增删行列后的图表同一个比法，`verify/charts.rs`）
                match (super::charts::dom(&ot), super::charts::dom(&nt)) {
                    (Some(a), Some(b)) if super::charts::same_but_refs(&a, &b) => {}
                    _ => return Err(Error::VerifyFailed),
                }
                let (os, of) = hollow(&ot, &["f"])?;
                let (ns, nf) = hollow(&nt, &["f"])?;
                let from = low(&self.from);
                let to = self.to.clone();
                let map = |n: &str| {
                    if low(n) == from {
                        to.clone()
                    } else {
                        n.to_string()
                    }
                };
                let same = |n: &str| n.to_string();
                if os != ns || of.len() != nf.len() {
                    return fail();
                }
                let mut allocated = HashMap::new();
                for (o, n) in of.iter().zip(&nf) {
                    let id = low(o.trim());
                    if kind == "chartEx" && id.starts_with("_xlchart.") {
                        let formula = self.originals.get(&id).ok_or(Error::VerifyFailed)?;
                        let dest = low(n.trim());
                        if !dest.starts_with("_xlchart.") || self.originals.contains_key(&dest) {
                            return fail();
                        }
                        if let Some(prior) = allocated.insert(id, dest.clone()) {
                            if prior != dest {
                                return fail();
                            }
                        } else if self.hidden.insert(dest, canon(formula, &map)).is_some() {
                            return fail();
                        }
                    } else if canon(o, &map) != canon(n, &same) {
                        return fail();
                    }
                }
            }
            "vmlDrawing" => {
                let text = |b: Vec<u8>| String::from_utf8(b).map_err(|_| Error::VerifyFailed);
                let (o, n) = (text(ob)?, text(nb)?);
                if vml_shape(&o) != vml_shape(&n) {
                    return fail();
                }
                // 新块别的 VML 没用过
                let mine = vml_blocks(&n);
                for name in self.new.names.clone() {
                    if low(&name) == low(new_part) || !low(&name).ends_with(".vml") {
                        continue;
                    }
                    let other = self.new.text(&name)?.unwrap_or_default();
                    if vml_blocks(&other).intersection(&mine).next().is_some() {
                        return fail();
                    }
                }
            }
            "table" => {
                let text = |b: Vec<u8>| String::from_utf8(b).map_err(|_| Error::VerifyFailed);
                let (o, n) = (text(ob)?, text(nb)?);
                let ((o_rest, _, o_name), o_end) = table_head(&o)?;
                let ((n_rest, _, n_name), n_end) = table_head(&n)?;
                if o_rest != n_rest || !fresh_name(&o_name, &n_name) {
                    return fail();
                }
                let names = ["calculatedColumnFormula", "totalsRowFormula"];
                let (os, of) = hollow(&o, &names)?;
                let (ns, nf) = hollow(&n, &names)?;
                // 根的开始标签在挖掉的字前面，切开比剩下的
                if os[o_end..] != ns[n_end..]
                    || of.len() != nf.len()
                    || of
                        .iter()
                        .zip(&nf)
                        .any(|(a, b)| renamed_table(a, &o_name, &n_name) != *b)
                {
                    return fail();
                }
                self.tables.push((o_name, n_name));
            }
            _ => {
                if ob != nb {
                    return fail();
                }
            }
        }
        self.rels(old_part, new_part)
    }
}

/// 像格子地址或 R1C1。
fn cellish(name: &str) -> bool {
    let up = name.to_ascii_uppercase();
    let letters = up.chars().take_while(char::is_ascii_alphabetic).count();
    let digits = &up[letters..];
    if (1..=3).contains(&letters)
        && !digits.is_empty()
        && digits.chars().all(|c| c.is_ascii_digit())
    {
        return true;
    }
    let mut s = up.as_str();
    if let Some(t) = s.strip_prefix('R') {
        s = t.trim_start_matches(|c: char| c.is_ascii_digit());
    }
    if let Some(t) = s.strip_prefix('C') {
        s = t.trim_start_matches(|c: char| c.is_ascii_digit());
    }
    s.is_empty()
}

/// 复制出来的表格对象名：原名后面接数字（或 `_` 加数字），不像格子地址。
fn fresh_name(old: &str, new: &str) -> bool {
    let Some(tail) = new.strip_prefix(old) else {
        return false;
    };
    let digits = tail.strip_prefix('_').unwrap_or(tail);
    !digits.is_empty() && digits.chars().all(|c| c.is_ascii_digit()) && !cellish(new)
}

/// 核对每一项复制带的对象；交回每一项里表格对象的 (原名, 新名)，新表格子公式的预期要用。
pub(super) fn compare_copies(
    before: &[u8],
    after: &[u8],
    req: &SheetEdit,
    max: u64,
    hidden: &mut HashMap<String, String>,
) -> Result<Vec<Vec<(String, String)>>> {
    if req.copy.is_empty() {
        return Ok(vec![]);
    }
    let old = Zip::open(before, max)?;
    let new = Zip::open(after, max)?;
    let originals = super::charts::chart_names(&old)?;
    let old_sheets = old.sheets()?;
    let new_sheets = new.sheets()?;
    let find = |list: &[(String, Option<Rel>)], name: &str| -> Result<String> {
        list.iter()
            .find(|(n, _)| low(n) == low(name))
            .and_then(|(_, r)| r.as_ref().map(|r| r.target.clone()))
            .ok_or(Error::VerifyFailed)
    };
    // 原表改名了的：图表里换成新表之前，原表写的是改完以后的名字
    let renamed: HashMap<String, String> = req
        .rename
        .iter()
        .map(|r| (low(&r.sheet), r.to.clone()))
        .collect();
    let mut out = vec![];
    let mut seen = HashSet::new();
    for c in &req.copy {
        let src = find(&old_sheets, &c.sheet)?;
        let copy = find(&new_sheets, &c.name)?;
        let from = renamed
            .get(&low(&c.sheet))
            .cloned()
            .unwrap_or_else(|| c.sheet.clone());
        let mut check = Check {
            old: &old,
            new: &new,
            from,
            to: c.name.clone(),
            tables: vec![],
            seen,
            hidden,
            originals: &originals,
        };
        check.rels(&src, &copy)?;
        seen = check.seen;
        // 列宽、列样式和源表一样（`verify/columns.rs`，没有增删列）。
        let head = |z: &Zip<'_>, part: &str| z.head(part)?.ok_or(Error::VerifyFailed);
        super::columns::follow(&head(&old, &src)?, &head(&new, &copy)?, None)?;
        out.push(check.tables);
    }
    // 表格对象：名字（不分大小写，连定义的名称）、id 整份不重
    let tables = all_tables(&new)?;
    let mut names: HashSet<String> = HashSet::new();
    let mut ids: HashSet<u32> = HashSet::new();
    for (_, id, n) in &tables {
        if !names.insert(low(n)) || !ids.insert(*id) {
            return fail();
        }
    }
    let added: HashSet<String> = out.iter().flatten().map(|(_, n)| low(n)).collect();
    if defined_names(&new)?.iter().any(|n| added.contains(n)) {
        return fail();
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copied_table_names_and_vml_shapes() {
        assert!(fresh_name("明细", "明细2"));
        assert!(fresh_name("AB", "AB_2"));
        assert!(!fresh_name("AB", "AB2"));
        assert!(!fresh_name("明细", "明细"));
        let a =
            r#"<o:idmap v:ext="edit" data="1"/><v:shape id="_x0000_s1025" o:spid="_x0000_s1025"/>"#;
        let b =
            r#"<o:idmap v:ext="edit" data="3"/><v:shape id="_x0000_s3073" o:spid="_x0000_s3073"/>"#;
        assert_eq!(vml_shape(a), vml_shape(b));
        assert_eq!(vml_blocks(b), BTreeSet::from([3]));
        let (rest, f) = hollow("<c:ser><c:f>'销售'!$A$1</c:f></c:ser>", &["f"]).unwrap();
        assert_eq!(
            (rest.as_str(), f),
            (
                "<c:ser><c:f></c:f></c:ser>",
                vec!["'销售'!$A$1".to_string()]
            )
        );
    }
}
