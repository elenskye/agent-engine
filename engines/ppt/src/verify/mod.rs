//! 独立核对演示文稿包。只用 ZIP 和 roxmltree，不调用样本写入器或引擎读入器。
mod comments;
mod graph;
mod pictures;
mod slides;

pub(crate) use pictures::{Placed, check as pictures};
use roxmltree::{Document, ParsingOptions};
use std::collections::{BTreeMap, BTreeSet};
use std::io::{Cursor, Read};

const MAX_DEPTH: usize = 128;
const MAX_NODES: u32 = 200_000;
const MAX_PROBLEMS: usize = 10_000;

const TYPES_NS: &str = "http://schemas.openxmlformats.org/package/2006/content-types";
const REL_NS: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const STRICT_R: &str = "http://purl.oclc.org/ooxml/officeDocument/relationships";
const P: &str = "http://schemas.openxmlformats.org/presentationml/2006/main";
const STRICT_P: &str = "http://purl.oclc.org/ooxml/presentationml/main";
const A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const STRICT_A: &str = "http://purl.oclc.org/ooxml/drawingml/main";

/// 核对发现的毛病种类。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum ProblemKind {
    PartName,
    SharedWorkbook,
    DuplicateEntry,
    ContentType,
    Xml,
    PartRoot,
    ShapeTree,
    TooLarge,
    DuplicateSlide,
    NotesOwnership,
    LayoutOwnership,
    Relationship,
    DuplicateRelationship,
    MissingTarget,
    RelationshipType,
    Orphan,
    ShapeId,
    RelationshipReference,
    ShapeReference,
    TimingList,
    TimingReference,
    LayoutChain,
    LayoutIds,
    /// 两套母版（幻灯片、备注、讲义）共用一份主题：PowerPoint 要修复才打得开。
    SharedTheme,
    SlideId,
    MasterLayoutId,
    PictureGeometry,
    Section,
    CustomShow,
    /// 链接跳到页清单里没有的页。
    SlideLink,
    /// 放映设置选的页或自定义放映不存在。
    ShowSettings,
    CommentAnchor,
    TableGrid,
    TableMerge,
    ChartWorkbook,
    /// 新式图表（`cx:`）缺样式或配色部件：PowerPoint 打不开整份。
    ChartStyle,
}

/// 一处毛病，位置为包内的部件名。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Problem {
    pub kind: ProblemKind,
    pub part: String,
    pub detail: String,
}

type Docs<'a> = BTreeMap<String, Document<'a>>;
type Problems = Vec<Problem>;

fn issue(problems: &mut Problems, kind: ProblemKind, part: &str, detail: &str) {
    if problems.len() < MAX_PROBLEMS {
        problems.push(Problem {
            kind,
            part: part.into(),
            detail: detail.into(),
        });
    }
}

fn decode(data: &[u8]) -> Result<std::borrow::Cow<'_, str>, ()> {
    if data.starts_with(&[0xff, 0xfe]) || data.starts_with(&[0xfe, 0xff]) {
        let (units, rest) = data[2..].as_chunks::<2>();
        if !rest.is_empty() {
            return Err(());
        }
        let little = data[0] == 0xff;
        let units: Vec<_> = units
            .iter()
            .map(|&b| {
                if little {
                    u16::from_le_bytes(b)
                } else {
                    u16::from_be_bytes(b)
                }
            })
            .collect();
        return String::from_utf16(&units).map(Into::into).map_err(|_| ());
    }
    std::str::from_utf8(data)
        .map(|s| s.trim_start_matches('\u{feff}').into())
        .map_err(|_| ())
}

fn parse(text: &str) -> Result<Document<'_>, ()> {
    let doc = Document::parse_with_options(
        text,
        ParsingOptions {
            allow_dtd: false,
            nodes_limit: MAX_NODES,
            ..ParsingOptions::default()
        },
    )
    .map_err(|_| ())?;
    if doc
        .descendants()
        .any(|n| n.ancestors().take(MAX_DEPTH + 1).count() > MAX_DEPTH)
    {
        return Err(());
    }
    Ok(doc)
}

