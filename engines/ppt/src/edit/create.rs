//! 照模板新建整份：母版、版式、主题整套带上，示例页和它们的东西都不带。
use super::{
    Problems, Refused, Seed, esc,
    object::{Board, Canvas, Object, What, missing},
    package::{DECL, Package, Rel},
    picture::{Probe, probe},
    readback,
    text::{Look, paragraphs, parse},
};
use crate::{
    Document, Format, Limits, Open, check,
    model::{Deck, LayoutRef, SlotKind},
    template::{find_layout, layout_key},
    verify,
};
use engine_core::Cancel;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Write,
    ops::Range,
};

const P: &str = "http://schemas.openxmlformats.org/presentationml/2006/main";
const A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const PKG: &str = "http://schemas.openxmlformats.org/package/2006";
const CT: &str = "application/vnd.openxmlformats-officedocument";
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
    let mut media = Media {
        load: images,
        limits,
        known: BTreeMap::new(),
        parts: BTreeMap::new(),
        total: 0,
    };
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
    problems.finish()?;
    for (slot, text) in footers.iter().take(3) {
        let text: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
        let text: String = text.chars().take(60).collect();
        warnings.push(format!(
            "页脚照模板写的是「{text}」；不对就在每页的 fill 里写 slot「{slot}」，留空串就不要页脚。"
        ));
    }
    if matches!(source.format(), Format::Pptm | Format::Potm | Format::Ppsm) {
        warnings.push("模板里的宏没有带进成品。".into());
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

/// 用这个版式的页要不要写页码：标题页不写；模板的示例页都没写的照它。
fn numbered(deck: &Deck, at: LayoutRef) -> bool {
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

fn first_number(presentation: &str) -> i64 {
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

/// 用到的图：同样的内容只存一份。
pub(super) struct MediaFile {
    pub sha: [u8; 32],
    probe: Probe,
}
struct Media<'a> {
    load: &'a dyn Fn(&str) -> Result<Vec<u8>, String>,
    limits: Limits,
    /// `src` → 部件，或读不了的原因。
    known: BTreeMap<String, Result<String, String>>,
    parts: BTreeMap<String, MediaFile>,
    total: u64,
}
impl Media<'_> {
    fn get(&mut self, src: &str, package: &mut Package) -> Result<(String, Probe), String> {
        if !self.known.contains_key(src) {
            let part = self.add(src, package);
            self.known.insert(src.into(), part);
        }
        let part = self.known[src].clone()?;
        let probe = self.parts[&part].probe;
        Ok((part, probe))
    }
    fn add(&mut self, src: &str, package: &mut Package) -> Result<String, String> {
        let bytes = (self.load)(src)?;
        let probe = probe(&bytes)?;
        let sha: [u8; 32] = Sha256::digest(&bytes).into();
        if let Some((part, _)) = self.parts.iter().find(|(_, m)| m.sha == sha) {
            return Ok(part.clone());
        }
        self.total += bytes.len() as u64;
        if self.total > self.limits.file {
            return Err("放不下：图片加起来太大了，请缩小".into());
        }
        let ext = if probe.format == "jpeg" {
            "jpg"
        } else {
            probe.format
        };
        let part = package.free("ppt/media/image", ext);
        package.put(&part, &format!("image/{}", probe.format), bytes);
        self.parts.insert(part.clone(), MediaFile { sha, probe });
        Ok(part)
    }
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
                let part = add_notes_master(package, deck)?;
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
        let mut shapes = String::new();
        for e in &page.board.elements {
            shapes.push_str(&page.board.xml(e, &seed, &mut |image| {
                if let Some(r) = own.iter().find(|r| r.part.as_deref() == Some(image)) {
                    return r.id.clone();
                }
                let id = format!("rId{}", own.len() + 1);
                own.push(Rel::to(&part, id.clone(), format!("{R}/image"), image));
                id
            }));
        }
        if let Some(notes) = page.notes {
            let note = format!("ppt/notesSlides/notesSlide{}.xml", i + 1);
            let id = format!("rId{}", own.len() + 1);
            own.push(Rel::to(&part, id, format!("{R}/notesSlide"), &note));
            package.set_rels(
                &note,
                vec![
                    Rel::to(
                        &note,
                        "rId1".into(),
                        format!("{R}/notesMaster"),
                        &notes_master,
                    ),
                    Rel::to(&note, "rId2".into(), format!("{R}/slide"), &part),
                ],
            );
            package.put(
                &note,
                &format!("{CT}.presentationml.notesSlide+xml"),
                notes_xml(notes),
            );
        }
        package.set_rels(&part, own);
        let xml = page_xml(
            "sld",
            &shapes,
            &format!(
                r#"<p:extLst><p:ext uri="{{BB962C8B-B14F-4D97-AF65-F5344CB8AC3E}}"><p14:creationId xmlns:p14="http://schemas.microsoft.com/office/powerpoint/2010/main" val="{}"/></p:ext></p:extLst>"#,
                seed.number()
            ),
            "<p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr>",
        );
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
        // 放映设置里指着自定义放映、示例页范围的去掉；没有就整份不动。
        let text = String::from_utf8(package.bytes(&part)?).unwrap_or_default();
        if let Some(xml) = strip(&text, |n| {
            n.tag_name().namespace() == Some(P)
                && matches!(n.tag_name().name(), "custShow" | "sldRg" | "htmlPubPr")
        }) {
            let own = package.rels(&part)?;
            package.put(
                &part,
                &format!("{CT}.presentationml.presProps+xml"),
                xml.into_bytes(),
            );
            package.set_rels(&part, own.into_iter().filter(|r| !r.external).collect());
        }
    }
    package.set_rels(&main, rels);
    properties(package, pages)?;
    Ok(relinked)
}

