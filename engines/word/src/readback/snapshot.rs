//! 用 word_read 的位置还原正文和各故事，另取每个字的格式和对象位置。

use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use engine_core::Cancel;
use roxmltree::Node;

use super::format::{Cascade, Definition, Format, Paragraph, Values};
use super::{Comment, Revision};
use crate::compare::{self, Thing};
use crate::dom::{NS_MC, is, on};
use crate::package::Package;
use crate::package::relationships;
use crate::read::{self, Container, HeaderKind, Para};
use crate::revise::Origins;
use crate::{Document, Error, NS_M, NS_R, NS_W, Result, outline, patch};
use sha2::{Digest, Sha256};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, serde::Serialize)]
pub(super) enum Story {
    Main,
    /// 全部脚注一组、全部尾注一组，按正文里引用的先后排（XML 的 id 会被 Word 重编，不用）
    Footnotes,
    Endnotes,
    Header(usize, u8),
    Footer(usize, u8),
}

impl Story {
    fn of(container: &Container) -> Self {
        let kind = |k| match k {
            HeaderKind::Default => 0,
            HeaderKind::First => 1,
            HeaderKind::Even => 2,
        };
        match *container {
            Container::Footnote { .. } => Self::Footnotes,
            Container::Endnote { .. } => Self::Endnotes,
            Container::Header { section, kind: k } => Self::Header(section, kind(k)),
            Container::Footer { section, kind: k } => Self::Footer(section, kind(k)),
            _ => Self::Main,
        }
    }
}

#[derive(Clone)]
pub(super) struct Place {
    pub number: usize,
    pub label: String,
    pub container: Container,
    pub revisions: Vec<usize>,
    /// 全部接受修订后这段还留下字或对象（并段时取第一个留下字的原段的编号）
    kept: bool,
}

impl From<&Para> for Place {
    fn from(p: &Para) -> Self {
        Self {
            number: p.para,
            label: p.label.clone(),
            container: p.container.clone(),
            revisions: p.revisions.clone(),
            kept: true,
        }
    }
}

pub(super) struct Block {
    pub place: Place,
    pub style_id: String,
    pub style: String,
    pub text: String,
    pub format: Format,
    pub empty_format: Option<Arc<Format>>,
    pub glyphs: Vec<Glyph>,
    pub objects: Vec<Object>,
    /// 脚注、尾注按正文引用先后的序号（从 1 起）；别的容器是 0
    pub note: usize,
    /// 超链接的目标（地址或书签），按先后
    pub links: Vec<String>,
    /// 域代码（空白归一），按先后
    pub fields: Vec<String>,
}

impl Block {
    pub fn zone(&self) -> u8 {
        match self.place.container {
            Container::Table { .. } => 1,
            Container::TextBox => 2,
            _ => 0,
        }
    }
}

pub(super) struct Glyph {
    pub ch: char,
    pub mark: u8,
    pub format: Arc<Format>,
    offset: usize,
}

pub(super) struct Object {
    pub at: usize,
    pub key: String,
    pub what: &'static str,
    /// 图片引用的部件字节的 SHA-256（外链的是地址）
    pub image: Option<String>,
}

#[derive(serde::Serialize)]
pub(super) struct RevisionContent(String, Option<String>, crate::revisions::RevKind, String);

pub(super) struct Snapshot {
    pub stories: BTreeMap<Story, Vec<Block>>,
    pub definitions: Vec<Definition>,
    pub pages: Vec<Values>,
    pub comments: Vec<Comment>,
    pub revisions: Vec<Revision>,
    pub revision_content: Vec<RevisionContent>,
    places: HashMap<String, HashMap<usize, Place>>,
}

