//! 照模板新建整份：母版、版式、主题整套带上，示例页和它们的东西都不带。
use super::{
    CT, P, Problems, R, Refused, Seed, esc,
    notes::{add_master, notes_rels, notes_xml, page_xml},
    object::{Board, Canvas, Object, What, missing},
    package::{DECL, Ids, Package, Rel},
    patch::{Patch, patch, select, strip},
    picture::{self, Shape},
    readback,
};
use crate::{
    Document, Format, Limits, Open, check,
    model::{Deck, LayoutRef, SlotKind},
    template::{find_layout, layout_key},
    verify,
};
use engine_core::{Cancel, opc};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
};

const PKG: &str = "http://schemas.openxmlformats.org/package/2006";
const MAX_PAGES: usize = 200;
const MAX_OBJECTS: usize = 60;

/// 要做的整份，字段同清单 `ppt_create`。
#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Spec {
    pub name: String,
    pub pages: Vec<PageSpec>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct PageSpec {
    pub layout: String,
    pub fill: Vec<SlotText>,
    pub objects: Vec<Object>,
    pub notes: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct SlotText {
    pub slot: String,
    pub text: String,
}

#[derive(Debug)]
pub struct Created {
    pub bytes: Vec<u8>,
    pub items: Vec<Item>,
    pub checks: Vec<check::Finding>,
    pub warnings: Vec<String>,
}

/// 放进去的一样东西。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Item {
    /// `pages` 里的下标，从 0 起。
    pub index: usize,
    pub page: usize,
    pub id: String,
    /// 字的开头，或「表格 3 行 2 列」「图片」。
    pub after: String,
    pub status: &'static str,
    #[serde(skip)]
    pub name: String,
}

/// 排好的一页。
pub(super) struct Page<'a> {
    pub layout: LayoutRef,
    pub board: Board<'a>,
    pub canvas: &'a Canvas<'a>,
    pub notes: Option<&'a str>,
}

