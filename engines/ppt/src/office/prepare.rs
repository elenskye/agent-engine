use crate::{Document, Error, Format, Limits, Open, Result, pkg, xml};
use engine_core::{Cancel, office};
use std::{
    collections::BTreeSet,
    io::{Cursor, Write},
    sync::Arc,
};

const MAIN: &str =
    "application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml";

/// 交给 PowerPoint 的副本先校验，再移除会影响打开、导出的内容。
pub fn prepared(bytes: &[u8], cancel: &Cancel) -> Result<Vec<u8>> {
    let options = Open {
        cancel: Some(cancel.clone()),
        ..Default::default()
    };
    let doc = Document::open(bytes, &options)?;
    let mut package = pkg::Package::new(Arc::from(bytes), Limits::default())?;
    let names: Vec<_> = package.entries().collect();
    let mut macros = BTreeSet::new();
    let types = package.xml("[Content_Types].xml")?;
    let is_macro = |ty: &str| {
        let ty = ty.to_ascii_lowercase();
        ty.contains("vbaproject") || ty.contains("vbadata")
    };
    for name in &names {
        if pkg::content_type(&types, name).is_some_and(is_macro)
            || name.to_ascii_lowercase().contains("vbaproject")
        {
            macros.insert(name.clone());
        }
    }
    let slides: BTreeSet<_> = doc.deck().pages.iter().map(|p| p.part.as_str()).collect();
    let mut out = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let bad = |_| Error::Damaged("副本的部件无法写出".into());
    let mut total = 0u64;
    for name in &names {
        cancel.check()?;
        let lower = name.to_ascii_lowercase();
        let raw = package.raw(name)?;
        total = total.checked_add(raw.size()).ok_or(Error::TooLarge)?;
        if total > options.limits.total {
            return Err(Error::TooLarge);
        }
        drop(raw);
        let rels = lower.ends_with(".rels");
        let xml_part = rels
            || lower.ends_with(".xml")
            || lower.ends_with(".vml")
            || lower.ends_with(".svg")
            || pkg::content_type(&types, name).is_some_and(|t| {
                t.ends_with("+xml") || matches!(t, "application/xml" | "text/xml")
            });
        let mut replacement = None;
        if xml_part {
            let bytes = package.part(name)?;
            let decoded = xml::decode(&bytes)?;
            // UTF-16 声明在改写为 UTF-8 时一并换掉。
            let source = decoded.as_ref();
            let tree = roxmltree::Document::parse(source)
                .map_err(|_| Error::Damaged("XML 部件无法解析".into()))?;
            let mut edits = Vec::new();
            if rels {
                if tree.root_element().tag_name().name() != "Relationships" {
                    return Err(Error::Damaged("关系部件无效".into()));
                }
                let owner = if name == "_rels/.rels" {
                    String::new()
                } else {
                    let (dir, file) = name
                        .rsplit_once("_rels/")
                        .ok_or_else(|| Error::Damaged("关系部件路径无效".into()))?;
                    format!("{dir}{}", file.strip_suffix(".rels").unwrap_or(file))
                };
                for node in tree.root_element().children().filter(|n| n.is_element()) {
                    let target = node
                        .attribute("Target")
                        .ok_or_else(|| Error::Damaged("缺少关系目标".into()))?;
                    let kind = node
                        .attribute("Type")
                        .ok_or_else(|| Error::Damaged("缺少关系类型".into()))?;
                    let external = node
                        .attribute("TargetMode")
                        .is_some_and(|s| s.eq_ignore_ascii_case("External"));
                    let part = if external {
                        None
                    } else {
                        let target = target.split('#').next().unwrap_or_default();
                        let resolved = pkg::resolve(&owner, target)
                            .and_then(|s| package.actual(&s))
                            .ok_or_else(|| Error::Damaged("内部关系指向不存在的部件".into()))?;
                        Some(resolved)
                    };
                    if is_macro(kind) || part.as_ref().is_some_and(|p| macros.contains(p)) {
                        edits.push((node.range(), String::new()));
                    } else if external
                        && !kind.rsplit('/').next().is_some_and(|k| {
                            k.eq_ignore_ascii_case("hyperlink")
                                || k.to_ascii_lowercase().ends_with("externallinkpath")
                        })
                    {
                        // XML 实体编码的 TargetMode 也要屏蔽。
                        let attr = node.attributes().find(|a| a.name() == "Target").unwrap();
                        edits.push((attr.range_value(), office::NOWHERE.into()));
                    }
                }
            } else if lower == "[content_types].xml" {
                for node in tree.root_element().children().filter(|n| n.is_element()) {
                    let ty = node.attribute("ContentType").unwrap_or_default();
                    if is_macro(ty)
                        || node
                            .attribute("PartName")
                            .and_then(|p| package.actual(p.trim_start_matches('/')))
                            .is_some_and(|p| macros.contains(&p))
                    {
                        edits.push((node.range(), String::new()));
                    } else if Format::content_type(ty).is_some() && ty != MAIN {
                        let attr = node
                            .attributes()
                            .find(|a| a.name() == "ContentType")
                            .unwrap();
                        edits.push((attr.range_value(), MAIN.into()));
                    }
                }
            } else if slides.contains(name.as_str()) {
                let root = tree.root_element();
                if let Some(attr) = root
                    .attributes()
                    .find(|a| a.name() == "show" && matches!(a.value(), "0" | "false"))
                {
                    edits.push((attr.range(), String::new()));
                }
            }
            if !edits.is_empty() || rels {
                let mut changed = source.to_owned();
                edits.sort_by_key(|(range, _)| std::cmp::Reverse(range.start));
                for (range, value) in edits {
                    changed.replace_range(range, &value);
                }
                if rels && let Some(quiet) = office::without_remote(&changed) {
                    changed = quiet;
                }
                if changed != source {
                    if let Some(end) = changed.find("?>").filter(|_| changed.starts_with("<?xml")) {
                        changed
                            .replace_range(..end + 2, "<?xml version=\"1.0\" encoding=\"UTF-8\"?>");
                    }
                    replacement = Some(changed.into_bytes());
                }
            }
        }
        if macros.contains(name) || macros.iter().any(|m| pkg::rels_part(m) == *name) {
            continue;
        }
        if let Some(bytes) = replacement {
            out.start_file(
                name,
                zip::write::SimpleFileOptions::default()
                    .compression_method(zip::CompressionMethod::Deflated),
            )
            .map_err(bad)?;
            out.write_all(&bytes)
                .map_err(|_| Error::Damaged("副本无法写出".into()))?;
        } else {
            out.raw_copy_file(package.raw(name)?).map_err(bad)?;
        }
    }
    Ok(out.finish().map_err(bad)?.into_inner())
}
