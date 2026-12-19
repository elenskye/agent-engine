use super::{
    graph::{self, Rel, Rels, Types},
    *,
};
use roxmltree::Node;

const MC: &str = "http://schemas.openxmlformats.org/markup-compatibility/2006";
const P14: &str = "http://schemas.microsoft.com/office/powerpoint/2010/main";

pub(super) fn p(n: Node<'_, '_>, tag: &str) -> bool {
    n.tag_name().name() == tag && matches!(n.tag_name().namespace(), Some(P | STRICT_P))
}
pub(super) fn a(n: Node<'_, '_>, tag: &str) -> bool {
    n.tag_name().name() == tag && matches!(n.tag_name().namespace(), Some(A | STRICT_A))
}
fn rid<'a>(n: Node<'a, '_>) -> Option<&'a str> {
    n.attribute((R, "id"))
        .or_else(|| n.attribute((STRICT_R, "id")))
}

pub(super) fn active(n: Node<'_, '_>) -> bool {
    for branch in n
        .ancestors()
        .filter(|b| b.has_tag_name((MC, "Choice")) || b.has_tag_name((MC, "Fallback")))
    {
        let Some(parent) = branch.parent() else {
            return false;
        };
        let choice = parent.children().find(|c| {
            c.has_tag_name((MC, "Choice"))
                && c.attribute("Requires").is_some_and(|r| {
                    !r.is_empty()
                        && r.split_whitespace().all(|prefix| {
                            c.lookup_namespace_uri(Some(prefix))
                                .is_some_and(crate::mce::understood)
                        })
                })
        });
        if choice.map_or_else(|| !branch.has_tag_name((MC, "Fallback")), |c| c != branch) {
            return false;
        }
    }
    true
}

fn expected_ref(n: Node<'_, '_>, attr: &str) -> Option<&'static str> {
    match attr {
        "embed" | "link" if a(n, "blip") || n.tag_name().name() == "svgBlip" => Some("image"),
        "dm" => Some("diagramData"),
        "lo" => Some("diagramLayout"),
        "qs" => Some("diagramQuickStyle"),
        "cs" => Some("diagramColors"),
        "pict" | "blip" => Some("image"),
        "id" => match n.tag_name().name() {
            "sldId" | "sld" => Some("slide"),
            "sldLayoutId" => Some("slideLayout"),
            "sldMasterId" => Some("slideMaster"),
            "notesMasterId" => Some("notesMaster"),
            "handoutMasterId" => Some("handoutMaster"),
            "chart"
                if n.tag_name().namespace()
                    == Some("http://schemas.microsoft.com/office/drawing/2014/chartex") =>
            {
                Some("chartEx")
            }
            "chart" => Some("chart"),
            "commentRel" => Some("comments"),
            "hlinkClick" | "hlinkHover"
                if n.attribute("action") == Some("ppaction://hlinksldjump") =>
            {
                Some("slide")
            }
            "hlinkClick" | "hlinkHover" => Some("hyperlink"),
            _ => None,
        },
        _ => None,
    }
}

fn reference_check(part: &str, doc: &Document<'_>, rels: &Rels, problems: &mut Problems) {
    for n in doc.descendants().filter(|n| n.is_element()) {
        if [
            "notesMasterId",
            "sldMasterId",
            "sldLayoutId",
            "sldId",
            "handoutMasterId",
        ]
        .iter()
        .any(|name| p(n, name))
            && rid(n).is_none()
        {
            issue(
                problems,
                ProblemKind::RelationshipReference,
                part,
                "页、母版或版式缺少关系编号",
            );
        }
        for attr in n
            .attributes()
            .filter(|attr| matches!(attr.namespace(), Some(R | STRICT_R)))
        {
            // 空的点击关系是 PowerPoint 自带的动作，例如下一页。
            if attr.value().is_empty()
                && ((matches!(n.tag_name().name(), "hlinkClick" | "hlinkHover")
                    && n.attribute("action").is_some())
                    || (attr.name() == "blip"
                        && n.has_tag_name((
                            "http://schemas.openxmlformats.org/drawingml/2006/diagram",
                            "shape",
                        ))))
            {
                continue;
            }
            // 节、放映和图表工作簿另用专门的分类。
            if n.ancestors().any(|a| p(a, "custShow")) || n.tag_name().name() == "externalData" {
                continue;
            }
            match graph::get(rels, part, attr.value()) {
                None => issue(
                    problems,
                    ProblemKind::RelationshipReference,
                    part,
                    "引用的关系不存在",
                ),
                Some(r) if expected_ref(n, attr.name()).is_some_and(|k| k != r.kind) => issue(
                    problems,
                    ProblemKind::RelationshipType,
                    part,
                    "引用的关系种类不符",
                ),
                _ => {}
            }
        }
    }
}