/// `images` 照 `src` 取图片的字节，取不到交回一句原因（接在「图片「名」」后面）。
pub fn create(
    template: &[u8],
    spec: &Spec,
    images: &dyn Fn(&str) -> Result<Vec<u8>, String>,
    limits: Limits,
    cancel: &Cancel,
) -> Result<Created, Refused> {
    if spec.pages.is_empty() || spec.pages.len() > MAX_PAGES {
        return Err(Refused::one(
            "bad_args",
            format!(
                "pages 要有 1 到 {MAX_PAGES} 页，现在 {} 页。",
                spec.pages.len()
            ),
        ));
    }
    let open = Open {
        limits,
        cancel: Some(cancel.clone()),
        name: None,
    };
    let source = Document::open(template, &open).map_err(|e| {
        let mut refused = Refused::from(e);
        refused.reasons[0].detail.insert_str(0, "模板：");
        refused
    })?;
    let deck = source.deck();
    if deck.strict {
        return Err(Refused::one(
            "unsupported",
            "模板是 Strict Open XML，照它做不了。请用户在 PowerPoint 里打开，另存成普通的 .pptx 再用。",
        ));
    }
    let mut package = Package::open(template.into(), limits)?;
    if matches!(source.format(), Format::Pptm | Format::Potm | Format::Ppsm) {
        strip_macros(&mut package, cancel)?;
    }
    let root = package.rels("")?;
    let root = root
        .into_iter()
        .find(|r| r.kind() == "officeDocument" && r.part.is_some())
        .ok_or_else(|| Refused::one("damaged", "模板缺主部件。"))?;
    let main = root.part.clone().unwrap_or_default();
    let presentation = String::from_utf8(package.bytes(&main)?).map_err(|_| {
        Refused::one(
            "unsupported",
            "模板的主部件不是 UTF-8，请用户在 PowerPoint 里另存一遍再用。",
        )
    })?;

    // 先排完所有的页，毛病一次列全，再动手写。
    let mut problems = Problems::default();
    let mut layouts = Vec::new();
    let mut canvases: BTreeMap<(usize, usize), Canvas<'_>> = BTreeMap::new();
    for (i, page) in spec.pages.iter().enumerate() {
        cancel.check()?;
        match find_layout(deck, &page.layout) {
            Ok(at) => {
                layouts.push(Some(at));
                if let std::collections::btree_map::Entry::Vacant(e) =
                    canvases.entry((at.master, at.layout))
                {
                    let master = &deck.masters[at.master];
                    let master_xml = package.xml(&master.part)?;
                    let layout_xml = package.xml(&master.layouts[at.layout].part)?;
                    e.insert(Canvas::new(deck, at, &master_xml, &layout_xml));
                }
            }
            Err(miss) => {
                layouts.push(None);
                let why = missing(&miss, &format!("版式「{}」", page.layout), "模板");
                problems.add("no_layout", format!("第 {} 页：{why}。", i + 1));
            }
        }
    }
    let mut media = Media::new(images, limits, cancel);
    let first = first_number(&presentation);
    let mut pages = Vec::new();
    let mut warnings = Vec::new();

    let mut footers = BTreeSet::new();
    for (i, page) in spec.pages.iter().enumerate() {
        cancel.check()?;
        let Some(at) = layouts[i] else { continue };
        let canvas = &canvases[&(at.master, at.layout)];
        let mut board = Board::new(canvas, i + 1);
        for slot in &page.fill {
            board.fill(&slot.slot, &slot.text, &mut problems);
        }
        if page.objects.len() > MAX_OBJECTS {
            problems.add(
                "bad_args",
                format!("第 {} 页：objects 最多 {MAX_OBJECTS} 个，请拆页。", i + 1),
            );
        }
        for (n, object) in page.objects.iter().take(MAX_OBJECTS).enumerate() {
            cancel.check()?;
            board.object(
                n,
                object,
                &mut |src| media.get(src, &mut package),
                &mut problems,
            );
        }
        let number = numbered(deck, at).then(|| (first + i as i64).to_string());
        board.finish_slots(number);
        board.settle(&mut problems);
        warnings.append(&mut board.warnings);
        footers.extend(board.footers.drain(..));
        pages.push(Page {
            layout: at,
            board,
            canvas,
            notes: page.notes.as_deref().filter(|n| !n.trim().is_empty()),
        });
    }
    // 图处理到一半取消的，不当成图有毛病。
    cancel.check()?;
    problems.finish()?;
    warnings.append(&mut media.notes);
    warnings.extend(about_footers(&footers));
    if matches!(source.format(), Format::Pptm | Format::Potm | Format::Ppsm) {
        warnings.push("生成 .pptx，模板的宏和签名不带入。".into());
    }

    let seed = Seed::new(source.fingerprint_source()).with(&spec.name);
    let relinked = write(&mut package, deck, root, &presentation, &pages, &seed)?;
    for name in relinked {
        warnings.push(format!(
            "{name}里有跳到示例页的链接，示例页没带进来，改成跳到第 1 页。"
        ));
    }
    let own: BTreeSet<String> = package
        .written()
        .filter(|part| *part != main)
        .flat_map(|part| [part.to_owned(), crate::pkg::rels_part(part)])
        .collect();
    let bytes = package.finish(cancel)?;

    cancel.check()?;
    let failed =
        |why: String| Refused::one("verify_failed", format!("写出的文件核对不过：{why}。"));
    let mut found = verify::package(&bytes).map_err(failed)?;
    if found
        .iter()
        .any(|p| p.kind == verify::ProblemKind::TooLarge)
    {
        return Err(Refused::one(
            "too_large",
            "做出来的文件太大，请少放几张图，或拆成几份。",
        ));
    }
    if !found.is_empty() {
        // 模板自己带来的毛病不算我们的；我们写的部件一处都不放过。
        let old: BTreeSet<_> = verify::package(template)
            .unwrap_or_default()
            .into_iter()
            .map(|p| (p.kind, p.part))
            .collect();
        found.retain(|p| own.contains(&p.part) || !old.contains(&(p.kind, p.part.clone())));
    }
    if let Some(p) = found.first() {
        return Err(failed(format!("{}（{}）", p.detail, p.part)));
    }
    verify::pictures(&bytes, &media.placed()).map_err(failed)?;
    let made = Document::open(bytes.clone(), &open).map_err(|e| failed(e.to_string()))?;
    readback::compare(&made, &pages, &media.parts).map_err(failed)?;
    let checks = check::check(made.deck(), None, cancel)?;
    warnings.extend(made.deck().warnings.iter().map(|w| format!("{w}。")));

    let items = pages
        .iter()
        .enumerate()
        .flat_map(|(i, page)| {
            let given = page.board.elements.iter().filter(|e| e.given);
            given.map(move |e| Item {
                index: i,
                page: i + 1,
                id: e.id.to_string(),
                after: e.summary(),
                status: "ok",
                name: e.name.clone(),
            })
        })
        .collect();
    Ok(Created {
        bytes,
        items,
        checks,
        warnings,
    })
}

