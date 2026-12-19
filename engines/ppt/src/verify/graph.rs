use super::*;

#[derive(Debug)]
pub(super) struct Rel {
    pub kind: String,
    pub target: String,
    pub external: bool,
}

pub(super) type Types = BTreeMap<String, String>;
pub(super) type Rels = BTreeMap<String, BTreeMap<String, Rel>>;

pub(super) fn content_types(
    parts: &BTreeMap<String, Vec<u8>>,
    docs: &Docs<'_>,
    problems: &mut Problems,
) -> Types {
    let file = "[Content_Types].xml";
    let mut defaults = BTreeMap::new();
    let mut overrides = BTreeMap::new();
    let Some(doc) = docs.get(file) else {
        if !parts.contains_key(file) {
            issue(problems, ProblemKind::ContentType, file, "缺少内容类型部件");
        }
        return Types::new();
    };
    let root = doc.root_element();
    if !root.has_tag_name((TYPES_NS, "Types")) {
        issue(
            problems,
            ProblemKind::ContentType,
            file,
            "内容类型根元素无效",
        );
        return Types::new();
    }
    for n in root.children().filter(|n| n.is_element()) {
        let ty = n.attribute("ContentType").unwrap_or("");
        let entry = if n.has_tag_name((TYPES_NS, "Default")) {
            n.attribute("Extension")
                .filter(|s| !s.is_empty())
                .map(|s| (&mut defaults, s.to_ascii_lowercase()))
        } else if n.has_tag_name((TYPES_NS, "Override")) {
            n.attribute("PartName")
                .and_then(|s| s.strip_prefix('/'))
                .filter(|s| !s.is_empty())
                .map(|s| {
                    let name = if parts.contains_key(s) {
                        s.to_owned()
                    } else {
                        resolve("", s).unwrap_or_else(|| s.to_owned())
                    };
                    (&mut overrides, name)
                })
        } else {
            None
        };
        if let Some((map, key)) = entry.filter(|_| !ty.is_empty() && ty.contains('/')) {
            if map.insert(key, ty.to_owned()).is_some() {
                issue(problems, ProblemKind::ContentType, file, "内容类型声明重复");
            }
        } else {
            issue(problems, ProblemKind::ContentType, file, "内容类型声明无效");
        }
    }
    let mut out = Types::new();
    for part in parts.keys().filter(|p| p.as_str() != file) {
        let ty = overrides.get(part).or_else(|| {
            part.rsplit_once('.')
                .and_then(|(_, ext)| defaults.get(&ext.to_ascii_lowercase()))
        });
        if let Some(ty) = ty {
            if part.ends_with(".rels")
                && ty != "application/vnd.openxmlformats-package.relationships+xml"
            {
                issue(
                    problems,
                    ProblemKind::ContentType,
                    part,
                    "关系部件内容类型不符",
                );
            }
            out.insert(part.clone(), ty.clone());
        } else {
            issue(problems, ProblemKind::ContentType, part, "部件缺少内容类型");
        }
    }
    out
}

fn owner(path: &str) -> Option<String> {
    if path == "_rels/.rels" {
        return Some(String::new());
    }
    let (dir, name) = path.rsplit_once('/')?;
    let file = name.strip_suffix(".rels")?;
    if file.is_empty() {
        return None;
    }
    if dir == "_rels" {
        return Some(file.to_owned());
    }
    let base = dir.strip_suffix("/_rels")?;
    Some(format!("{base}/{file}"))
}

fn rel_file(part: &str) -> String {
    if part.is_empty() {
        "_rels/.rels".into()
    } else if let Some((dir, name)) = part.rsplit_once('/') {
        format!("{dir}/_rels/{name}.rels")
    } else {
        format!("_rels/{part}.rels")
    }
}