/// 没用过的关系编号。
struct Ids {
    used: BTreeSet<String>,
    last: usize,
}
impl Ids {
    fn new(rels: &[Rel]) -> Self {
        Self {
            used: rels.iter().map(|r| r.id.clone()).collect(),
            last: 0,
        }
    }
    fn next(&mut self) -> String {
        loop {
            self.last += 1;
            let id = format!("rId{}", self.last);
            if !self.used.contains(&id) {
                return id;
            }
        }
    }
}

/// 一页的外壳：`sld`、`notes`、`notesMaster` 都是这个样子。
fn page_xml(tag: &str, shapes: &str, extra: &str, tail: &str) -> Vec<u8> {
    format!(
        r#"{DECL}<p:{tag} xmlns:a="{A}" xmlns:r="{R}" xmlns:p="{P}"><p:cSld>{}<p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/><a:chOff x="0" y="0"/><a:chExt cx="0" cy="0"/></a:xfrm></p:grpSpPr>{shapes}</p:spTree>{extra}</p:cSld>{tail}</p:{tag}>"#,
        if tag == "notesMaster" {
            r#"<p:bg><p:bgRef idx="1001"><a:schemeClr val="bg1"/></p:bgRef></p:bg>"#
        } else {
            ""
        }
    )
    .into_bytes()
}

fn notes_xml(text: &str) -> Vec<u8> {
    let shapes = format!(
        r#"<p:sp><p:nvSpPr><p:cNvPr id="2" name="幻灯片"/><p:cNvSpPr><a:spLocks noGrp="1" noRot="1" noChangeAspect="1"/></p:cNvSpPr><p:nvPr><p:ph type="sldImg"/></p:nvPr></p:nvSpPr><p:spPr/></p:sp><p:sp><p:nvSpPr><p:cNvPr id="3" name="备注"/><p:cNvSpPr><a:spLocks noGrp="1"/></p:cNvSpPr><p:nvPr><p:ph type="body" idx="1"/></p:nvPr></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/><a:lstStyle/>{}</p:txBody></p:sp>"#,
        paragraphs(&note_lines(text), &Look::default())
    );
    page_xml(
        "notes",
        &shapes,
        "",
        "<p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr>",
    )
}

pub(super) fn note_lines(text: &str) -> Vec<super::text::Line> {
    parse(text, true)
}

