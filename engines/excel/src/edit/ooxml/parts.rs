//! 写备注、超链接时改的部件：改过的、新建的、删掉的部件，表的关系，内容类型要加的。最后并进 `Repack`
//! （包里原来有的改写，没有的新建）。
use super::*;
use crate::pkg::{NewPart, relative, rels_edited, types_edited};

pub(super) const COMMENTS_REL: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/comments";
pub(super) const VML_REL: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/vmlDrawing";
pub(super) const LINK_REL: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink";
pub(super) const COMMENTS_CT: &str =
    "application/vnd.openxmlformats-officedocument.spreadsheetml.comments+xml";
pub(super) const VML_CT: &str = "application/vnd.openxmlformats-officedocument.vmlDrawing";
const EMPTY_RELS: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\"/>";

pub(super) struct Parts<'p, 'a> {
    pkg: &'p Package<'a>,
    /// 改过或新建的部件（名字照包里的写法）。
    docs: HashMap<String, String>,
    removed: Vec<String>,
    /// 内容类型要加的 Override：(部件, 类型)。
    types: Vec<(String, String)>,
    /// 要加 `vml` 扩展名的 Default。
    vml_default: bool,
    /// 这一批给出去的新名字（新部件可能还在别处攒着，没进 `docs`）。
    reserved: Vec<String>,
}

impl<'p, 'a> Parts<'p, 'a> {
    pub(super) fn new(pkg: &'p Package<'a>) -> Self {
        Parts {
            pkg,
            docs: HashMap::new(),
            removed: vec![],
            types: vec![],
            vml_default: false,
            reserved: vec![],
        }
    }

    fn key(&self, name: &str) -> String {
        self.pkg.actual(name).unwrap_or_else(|| name.to_string())
    }

    /// 这一刻的部件；删掉的、没有的交 `None`。
    pub(super) fn text(&self, name: &str) -> Result<Option<String>, Fail> {
        let key = self.key(name);
        if self.removed.iter().any(|r| r.eq_ignore_ascii_case(&key)) {
            return Ok(None);
        }
        match self.docs.get(&key) {
            Some(x) => Ok(Some(x.clone())),
            None => Ok(self.pkg.read(&key)?),
        }
    }

    pub(super) fn put(&mut self, name: &str, xml: String) {
        let key = self.key(name);
        self.removed.retain(|r| !r.eq_ignore_ascii_case(&key));
        self.docs.insert(key, xml);
    }

    pub(super) fn remove(&mut self, name: &str) {
        let key = self.key(name);
        self.docs.remove(&key);
        if self.pkg.has(&key) {
            self.removed.push(key.clone());
        }
        self.types.retain(|(p, _)| !p.eq_ignore_ascii_case(&key));
    }

    /// 包里的名字和这一批新建的。
    pub(super) fn names(&self) -> Vec<String> {
        let mut out = self.pkg.names.clone();
        out.extend(self.docs.keys().filter(|k| !self.pkg.has(k)).cloned());
        out
    }

    /// `dir` 下没人用的 `stem{n}.{ext}`（包里的、这一批新建的和已经给出去的都不算），给出去就占上。
    pub(super) fn free_name(&mut self, dir: &str, stem: &str, ext: &str) -> String {
        let name = (1..)
            .map(|n| format!("{dir}{stem}{n}.{ext}"))
            .find(|name| {
                !self.pkg.has(name)
                    && !self
                        .docs
                        .keys()
                        .chain(&self.reserved)
                        .any(|k| k.eq_ignore_ascii_case(name))
            })
            .expect("总有空的名字");
        self.reserved.push(name.clone());
        name
    }

    /// 新部件登记内容类型。
    pub(super) fn add_type(&mut self, part: &str, ct: &str) {
        self.types.push((part.to_string(), ct.to_string()));
    }

    pub(super) fn want_vml_default(&mut self) {
        self.vml_default = true;
    }

    /// 表的关系（没有就是空的）。
    fn rels(&self, sheet_part: &str) -> Result<String, Fail> {
        Ok(self
            .text(&rels_of(sheet_part))?
            .unwrap_or_else(|| EMPTY_RELS.to_string()))
    }

    /// 表的关系里加一条，交新的编号。`target` 内部的是包里的路径，外部的照原样。
    pub(super) fn add_rel(
        &mut self,
        sheet_part: &str,
        ty: &str,
        target: &str,
        external: bool,
    ) -> Result<String, Fail> {
        let rels = self.rels(sheet_part)?;
        let used: Vec<String> = crate::pkg::parse_rels(&rels, dir_of(sheet_part))
            .into_iter()
            .map(|r| r.id)
            .collect();
        let id = (1..)
            .map(|n| format!("rId{n}"))
            .find(|id| !used.contains(id))
            .expect("总有空的编号");
        let target = if external {
            target.to_string()
        } else {
            relative(sheet_part, target)
        };
        let new = rels_edited(&rels, &[], &[(id.clone(), ty.into(), target, external)])
            .ok_or_else(bad)?;
        self.put(&rels_of(sheet_part), new);
        Ok(id)
    }

    /// 表的关系里去掉几条。
    pub(super) fn drop_rels(&mut self, sheet_part: &str, ids: &[String]) -> Result<(), Fail> {
        if ids.is_empty() {
            return Ok(());
        }
        let Some(rels) = self.text(&rels_of(sheet_part))? else {
            return Ok(());
        };
        let new = rels_edited(&rels, ids, &[]).ok_or_else(bad)?;
        self.put(&rels_of(sheet_part), new);
        Ok(())
    }