fn resolve(source: &str, target: &str) -> Option<String> {
    // Pack URI 的片段不属于部件名。将百分号转义解开，再归一化相对路径。
    let raw = target.split('#').next()?;
    if raw.is_empty() {
        return (!source.is_empty()).then(|| source.to_owned());
    }
    if raw.contains(['\\', '?', ':']) {
        return None;
    }
    let mut path = Vec::new();
    let dir = source.rsplit_once('/').map_or("", |(dir, _)| dir);
    if !raw.starts_with('/') {
        path.extend(dir.split('/').filter(|s| !s.is_empty()).map(str::to_owned));
    }
    for segment in raw.trim_start_matches('/').split('/') {
        let mut bytes = Vec::new();
        let mut it = segment.bytes();
        while let Some(b) = it.next() {
            if b == b'%' {
                let h = (it.next()? as char).to_digit(16)?;
                let l = (it.next()? as char).to_digit(16)?;
                bytes.push((h * 16 + l) as u8);
            } else {
                bytes.push(b);
            }
        }
        let segment = String::from_utf8(bytes).ok()?;
        match segment.as_str() {
            "." => {}
            ".." => {
                path.pop()?;
            }
            "" => return None,
            s if s.contains(['/', '\\', '\0']) => return None,
            _ => path.push(segment),
        }
    }
    (!path.is_empty()).then(|| path.join("/"))
}

fn matches_type(kind: &str, ty: &str) -> bool {
    match kind {
        "officeDocument" => {
            ty.ends_with("presentation.main+xml")
                || ty.ends_with("template.main+xml")
                || ty.ends_with("slideshow.main+xml")
                || ty.ends_with("presentation.macroEnabled.main+xml")
                || ty.ends_with("template.macroEnabled.main+xml")
                || ty.ends_with("slideshow.macroEnabled.main+xml")
        }
        "slide" | "slideLayout" | "slideMaster" | "notesSlide" | "notesMaster"
        | "handoutMaster" | "presProps" | "viewProps" | "tableStyles" | "commentAuthors" => {
            ty.ends_with(&format!(".presentationml.{kind}+xml"))
        }
        "theme" | "themeOverride" => ty.ends_with(&format!(".{kind}+xml")),
        "image" => ty.starts_with("image/"),
        "audio" => ty.starts_with("audio/"),
        "video" => ty.starts_with("video/"),
        "media" => ty.starts_with("audio/") || ty.starts_with("video/"),
        "chart" => ty.ends_with(".drawingml.chart+xml"),
        "chartStyle" => ty == "application/vnd.ms-office.chartstyle+xml",
        "chartColorStyle" => ty == "application/vnd.ms-office.chartcolorstyle+xml",
        "chartEx" => ty == "application/vnd.ms-office.chartex+xml",
        "diagramData" | "diagramLayout" | "diagramColors" => {
            ty.ends_with(&format!(".drawingml.{kind}+xml"))
        }
        "diagramQuickStyle" => ty.ends_with(".drawingml.diagramStyle+xml"),
        "diagramDrawing" => ty.ends_with(".drawingml.diagramDrawing+xml"),
        "comments" => {
            ty.ends_with(".presentationml.comments+xml")
                || ty == "application/vnd.ms-powerpoint.comments+xml"
        }
        "authors" => ty == "application/vnd.ms-powerpoint.authors+xml",
        "core-properties" => ty == "application/vnd.openxmlformats-package.core-properties+xml",
        "extended-properties" => ty.ends_with(".extended-properties+xml"),
        "package" => !ty.ends_with("+xml"),
        "hyperlink" => false,
        _ => true, // 不认识的扩展关系不猜其内容类型。
    }
}

