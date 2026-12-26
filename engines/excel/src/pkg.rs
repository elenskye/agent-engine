//! OOXML 包（读的 `xlsx.rs` 和各写入器共用）：部件路径和关系的换算、按真解压的字节卡上限；写入器用的
//! `Package`（读部件、关系、关系图、工作簿里的表）和 `repack`（改的重写、没改的按原压缩字节复制）。
//! 核对（`verify/`）不用这里，自己在 `verify/pkg.rs` 另写一份，两边换算错了不会一起错。

use crate::xml::attr;
use crate::xml::patch::{El, parse};
use crate::{Cancel, Error, Result};
use quick_xml::Reader;
use quick_xml::events::Event;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::io::{Cursor, Read, Write};

// ---------- 卡上限 ----------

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

// ---------- 路径 ----------

/// 部件所在的目录（带结尾的 `/`）。
pub(crate) fn dir_of(part: &str) -> &str {
    part.rfind('/').map_or("", |i| &part[..=i])
}

/// 部件的关系文件。根的关系（`""`）是 `_rels/.rels`。
pub(crate) fn rels_of(part: &str) -> String {
    let (dir, file) = part.rsplit_once('/').unwrap_or(("", part));
    if dir.is_empty() {
        format!("_rels/{file}.rels")
    } else {
        format!("{dir}/_rels/{file}.rels")
    }
}

/// 关系文件 → 它是谁的关系；不是关系文件交 `None`。
pub(crate) fn owner_of(rels: &str) -> Option<String> {
    let (dir, file) = rels.rsplit_once('/').unwrap_or(("", rels));
    let file = file.strip_suffix(".rels")?;
    if dir == "_rels" {
        return Some(file.to_string());
    }
    let dir = dir.strip_suffix("/_rels")?;
    Some(format!("{dir}/{file}"))
}

