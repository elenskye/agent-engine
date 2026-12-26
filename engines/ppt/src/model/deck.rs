use super::{
    color::{self, ColorMap},
    comments,
    element::{self, Eval},
    text::{self, TextStyles},
    *,
};
use crate::{
    Error, Result,
    pkg::{Package, Rel},
    xml::El,
};
use engine_core::Cancel;

struct RawLayout {
    part: String,
    root: El,
    rels: Vec<Rel>,
    map: ColorMap,
}
struct RawMaster {
    part: String,
    root: El,
    rels: Vec<Rel>,
    theme: Theme,
    theme_xml: Option<El>,
    theme_rels: Vec<Rel>,
    map: ColorMap,
    layouts: Vec<RawLayout>,
}

fn related<'a>(rels: &'a [Rel], kind: &str, id: Option<&str>) -> Option<&'a str> {
    rels.iter()
        .find(|r| !r.external && r.kind == kind && id.is_none_or(|id| id == r.id))
        .map(|r| r.target.as_str())
}
fn optional(
    pkg: &mut Package,
    part: &str,
    warnings: &mut Vec<String>,
    label: &str,
) -> Result<Option<El>> {
    match pkg.xml(part) {
        Ok(root) => Ok(Some(root)),
        Err(Error::Damaged(_)) => {
            warnings.push(format!("{label}部件读不了"));
            Ok(None)
        }
        Err(e) => Err(e),
    }
}
fn optional_rels(pkg: &mut Package, part: &str, warnings: &mut Vec<String>) -> Result<Vec<Rel>> {
    match pkg.rels(part) {
        Ok(rels) => Ok(rels),
        Err(Error::Damaged(_)) => {
            warnings.push("关系部件读不了".into());
            Ok(vec![])
        }
        Err(e) => Err(e),
    }
}
fn load_master(
    pkg: &mut Package,
    part: &str,
    warnings: &mut Vec<String>,
    cancel: Option<&Cancel>,
) -> Result<Option<RawMaster>> {
    if let Some(c) = cancel {
        c.check()?;
    }
    let Some(root) = optional(pkg, part, warnings, "母版")? else {
        return Ok(None);
    };
    let rels = optional_rels(pkg, part, warnings)?;
    let theme_part = related(&rels, "theme", None).unwrap_or("").to_string();
    if let Some(c) = cancel {
        c.check()?;
    }
    let theme_xml = if theme_part.is_empty() {
        None
    } else {
        optional(pkg, &theme_part, warnings, "主题")?
    };
    let theme_rels = if theme_part.is_empty() {
        vec![]
    } else {
        optional_rels(pkg, &theme_part, warnings)?
    };
    let theme = color::theme(theme_xml.as_ref(), theme_part);
    let map = color::mapping(&ColorMap::new(), &root);
    let mut layouts = Vec::new();
    if let Some(list) = root.child("p:sldLayoutIdLst") {
        for n in list.kids("p:sldLayoutId") {
            if let Some(c) = cancel {
                c.check()?;
            }
            let id = n
                .attr("r:id")
                .filter(|id| !id.is_empty())
                .ok_or_else(|| Error::Damaged("版式名单缺关系编号".into()))?;
            if let Some(part) = related(&rels, "slideLayout", Some(id))
                && let Some(layout) = optional(pkg, part, warnings, "版式")?
            {
                let lm = color::mapping(&map, &layout);
                layouts.push(RawLayout {
                    part: part.into(),
                    root: layout,
                    rels: optional_rels(pkg, part, warnings)?,
                    map: lm,
                });
            }
        }
    }
    // 某些生成器只在关系里列出版式。
    for r in rels
        .iter()
        .filter(|r| !r.external && r.kind == "slideLayout")
    {
        if let Some(c) = cancel {
            c.check()?;
        }
        if layouts
            .iter()
            .any(|l| l.part.eq_ignore_ascii_case(&r.target))
        {
            continue;
        }
        if let Some(layout) = optional(pkg, &r.target, warnings, "版式")? {
            let lm = color::mapping(&map, &layout);
            layouts.push(RawLayout {
                part: r.target.clone(),
                root: layout,
                rels: optional_rels(pkg, &r.target, warnings)?,
                map: lm,
            });
        }
    }
    Ok(Some(RawMaster {
        part: part.into(),
        root,
        rels,
        theme,
        theme_xml,
        theme_rels,
        map,
        layouts,
    }))
}