/// 照抄了版式上的页脚（占位符的名字和字）：说一声写的是什么、怎么换。
pub(super) fn about_footers(footers: &BTreeSet<(String, String)>) -> impl Iterator<Item = String> {
    footers.iter().take(3).map(|(slot, text)| {
        let text: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
        let text: String = text.chars().take(60).collect();
        format!(
            "页脚照模板写的是「{text}」；不对就在每页的 fill 里写 slot「{slot}」，留空串就不要页脚。"
        )
    })
}

/// 用这个版式的页要不要写页码：标题页不写；模板的示例页都没写的照它。
pub(super) fn numbered(deck: &Deck, at: LayoutRef) -> bool {
    if deck.layout(at).and_then(|l| l.kind.as_deref()) == Some("title") {
        return false;
    }
    let mut samples = deck.pages.iter().filter(|p| p.layout == at).peekable();
    samples.peek().is_none()
        || samples.any(|p| {
            p.walk()
                .any(|e| e.slot.as_ref().is_some_and(|s| s.kind == SlotKind::Number))
        })
}

pub(super) fn first_number(presentation: &str) -> i64 {
    roxmltree::Document::parse(presentation)
        .ok()
        .and_then(|doc| {
            doc.root_element()
                .attribute("firstSlideNum")?
                .parse::<i32>()
                .ok()
        })
        .map_or(1, i64::from)
}

/// 一张能放的图：位图的部件、矢量的部件（有的话），和摆放要的宽高。
#[derive(Clone)]
pub(super) struct Shown {
    pub part: String,
    pub svg: Option<String>,
    pub shape: Shape,
}

/// 用到的部件：同样的内容只存一份。
pub(super) struct MediaFile {
    pub sha: [u8; 32],
    /// 这一批新写的；不是的就是原稿里已有的。
    new: bool,
}
pub(super) struct Media<'a> {
    load: &'a dyn Fn(&str) -> Result<Vec<u8>, String>,
    limits: Limits,
    cancel: &'a Cancel,
    /// `src` → 图，或用不了的原因。
    known: BTreeMap<String, Result<Shown, String>>,
    parts: BTreeMap<String, MediaFile>,
    /// 用到的图和它们交来时的字节，核对用。
    placed: verify::Placed,
    total: u64,
    /// 转了什么，要告诉模型的。
    pub notes: Vec<String>,
}
impl<'a> Media<'a> {
    fn new(
        load: &'a dyn Fn(&str) -> Result<Vec<u8>, String>,
        limits: Limits,
        cancel: &'a Cancel,
    ) -> Self {
        Self {
            load,
            limits,
            cancel,
            known: BTreeMap::new(),
            parts: BTreeMap::new(),
            placed: verify::Placed::new(),
            total: 0,
            notes: vec![],
        }
    }

    pub(super) fn for_edit(
        load: &'a dyn Fn(&str) -> Result<Vec<u8>, String>,
        limits: Limits,
        cancel: &'a Cancel,
        bytes: Option<&[u8]>,
    ) -> Self {
        let mut media = Self::new(load, limits, cancel);
        if let Some(bytes) = bytes
            && let Ok(mut zip) = zip::ZipArchive::new(std::io::Cursor::new(bytes))
        {
            for i in 0..zip.len() {
                let Some(Ok(name)) = zip.name_for_index(i).map(|n| n.map(|n| n.into_owned()))
                else {
                    continue;
                };
                let image = name.starts_with("ppt/media/")
                    || name.rsplit_once('.').is_some_and(|(_, ext)| {
                        matches!(
                            ext.to_ascii_lowercase().as_str(),
                            "png" | "jpg" | "jpeg" | "gif" | "svg"
                        )
                    });
                if image
                    && let Ok(bytes) = opc::read(&mut zip, i, picture::MAX_BYTES as u64)
                    && engine_image::sniff::image_format(&bytes).is_some()
                {
                    let sha = Sha256::digest(&bytes).into();
                    media.parts.insert(name, MediaFile { sha, new: false });
                }
            }
        }
        media
    }