impl Snapshot {
    pub fn load(
        doc: &Document,
        accepted_from: Option<(&Self, &Origins)>,
        cancel: &Cancel,
    ) -> Result<Self> {
        cancel.check()?;
        let pkg = doc.view();
        let rels = relationships(doc.package(), &patch::rels_path(doc.main_part()));
        let target = |kind: &str| {
            rels.iter()
                .find(|(_, ty, _, mode)| ty.rsplit('/').next() == Some(kind) && mode != "External")
                .map(|(_, _, target, _)| patch::resolve_target(doc.main_part(), target))
        };
        let xml = |kind: &str, default: &str| -> Result<Option<String>> {
            let part = target(kind);
            let name = part.as_deref().unwrap_or(default);
            pkg.get(name).map(|_| pkg.get_str(name)).transpose()
        };
        let style_xml = xml("styles", "word/styles.xml")?;
        let theme_xml = xml("theme", "word/theme/theme1.xml")?;
        let settings_xml = xml("settings", "word/settings.xml")?;
        let numbering_xml = xml("numbering", "word/numbering.xml")?;
        let styles = style_xml.as_deref().map(outline::parse).transpose()?;
        let theme = theme_xml.as_deref().map(outline::parse).transpose()?;
        let settings = settings_xml.as_deref().map(outline::parse).transpose()?;
        let numbering = numbering_xml.as_deref().map(outline::parse).transpose()?;
        let cascade = Cascade::new(styles.as_ref(), theme.as_ref(), numbering.as_ref());

        let (revisions, details) = read::readback_details(&pkg, cancel)?;
        let mut out = Self {
            stories: BTreeMap::new(),
            definitions: cascade.definitions(),
            pages: Vec::new(),
            comments: details.comments.into_iter().map(Comment::from).collect(),
            revisions: revisions.into_iter().map(Revision::from).collect(),
            revision_content: details
                .scan
                .revs
                .into_iter()
                .map(|r| RevisionContent(r.author, r.date, r.kind, r.text))
                .collect(),
            places: HashMap::new(),
        };
        let body = pkg.get_str("word/document.xml")?;
        let main = outline::parse(&body)?;
        let odd_even = settings.as_ref().is_some_and(|s| {
            s.descendants()
                .any(|n| is(&n, "evenAndOddHeaders") && on(n))
        });
        let sections = super::page::sections(&main);
        let section_count = sections.len().max(1);
        for i in 0..section_count {
            cancel.check()?;
            out.pages.push(super::page::settings(
                sections.get(i).copied(),
                (i == 0).then_some(odd_even),
            ));
        }

        for (part, locs) in details.places {
            cancel.check()?;
            let real = match part.as_str() {
                "word/document.xml" => doc.main_part().to_string(),
                "word/footnotes.xml" => target("footnotes").unwrap_or_else(|| part.clone()),
                "word/endnotes.xml" => target("endnotes").unwrap_or_else(|| part.clone()),
                _ => part.clone(),
            };
            let src = pkg.get_str(&part)?;
            let tree = outline::parse(&src).map_err(|e| e.in_part(&part))?;
            let rels = relationships(&pkg, &patch::rels_path(&part));
            let target_of = |id: &str| {
                rels.iter()
                    .find(|(rid, ..)| rid == id)
                    .map(|(_, _, target, mode)| {
                        if mode == "External" {
                            Err(target.clone())
                        } else {
                            Ok(patch::resolve_target(&part, target))
                        }
                    })
            };
            let paragraphs: Vec<_> = tree.descendants().filter(|n| is(n, "p")).collect();
            let by_offset: HashMap<_, _> = paragraphs
                .iter()
                .enumerate()
                .map(|(i, n)| (n.range().start, i))
                .collect();
            let old_places = accepted_from.and_then(|(old, _)| old.places.get(&part));
            let mapped = accepted_from.and_then(|(_, origins)| origins.get(&real));
            if mapped.is_some_and(|m| m.len() != paragraphs.len()) {
                return Err(Error::Internal("接受修订前后的段落对不上".into()));
            }
            let places = out.places.entry(part.clone()).or_default();
            let mut blocks = BTreeMap::<Story, Vec<Block>>::new();
            for (offset, p) in locs {
                cancel.check()?;
                let index = by_offset[&offset];
                let story = Story::of(&p.container);
                let note = match p.container {
                    Container::Footnote { id } => details.notes.get(&(true, id)).copied(),
                    Container::Endnote { id } => details.notes.get(&(false, id)).copied(),
                    _ => None,
                }
                .unwrap_or(0);
                let node = paragraphs[index];
                let mut place = Place::from(&p);
                if let Some(old_places) = old_places {
                    let starts =
                        mapped.map_or(std::slice::from_ref(&offset), |m| m[index].as_slice());
                    let origins: Vec<_> = starts
                        .iter()
                        .filter_map(|old| old_places.get(old))
                        .collect();
                    if let Some(chosen) = origins.iter().find(|o| o.kept).or(origins.first()) {
                        place = (*chosen).clone();
                        place
                            .revisions
                            .extend(origins.iter().flat_map(|p| p.revisions.iter().copied()));
                        place.revisions.sort_unstable();
                        place.revisions.dedup();
                    }
                } else if !p.copy {
                    place.kept = kept(node);
                }
                places.insert(offset, place.clone());
                if p.copy {
                    continue;
                }
                let para = cascade.paragraph(node);
                let before_accept = accepted_from.is_none();
                let mut glyphs = Vec::new();
                let format = cascade.run(&para, None);
                glyphs_of(
                    node,
                    &cascade,
                    &para,
                    &format,
                    0,
                    before_accept,
                    &mut glyphs,
                );
                let things = compare::things_with(node, before_accept);
                let objects = things
                    .into_iter()
                    .map(|Thing { start, key, what }| Object {
                        at: glyphs.partition_point(|g| g.offset < start),
                        image: (what == "图").then(|| image_digest(node, start, &pkg, &target_of)),
                        key,
                        what,
                    })
                    .collect();
                let (links, fields) = links_and_fields(node, &target_of);
                let empty_format = glyphs.is_empty().then(|| cascade.mark(&para));
                let style = para.format.values["style"].shown.clone();
                blocks.entry(story).or_default().push(Block {
                    place,
                    style_id: para.style_id,
                    style,
                    text: p.plain,
                    format: para.format,
                    empty_format,
                    glyphs,
                    objects,
                    note,
                    links,
                    fields,
                });
            }
            for (story, paragraphs) in blocks {
                out.stories.entry(story).or_default().extend(paragraphs);
            }
        }
        for story in [Story::Footnotes, Story::Endnotes] {
            if let Some(blocks) = out.stories.get_mut(&story) {
                blocks.sort_by_key(|b| b.note);
            }
        }
        Ok(out)
    }