fn unique_target<'a>(rels: &'a Rels, part: &str, kind: &'a str) -> Option<&'a Rel> {
    let mut links = graph::targets(rels, part, kind);
    let first = links.next()?;
    links.next().is_none().then_some(first)
}

fn inherited_geom(n: Node<'_, '_>, part: &str, docs: &Docs<'_>, rels: &Rels) -> bool {
    let geom = |shape: Node<'_, '_>| {
        shape
            .children()
            .find(|c| p(*c, "spPr"))
            .is_some_and(|pr| pr.children().any(|g| a(g, "prstGeom") || a(g, "custGeom")))
    };
    if geom(n) {
        return true;
    }
    let Some(ph) = n
        .children()
        .find(|c| p(*c, "nvPicPr") || p(*c, "nvSpPr"))
        .and_then(|c| c.descendants().find(|ph| p(*ph, "ph")))
    else {
        return false;
    };
    let idx = ph
        .attribute("idx")
        .and_then(|v| v.parse::<u32>().ok())
        .unwrap_or(0);
    let mut current = part;
    let mut ph = ph;
    if p(n.document().root_element(), "sld") {
        let Some(layout) = unique_target(rels, part, "slideLayout") else {
            return false;
        };
        current = &layout.target;
        let Some(found) = docs.get(current).and_then(|doc| {
            doc.descendants().find(|c| {
                p(*c, "ph")
                    && active(*c)
                    && c.attribute("idx")
                        .and_then(|v| v.parse::<u32>().ok())
                        .unwrap_or(0)
                        == idx
            })
        }) else {
            return false;
        };
        if found
            .ancestors()
            .find(|s| p(*s, "sp") || p(*s, "pic"))
            .is_some_and(geom)
        {
            return true;
        }
        ph = found;
    }
    let ty = match ph.attribute("type").unwrap_or("obj") {
        "title" | "ctrTitle" => "title",
        ty @ ("dt" | "ftr" | "sldNum") => ty,
        _ => "body",
    };
    unique_target(rels, current, "slideMaster")
        .and_then(|r| docs.get(&r.target))
        .and_then(|doc| {
            doc.descendants()
                .find(|c| p(*c, "ph") && active(*c) && c.attribute("type").unwrap_or("obj") == ty)
        })
        .and_then(|ph| ph.ancestors().find(|s| p(*s, "sp") || p(*s, "pic")))
        .is_some_and(geom)
}