/// 另读写过的 XML，拒绝 Strict 中混入常规命名空间，以及残留的文档签名入口。
pub(crate) fn dialect(
    bytes: &[u8],
    changed: &BTreeSet<String>,
    strict: bool,
) -> Result<(), String> {
    let bad = |_| "无法核对改写后的命名空间".to_owned();
    let mut archive = zip::ZipArchive::new(Cursor::new(bytes)).map_err(bad)?;
    for i in 0..archive.len() {
        let mut entry = archive.by_index(i).map_err(|_| "无法读取部件")?;
        let part = entry.name().map_err(|_| "无法读取部件名")?.into_owned();
        if part != "_rels/.rels"
            && !(strict
                && changed.contains(&part)
                && (part.ends_with(".xml") || part.ends_with(".rels")))
        {
            continue;
        }
        let mut data = vec![];
        entry.read_to_end(&mut data).map_err(|_| "无法读取部件")?;
        let text = decode(&data).map_err(|_| "无法解码 XML")?;
        let xml = parse(&text).map_err(|_| "无法核对 XML")?;
        for n in xml.descendants().filter(|n| n.is_element()) {
            let ty = n.attribute("Type").unwrap_or_default();
            if part == "_rels/.rels" && ty.ends_with("/digital-signature/origin") {
                return Err("文档签名入口仍存在".into());
            }
            if strict
                && (matches!(
                    n.tag_name().namespace(),
                    Some(P | A | "http://schemas.openxmlformats.org/drawingml/2006/chart")
                ) || n.attributes().any(|a| a.namespace() == Some(R))
                    || n.has_tag_name((REL_NS, "Relationship")) && ty.starts_with(R))
            {
                return Err(format!("{part} 混入常规 Open XML 命名空间"));
            }
        }
    }
    Ok(())
}
/// 除了 `changed` 里的，两个包的条目一样多、压缩着的字节也一样。
pub(crate) fn same_parts(
    before: &[u8],
    after: &[u8],
    changed: &BTreeSet<String>,
) -> Result<(), String> {
    let entries = |bytes| -> Result<BTreeMap<String, Vec<u8>>, String> {
        let unreadable = |_| "压缩包读不出来".to_owned();
        let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(unreadable)?;
        let mut out = BTreeMap::new();
        for i in 0..zip.len() {
            let mut entry = zip.by_index_raw(i).map_err(unreadable)?;
            let name = entry.name().map_err(unreadable)?.into_owned();
            if !changed.contains(&name) {
                let mut data = entry.crc32().to_le_bytes().to_vec();
                entry
                    .read_to_end(&mut data)
                    .map_err(|_| "压缩包读不出来".to_owned())?;
                out.insert(name, data);
            }
        }
        Ok(out)
    };
    let (a, b) = (entries(before)?, entries(after)?);
    let moved = a
        .iter()
        .find(|(name, data)| b.get(*name) != Some(data))
        .map(|(name, _)| name)
        .or_else(|| b.keys().find(|name| !a.contains_key(*name)));
    match moved {
        Some(name) => Err(format!("没点到的部件 {name} 变了")),
        None => Ok(()),
    }
}

/// 去掉的部件真的不在包里了；连不连得上由 [`package`] 查。
pub(crate) fn gone(bytes: &[u8], parts: &[&str]) -> Result<(), String> {
    let zip = zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| "压缩包读不出来".to_owned())?;
    let mut names = zip.file_names().flatten();
    match names.find(|name| parts.iter().any(|part| part.eq_ignore_ascii_case(name))) {
        Some(name) => Err(format!("去掉的部件 {name} 还在")),
        None => Ok(()),
    }
}