    /// 接受修订后的临时文档只在读回内部使用。原文的编号、标签和修订编号来自原来的位置。
    pub fn accepted(
        &self,
        doc: &Document,
        cancel: &Cancel,
        warnings: &mut Vec<String>,
    ) -> Result<Option<Self>> {
        if self.revision_content.is_empty() {
            return Ok(None);
        }
        let mut notes = Vec::new();
        match self.try_accept(doc, cancel, &mut notes) {
            Ok(accepted) => {
                warnings.extend(notes);
                Ok(Some(accepted))
            }
            // 接受核对不过、段落对不上：退回按带修订的原样比，不整次报错。
            Err(Error::VerifyFailed(_) | Error::Internal(_)) => {
                const FALLBACK: &str = "修订没能在内存里接受，按带修订的原样比的。";
                if !warnings.iter().any(|w| w == FALLBACK) {
                    warnings.push(FALLBACK.into());
                }
                Ok(None)
            }
            Err(e) => Err(e),
        }
    }

    fn try_accept(
        &self,
        doc: &Document,
        cancel: &Cancel,
        warnings: &mut Vec<String>,
    ) -> Result<Self> {
        #[cfg(feature = "samples")]
        if FAIL_ACCEPT.with(std::cell::Cell::get) {
            return Err(Error::Internal("接受修订前后的段落对不上".into()));
        }
        let (revised, origins) = crate::revise::accept_mapped(doc, cancel)?;
        for refused in revised.rejected {
            warnings.push(format!(
                "修订 {} 未能在内存接受，{}。",
                refused.revision, refused.why
            ));
        }
        warnings.extend(revised.warnings);
        if revised.bytes.is_empty() {
            return Self::load(doc, Some((self, &origins)), cancel);
        }
        let accepted = Document::open(&revised.bytes)?;
        Self::load(&accepted, Some((self, &origins)), cancel)
    }
}