pub(super) fn relationships(
    parts: &BTreeMap<String, Vec<u8>>,
    docs: &Docs<'_>,
    types: &Types,
    problems: &mut Problems,
) -> Rels {
    let mut out = Rels::new();
    for part in parts.keys().filter(|p| p.ends_with(".rels")) {
        let Some(source) = owner(part) else {
            issue(
                problems,
                ProblemKind::Relationship,
                part,
                "关系部件位置无效",
            );
            continue;
        };
        if !source.is_empty() && !parts.contains_key(&source) {
            issue(
                problems,
                ProblemKind::Relationship,
                part,
                "关系的所属部件不存在",
            );
            continue;
        }
        let Some(doc) = docs.get(part) else {
            continue;
        };
        if !doc.root_element().has_tag_name((REL_NS, "Relationships")) {
            issue(problems, ProblemKind::Relationship, part, "关系根元素无效");
            continue;
        }
        let mut entries = BTreeMap::new();
        for n in doc.root_element().children().filter(|n| n.is_element()) {
            let id = n.attribute("Id").unwrap_or("");
            let ty = n.attribute("Type").unwrap_or("");
            let target = n.attribute("Target").unwrap_or("");
            let mode = n.attribute("TargetMode").unwrap_or("Internal");
            let mut chars = id.chars();
            let id_valid = chars.next().is_some_and(|c| c.is_alphabetic() || c == '_')
                && chars.all(|c| {
                    c.is_alphanumeric()
                        || matches!(c, '_' | '-' | '.')
                        || (c as u32 >= 0x80 && !c.is_whitespace() && !c.is_control())
                });
            let type_valid = ty.split_once(':').is_some_and(|(scheme, rest)| {
                !rest.is_empty()
                    && scheme
                        .as_bytes()
                        .first()
                        .is_some_and(u8::is_ascii_alphabetic)
                    && scheme
                        .bytes()
                        .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'+' | b'-' | b'.'))
            });
            if !n.has_tag_name((REL_NS, "Relationship"))
                || !id_valid
                || !type_valid
                || target.trim().is_empty()
                || !matches!(mode, "Internal" | "External")
            {
                issue(problems, ProblemKind::Relationship, part, "关系写法无效");
                continue;
            }
            if entries.contains_key(id) {
                issue(
                    problems,
                    ProblemKind::DuplicateRelationship,
                    part,
                    "关系编号重复",
                );
                continue;
            }
            let kind = ty.rsplit('/').next().unwrap_or(ty);
            let external = mode == "External";
            let target = if external {
                target.to_owned()
            } else if let Some(t) = resolve(&source, target) {
                t
            } else {
                issue(
                    problems,
                    ProblemKind::Relationship,
                    part,
                    "内部关系目标写法无效",
                );
                continue;
            };
            if !external {
                if !parts.contains_key(&target) {
                    issue(
                        problems,
                        ProblemKind::MissingTarget,
                        part,
                        "内部关系目标不存在",
                    );
                } else if types.get(&target).is_some_and(|t| !matches_type(kind, t)) {
                    issue(
                        problems,
                        ProblemKind::RelationshipType,
                        part,
                        "关系种类与目标内容类型不一致",
                    );
                }
            }
            entries.insert(
                id.to_owned(),
                Rel {
                    kind: kind.into(),
                    target,
                    external,
                },
            );
        }
        out.insert(source, entries);
    }
    if !parts.contains_key("_rels/.rels") {
        issue(
            problems,
            ProblemKind::Relationship,
            "_rels/.rels",
            "缺少根关系",
        );
    } else if out.get("").is_some_and(|r| {
        r.values()
            .filter(|r| r.kind == "officeDocument" && !r.external)
            .count()
            != 1
    }) {
        issue(
            problems,
            ProblemKind::Relationship,
            "_rels/.rels",
            "根关系须有一个演示文稿",
        );
    }
    // 两张图共用一份内嵌工作簿，PowerPoint 打开就要求修复。
    let mut books = BTreeSet::new();
    for r in out.values().flat_map(BTreeMap::values) {
        if r.kind == "package" && !r.external && !books.insert(&r.target) {
            issue(
                problems,
                ProblemKind::SharedWorkbook,
                &r.target,
                "两处共用一份内嵌工作簿",
            );
        }
    }
    let mut reachable = BTreeSet::new();
    let mut pending = vec![String::new()];
    while let Some(source) = pending.pop() {
        if !reachable.insert(source.clone()) {
            continue;
        }
        if let Some(rels) = out.get(&source) {
            reachable.insert(rel_file(&source));
            pending.extend(
                rels.values()
                    .filter(|r| !r.external)
                    .map(|r| r.target.clone()),
            );
        }
    }
    for part in parts
        .keys()
        .filter(|p| p.as_str() != "[Content_Types].xml" && !reachable.contains(*p))
    {
        issue(problems, ProblemKind::Orphan, part, "根关系无法到达部件");
    }
    out
}

pub(super) fn get<'a>(rels: &'a Rels, part: &str, id: &str) -> Option<&'a Rel> {
    rels.get(part)?.get(id)
}

pub(super) fn targets<'a>(
    rels: &'a Rels,
    part: &str,
    kind: &'a str,
) -> impl Iterator<Item = &'a Rel> {
    rels.get(part)
        .into_iter()
        .flat_map(|r| r.values())
        .filter(move |r| r.kind == kind && !r.external)
}