/// 逐个属性核对，任一级有自定义值都保留整组。
pub(crate) fn office_defaults(style: &El) -> bool {
    if !style.exact("p:defaultTextStyle", &[], 10) {
        return false;
    }
    let d = &style.children[0];
    if !d.exact("a:defPPr", &[], 1) || !d.children[0].exact("a:defRPr", &[("lang", "en-US")], 0) {
        return false;
    }
    style.children[1..].iter().enumerate().all(|(i, level)| {
        if !level.exact(
            &format!("a:lvl{}pPr", i + 1),
            &[
                ("marL", &(457200 * i).to_string()),
                ("algn", "l"),
                ("defTabSz", "914400"),
                ("rtl", "0"),
                ("eaLnBrk", "1"),
                ("latinLnBrk", "0"),
                ("hangingPunct", "1"),
            ],
            1,
        ) {
            return false;
        }
        let run = &level.children[0];
        run.exact("a:defRPr", &[("sz", "1800"), ("kern", "1200")], 4)
            && run.children[0].exact("a:solidFill", &[], 1)
            && run.children[0].children[0].exact("a:schemeClr", &[("val", "tx1")], 0)
            && run.children[1].exact("a:latin", &[("typeface", "+mn-lt")], 0)
            && run.children[2].exact("a:ea", &[("typeface", "+mn-ea")], 0)
            && run.children[3].exact("a:cs", &[("typeface", "+mn-cs")], 0)
    })
}
pub(crate) fn read(pkg: &mut Package, main: &str, cancel: Option<&Cancel>) -> Result<Deck> {
    let mut presentation = pkg.xml(main)?;
    // PowerPoint 给空样式补全九级。求值和读回必须同时折掉这组默认项。
    if let Some(style) = presentation
        .children
        .iter_mut()
        .find(|n| n.name == "p:defaultTextStyle")
        && office_defaults(style)
    {
        style.children.clear();
    }
    if presentation.name != "p:presentation" {
        return Err(Error::Damaged("主部件不是演示文稿".into()));
    }
    let size = presentation.child("p:sldSz");
    let size = Size {
        width: size.map_or(9144000, |n| n.val("cx").unwrap_or(0)),
        height: size.map_or(6858000, |n| n.val("cy").unwrap_or(0)),
    };
    if size.width <= 0 || size.height <= 0 {
        return Err(Error::Damaged("页尺寸必须为正数".into()));
    }
    let rels = pkg.rels(main)?;
    let mut warnings = Vec::new();
    let mut raw = Vec::new();
    if let Some(list) = presentation.child("p:sldMasterIdLst") {
        for n in list.kids("p:sldMasterId") {
            if let Some(c) = cancel {
                c.check()?;
            }
            let id = n
                .attr("r:id")
                .filter(|id| !id.is_empty())
                .ok_or_else(|| Error::Damaged("母版名单缺关系编号".into()))?;
            if let Some(part) = related(&rels, "slideMaster", Some(id))
                && let Some(m) = load_master(pkg, part, &mut warnings, cancel)?
            {
                raw.push(m);
            }
        }
    }
    let mut parts = Vec::new();
    let mut slide_ids = Vec::new();
    if let Some(list) = presentation.child("p:sldIdLst") {
        for n in list.kids("p:sldId") {
            let part = n
                .attr("r:id")
                .and_then(|id| related(&rels, "slide", Some(id)))
                .ok_or_else(|| Error::Damaged(format!("第 {} 页缺关系", parts.len() + 1)))?;
            parts.push(part.to_owned());
            slide_ids.push(n.val("id").unwrap_or(0));
        }
    }
    let styles = if let Some(part) = related(&rels, "tableStyles", None) {
        optional(pkg, part, &mut warnings, "表格样式")?
    } else {
        None
    };
    let style_rels = if let Some(part) = related(&rels, "tableStyles", None) {
        optional_rels(pkg, part, &mut warnings)?
    } else {
        vec![]
    };
    let authors = comments::authors(pkg, &rels, &mut warnings, cancel)?;
    // 字体和颜色等继承值会在每截文字中展开，限制语义模型的累计内存。
    let budget = std::cell::Cell::new(256 * 1024 * 1024);
    let mut masters = Vec::new();
    for (i, m) in raw.iter().enumerate() {
        if let Some(c) = cancel {
            c.check()?;
        }
        let eval = Eval {
            theme: &m.theme,
            format: m
                .theme_xml
                .as_ref()
                .and_then(|n| n.path(&["a:themeElements", "a:fmtScheme"])),
            theme_rels: &m.theme_rels,
            master_rels: &m.rels,
            layout_rels: &[],
            style_rels: &style_rels,
            cancel,
            map: &m.map,
            master: Some(&m.root),
            layout: None,
            presentation: &presentation,
            rels: &m.rels,
            pages: &parts,
            styles: styles.as_ref(),
            layer: Layer::Master,
            budget: &budget,
        };
        let ctx = eval.text_context();
        ctx.reserve(
            std::mem::size_of::<Master>()
                + format!("M{}", i + 1).len()
                + m.part.len()
                + m.theme.part.len()
                + 2 * m.theme.name.len()
                + m.theme
                    .colors
                    .iter()
                    .map(|(k, _)| k.len() + std::mem::size_of::<(String, Rgb)>())
                    .sum::<usize>()
                + [&m.theme.major, &m.theme.minor]
                    .into_iter()
                    .map(|f| {
                        f.latin.len()
                            + f.ea.len()
                            + f.cs.len()
                            + f.scripts
                                .iter()
                                .map(|(k, v)| {
                                    k.len() + v.len() + std::mem::size_of::<(String, String)>()
                                })
                                .sum::<usize>()
                    })
                    .sum::<usize>(),
        )?;
        let master_levels = |key| {
            text::levels(
                None,
                &TextStyles {
                    bodies: vec![],
                    lists: m
                        .root
                        .path(&["p:txStyles", key])
                        .map(|n| vec![(n, Layer::MasterText)])
                        .unwrap_or_default(),
                    font_ref: None,
                    table: vec![],
                    table_default: None,
                },
                &ctx,
            )
        };
        let master_styles = MasterStyles {
            title: master_levels("p:titleStyle")?,
            body: master_levels("p:bodyStyle")?,
            other: master_levels("p:otherStyle")?,
        };
        let background = eval.background(&m.root, Layer::Master)?;
        let elements = element::elements(&m.root, &eval, pkg, &mut warnings)?;
        let mut layouts = Vec::new();
        for (j, l) in m.layouts.iter().enumerate() {
            eval.check_cancel()?;
            let eval = Eval {
                map: &l.map,
                rels: &l.rels,
                layout_rels: &l.rels,
                layer: Layer::Layout,
                ..eval
            };
            let ctx = eval.text_context();
            ctx.reserve(
                std::mem::size_of::<Layout>()
                    + format!("M{}/L{}", i + 1, j + 1).len()
                    + l.part.len()
                    + l.root
                        .child("p:cSld")
                        .and_then(|n| n.attr("name"))
                        .map_or(0, str::len)
                    + l.root.attr("type").map_or(0, str::len),
            )?;
            let background = match eval.background(&l.root, Layer::Layout)? {
                Some(v) => Some(v),
                None => eval.background(&m.root, Layer::Master)?,
            };
            layouts.push(Layout {
                background,
                reference: format!("M{}/L{}", i + 1, j + 1),
                name: l
                    .root
                    .child("p:cSld")
                    .and_then(|n| n.attr("name"))
                    .unwrap_or("")
                    .into(),
                part: l.part.clone(),
                kind: l.root.attr("type").map(str::to_owned),
                show_master_shapes: l.root.attr("showMasterSp").is_none()
                    || l.root.flag("showMasterSp"),
                elements: element::elements(&l.root, &eval, pkg, &mut warnings)?,
            });
        }
        masters.push(Master {
            background,
            styles: master_styles,
            reference: format!("M{}", i + 1),
            name: m.theme.name.clone(),
            part: m.part.clone(),
            theme: m.theme.clone(),
            elements,
            layouts,
        });
    }
    let empty_theme = color::theme(None, String::new());
    let empty_map = ColorMap::new();
    let mut pages = Vec::new();
    for (i, part) in parts.iter().enumerate() {
        if let Some(c) = cancel {
            c.check()?;
        }
        let number = i + 1;
        let root = pkg.xml(part).map_err(|e| {
            if matches!(e, Error::Damaged(_)) {
                Error::Damaged(format!("第 {number} 页 XML 无法读取"))
            } else {
                e
            }
        })?;
        if root.name != "p:sld" || element::tree(&root).is_none() {
            return Err(Error::Damaged(format!("第 {number} 页 XML 无效")));
        }
        let mut local_warnings = Vec::new();
        let rels = optional_rels(pkg, part, &mut local_warnings)?;
        let layout_part = related(&rels, "slideLayout", None);
        let found = layout_part.and_then(|p| {
            raw.iter().enumerate().find_map(|(i, m)| {
                m.layouts
                    .iter()
                    .position(|l| l.part.eq_ignore_ascii_case(p))
                    .map(|j| (i, j))
            })
        });
        let (master, layout) = found
            .map(|(i, j)| (Some(&raw[i]), Some(&raw[i].layouts[j])))
            .unwrap_or((None, None));
        if found.is_none() {
            warnings.push(format!("第 {number} 页缺版式"));
        }
        let map = color::mapping(layout.map(|l| &l.map).unwrap_or(&empty_map), &root);
        let eval = Eval {
            theme: master.map(|m| &m.theme).unwrap_or(&empty_theme),
            format: master
                .and_then(|m| m.theme_xml.as_ref())
                .and_then(|n| n.path(&["a:themeElements", "a:fmtScheme"])),
            theme_rels: master.map(|m| m.theme_rels.as_slice()).unwrap_or_default(),
            master_rels: master.map(|m| m.rels.as_slice()).unwrap_or_default(),
            layout_rels: layout.map(|l| l.rels.as_slice()).unwrap_or_default(),
            style_rels: &style_rels,
            cancel,
            map: &map,
            master: master.map(|m| &m.root),
            layout: layout.map(|l| &l.root),
            presentation: &presentation,
            rels: &rels,
            pages: &parts,
            styles: styles.as_ref(),
            layer: Layer::Direct,
            budget: &budget,
        };
        let ctx = eval.text_context();
        ctx.reserve(std::mem::size_of::<Page>() + part.len())?;
        let background = if let Some(v) = eval.background(&root, Layer::Direct)? {
            Some(v)
        } else if let Some(l) = layout
            && let Some(v) = eval.background(&l.root, Layer::Layout)?
        {
            Some(v)
        } else if let Some(m) = master {
            eval.background(&m.root, Layer::Master)?
        } else {
            None
        };
        let elements = element::elements(&root, &eval, pkg, &mut local_warnings)?;
        let notes = if let Some(part) = related(&rels, "notesSlide", None) {
            if let Some(n) = optional(pkg, part, &mut local_warnings, "备注")? {
                let notes_rels = optional_rels(pkg, part, &mut local_warnings)?;
                let notes_eval = Eval {
                    rels: &notes_rels,
                    ..eval
                };
                ctx.reserve(std::mem::size_of::<Notes>() + part.len())?;
                element::tree(&n)
                    .and_then(|t| {
                        t.children
                            .iter()
                            .find(|e| element::slot(e).is_some_and(|s| s.kind == SlotKind::Body))
                    })
                    .and_then(|e| e.child("p:txBody"))
                    .map(|b| -> Result<Notes> {
                        Ok(Notes {
                            part: part.into(),
                            text: text::body_cancel(
                                b,
                                &TextStyles {
                                    bodies: vec![],
                                    lists: vec![],
                                    font_ref: None,
                                    table: vec![],
                                    table_default: None,
                                },
                                &notes_eval.text_context(),
                                cancel,
                            )?,
                        })
                    })
                    .transpose()?
            } else {
                None
            }
        } else {
            None
        };
        let mut page = Page {
            background,
            number,
            slide_id: slide_ids[i],
            creation_id: root
                .descendants()
                .find(|n| n.name == "p14:creationId")
                .and_then(|n| n.val("val")),
            part: part.clone(),
            layout: found
                .map(|(master, layout)| LayoutRef { master, layout })
                .unwrap_or(LayoutRef {
                    master: usize::MAX,
                    layout: usize::MAX,
                }),
            hidden: root.attr("show").is_some_and(|_| !root.flag("show")),
            show_master_shapes: root.attr("showMasterSp").is_none() || root.flag("showMasterSp"),
            elements,
            notes,
            comments: vec![],
            animated: root.child("p:timing").is_some_and(|t| {
                t.descendants().any(|n| {
                    matches!(
                        n.name.as_str(),
                        "p:anim"
                            | "p:animEffect"
                            | "p:animMotion"
                            | "p:animRot"
                            | "p:animScale"
                            | "p:animClr"
                            | "p:set"
                            | "p:cmd"
                            | "p:audio"
                            | "p:video"
                    )
                })
            }),
            transition: root.child("p:transition").is_some(),
        };
        page.comments = comments::read(
            pkg,
            &rels,
            &authors,
            &page,
            &mut local_warnings,
            &eval.text_context(),
            cancel,
        )?;
        warnings.extend(
            local_warnings
                .into_iter()
                .map(|w| format!("第 {number} 页：{w}")),
        );
        pages.push(page);
    }
    let sections: Vec<Section> = presentation
        .descendants()
        .filter(|n| n.name == "p14:section")
        .map(|n| Section {
            name: n.attr("name").unwrap_or("").into(),
            pages: n
                .descendants()
                .filter(|n| n.name == "p14:sldId")
                .filter_map(|n| {
                    slide_ids
                        .iter()
                        .position(|id| Some(*id) == n.val("id"))
                        .map(|i| i + 1)
                })
                .collect(),
        })
        .collect();
    let mut shows = Vec::new();
    for n in presentation
        .descendants()
        .filter(|n| n.name == "p:custShow")
    {
        let mut pages = Vec::new();
        for slide in n.descendants().filter(|n| n.name == "p:sld") {
            if let Some(c) = cancel {
                c.check()?;
            }
            let id = slide
                .attr("r:id")
                .filter(|id| !id.is_empty())
                .ok_or_else(|| Error::Damaged("放映名单缺关系编号".into()))?;
            if let Some(i) = related(&rels, "slide", Some(id))
                .and_then(|part| parts.iter().position(|p| p.eq_ignore_ascii_case(part)))
            {
                pages.push(i + 1);
            }
        }
        shows.push(Show {
            name: n.attr("name").unwrap_or("").into(),
            pages,
        });
    }
    for (name, pages) in sections
        .iter()
        .map(|s| (&s.name, &s.pages))
        .chain(shows.iter().map(|s| (&s.name, &s.pages)))
    {
        budget.set(
            budget
                .get()
                .checked_sub(name.len() + pages.len() * std::mem::size_of::<usize>())
                .ok_or(Error::TooLarge)?,
        );
    }
    let warning_bytes = warnings
        .iter()
        .map(|w| w.len() + std::mem::size_of::<String>())
        .sum();
    if budget.get() < warning_bytes {
        return Err(Error::TooLarge);
    }
    Ok(Deck {
        size,
        masters,
        pages,
        sections,
        shows,
        strict: presentation.strict,
        warnings,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    #[test]
    fn f2_master_loading_checks_cancel() {
        let zip = zip::ZipWriter::new(Cursor::new(Vec::new()))
            .finish()
            .unwrap()
            .into_inner();
        let mut pkg = Package::new(zip.into(), crate::Limits::default()).unwrap();
        let cancel = Cancel::new();
        cancel.cancel();
        assert!(matches!(
            load_master(&mut pkg, "master.xml", &mut vec![], Some(&cancel)),
            Err(Error::Cancelled)
        ));
    }
}