/// 核对结构。无法打开 ZIP 或超过展开大小限制时返回简短中文错误。
/// 不访问外部关系，不执行嵌入的任何内容。
pub fn package(bytes: &[u8]) -> Result<Vec<Problem>, String> {
    let limits = crate::Limits::default();
    let mut problems = Vec::new();
    if bytes.len() as u64 > limits.file {
        issue(
            &mut problems,
            ProblemKind::TooLarge,
            "",
            "压缩包超过大小上限",
        );
        return Ok(problems);
    }
    let mut zip =
        zip::ZipArchive::new(Cursor::new(bytes)).map_err(|_| "无法打开压缩包".to_owned())?;
    if zip.len() > limits.entries {
        issue(&mut problems, ProblemKind::TooLarge, "", "部件数超过上限");
        return Ok(problems);
    }
    if zip.has_duplicate_names() {
        issue(
            &mut problems,
            ProblemKind::DuplicateEntry,
            "",
            "压缩条目重名",
        );
        // ZIP 读取器只保留一个同名条目，无法继续可靠核对。
        return Ok(problems);
    }
    let mut parts = BTreeMap::new();
    let mut seen = BTreeSet::new();
    let mut total = 0u64;
    for i in 0..zip.len() {
        let mut file = zip.by_index(i).map_err(|_| "无法读取压缩条目".to_owned())?;
        let name = file
            .name()
            .map_err(|_| "压缩条目名字无效".to_owned())?
            .into_owned();
        if !seen.insert(name.to_ascii_lowercase()) {
            issue(
                &mut problems,
                ProblemKind::DuplicateEntry,
                &name,
                "压缩条目重名",
            );
            continue;
        }
        if file.is_dir() {
            continue;
        }
        let limit = if name.ends_with(".xml") || name.ends_with(".rels") || name.ends_with(".vml") {
            limits.part
        } else {
            limits.media
        };
        if name.len() > 1024 || file.size() > limit {
            issue(
                &mut problems,
                ProblemKind::TooLarge,
                &name,
                "部件超过大小上限",
            );
            return Ok(problems);
        }
        let mut data = Vec::new();
        (&mut file)
            .take(limit + 1)
            .read_to_end(&mut data)
            .map_err(|_| "无法解压部件".to_owned())?;
        total += data.len() as u64;
        if data.len() as u64 > limit || total > limits.total {
            issue(
                &mut problems,
                ProblemKind::TooLarge,
                &name,
                "解压大小超过上限",
            );
            return Ok(problems);
        }
        parts.insert(name, data);
    }
    // 包里的名字要照 URI 写：工作簿叫「Sheet 1.xlsx」，PowerPoint 打开就要求修复。
    for part in parts.keys() {
        if !part
            .bytes()
            .all(|c| c.is_ascii_graphic() && !br#""<>\^`{|}"#.contains(&c))
        {
            issue(
                &mut problems,
                ProblemKind::PartName,
                part,
                "部件名里有空格或非 ASCII 字符",
            );
        }
    }
    let mut decoded = BTreeMap::new();
    for (part, data) in &parts {
        if part.ends_with(".xml") || part.ends_with(".rels") || part.ends_with(".vml") {
            decoded.insert(part.clone(), decode(data));
        }
    }
    let content_types = {
        let mut docs = Docs::new();
        if let Some(Ok(text)) = decoded.get("[Content_Types].xml")
            && let Ok(doc) = parse(text)
        {
            docs.insert("[Content_Types].xml".into(), doc);
        }
        graph::content_types(&parts, &docs, &mut problems)
    };
    for (part, ty) in &content_types {
        if ty.ends_with("+xml") || ty == "application/xml" || ty == "text/xml" {
            if parts[part].len() as u64 > limits.part {
                issue(
                    &mut problems,
                    ProblemKind::TooLarge,
                    part,
                    "XML 部件超过大小上限",
                );
                return Ok(problems);
            }
            decoded
                .entry(part.clone())
                .or_insert_with(|| decode(&parts[part]));
        }
    }
    let mut docs = Docs::new();
    let mut total_nodes = 0usize;
    for (part, text) in &decoded {
        match text.as_ref().map_err(|_| ()).and_then(|s| parse(s)) {
            Ok(doc) => {
                total_nodes += doc.descendants().count();
                if total_nodes > 1_000_000 {
                    issue(
                        &mut problems,
                        ProblemKind::TooLarge,
                        part,
                        "XML 节点数超过上限",
                    );
                    return Ok(problems);
                }
                docs.insert(part.clone(), doc);
            }
            Err(()) => issue(
                &mut problems,
                ProblemKind::Xml,
                part,
                "XML 不合格或超过解析上限",
            ),
        }
    }
    let rels = graph::relationships(&parts, &docs, &content_types, &mut problems);
    slides::check(&docs, &rels, &content_types, &mut problems);
    if problems.len() == MAX_PROBLEMS {
        return Err("问题数量超过上限".into());
    }
    Ok(problems)
}