    /// 表的关系里指着 `id` 的那一条：(类型全文, 目标的包里路径或外部网址, 是不是外部的)。
    pub(super) fn rel(
        &self,
        sheet_part: &str,
        id: &str,
    ) -> Result<Option<(String, String, bool)>, Fail> {
        let Some(rels) = self.text(&rels_of(sheet_part))? else {
            return Ok(None);
        };
        Ok(crate::pkg::parse_rels(&rels, dir_of(sheet_part))
            .into_iter()
            .find(|r| r.id == id)
            .map(|r| (r.ty, r.target, r.external)))
    }

    /// 并进重新打包：原来有的改写，没有的新建；删掉的部件去掉内容类型；新部件登记内容类型。
    /// `types_now` 是这一刻的内容类型（已经被别处改过的；包里没有时只在要改它时算错），交回要不要改写。
    pub(super) fn finish(
        self,
        job: &mut Repack,
        types_now: Option<String>,
    ) -> Result<Option<String>, Fail> {
        let touched = !self.removed.is_empty() || !self.types.is_empty() || self.vml_default;
        for (name, xml) in self.docs {
            if self.pkg.has(&name) {
                job.replaced.insert(name, xml);
            } else {
                job.created.push((name, NewPart::Text(xml)));
            }
        }
        job.removed.extend(self.removed.iter().cloned());
        if !touched {
            return Ok(None);
        }
        let types_now = types_now.ok_or_else(bad)?;
        let mut types = types_edited(&types_now, &self.removed, &self.types).ok_or_else(bad)?;
        if self.vml_default && !has_default(&types, "vml") {
            let at = types.find("<Default").or_else(|| types.find("<Override"));
            let entry = format!("<Default Extension=\"vml\" ContentType=\"{VML_CT}\"/>");
            match at {
                Some(at) => types.insert_str(at, &entry),
                None => {
                    let end = types.rfind("</").ok_or_else(bad)?;
                    types.insert_str(end, &entry);
                }
            }
        }
        Ok(Some(types))
    }
}

/// 内容类型里有没有这个扩展名的 Default。
fn has_default(types: &str, ext: &str) -> bool {
    crate::xml::patch::parse(types).is_some_and(|root| {
        root.kids("Default").any(|d| {
            d.attr("Extension")
                .is_some_and(|e| e.eq_ignore_ascii_case(ext))
        })
    })
}

/// 表 XML 的根元素上关系命名空间的前缀（带冒号）；没有就在 `head` 的根元素上加 `xmlns:r` 再交。
pub(super) fn rel_prefix(head: &mut String) -> Result<String, String> {
    let mut r = Reader::from_str(head.as_str());
    loop {
        let at = r.buffer_position() as usize;
        match r.read_event() {
            Ok(Event::Start(e)) => {
                let end = r.buffer_position() as usize;
                let mut taken = vec![];
                for a in e.attributes().flatten() {
                    let key = AsRef::<str>::as_ref(&a.key).to_string();
                    let value = a.value.to_string();
                    if let Some(p) = key.strip_prefix("xmlns:") {
                        if value == crate::pkg::REL_NS {
                            return Ok(format!("{p}:"));
                        }
                        taken.push(p.to_string());
                    }
                }
                let p = ["r", "rel", "r2"]
                    .into_iter()
                    .find(|p| !taken.iter().any(|t| t == p))
                    .ok_or_else(bad)?;
                let tag = &head[at..end];
                let close = tag.rfind('>').ok_or_else(bad)?;
                head.insert_str(
                    at + close,
                    &format!(" xmlns:{p}=\"{}\"", crate::pkg::REL_NS),
                );
                return Ok(format!("{p}:"));
            }
            Ok(Event::Eof) | Err(_) => return Err(bad()),
            _ => {}
        }
    }
}

/// 表尾（`</sheetData>` 到 `</worksheet>`）里的直属元素，包成一棵小树；交 (树, 包好的原文, 树里位置换回表尾位置
/// 要加的数)。
pub(super) fn tail_tree(tail: &str) -> Result<(crate::xml::patch::El, String, usize), String> {
    let mut r = tail_reader(tail);
    let mut start = None;
    let mut end = None;
    loop {
        let at = r.buffer_position() as usize;
        match r.read_event() {
            Ok(Event::End(e)) if start.is_none() && e.local_name().as_ref() == "sheetData" => {
                start = Some(r.buffer_position() as usize)
            }
            Ok(Event::End(e)) if e.local_name().as_ref() == "worksheet" => end = Some(at),
            Ok(Event::Eof) => break,
            Err(_) => return Err(bad()),
            _ => {}
        }
    }
    let (Some(start), Some(end)) = (start, end) else {
        return Err(bad());
    };
    let wrapped = format!("<t>{}</t>", &tail[start..end]);
    let root = crate::xml::patch::parse(&wrapped).ok_or_else(bad)?;
    Ok((root, wrapped, start - 3))
}

/// 表尾里换掉（或去掉、按 CT_Worksheet 的先后插入）直属元素 `local`：`new` 为空串是去掉。
pub(super) fn tail_with(tail: &str, local: &str, new: &str) -> Result<String, String> {
    let (root, _, shift) = tail_tree(tail)?;
    let mut out = tail.to_string();
    match root.child(local) {
        Some(el) => out.replace_range(el.start + shift..el.end + shift, new),
        None if new.is_empty() => {}
        None => {
            let at = root.place(local, crate::xml::WORKSHEET_ORDER) + shift;
            out.insert_str(at, new);
        }
    }
    Ok(out)
}