    /// 用到的部件和它们该有的摘要。
    pub(super) fn used(&self) -> BTreeMap<String, [u8; 32]> {
        self.placed
            .keys()
            .flat_map(|(part, svg)| [Some(part), svg.as_ref()])
            .flatten()
            .map(|part| (part.clone(), self.parts[part].sha))
            .collect()
    }

    /// 用到的图：位图和它的矢量，连同交来的字节。
    pub(super) fn placed(&mut self) -> verify::Placed {
        std::mem::take(&mut self.placed)
    }

    pub(super) fn get(&mut self, src: &str, package: &mut Package) -> Result<Shown, String> {
        if !self.known.contains_key(src) {
            let name = src.rsplit(['/', '\\']).next().unwrap_or_default();
            let shown = self
                .add(src, name, package)
                .map_err(|why| format!("图片「{name}」{why}"));
            self.known.insert(src.into(), shown);
        }
        self.known[src].clone()
    }

    fn add(&mut self, src: &str, name: &str, package: &mut Package) -> Result<Shown, String> {
        let bytes = (self.load)(src)?;
        let ready = picture::prepare(&bytes, name, self.cancel)?;
        let (width, height) = ready.natural_emu();
        let (ext, mime) = match ready.raster.extension() {
            "jpeg" => ("jpg", ready.raster.mime()),
            ext => (ext, ready.raster.mime()),
        };
        let part = self.put(ready.raster.bytes, ext, mime, package)?;
        let svg = match ready.svg {
            Some(svg) => Some(self.put(svg.into_bytes(), "svg", "image/svg+xml", package)?),
            None => None,
        };
        self.placed
            .entry((part.clone(), svg.clone()))
            .or_default()
            .push(bytes);
        for note in ready.notes {
            if !self.notes.contains(&note) {
                self.notes.push(note);
            }
        }
        Ok(Shown {
            part,
            svg,
            shape: Shape {
                width,
                height,
                rotation: 0,
            },
        })
    }

    fn put(
        &mut self,
        bytes: Vec<u8>,
        ext: &str,
        mime: &str,
        package: &mut Package,
    ) -> Result<String, String> {
        let sha: [u8; 32] = Sha256::digest(&bytes).into();
        // 原稿里字节一样、内容类型却写错了的不借用。
        let same = self.parts.iter().find(|(part, m)| {
            m.sha == sha && (m.new || package.content_type(part).is_ok_and(|ty| ty == mime))
        });
        if let Some((part, _)) = same {
            return Ok(part.clone());
        }
        self.total += bytes.len() as u64;
        if self.total > self.limits.file {
            return Err("放不下：图片加起来太大了，请缩小".into());
        }
        let part = package.free("ppt/media/image", ext);
        package.put(&part, mime, bytes);
        self.parts
            .insert(part.clone(), MediaFile { sha, new: true });
        Ok(part)
    }
}

/// 从模板可能保留的版式、母版也不能把 VBA 或控件带到新文稿。
fn strip_macros(package: &mut Package, cancel: &Cancel) -> crate::Result<()> {
    // 先断入口，再看仍有引用的部件，避免再读已经移除的二进制控件。
    let mut owners = vec![String::new()];
    let mut seen = BTreeSet::new();
    while let Some(owner) = owners.pop() {
        cancel.check()?;
        let mut links = package.rels(&owner)?;
        let old = links.len();
        links.retain(|r| {
            !matches!(
                r.kind(),
                "vbaProject" | "vbaData" | "control" | "activeXControlBinary"
            ) && !r.ty.ends_with("/digital-signature/origin")
        });
        for part in links.iter().filter_map(|r| r.part.as_ref()) {
            if seen.insert(part.clone()) {
                owners.push(part.clone());
            }
        }
        if owner.ends_with(".xml") && owner.starts_with("ppt/") {
            let data = package.bytes(&owner)?;
            let xml = crate::xml::decode(&data)?;
            if let Some(clean) = strip(&xml, |n| {
                n.has_tag_name((P, "controls"))
                    || n.attribute("action")
                        .is_some_and(|a| a.to_ascii_lowercase().starts_with("ppaction://macro"))
            }) {
                package.rewrite(&owner, clean.into_bytes());
            }
        }
        if old != links.len() {
            package.set_rels(&owner, links);
        }
    }
    Ok(())
}