#[cfg(feature = "samples")]
thread_local! {
    static FAIL_ACCEPT: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// 测试用：让这个线程上的读回在内存里接受修订时失败（看退回不接受、直接比的路）
#[cfg(feature = "samples")]
pub fn fail_accept(on: bool) {
    FAIL_ACCEPT.with(|f| f.set(on));
}

/// 一个关系 id 指向的部件（`Ok`）或外链地址（`Err`）
type Target = std::result::Result<String, String>;

/// 全部接受修订后这段还留不留下字或对象
fn kept(node: Node) -> bool {
    let own = |d: &Node| {
        d.ancestors()
            .take_while(|a| a.id() != node.id())
            .all(|a| !(is(&a, "p") || is(&a, "del") || is(&a, "moveFrom")))
    };
    !compare::things_with(node, false).is_empty()
        || node
            .descendants()
            .any(|d| is(&d, "t") && d.text().is_some_and(|t| !t.is_empty()) && own(&d))
}

fn digest_of(pkg: &Package, target: Target) -> String {
    match target {
        // 只看媒体字节：部件名、关系 id 都可能被 Word 另存时重编
        Ok(part) => pkg.get(&part).map_or_else(
            || "missing".to_string(),
            |bytes| crate::verify::hex(&Sha256::digest(bytes)),
        ),
        Err(url) => format!("link:{url}"),
    }
}

/// 图片对象引用的部件字节摘要：对象里每个关系 id 按先后一条
fn image_digest(
    node: Node,
    start: usize,
    pkg: &Package,
    target_of: &impl Fn(&str) -> Option<Target>,
) -> String {
    let Some(object) = node
        .descendants()
        .find(|d| d.is_element() && d.range().start == start)
    else {
        return String::new();
    };
    // 有 SVG 的图（`asvg:svgBlip`）只算 SVG：外面那层 `a:blip` 的 PNG 是给旧版 Word 看的预览，
    // Word 另存会重画它（实测 SVG 字节不变、PNG 变了）
    let svg_blips: Vec<Node> = object
        .descendants()
        .filter(|d| d.is_element() && d.tag_name().name() == "svgBlip")
        .collect();
    let fallback = |d: &Node| {
        d.tag_name().name() == "blip"
            && svg_blips.iter().any(|svg| svg.ancestors().any(|a| a == *d))
    };
    object
        .descendants()
        .filter(|d| !fallback(d))
        .flat_map(|d| d.attributes())
        .filter(|a| a.namespace() == Some(NS_R))
        .map(|a| target_of(a.value()).map_or_else(|| "missing".to_string(), |t| digest_of(pkg, t)))
        .collect::<Vec<_>>()
        .join(",")
}

/// 超链接的目标和域代码，按先后
fn links_and_fields(
    node: Node,
    target_of: &impl Fn(&str) -> Option<Target>,
) -> (Vec<String>, Vec<String>) {
    let mut links = Vec::new();
    let mut fields = Vec::new();
    let mut open: Vec<(String, bool)> = Vec::new();
    let normal = |s: &str| s.split_whitespace().collect::<Vec<_>>().join(" ");
    for d in node.descendants().filter(|d| d.is_element()) {
        let name = d.tag_name().name();
        if d.tag_name().namespace() != Some(NS_W) {
            continue;
        }
        match name {
            "hyperlink" => {
                let target = d.attribute((NS_R, "id")).map(|id| {
                    target_of(id)
                        .map_or_else(|| "missing".to_string(), |t| t.unwrap_or_else(|url| url))
                });
                let anchor = d.attribute((NS_W, "anchor")).unwrap_or("");
                links.push(format!("{}#{anchor}", target.unwrap_or_default()));
            }
            "fldSimple" => {
                file_field(
                    &mut links,
                    &mut fields,
                    &normal(d.attribute((NS_W, "instr")).unwrap_or("")),
                );
            }
            "fldChar" => match d.attribute((NS_W, "fldCharType")) {
                Some("begin") => open.push((String::new(), false)),
                Some("separate") => {
                    if let Some((code, done)) = open.last_mut()
                        && !*done
                    {
                        file_field(&mut links, &mut fields, &normal(code));
                        *done = true;
                    }
                }
                Some("end") => {
                    if let Some((code, false)) = open.pop() {
                        file_field(&mut links, &mut fields, &normal(&code));
                    }
                }
                _ => {}
            },
            "instrText" | "delInstrText" => {
                if let Some((code, false)) = open.last_mut() {
                    code.push_str(d.text().unwrap_or(""));
                }
            }
            _ => {}
        }
    }
    for (code, done) in open {
        if !done {
            file_field(&mut links, &mut fields, &normal(&code));
        }
    }
    (links, fields)
}

/// `HYPERLINK` 域算成超链接（网址#锚点，和 `w:hyperlink` 同一种写法），别的域记域代码。
/// 实测 Word 另存会把 `HYPERLINK` 域改写成 `w:hyperlink` 元素（`\t` 这类开关丢掉），网址不变。
fn file_field(links: &mut Vec<String>, fields: &mut Vec<String>, code: &str) {
    let mut words = code.split_whitespace();
    if !words
        .next()
        .is_some_and(|w| w.eq_ignore_ascii_case("HYPERLINK"))
    {
        fields.push(code.to_string());
        return;
    }
    // 按引号和空白切出参数：第一个不是开关的是网址，`\l` 后面的是锚点
    let mut args = Vec::new();
    let rest = code.trim_start()["HYPERLINK".len()..].trim();
    let mut chars = rest.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
        } else if c == '"' {
            chars.next();
            args.push(chars.by_ref().take_while(|&x| x != '"').collect::<String>());
        } else {
            let mut word = String::new();
            while let Some(&x) = chars.peek() {
                if x.is_whitespace() {
                    break;
                }
                word.push(x);
                chars.next();
            }
            args.push(word);
        }
    }
    let (mut url, mut anchor) = (String::new(), String::new());
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if a.eq_ignore_ascii_case("\\l") {
            anchor = args.get(i + 1).cloned().unwrap_or_default();
            i += 2;
        } else if a.starts_with('\\') {
            // 带值的开关（\t、\o、\m 不带值、\n 不带值）：\t \o 跳过它的值
            i += if matches!(a.to_ascii_lowercase().as_str(), "\\t" | "\\o") {
                2
            } else {
                1
            };
        } else {
            if url.is_empty() {
                url = a.clone();
            }
            i += 1;
        }
    }
    links.push(format!("{url}#{anchor}"));
}