fn check_shapes(
    part: &str,
    doc: &Document<'_>,
    docs: &Docs<'_>,
    rels: &Rels,
    problems: &mut Problems,
) {
    let mut seen = BTreeSet::new();
    for n in doc.descendants().filter(|n| active(*n)) {
        let non_visual = match n.tag_name().name() {
            "spTree" | "grpSp" => Some("nvGrpSpPr"),
            "sp" => Some("nvSpPr"),
            "pic" => Some("nvPicPr"),
            "cxnSp" => Some("nvCxnSpPr"),
            "graphicFrame" => Some("nvGraphicFramePr"),
            _ => None,
        };
        if matches!(n.tag_name().namespace(), Some(P | STRICT_P))
            && non_visual.is_some_and(|tag| {
                !n.children()
                    .find(|c| p(*c, tag))
                    .is_some_and(|nv| nv.children().any(|c| p(c, "cNvPr")))
            })
        {
            issue(
                problems,
                ProblemKind::ShapeId,
                part,
                "元素缺少编号属性所在的非视觉属性",
            );
        }
        if p(n, "cNvPr") {
            if !n
                .attribute("id")
                .and_then(|v| v.parse::<u32>().ok())
                .is_some_and(|id| seen.insert(id))
            {
                issue(
                    problems,
                    ProblemKind::ShapeId,
                    part,
                    "元素编号缺失、无效或重复",
                );
            }
        } else if (p(n, "pic")
            || (p(n, "sp")
                && n.children()
                    .any(|pr| p(pr, "spPr") && pr.children().any(|f| a(f, "blipFill")))))
            && !inherited_geom(n, part, docs, rels)
        {
            issue(
                problems,
                ProblemKind::PictureGeometry,
                part,
                "图片无法解析到几何形状",
            );
        }
    }
    for timing in doc.descendants().filter(|n| p(*n, "timing") && active(*n)) {
        let ids: BTreeSet<_> = timing
            .descendants()
            .filter(|n| p(*n, "cTn") && active(*n))
            .filter_map(|n| n.attribute("id")?.trim().parse::<u32>().ok())
            .collect();
        for n in timing.descendants().filter(|n| p(*n, "tn") && active(*n)) {
            if !n
                .attribute("val")
                .and_then(|v| v.trim().parse::<u32>().ok())
                .is_some_and(|id| ids.contains(&id))
            {
                issue(
                    problems,
                    ProblemKind::TimingReference,
                    part,
                    "动画时间条件指向不存在的时间节点",
                );
            }
        }
    }
    for n in doc.descendants().filter(|n| active(*n)) {
        if (p(n, "childTnLst") || p(n, "bldLst"))
            && n.ancestors().any(|a| p(a, "timing"))
            && !n.children().any(|c| c.is_element() && active(c))
        {
            issue(
                problems,
                ProblemKind::TimingList,
                part,
                &format!("动画里的 {} 不能为空", n.tag_name().name()),
            );
        }
        let key = if a(n, "stCxn") || a(n, "endCxn") {
            "id"
        } else if p(n, "spTgt") {
            "spid"
        } else {
            continue;
        };
        if !n
            .attribute(key)
            .and_then(|v| v.trim().parse::<u32>().ok())
            .is_some_and(|id| seen.contains(&id))
        {
            issue(
                problems,
                ProblemKind::ShapeReference,
                part,
                "连接线或动画指向不存在的元素",
            );
        }
    }
}

fn check_tables(part: &str, doc: &Document<'_>, problems: &mut Problems) {
    for tbl in doc.descendants().filter(|n| a(*n, "tbl") && active(*n)) {
        let cols = tbl.children().find(|n| a(*n, "tblGrid")).map_or(0, |grid| {
            grid.children().filter(|n| a(*n, "gridCol")).count()
        });
        let rows: Vec<Vec<Node<'_, '_>>> = tbl
            .children()
            .filter(|n| a(*n, "tr"))
            .map(|r| r.children().filter(|n| a(*n, "tc")).collect())
            .collect();
        if cols == 0 || rows.is_empty() || rows.iter().any(|r| r.len() != cols) {
            issue(problems, ProblemKind::TableGrid, part, "表格行列数不一致");
            continue;
        }
        // 每个合并矩形只从左上角登记一次，其余格子必须被覆盖并带对应方向标志。
        let mut covered = vec![vec![(false, false, 1, 1); cols]; rows.len()];
        let mut invalid = false;
        'cells: for (r, row) in rows.iter().enumerate() {
            for (c, cell) in row.iter().enumerate() {
                let parse_flag = |key| match cell.attribute(key) {
                    None | Some("0" | "false") => Some(false),
                    Some("1" | "true") => Some(true),
                    _ => None,
                };
                let (Some(h), Some(v)) = (parse_flag("hMerge"), parse_flag("vMerge")) else {
                    invalid = true;
                    break 'cells;
                };
                let (expected_h, expected_v, expected_w, expected_height) = covered[r][c];
                if (expected_h, expected_v) != (h, v) {
                    invalid = true;
                    break 'cells;
                }
                let span = |key| {
                    cell.attribute(key)
                        .unwrap_or("1")
                        .parse::<usize>()
                        .ok()
                        .filter(|&v| v > 0)
                };
                let (Some(w), Some(height)) = (span("gridSpan"), span("rowSpan")) else {
                    invalid = true;
                    break 'cells;
                };
                if w > cols - c || height > rows.len() - r {
                    invalid = true;
                    break 'cells;
                }
                if h || v {
                    // PowerPoint 在合并块首行的 hMerge 格子写 rowSpan，首列的 vMerge 格子写 gridSpan。
                    if (w > 1 && w != expected_w) || (height > 1 && height != expected_height) {
                        invalid = true;
                        break 'cells;
                    }
                    continue;
                }
                for (dy, line) in covered[r..r + height].iter_mut().enumerate() {
                    for (dx, slot) in line[c..c + w].iter_mut().enumerate() {
                        if slot.0 || slot.1 {
                            invalid = true;
                            break 'cells;
                        }
                        *slot = (
                            dx > 0,
                            dy > 0,
                            if dx == 0 { w } else { 1 },
                            if dy == 0 { height } else { 1 },
                        );
                    }
                }
            }
        }
        if invalid {
            issue(
                problems,
                ProblemKind::TableMerge,
                part,
                "表格合并跨度或方向标志不一致",
            );
        }
    }
}