/// 写齐所有部件；交回改过链接的版式、母版。
fn write(
    package: &mut Package,
    deck: &Deck,
    root: Rel,
    presentation: &str,
    pages: &[Page<'_>],
    seed: &Seed,
) -> Result<Vec<String>, Refused> {
    let main = root.part.clone().unwrap_or_default();
    let slide = |i: usize| format!("ppt/slides/slide{}.xml", i + 1);

    // 主部件只留母版、主题、字体这些；别的（页、批注作者、视图、宏、自定义 XML、改动记录）都不带。
    let (mut rels, dropped): (Vec<_>, Vec<_>) = package.rels(&main)?.into_iter().partition(|r| {
        matches!(
            r.kind(),
            "slideMaster"
                | "notesMaster"
                | "handoutMaster"
                | "theme"
                | "font"
                | "presProps"
                | "tableStyles"
                | "tags"
        )
    });
    let samples: BTreeSet<_> = dropped
        .iter()
        .filter(|r| r.kind() == "slide")
        .filter_map(|r| r.part.clone())
        .collect();
    let dropped: BTreeSet<_> = dropped.into_iter().map(|r| r.id).collect();

    // 版式、母版里跳到示例页的链接：部件本身不改，只让关系指到新的第一页。
    let mut relinked = Vec::new();
    let mut later = Vec::new();
    for (part, name) in deck.masters.iter().enumerate().flat_map(|(i, m)| {
        std::iter::once((&m.part, format!("母版 {}", m.reference))).chain(
            m.layouts.iter().enumerate().map(move |(j, l)| {
                let at = LayoutRef {
                    master: i,
                    layout: j,
                };
                (&l.part, format!("版式「{}」", layout_key(deck, at)))
            }),
        )
    }) {
        let part = package.actual(part);
        let mut own = package.rels(&part)?;
        let points = |r: &Rel| r.part.as_ref().is_some_and(|p| samples.contains(p));
        if own.iter().any(points) {
            let kept = own.iter().filter(|r| !points(r)).cloned().collect();
            for r in own.iter_mut().filter(|r| points(r)) {
                *r = Rel::to(&part, r.id.clone(), r.ty.clone(), &slide(0));
            }
            package.set_rels(&part, kept);
            later.push((part, own));
            relinked.push(name);
        }
    }

    let mut ids = Ids::new(&rels);
    let mut notes_id = None;
    let mut new_notes = false;
    let mut notes_master = String::new();
    if pages.iter().any(|p| p.notes.is_some()) {
        let found = rels
            .iter()
            .find(|r| r.kind() == "notesMaster" && r.part.is_some());
        let rel = match found {
            Some(rel) => rel.clone(),
            None => {
                new_notes = true;
                rels.retain(|r| r.kind() != "notesMaster");
                let part = add_master(package, deck)?;
                let rel = Rel::to(&main, ids.next(), format!("{R}/notesMaster"), &part);
                rels.push(rel.clone());
                rel
            }
        };
        notes_master = rel.part.unwrap_or_default();
        notes_id = Some(rel.id);
    }
    package.set_rels("", vec![root]);
    package.set_rels(&main, rels.clone());
    if package.reachable()?.iter().any(|p| samples.contains(p)) {
        return Err(Refused::one(
            "refused",
            "模板的备注母版或主题里有指着示例页的链接，照它做不了。请用户在 PowerPoint 里去掉这个链接再用。",
        ));
    }
    for (part, rels) in later {
        package.set_rels(&part, rels);
    }

    let mut list = String::new();
    for (i, page) in pages.iter().enumerate() {
        let part = slide(i);
        let id = ids.next();
        let _ = write!(list, r#"<p:sldId id="{}" r:id="{id}"/>"#, 256 + i);
        rels.push(Rel::to(&main, id, format!("{R}/slide"), &part));

        let layout = &deck.masters[page.layout.master].layouts[page.layout.layout];
        let layout = package.actual(&layout.part);
        let mut own = vec![Rel::to(
            &part,
            "rId1".into(),
            format!("{R}/slideLayout"),
            &layout,
        )];
        let seed = seed.with(&format!("第 {} 页", i + 1));
        let xml = slide_xml(&page.board, &part, &seed, &mut own);
        if let Some(notes) = page.notes {
            let note = format!("ppt/notesSlides/notesSlide{}.xml", i + 1);
            let id = format!("rId{}", own.len() + 1);
            own.push(Rel::to(&part, id, format!("{R}/notesSlide"), &note));
            package.set_rels(&note, notes_rels(&note, &notes_master, &part));
            package.put(
                &note,
                &format!("{CT}.presentationml.notesSlide+xml"),
                notes_xml(notes),
            );
        }
        package.set_rels(&part, own);
        package.put(&part, &format!("{CT}.presentationml.slide+xml"), xml);
    }

    let xml = presentation_xml(
        presentation,
        &dropped,
        &list,
        notes_id.as_deref(),
        new_notes,
    )
    .ok_or_else(|| Refused::one("damaged", "模板的主部件读不出来。"))?;
    package.put(
        &main,
        &format!("{CT}.presentationml.presentation.main+xml"),
        xml.into_bytes(),
    );
    if let Some(part) = rels
        .iter()
        .find(|r| r.kind() == "presProps")
        .and_then(|r| r.part.clone())
    {
        // 放映设置里指着自定义放映、示例页范围的去掉。
        let text = String::from_utf8(package.bytes(&part)?).unwrap_or_default();
        if let Some(xml) = strip(&text, |n| {
            n.tag_name().namespace() == Some(P)
                && matches!(n.tag_name().name(), "custShow" | "sldRg" | "htmlPubPr")
        }) {
            package.put(
                &part,
                &format!("{CT}.presentationml.presProps+xml"),
                xml.into_bytes(),
            );
        }
        let own = package.rels(&part)?;
        if own.iter().any(|r| r.external) {
            package.set_rels(&part, own.into_iter().filter(|r| !r.external).collect());
        }
    }
    package.set_rels(&main, rels);
    properties(package, pages)?;
    Ok(relinked)
}

/// 排好的一页写成 XML；用到的图接在它的关系 `rels` 后面。
pub(super) fn slide_xml(
    board: &Board<'_>,
    part: &str,
    seed: &Seed,
    rels: &mut Vec<Rel>,
) -> Vec<u8> {
    let mut shapes = String::new();
    for e in &board.elements {
        shapes.push_str(&board.xml(e, seed, &mut |image| {
            if let Some(r) = rels.iter().find(|r| r.part.as_deref() == Some(image)) {
                return r.id.clone();
            }
            let id = format!("rId{}", rels.len() + 1);
            rels.push(Rel::to(part, id.clone(), format!("{R}/image"), image));
            id
        }));
    }
    page_xml(
        "sld",
        &shapes,
        &format!(
            r#"<p:extLst><p:ext uri="{{BB962C8B-B14F-4D97-AF65-F5344CB8AC3E}}"><p14:creationId xmlns:p14="http://schemas.microsoft.com/office/powerpoint/2010/main" val="{}"/></p:ext></p:extLst>"#,
            seed.number()
        ),
        "<p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr>",
    )
}

/// 文件属性重写：不带模板作者、公司、时间。
fn properties(package: &mut Package, pages: &[Page<'_>]) -> Result<(), Refused> {
    let title = pages[0]
        .board
        .elements
        .iter()
        .find_map(|e| {
            let kind = pages[0].canvas.slots[e.slot?].kind;
            match &e.what {
                What::Text(lines, _) if matches!(kind, SlotKind::Title | SlotKind::CenterTitle) => {
                    Some(
                        lines
                            .iter()
                            .map(|l| l.plain())
                            .collect::<Vec<_>>()
                            .join(" "),
                    )
                }
                _ => None,
            }
        })
        .unwrap_or_default();
    let mut rels = package.rels("")?;
    let mut ids = Ids::new(&rels);
    for (part, kind, ty, xml) in [
        (
            "docProps/core.xml",
            format!("{PKG}/relationships/metadata/core-properties"),
            "application/vnd.openxmlformats-package.core-properties+xml".to_owned(),
            format!(
                r#"{DECL}<cp:coreProperties xmlns:cp="{PKG}/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>{}</dc:title></cp:coreProperties>"#,
                esc(&title)
            ),
        ),
        (
            "docProps/app.xml",
            format!("{R}/extended-properties"),
            format!("{CT}.extended-properties+xml"),
            format!(
                r#"{DECL}<Properties xmlns="http://schemas.openxmlformats.org/officeDocument/2006/extended-properties"><Slides>{}</Slides></Properties>"#,
                pages.len()
            ),
        ),
    ] {
        package.put(part, &ty, xml.into_bytes());
        rels.push(Rel::to("", ids.next(), kind, part));
    }
    package.set_rels("", rels);
    Ok(())
}

/// 主部件：换页清单，去掉节、自定义放映、写保护和指着没带的部件的元素。
fn presentation_xml(
    text: &str,
    dropped: &BTreeSet<String>,
    slides: &str,
    notes: Option<&str>,
    new_notes: bool,
) -> Option<String> {
    let doc = roxmltree::Document::parse(text).ok()?;
    let root = doc.root_element();
    let is = |n: roxmltree::Node<'_, '_>, name: &str| {
        n.tag_name().name() == name && n.tag_name().namespace() == Some(P)
    };
    // 这几个前缀在根上另有所指（或没有）的，就写在新元素自己身上。
    let space: String = [("p", P), ("r", R)]
        .iter()
        .filter(|(prefix, uri)| root.lookup_namespace_uri(Some(prefix)) != Some(uri))
        .map(|(prefix, uri)| format!(r#" xmlns:{prefix}="{uri}""#))
        .collect();
    let child = |name: &str| root.children().find(|n| is(*n, name));
    let masters = child("sldMasterIdLst")?.range().end;
    let mut patches: Vec<Patch> = Vec::new();

    let old = child("notesMasterIdLst");
    if let Some(id) = notes.filter(|_| new_notes || old.is_none()) {
        let xml = format!(
            r#"<p:notesMasterIdLst{space}><p:notesMasterId r:id="{}"/></p:notesMasterIdLst>"#,
            esc(id)
        );
        patches.push((old.map_or(masters..masters, |n| n.range()), xml));
    }
    let xml = format!("<p:sldIdLst{space}>{slides}</p:sldIdLst>");
    let list = child("sldIdLst");
    let end = ["handoutMasterIdLst", "notesMasterIdLst"]
        .iter()
        .find_map(|name| child(name))
        .map_or(masters, |n| n.range().end);
    patches.push((list.map_or(end..end, |n| n.range()), xml));

    let mut gone = Vec::new();
    select(
        root,
        &|n| {
            is(n, "custShowLst")
                || is(n, "modifyVerifier")
                || (is(n, "ext") && n.descendants().any(|d| d.tag_name().name() == "sectionLst"))
                || (!is(n, "sldIdLst")
                    && n.attributes()
                        .any(|a| a.namespace() == Some(R) && dropped.contains(a.value())))
        },
        &mut gone,
    );
    // 扩展都去掉了，外面那层空壳也去掉。
    let shell = child("extLst").filter(|list| {
        let mut kids = list.children().filter(|n| n.is_element()).peekable();
        kids.peek().is_some() && kids.all(|n| gone.contains(&n))
    });
    if let Some(shell) = shell {
        gone.retain(|n| n.parent() != Some(shell));
        gone.push(shell);
    }
    let inside = |outer: Option<roxmltree::Node<'_, '_>>, n: &roxmltree::Node<'_, '_>| {
        outer.is_some_and(|o| o.range().contains(&n.range().start))
    };
    patches.extend(
        gone.iter()
            .filter(|n| !inside(list, n) && !(new_notes && inside(old, n)))
            .map(|n| (n.range(), String::new())),
    );
    Some(patch(text, patches))
}