/// 模板没有备注母版：新建一个，主题另存一份（和幻灯片母版共用，PowerPoint 会要修复）。
fn add_notes_master(package: &mut Package, deck: &Deck) -> Result<String, Refused> {
    let source = package.actual(&deck.masters[0].theme.part);
    let theme = package.free("ppt/theme/theme", "xml");
    let bytes = package
        .bytes(&source)
        .map_err(|_| Refused::one("damaged", "模板的主题读不出来，备注写不进去。"))?;
    let rels = package.rels(&source)?;
    let rels = rels
        .into_iter()
        .map(|r| match &r.part {
            Some(part) => Rel::to(&theme, r.id, r.ty, part),
            None => r,
        })
        .collect();
    package.put(&theme, &format!("{CT}.theme+xml"), bytes);
    package.set_rels(&theme, rels);
    let part = package.free("ppt/notesMasters/notesMaster", "xml");
    let frame = |x, y, w, h| {
        format!(
            r#"<a:xfrm><a:off x="{x}" y="{y}"/><a:ext cx="{w}" cy="{h}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom>"#
        )
    };
    let shapes = format!(
        r#"<p:sp><p:nvSpPr><p:cNvPr id="2" name="幻灯片"/><p:cNvSpPr><a:spLocks noGrp="1" noRot="1" noChangeAspect="1"/></p:cNvSpPr><p:nvPr><p:ph type="sldImg" idx="2"/></p:nvPr></p:nvSpPr><p:spPr>{}<a:noFill/><a:ln w="12700"><a:solidFill><a:schemeClr val="tx1"/></a:solidFill></a:ln></p:spPr></p:sp><p:sp><p:nvSpPr><p:cNvPr id="3" name="备注"/><p:cNvSpPr><a:spLocks noGrp="1"/></p:cNvSpPr><p:nvPr><p:ph type="body" sz="quarter" idx="3"/></p:nvPr></p:nvSpPr><p:spPr>{}</p:spPr><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:rPr lang="zh-CN" altLang="en-US"/><a:t>备注</a:t></a:r></a:p></p:txBody></p:sp>"#,
        frame(685_800, 1_143_000, 5_486_400, 3_086_100),
        frame(685_800, 4_400_550, 5_486_400, 3_600_450)
    );
    let mut tail = String::from(
        r#"<p:clrMap bg1="lt1" tx1="dk1" bg2="lt2" tx2="dk2" accent1="accent1" accent2="accent2" accent3="accent3" accent4="accent4" accent5="accent5" accent6="accent6" hlink="hlink" folHlink="folHlink"/><p:notesStyle>"#,
    );
    for level in 1..=9 {
        let _ = write!(
            tail,
            r#"<a:lvl{level}pPr marL="{}" algn="l" defTabSz="914400" rtl="0" eaLnBrk="1" latinLnBrk="0" hangingPunct="1"><a:defRPr sz="1200" kern="1200"><a:solidFill><a:schemeClr val="tx1"/></a:solidFill><a:latin typeface="+mn-lt"/><a:ea typeface="+mn-ea"/><a:cs typeface="+mn-cs"/></a:defRPr></a:lvl{level}pPr>"#,
            (level - 1) * 457_200
        );
    }
    tail.push_str("</p:notesStyle>");
    package.put(
        &part,
        &format!("{CT}.presentationml.notesMaster+xml"),
        page_xml("notesMaster", &shapes, "", &tail),
    );
    package.set_rels(
        &part,
        vec![Rel::to(&part, "rId1".into(), format!("{R}/theme"), &theme)],
    );
    Ok(part)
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

type Patch = (Range<usize>, String);

/// 按原文的范围换掉几截，别的字节不动。
fn patch(text: &str, mut patches: Vec<Patch>) -> String {
    // 稳定排序：插在同一处的照加进来的先后。
    patches.sort_by_key(|(range, _)| range.start);
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for (range, new) in patches {
        out.push_str(&text[at..range.start]);
        out.push_str(&new);
        at = range.end;
    }
    out.push_str(&text[at..]);
    out
}

/// 最外层符合 `gone` 的元素。
fn select<'a, 'i>(
    node: roxmltree::Node<'a, 'i>,
    gone: &dyn Fn(roxmltree::Node<'a, 'i>) -> bool,
    out: &mut Vec<roxmltree::Node<'a, 'i>>,
) {
    for child in node.children().filter(|n| n.is_element()) {
        if gone(child) {
            out.push(child);
        } else {
            select(child, gone, out);
        }
    }
}

/// 去掉符合的元素；一个都没有（或读不出来）是 `None`。
fn strip(text: &str, gone: impl Fn(roxmltree::Node<'_, '_>) -> bool) -> Option<String> {
    let doc = roxmltree::Document::parse(text).ok()?;
    let mut found = Vec::new();
    select(doc.root_element(), &|n| gone(n), &mut found);
    let patches: Vec<Patch> = found.iter().map(|n| (n.range(), String::new())).collect();
    (!patches.is_empty()).then(|| patch(text, patches))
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