fn check_master_layout(part: &str, doc: &Document<'_>, rels: &Rels, problems: &mut Problems) {
    let list: BTreeSet<&str> = doc
        .descendants()
        .filter(|n| p(*n, "sldLayoutId"))
        .filter_map(rid)
        .collect();
    let actual: BTreeSet<&str> = rels
        .get(part)
        .into_iter()
        .flat_map(|rs| rs.iter())
        .filter(|(_, r)| r.kind == "slideLayout" && !r.external)
        .map(|(id, _)| id.as_str())
        .collect();
    if list != actual
        || list.is_empty()
        || doc.descendants().filter(|n| p(*n, "sldLayoutId")).count() != list.len()
    {
        issue(
            problems,
            ProblemKind::LayoutIds,
            part,
            "母版版式表与关系不一致",
        );
    }
}

/// 每套母版（幻灯片、备注、讲义）都要有自己的主题。
fn shared_themes(docs: &Docs<'_>, rels: &Rels, problems: &mut Problems) {
    let mut used = BTreeSet::new();
    for (part, doc) in docs {
        let root = doc.root_element();
        if !["sldMaster", "notesMaster", "handoutMaster"]
            .iter()
            .any(|tag| p(root, tag))
        {
            continue;
        }
        for theme in graph::targets(rels, part, "theme") {
            if !used.insert(&theme.target) {
                issue(
                    problems,
                    ProblemKind::SharedTheme,
                    part,
                    "和别的母版共用一份主题",
                );
            }
        }
    }
}

