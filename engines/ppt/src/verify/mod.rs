//! 独立核对演示文稿包。只用 ZIP 和 roxmltree，不调用样本写入器或引擎读入器。
mod comments;
mod graph;
mod slides;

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
    LayoutChain,
    LayoutIds,
    /// 两套母版（幻灯片、备注、讲义）共用一份主题：PowerPoint 要修复才打得开。
    SharedTheme,
    SlideId,
    MasterLayoutId,
    PictureGeometry,
    Section,
    CustomShow,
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