fn glyphs_of<'a>(
    node: Node<'a, 'a>,
    cascade: &Cascade<'a>,
    para: &Paragraph<'a>,
    format: &Arc<Format>,
    mark: u8,
    include_deleted: bool,
    out: &mut Vec<Glyph>,
) {
    for c in node.children().filter(|n| n.is_element()) {
        let name = c.tag_name().name();
        let ns = c.tag_name().namespace();
        if ns == Some(NS_W) {
            let mut push = |ch| {
                out.push(Glyph {
                    ch,
                    mark,
                    format: format.clone(),
                    offset: c.range().start,
                })
            };
            match name {
                "t" | "delText" if name == "t" || include_deleted => {
                    c.text().unwrap_or("").chars().for_each(&mut push);
                }
                "tab" => push('\t'),
                "br" | "cr" => push('\n'),
                "noBreakHyphen" => push('-'),
                "p" | "pPr" | "rPr" | "drawing" | "pict" | "object" | "txbxContent" => {}
                "r" => glyphs_of(
                    c,
                    cascade,
                    para,
                    &cascade.run(para, Some(c)),
                    mark,
                    include_deleted,
                    out,
                ),
                "del" | "moveFrom" if !include_deleted => {}
                "ins" | "moveTo" | "del" | "moveFrom" => {
                    let revision = match name {
                        "ins" => 1,
                        "del" => 2,
                        "moveTo" => 3,
                        _ => 4,
                    };
                    glyphs_of(c, cascade, para, format, revision, include_deleted, out);
                }
                _ => glyphs_of(c, cascade, para, format, mark, include_deleted, out),
            }
        } else if ns != Some(NS_M) && !c.has_tag_name((NS_MC, "AlternateContent")) {
            glyphs_of(c, cascade, para, format, mark, include_deleted, out);
        }
    }
}