// 已知部件的类型决定根节点；自定义 XML 和未知扩展没有固定根节点。
fn root_matches(root: Node<'_, '_>, ty: &str) -> bool {
    let suffix = ty.rsplit('.').next().unwrap_or(ty);
    let p_tag = match suffix {
        "slide+xml" => "sld",
        "slideLayout+xml" => "sldLayout",
        "slideMaster+xml" => "sldMaster",
        "notesSlide+xml" => "notes",
        "notesMaster+xml" => "notesMaster",
        "handoutMaster+xml" => "handoutMaster",
        "presProps+xml" => "presentationPr",
        "viewProps+xml" => "viewPr",
        "commentAuthors+xml" => "cmAuthorLst",
        "comments+xml" if ty.contains("presentationml") => "cmLst",
        "main+xml" if ty.contains("presentation") || ty.contains("powerpoint") => "presentation",
        _ => "",
    };
    if !p_tag.is_empty() {
        return p(root, p_tag);
    }
    match suffix {
        "theme+xml" => a(root, "theme"),
        "themeOverride+xml" => a(root, "themeOverride"),
        "tableStyles+xml" => a(root, "tblStyleLst"),
        "chart+xml" => {
            root.tag_name().name() == "chartSpace"
                && matches!(
                    root.tag_name().namespace(),
                    Some(
                        "http://schemas.openxmlformats.org/drawingml/2006/chart"
                            | "http://purl.oclc.org/ooxml/drawingml/chart"
                    )
                )
        }
        "chartex+xml" => root.has_tag_name((
            "http://schemas.microsoft.com/office/drawing/2014/chartex",
            "chartSpace",
        )),
        "chartstyle+xml" => root.has_tag_name((
            "http://schemas.microsoft.com/office/drawing/2012/chartStyle",
            "chartStyle",
        )),
        "chartcolorstyle+xml" => root.has_tag_name((
            "http://schemas.microsoft.com/office/drawing/2012/chartStyle",
            "colorStyle",
        )),
        "comments+xml" if ty == "application/vnd.ms-powerpoint.comments+xml" => {
            root.has_tag_name((
                "http://schemas.microsoft.com/office/powerpoint/2018/8/main",
                "cmLst",
            ))
        }
        "authors+xml" if ty == "application/vnd.ms-powerpoint.authors+xml" => root.has_tag_name((
            "http://schemas.microsoft.com/office/powerpoint/2018/8/main",
            "authorLst",
        )),
        "diagramData+xml" | "diagramLayout+xml" | "diagramColors+xml" | "diagramStyle+xml" => {
            let tag = match suffix {
                "diagramData+xml" => "dataModel",
                "diagramLayout+xml" => "layoutDef",
                "diagramColors+xml" => "colorsDef",
                _ => "styleDef",
            };
            root.tag_name().name() == tag
                && matches!(
                    root.tag_name().namespace(),
                    Some(
                        "http://schemas.openxmlformats.org/drawingml/2006/diagram"
                            | "http://purl.oclc.org/ooxml/drawingml/diagram"
                    )
                )
        }
        "diagramDrawing+xml" => root.has_tag_name((
            "http://schemas.microsoft.com/office/drawing/2008/diagram",
            "drawing",
        )),
        "core-properties+xml" => root.has_tag_name((
            "http://schemas.openxmlformats.org/package/2006/metadata/core-properties",
            "coreProperties",
        )),
        "extended-properties+xml" => {
            root.tag_name().name() == "Properties"
                && matches!(
                    root.tag_name().namespace(),
                    Some(
                        "http://schemas.openxmlformats.org/officeDocument/2006/extended-properties"
                            | "http://purl.oclc.org/ooxml/officeDocument/extendedProperties"
                    )
                )
        }
        _ => true,
    }
}

/// 指着页和自定义放映的：链接、放映设置。
fn links(
    docs: &Docs<'_>,
    rels: &Rels,
    slides: &BTreeMap<u32, String>,
    shows: &BTreeSet<&str>,
    problems: &mut Problems,
) {
    let pages: BTreeSet<&String> = slides.values().collect();
    for (part, doc) in docs {
        let root = doc.root_element();
        let from_notes = p(root, "notes");
        if !p(root, "presentation")
            && graph::targets(rels, part, "slide").any(|r| !pages.contains(&r.target))
        {
            let detail = if from_notes {
                "备注页所属的页不在页清单里"
            } else {
                "有跳到页清单里没有的页的链接"
            };
            issue(problems, ProblemKind::SlideLink, part, detail);
        }
        if p(root, "sld") {
            for attr in doc
                .descendants()
                .flat_map(|n| n.attributes())
                .filter(|a| a.name() == "sldId")
            {
                if !attr
                    .value()
                    .trim()
                    .parse::<u32>()
                    .ok()
                    .is_some_and(|id| slides.contains_key(&id))
                {
                    issue(
                        problems,
                        ProblemKind::SlideLink,
                        part,
                        "页内扩展指向不存在的页",
                    );
                }
            }
        }
        let plays = |n: Node<'_, '_>| {
            let action = n.attribute("action")?;
            let query = action.strip_prefix("ppaction://customshow?")?;
            let id = query.split('&').find_map(|q| q.strip_prefix("id="))?;
            Some(!shows.contains(id))
        };
        if doc.descendants().filter_map(plays).any(|missing| missing) {
            issue(
                problems,
                ProblemKind::CustomShow,
                part,
                "链接要播放的自定义放映不存在",
            );
        }
        if !p(root, "presentationPr") {
            continue;
        }
        for n in doc.descendants() {
            let number = |key| n.attribute(key).and_then(|v| v.parse::<usize>().ok());
            let wrong = if p(n, "sldRg") {
                !number("st")
                    .zip(number("end"))
                    .is_some_and(|(from, to)| 1 <= from && from <= to && to <= slides.len())
            } else {
                p(n, "custShow") && !n.attribute("id").is_some_and(|id| shows.contains(id))
            };
            if wrong {
                issue(
                    problems,
                    ProblemKind::ShowSettings,
                    part,
                    "放映设置选的页或自定义放映不存在",
                );
            }
        }
    }
}