/// 关系里的 Target → 包里的路径（相对 `base` 目录，带结尾的 `/`；`/` 开头的从根算；`..` 往上）。
pub(crate) fn resolve(base: &str, target: &str) -> String {
    let joined = match target.strip_prefix('/') {
        Some(abs) => abs.to_string(),
        None => format!("{base}{target}"),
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

/// 从 `from` 所在目录到 `to` 的相对写法（`to` 不在同一棵目录下时写成 `/` 开头的绝对路径，Excel 都认）。
pub(crate) fn relative(from: &str, to: &str) -> String {
    let base: Vec<&str> = dir_of(from).split('/').filter(|s| !s.is_empty()).collect();
    let target: Vec<&str> = to.split('/').collect();
    let common = base.iter().zip(&target).take_while(|(a, b)| a == b).count();
    if common == 0 && !base.is_empty() {
        return format!("/{to}");
    }
    format!(
        "{}{}",
        "../".repeat(base.len() - common),
        target[common..].join("/")
    )
}

// ---------- 关系 ----------

/// 一条关系。`target` 是包里的路径（外部的照原样）。
#[derive(Debug, Clone)]
pub(crate) struct Rel {
    pub id: String,
    /// 类型的全文和最后一段（`worksheet`、`drawing`…）。
    pub ty: String,
    pub kind: String,
    pub target: String,
    pub external: bool,
}

impl Rel {
    pub fn is(&self, kind: &str) -> bool {
        self.kind == kind
    }
}

/// 解析关系部件；`base` 是关系所属部件的目录（`dir_of`）。读不懂的地方停下，交已经认出的。
pub(crate) fn parse_rels(xml: &str, base: &str) -> Vec<Rel> {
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
                    ty,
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

/// 关系部件：去掉编号在 `removed` 里的关系，在末尾加上 `added`（每条是 (编号, 类型全文, 目标, 是不是外部的)）。
/// 一条不剩时留个空的 `Relationships`。读不懂交 `None`。
pub(crate) fn rels_edited(
    xml: &str,
    removed: &[String],
    added: &[(String, String, String, bool)],
) -> Option<String> {
    use crate::xml::patch::{Patches, parse};
    let root = parse(xml)?;
    let mut p = Patches::default();
    for r in root.kids("Relationship") {
        if r.attr("Id")
            .is_some_and(|id| removed.iter().any(|x| x == id))
        {
            p.put(r.start, r.end, "");
        }
    }
    let pfx = root.prefix();
    let new: String = added
        .iter()
        .map(|(id, ty, target, external)| {
            format!(
                "<{pfx}Relationship Id=\"{}\" Type=\"{}\" Target=\"{}\"{}/>",
                crate::xml::esc_attr(id),
                crate::xml::esc_attr(ty),
                crate::xml::esc_attr(target),
                if *external {
                    " TargetMode=\"External\""
                } else {
                    ""
                }
            )
        })
        .collect();
    if !new.is_empty() {
        if root.empty {
            let open = root.tag(xml).trim_end_matches("/>").trim_end();
            p.put(
                root.start,
                root.end,
                format!("{open}>{new}</{}>", root.name),
            );
        } else {
            p.put(root.inner_end, root.inner_end, new);
        }
    }
    p.apply(xml)
}

/// 内容类型：去掉 `removed` 里的部件（包里的路径，不带 `/`）的 Override，在末尾加上 `added`（部件, 类型）的。
/// 读不懂交 `None`。
pub(crate) fn types_edited(
    xml: &str,
    removed: &[String],
    added: &[(String, String)],
) -> Option<String> {
    use crate::xml::patch::{Patches, parse};
    let root = parse(xml)?;
    let mut p = Patches::default();
    let gone: Vec<String> = removed
        .iter()
        .map(|r| format!("/{}", r.to_lowercase()))
        .collect();
    for o in root.kids("Override") {
        if o.attr("PartName")
            .is_some_and(|n| gone.contains(&n.to_lowercase()))
        {
            p.put(o.start, o.end, "");
        }
    }
    let new: String = added
        .iter()
        .map(|(part, ct)| {
            format!(
                "<Override PartName=\"/{}\" ContentType=\"{}\"/>",
                crate::xml::esc_attr(part),
                crate::xml::esc_attr(ct)
            )
        })
        .collect();
    if !new.is_empty() {
        p.put(root.inner_end, root.inner_end, new);
    }
    p.apply(xml)
}

// ---------- 常量 ----------

/// 新写的部件开头的 XML 声明。
pub(crate) const DECL: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n";
pub(crate) const CONTENT_TYPES: &str = "[Content_Types].xml";
pub(crate) const REL_NS: &str =
    "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
pub(crate) const PKG_REL_NS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
pub(crate) const XDR_NS: &str =
    "http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing";
pub(crate) const A_NS: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
pub(crate) const C_NS: &str = "http://schemas.openxmlformats.org/drawingml/2006/chart";
pub(crate) const CHART_CT: &str =
    "application/vnd.openxmlformats-officedocument.drawingml.chart+xml";
pub(crate) const DRAWING_CT: &str = "application/vnd.openxmlformats-officedocument.drawing+xml";

pub(crate) fn damaged() -> Error {
    Error::Damaged { part: "工作簿" }
}

/// 写入器要的文字：主命名空间带前缀的部件改写成默认命名空间；认不出的写法（默认命名空间另有所指）报不支持。
fn for_write(text: String) -> Result<String> {
    match crate::xmlns::unprefix(&text) {
        Ok(std::borrow::Cow::Borrowed(_)) => Ok(text),
        Ok(std::borrow::Cow::Owned(t)) => Ok(t),
        Err(crate::xmlns::Fail) => Err(Error::Unsupported {
            what: "改这种写法的部件（主命名空间带前缀，默认命名空间又另有所指）；请用户在 Excel 里打开另存一份再改",
        }),
    }
}

// ---------- 包 ----------

type Zip<'a> = zip::ZipArchive<Cursor<&'a [u8]>>;

/// 打开的包：部件名字（精确和不分大小写都认），按真解压的字节卡上限读部件，读关系（目标换成包里的真名字）。
pub(crate) struct Package<'a> {
    zip: RefCell<Zip<'a>>,
    /// 包里的名字，照原来的先后。
    pub names: Vec<String>,
    exact: HashSet<String>,
    lower: HashMap<String, String>,
    max: u64,
    /// `cached()` 打开的：读过的部件留着（图表要反复读 drawing、chart）。
    cache: Option<RefCell<HashMap<String, Option<String>>>>,
}

impl<'a> Package<'a> {
    pub(crate) fn open(data: &'a [u8], max: u64) -> Result<Package<'a>> {
        let zip = Zip::new(Cursor::new(data)).map_err(|_| damaged())?;
        let mut names = Vec::with_capacity(zip.len());
        for i in 0..zip.len() {
            let name = zip
                .name_for_index(i)
                .ok_or_else(damaged)?
                .map_err(|_| damaged())?;
            names.push(name.to_string());
        }
        let lower = names
            .iter()
            .map(|n| (n.to_lowercase(), n.clone()))
            .collect();
        let exact = names.iter().cloned().collect();
        Ok(Package {
            zip: RefCell::new(zip),
            names,
            exact,
            lower,
            max,
            cache: None,
        })
    }

    /// 读过的部件留着，再读不再解压。
    pub(crate) fn cached(mut self) -> Package<'a> {
        self.cache = Some(RefCell::default());
        self
    }

    /// 包里的实际名字：先精确，再不分大小写。
    pub(crate) fn actual(&self, name: &str) -> Option<String> {
        let name = name.trim_start_matches('/');
        if self.exact.contains(name) {
            return Some(name.to_string());
        }
        self.lower.get(&name.to_lowercase()).cloned()
    }

    /// 部件解压后多大（ZIP 头里写的）；没有这个部件是 0。
    pub(crate) fn size(&self, name: &str) -> u64 {
        let name = self.actual(name).unwrap_or_default();
        self.zip.borrow_mut().by_name(&name).map_or(0, |f| f.size())
    }

    pub(crate) fn has(&self, name: &str) -> bool {
        self.actual(name).is_some()
    }

    /// 解压一个部件的字节，按真解压的字节数卡上限（ZIP 头里写的大小超了也算）；`stop` 给了就读到出现它为止。
    fn bytes_until(&self, name: &str, stop: Option<&[u8]>) -> Result<Option<Vec<u8>>> {
        let Some(name) = self.actual(name) else {
            return Ok(None);
        };
        let mut zip = self.zip.borrow_mut();
        let f = zip.by_name(&name).map_err(|_| damaged())?;
        if f.size() > self.max {
            return Err(Error::too_large(self.max));
        }
        let mut r = Limited {
            inner: f,
            left: self.max,
        };
        let map = |e: std::io::Error| {
            if is_too_large(&e) {
                Error::too_large(self.max)
            } else {
                damaged()
            }
        };
        let mut out = Vec::new();
        match stop {
            None => {
                r.read_to_end(&mut out).map_err(map)?;
            }
            Some(stop) => {
                let mut buf = [0u8; 16 * 1024];
                loop {
                    let n = r.read(&mut buf).map_err(map)?;
                    if n == 0 {
                        break;
                    }
                    let from = out.len().saturating_sub(stop.len());
                    out.extend_from_slice(&buf[..n]);
                    if memchr::memmem::find(&out[from..], stop).is_some() {
                        break;
                    }
                }
            }
        }
        Ok(Some(out))
    }

    /// 一个部件的文字；没有这个部件交 `None`，不是 UTF-8 算坏了。主命名空间带前缀的改写成默认命名空间
    /// （`xmlns.rs`）：写入器都经这里读要改的部件，没改的部件按原字节复制，不经这里。
    pub(crate) fn read(&self, name: &str) -> Result<Option<String>> {
        if let Some(hit) = self
            .cache
            .as_ref()
            .and_then(|c| c.borrow().get(name).cloned())
        {
            return Ok(hit);
        }
        let text = match self.bytes_until(name, None)? {
            Some(b) if name.to_ascii_lowercase().ends_with(".rels") => Some(for_write(
                engine_core::office::relationship_text(&b)
                    .map_err(|_| damaged())?
                    .into_owned(),
            )?),
            Some(b) => Some(for_write(String::from_utf8(b).map_err(|_| damaged())?)?),
            None => None,
        };
        if let Some(c) = &self.cache {
            c.borrow_mut().insert(name.into(), text.clone());
        }
        Ok(text)
    }

    /// 一个部件的字节（图片这类不是文字的）；没有这个部件交 `None`。
    pub(crate) fn bytes(&self, name: &str) -> Result<Option<Vec<u8>>> {
        self.bytes_until(name, None)
    }

    /// 读到 `stop` 出现为止（看工作表开头的 `sheetView`，不解压整张表）。截断处可能在一个字的中间。
    pub(crate) fn head(&self, name: &str, stop: &str) -> Result<Option<String>> {
        Ok(self
            .bytes_until(name, Some(stop.as_bytes()))?
            .map(|b| String::from_utf8_lossy(&b).into_owned()))
    }

    /// 一个部件的关系（`""` 是包的根）。
    pub(crate) fn rels(&self, part: &str) -> Result<Vec<Rel>> {
        let xml = self.read(&rels_of(part))?.unwrap_or_default();
        Ok(self.parse_rels(&xml, dir_of(part)))
    }

    /// 解析关系，包里的目标换成包里的真名字（大小写不同也认）。
    pub(crate) fn parse_rels(&self, xml: &str, base: &str) -> Vec<Rel> {
        let mut rels = parse_rels(xml, base);
        for r in rels.iter_mut().filter(|r| !r.external) {
            if let Some(actual) = self.actual(&r.target) {
                r.target = actual;
            }
        }
        rels
    }

    /// 包里所有部件的关系：部件（根是 `""`）→ 它的关系。
    pub(crate) fn graph(&self) -> Result<Graph> {
        let mut rels = HashMap::new();
        for name in &self.names {
            if let Some(owner) = owner_of(name) {
                let owner = if owner.is_empty() {
                    owner
                } else {
                    self.actual(&owner).unwrap_or(owner)
                };
                let xml = self.read(name)?.unwrap_or_default();
                rels.insert(owner.clone(), self.parse_rels(&xml, dir_of(&owner)));
            }
        }
        Ok(Graph { rels })
    }

    /// 工作簿的路径：包的根关系里的 `officeDocument`，没有就是 `xl/workbook.xml`。
    pub(crate) fn workbook_path(&self) -> Result<String> {
        Ok(self
            .rels("")?
            .into_iter()
            .find(|r| r.is("officeDocument") && !r.external)
            .map_or_else(|| "xl/workbook.xml".into(), |r| r.target))
    }

    /// 工作簿里的每张表：名字、部件（包里没有的是 `None`）、种类。
    pub(crate) fn sheets(&self, cancel: Option<&Cancel>) -> Result<Vec<SheetPart>> {
        let wb = self.workbook_path()?;
        let xml = self.read(&wb)?.ok_or_else(damaged)?;
        let root = root_of(&xml)?;
        let rels = self.rels(&wb)?;
        let mut out = vec![];
        let mut all = vec![];
        root.all("sheet", &mut all);
        for e in all {
            if let Some(c) = cancel {
                c.check()?;
            }
            let (Some(name), Some(id)) = (e.attr("name"), e.attr("id")) else {
                continue;
            };
            let rel = rels.iter().find(|r| r.id == id && !r.external);
            let kind = match rel {
                Some(r) if r.is("worksheet") => SheetKind::Work,
                Some(r) if r.is("chartsheet") => SheetKind::Chart,
                _ => SheetKind::Other,
            };
            out.push(SheetPart {
                name: name.to_string(),
                part: rel.map(|r| r.target.clone()).filter(|p| self.has(p)),
                kind,
            });
        }
        if out.is_empty() {
            return Err(damaged());
        }
        Ok(out)
    }

    /// 内容类型部件的原文。
    pub(crate) fn content_types(&self) -> Result<String> {
        self.read(CONTENT_TYPES)?.ok_or_else(damaged)
    }
}

/// 包里所有部件的关系。
pub(crate) struct Graph {
    pub rels: HashMap<String, Vec<Rel>>,
}

impl Graph {
    /// 从 `from` 顺着关系能走到的部件（不含 `from` 自己，除非绕回来）。`skip(源, 关系)` 为真的边不走。
    pub(crate) fn reach(
        &self,
        from: &[&str],
        skip: &dyn Fn(&str, &Rel) -> bool,
    ) -> HashSet<String> {
        let mut seen: HashSet<String> = HashSet::new();
        let mut todo: Vec<String> = from.iter().map(|s| s.to_string()).collect();
        while let Some(part) = todo.pop() {
            for rel in self.rels.get(&part).into_iter().flatten() {
                if rel.external || skip(&part, rel) {
                    continue;
                }
                if seen.insert(rel.target.clone()) {
                    todo.push(rel.target.clone());
                }
            }
        }
        seen
    }

    /// 每个部件被哪种关系指着（第一种）：`chart`、`table`、`pivotCacheDefinition`…
    pub(crate) fn kinds(&self) -> HashMap<String, String> {
        let mut out = HashMap::new();
        for rels in self.rels.values() {
            for rel in rels.iter().filter(|r| !r.external) {
                out.entry(rel.target.clone())
                    .or_insert_with(|| rel.kind.clone());
            }
        }
        out
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SheetKind {
    Work,
    Chart,
    Other,
}

/// 工作簿里的一张表。
#[derive(Debug, Clone)]
pub(crate) struct SheetPart {
    pub name: String,
    pub part: Option<String>,
    pub kind: SheetKind,
}

/// 根元素（解析不了算坏了）。
pub(crate) fn root_of(xml: &str) -> Result<El> {
    parse(xml).ok_or_else(damaged)
}

// ---------- 重新打包 ----------

/// 新部件：写的文字，照搬原包里某个部件的压缩字节（改个名字），或原样的字节（图片）。
pub(crate) enum NewPart {
    Text(String),
    Raw(String),
    Bytes(Vec<u8>),
}

/// 一次重新打包要做的：改写哪些（名字不分大小写）、删哪些、在最后加哪些（照给的先后）。
#[derive(Default)]
pub(crate) struct Repack {
    pub replaced: HashMap<String, String>,
    pub removed: HashSet<String>,
    pub created: Vec<(String, NewPart)>,
}

/// 解压后超过它的部件用低的一档（2）压缩（`docs/decisions.md`「大表」：75 MB 的表默认一档（6）要 0.5 秒，
/// 第 2 档 0.13 秒，压出来和 Excel 自己存的一样大；第 1 档再快一点，但大三成）。
const FAST_OVER: usize = 20 * 1024 * 1024;

fn options(len: usize) -> zip::write::SimpleFileOptions {
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    if len > FAST_OVER {
        opts.compression_level(Some(2))
    } else {
        opts
    }
}

/// 写出新包：删的跳过，改的重写，别的按原压缩字节复制，新部件在最后。
pub(crate) fn repack(data: &[u8], job: Repack, cancel: Option<&Cancel>) -> Result<Vec<u8>> {
    let check = || -> Result<()> {
        if let Some(c) = cancel {
            c.check()?;
        }
        Ok(())
    };
    let mut zip = Zip::new(Cursor::new(data)).map_err(|_| damaged())?;
    let replaced: HashMap<String, String> = job
        .replaced
        .into_iter()
        .map(|(k, v)| (k.to_lowercase(), v))
        .collect();
    let removed: HashSet<String> = job.removed.iter().map(|k| k.to_lowercase()).collect();
    let mut w = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let failed = |_| Error::Damaged { part: "新文件" };
    let put = |w: &mut zip::ZipWriter<Cursor<Vec<u8>>>, name: String, bytes: &[u8]| {
        w.start_file(name, options(bytes.len())).map_err(failed)?;
        w.write_all(bytes)
            .map_err(|_| Error::Damaged { part: "新文件" })
    };
    for i in 0..zip.len() {
        check()?;
        let name = zip
            .name_for_index(i)
            .ok_or_else(damaged)?
            .map_err(|_| damaged())?
            .to_string();
        let low = name.to_lowercase();
        if removed.contains(&low) {
            continue;
        }
        match replaced.get(&low) {
            Some(text) if low.ends_with(".rels") => {
                let mut bom = [0u8; 2];
                let mut part = zip.by_index(i).map_err(|_| damaged())?;
                if part.size() >= 2 {
                    part.read_exact(&mut bom)
                        .map_err(|_| Error::Damaged { part: "新文件" })?;
                }
                drop(part);
                let bytes = engine_core::office::relationship_bytes(text, &bom);
                put(&mut w, name, &bytes)?;
            }
            Some(text) => put(&mut w, name, text.as_bytes())?,
            None => {
                let f = zip.by_index_raw(i).map_err(|_| damaged())?;
                w.raw_copy_file(f).map_err(failed)?;
            }
        }
    }
    for (name, part) in job.created {
        check()?;
        match part {
            NewPart::Text(text) => put(&mut w, name, text.as_bytes())?,
            NewPart::Bytes(data) => {
                w.start_file(name, options(data.len())).map_err(failed)?;
                w.write_all(&data)
                    .map_err(|_| Error::Damaged { part: "新文件" })?;
            }
            NewPart::Raw(src) => {
                let index = zip.index_for_name(&src).ok_or_else(damaged)?;
                let f = zip.by_index_raw(index).map_err(|_| damaged())?;
                w.raw_copy_file_rename(f, name).map_err(failed)?;
            }
        }
    }
    Ok(w.finish().map_err(failed)?.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths() {
        assert_eq!(
            resolve("xl/", "worksheets/sheet1.xml"),
            "xl/worksheets/sheet1.xml"
        );
        assert_eq!(
            resolve("xl/worksheets/", "../drawings/drawing1.xml"),
            "xl/drawings/drawing1.xml"
        );
        assert_eq!(
            resolve("xl/", "/xl/charts/chart1.xml"),
            "xl/charts/chart1.xml"
        );
        assert_eq!(rels_of("xl/workbook.xml"), "xl/_rels/workbook.xml.rels");
        assert_eq!(rels_of("workbook.xml"), "_rels/workbook.xml.rels");
        assert_eq!(
            owner_of("xl/_rels/workbook.xml.rels").unwrap(),
            "xl/workbook.xml"
        );
        assert_eq!(owner_of("_rels/.rels").unwrap(), "");
        assert_eq!(
            relative("xl/worksheets/sheet1.xml", "xl/drawings/drawing1.xml"),
            "../drawings/drawing1.xml"
        );
        assert_eq!(
            relative("xl/drawings/drawing1.xml", "xl/charts/chart2.xml"),
            "../charts/chart2.xml"
        );
        assert_eq!(
            relative("xl/workbook.xml", "xl/worksheets/sheet1.xml"),
            "worksheets/sheet1.xml"
        );
        assert_eq!(
            relative("book/workbook.xml", "xl/charts/c.xml"),
            "/xl/charts/c.xml"
        );
    }
}