pub(super) fn check(docs: &Docs<'_>, rels: &Rels, types: &Types, problems: &mut Problems) {
    shared_themes(docs, rels, problems);
    let mut master_ids = BTreeSet::new();
    let mut slide_ids = BTreeMap::new();
    let mut notes_owners = BTreeSet::new();
    let mut show_ids = BTreeSet::new();
    for (part, doc) in docs {
        let root = doc.root_element();
        if types.get(part).is_some_and(|ty| !root_matches(root, ty)) {
            issue(
                problems,
                ProblemKind::PartRoot,
                part,
                "根元素与部件类型不一致",
            );
            continue;
        }
        reference_check(part, doc, rels, problems);
        if [
            "sld",
            "sldLayout",
            "sldMaster",
            "notes",
            "notesMaster",
            "handoutMaster",
        ]
        .iter()
        .any(|tag| p(root, tag))
            && !root
                .children()
                .find(|c| p(*c, "cSld"))
                .is_some_and(|c| c.children().any(|t| p(t, "spTree")))
        {
            issue(problems, ProblemKind::ShapeTree, part, "缺少 cSld/spTree");
        }
        if p(root, "sld") {
            let mut notes = graph::targets(rels, part, "notesSlide");
            if let Some(note) = notes.next()
                && (notes.next().is_some()
                    || !notes_owners.insert(&note.target)
                    || !unique_target(rels, &note.target, "slide")
                        .is_some_and(|r| r.target == *part))
            {
                issue(
                    problems,
                    ProblemKind::NotesOwnership,
                    part,
                    "备注页与所属页的双向关系不一致或被共用",
                );
            }
        }
        if p(root, "sld") || p(root, "sldLayout") || p(root, "sldMaster") {
            check_shapes(part, doc, docs, rels, problems);
            let kind = if p(root, "sld") {
                "slideLayout"
            } else if p(root, "sldLayout") {
                "slideMaster"
            } else {
                "theme"
            };
            if unique_target(rels, part, kind).is_none() {
                issue(
                    problems,
                    ProblemKind::LayoutChain,
                    part,
                    "页、版式、母版或主题的关系链不完整",
                );
            }
            if p(root, "sldMaster") {
                check_master_layout(part, doc, rels, problems);
                for layout in graph::targets(rels, part, "slideLayout") {
                    if !unique_target(rels, &layout.target, "slideMaster")
                        .is_some_and(|r| r.target == *part)
                    {
                        issue(
                            problems,
                            ProblemKind::LayoutOwnership,
                            part,
                            "版式未反指列出它的母版",
                        );
                    }
                }
            }
            if p(root, "sldLayout")
                && let Some(master) = unique_target(rels, part, "slideMaster")
                && !graph::targets(rels, &master.target, "slideLayout").any(|r| r.target == *part)
            {
                issue(
                    problems,
                    ProblemKind::LayoutIds,
                    part,
                    "版式不在所属母版的关系表内",
                );
            }
            check_tables(part, doc, problems);
        }
        for n in doc
            .descendants()
            .filter(|n| p(*n, "sldMasterId") || p(*n, "sldLayoutId"))
        {
            if !n
                .attribute("id")
                .and_then(|v| v.parse::<u32>().ok())
                .is_some_and(|id| id >= 2147483648 && master_ids.insert(id))
            {
                issue(
                    problems,
                    ProblemKind::MasterLayoutId,
                    part,
                    "母版或版式编号无效或重复",
                );
            }
        }
        if p(root, "presentation") {
            let mut seen = BTreeSet::new();
            let mut slide_rids = BTreeSet::new();
            let mut slide_targets = BTreeSet::new();
            for n in doc.descendants().filter(|n| p(*n, "sldId")) {
                let Some(id) = n
                    .attribute("id")
                    .and_then(|v| v.parse::<u32>().ok())
                    .filter(|id| *id >= 256 && *id < 2147483648 && seen.insert(*id))
                else {
                    issue(problems, ProblemKind::SlideId, part, "页编号无效或重复");
                    continue;
                };
                if let Some(r) = rid(n) {
                    slide_rids.insert(r);
                    if let Some(link) = graph::get(rels, part, r) {
                        if link.kind == "slide" && !link.external {
                            if !slide_targets.insert(&link.target) {
                                issue(
                                    problems,
                                    ProblemKind::DuplicateSlide,
                                    part,
                                    "页清单重复引用同一页部件",
                                );
                            }
                            slide_ids.insert(id, link.target.clone());
                        } else if link.external {
                            issue(
                                problems,
                                ProblemKind::RelationshipType,
                                part,
                                "页关系必须指向包内部件",
                            );
                        }
                    }
                }
            }
            // 节要照页清单的先后把每一页列一次。
            let listed = doc.descendants().filter(|n| n.has_tag_name((P14, "sldId")));
            let order = doc.descendants().filter(|n| p(*n, "sldId"));
            if doc
                .descendants()
                .any(|n| n.has_tag_name((P14, "sectionLst")))
                && !listed
                    .map(|n| n.attribute("id"))
                    .eq(order.map(|n| n.attribute("id")))
            {
                issue(
                    problems,
                    ProblemKind::Section,
                    part,
                    "节里的页和页清单对不上",
                );
            }
            for n in doc.descendants().filter(|n| n.has_tag_name((P14, "sldId"))) {
                if !n
                    .attribute("id")
                    .and_then(|id| id.parse::<u32>().ok())
                    .is_some_and(|id| seen.contains(&id))
                {
                    issue(problems, ProblemKind::Section, part, "节引用的页不存在");
                }
            }
            for show in doc.descendants().filter(|n| p(*n, "custShow")) {
                show_ids.extend(show.attribute("id"));
                if !show.descendants().any(|n| p(n, "sld")) {
                    issue(
                        problems,
                        ProblemKind::CustomShow,
                        part,
                        "自定义放映里一页都没有",
                    );
                }
            }
            for n in doc
                .descendants()
                .filter(|n| p(*n, "sld") && n.ancestors().any(|a| p(a, "custShow")))
            {
                if !rid(n).is_some_and(|r| slide_rids.contains(r)) {
                    issue(
                        problems,
                        ProblemKind::CustomShow,
                        part,
                        "自定义放映引用的页不存在",
                    );
                }
            }
        }
        if types.get(part).is_some_and(|t| t.ends_with(".chartex+xml"))
            && ["chartStyle", "chartColorStyle"]
                .iter()
                .any(|kind| graph::targets(rels, part, kind).next().is_none())
        {
            issue(
                problems,
                ProblemKind::ChartStyle,
                part,
                "新式图表缺样式或配色部件",
            );
        }
        if types
            .get(part)
            .is_some_and(|t| t.ends_with(".chart+xml") || t.ends_with(".chartex+xml"))
        {
            for n in doc
                .descendants()
                .filter(|n| n.tag_name().name() == "externalData")
            {
                let valid = rid(n)
                    .and_then(|id| graph::get(rels, part, id))
                    .is_some_and(|r| {
                        (r.external
                            && matches!(r.kind.as_str(), "package" | "oleObject" | "externalLink"))
                            || (r.kind == "package"
                                && types.get(&r.target).is_some_and(|t| {
                                    t.contains("spreadsheetml") || t.contains("ms-excel")
                                }))
                    });
                if !valid {
                    issue(
                        problems,
                        ProblemKind::ChartWorkbook,
                        part,
                        "图表引用的内嵌工作簿不存在或类型不符",
                    );
                }
            }
        }
    }
    links(docs, rels, &slide_ids, &show_ids, problems);
    for (part, doc) in docs {
        if types
            .get(part)
            .is_some_and(|t| t == "application/vnd.ms-powerpoint.comments+xml")
        {
            super::comments::check(part, doc, docs, &slide_ids, rels, problems);
        }
    }
}
