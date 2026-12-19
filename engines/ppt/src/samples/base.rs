use std::collections::BTreeMap;
use std::io::{Cursor, Write};

pub(super) const A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
pub(super) const P: &str = "http://schemas.openxmlformats.org/presentationml/2006/main";
pub(super) const R: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
pub(super) const CT: &str = "application/vnd.openxmlformats-officedocument";
pub(super) const PKG: &str = "http://schemas.openxmlformats.org/package/2006";
pub(super) const MAP: &str = r#"bg1="lt1" tx1="dk1" bg2="lt2" tx2="dk2" accent1="accent1" accent2="accent2" accent3="accent3" accent4="accent4" accent5="accent5" accent6="accent6" hlink="hlink" folHlink="folHlink""#;
pub(super) const OVR: &str = "<p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr>";
pub(super) const GEOM: &str = r#"<a:prstGeom prst="rect"><a:avLst/></a:prstGeom>"#;
pub(super) const TABLE_STYLE: &str = "{5C22544A-7EE6-4342-B048-85BDC9FD1C3A}";
pub(super) type Rect = [i32; 4];

pub(super) fn esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[derive(Default)]
pub(super) struct Package {
    parts: BTreeMap<String, (String, Vec<u8>)>,
    rels: BTreeMap<String, Vec<String>>,
}

impl Package {
    pub fn xml(&mut self, path: &str, ct: &str, xml: String) {
        self.binary(
            path,
            ct,
            format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n{xml}")
                .into_bytes(),
        );
    }

    pub fn binary(&mut self, path: &str, ct: &str, bytes: Vec<u8>) {
        assert!(self.parts.insert(path.into(), (ct.into(), bytes)).is_none());
    }

    pub fn ppt(&mut self, path: &str, kind: &str, xml: String) {
        self.xml(path, &format!("{CT}.presentationml.{kind}+xml"), xml);
    }

    pub fn rel(&mut self, source: &str, id: &str, kind: &str, target: &str) {
        let ty = if kind.contains("://") {
            kind.to_owned()
        } else {
            format!("{R}/{kind}")
        };
        self.relationship(source, id, &ty, target, false);
    }

    pub fn relationship(&mut self, source: &str, id: &str, ty: &str, target: &str, external: bool) {
        let mode = if external {
            r#" TargetMode="External""#
        } else {
            ""
        };
        self.rels.entry(source.into()).or_default().push(format!(
            r#"<Relationship Id="{id}" Type="{ty}" Target="{}"{mode}/>"#,
            esc(target)
        ));
    }

    pub fn finish(self, strict: bool) -> Vec<u8> {
        let mut types = format!(
            r#"<Types xmlns="{PKG}/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/>"#
        );
        let mut parts = BTreeMap::new();
        for (path, (ct, bytes)) in self.parts {
            types.push_str(&format!(
                r#"<Override PartName="/{path}" ContentType="{ct}"/>"#
            ));
            parts.insert(path, bytes);
        }
        types.push_str("</Types>");
        parts.insert("[Content_Types].xml".into(), types.into_bytes());
        for (source, rels) in self.rels {
            let path = if source.is_empty() {
                "_rels/.rels".to_owned()
            } else if let Some((dir, name)) = source.rsplit_once('/') {
                format!("{dir}/_rels/{name}.rels")
            } else {
                format!("_rels/{source}.rels")
            };
            parts.insert(
                path,
                format!(
                    r#"<Relationships xmlns="{PKG}/relationships">{}</Relationships>"#,
                    rels.concat()
                )
                .into_bytes(),
            );
        }
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let opts = zip::write::SimpleFileOptions::default()
            .last_modified_time(zip::DateTime::default())
            .compression_method(zip::CompressionMethod::Deflated);
        for (name, mut data) in parts {
            if strict && (name.ends_with(".xml") || name.ends_with(".rels")) {
                data = String::from_utf8(data)
                    .unwrap()
                    .replace(
                        "http://schemas.openxmlformats.org/drawingml/2006/",
                        "http://purl.oclc.org/ooxml/drawingml/",
                    )
                    .replace(P, "http://purl.oclc.org/ooxml/presentationml/main")
                    .replace(R, "http://purl.oclc.org/ooxml/officeDocument/relationships")
                    .replace(
                        "http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes",
                        "http://purl.oclc.org/ooxml/officeDocument/docPropsVTypes",
                    )
                    .replace(
                        "http://schemas.openxmlformats.org/officeDocument/2006/extended-properties",
                        "http://purl.oclc.org/ooxml/officeDocument/extendedProperties",
                    )
                    .into_bytes();
            }
            zip.start_file(name, opts).unwrap();
            zip.write_all(&data).unwrap();
        }
        zip.finish().unwrap().into_inner()
    }
}

pub(super) fn root(tag: &str, attrs: &str, inner: &str) -> String {
    format!(r#"<p:{tag} xmlns:p="{P}" xmlns:a="{A}" xmlns:r="{R}"{attrs}>{inner}</p:{tag}>"#)
}

pub(super) fn transform(tag: &str, [x, y, w, h]: Rect) -> String {
    format!(
        r#"<{tag}><a:off x="{}" y="{}"/><a:ext cx="{}" cy="{}"/></{tag}>"#,
        x * 9525,
        y * 9525,
        w * 9525,
        h * 9525
    )
}

pub(super) fn run(text: &str) -> String {
    format!(
        r#"<a:r><a:rPr lang="zh-CN"/><a:t>{}</a:t></a:r>"#,
        esc(text)
    )
}

pub(super) fn para(text: &str, level: u32) -> String {
    format!(r#"<a:p><a:pPr lvl="{level}"/>{}</a:p>"#, run(text))
}

pub(super) fn body(paragraphs: &str) -> String {
    format!("<p:txBody><a:bodyPr/><a:lstStyle/>{paragraphs}</p:txBody>")
}

pub(super) fn placeholder(
    id: u32,
    name: &str,
    ph: &str,
    rect: Option<Rect>,
    paragraphs: &str,
) -> String {
    let shape = rect.map_or(String::new(), |r| transform("a:xfrm", r) + GEOM);
    let text = if paragraphs.is_empty() {
        body("<a:p/>")
    } else {
        body(paragraphs)
    };
    format!(
        r#"<p:sp><p:nvSpPr><p:cNvPr id="{id}" name="{name}"/><p:cNvSpPr><a:spLocks noGrp="1"/></p:cNvSpPr><p:nvPr><p:ph {ph}/></p:nvPr></p:nvSpPr><p:spPr>{shape}</p:spPr>{text}</p:sp>"#
    )
}

pub(super) fn title(text: &str) -> String {
    placeholder(2, "标题", r#"type="title""#, None, &para(text, 0))
}

pub(super) fn text_box(id: u32, name: &str, rect: Rect, paragraphs: &str) -> String {
    format!(
        r#"<p:sp><p:nvSpPr><p:cNvPr id="{id}" name="{name}"/><p:cNvSpPr txBox="1"/><p:nvPr/></p:nvSpPr><p:spPr>{}{GEOM}<a:noFill/></p:spPr>{}</p:sp>"#,
        transform("a:xfrm", rect),
        body(paragraphs)
    )
}

pub(super) fn tree(shapes: &str) -> String {
    format!(
        r#"<p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/>{shapes}</p:spTree>"#
    )
}

pub(super) fn common(name: &str, shapes: &str) -> String {
    format!(r#"<p:cSld name="{name}">{}</p:cSld>"#, tree(shapes))
}

fn level(n: u32, size: u32, bullets: bool) -> String {
    let bullet = if bullets {
        r#"<a:buFont typeface="Arial"/><a:buChar char="•"/>"#
    } else {
        "<a:buNone/>"
    };
    format!(
        r#"<a:lvl{n}pPr marL="{}" indent="{}">{bullet}<a:defRPr sz="{size}"><a:solidFill><a:schemeClr val="tx1"/></a:solidFill><a:latin typeface="+mn-lt"/><a:ea typeface="+mn-ea"/></a:defRPr></a:lvl{n}pPr>"#,
        if bullets { n * 342900 } else { 0 },
        if bullets { -228600 } else { 0 }
    )
}

pub(super) fn theme(index: usize) -> String {
    let colors = if index == 1 {
        [
            "15383A", "F5FAF7", "214F54", "DBEBE6", "197E80", "D08D43", "4A7993", "809B66",
            "836F91", "B4695C", "1469A0", "805C84",
        ]
    } else {
        [
            "1B203E", "FFF6E3", "363E67", "E1DAED", "8661BA", "D16D58", "447AAB", "668E77",
            "A18748", "AE6287", "284AC0", "86448D",
        ]
    };
    let mut scheme = String::new();
    for (k, v) in [
        "dk1", "lt1", "dk2", "lt2", "accent1", "accent2", "accent3", "accent4", "accent5",
        "accent6", "hlink", "folHlink",
    ]
    .iter()
    .zip(colors)
    {
        scheme.push_str(&format!(r#"<a:{k}><a:srgbClr val="{v}"/></a:{k}>"#));
    }
    let font = r#"<a:latin typeface="Arial"/><a:ea typeface="Microsoft YaHei"/><a:cs typeface="Arial"/><a:font script="Hans" typeface="Microsoft YaHei"/>"#;
    let fill = r#"<a:solidFill><a:schemeClr val="phClr"/></a:solidFill>"#;
    let fills = fill.repeat(3);
    let lines: String = [9525, 15875, 25400]
        .iter()
        .map(|w| format!(r#"<a:ln w="{w}">{fill}<a:prstDash val="solid"/></a:ln>"#))
        .collect();
    let effects = "<a:effectStyle><a:effectLst/></a:effectStyle>".repeat(3);
    format!(
        r#"<a:theme xmlns:a="{A}" name="潮汐 {index}"><a:themeElements><a:clrScheme name="潮汐">{scheme}</a:clrScheme><a:fontScheme name="海岸"><a:majorFont>{font}</a:majorFont><a:minorFont>{font}</a:minorFont></a:fontScheme><a:fmtScheme name="海岸"><a:fillStyleLst>{fills}</a:fillStyleLst><a:lnStyleLst>{lines}</a:lnStyleLst><a:effectStyleLst>{effects}</a:effectStyleLst><a:bgFillStyleLst>{fills}</a:bgFillStyleLst></a:fmtScheme></a:themeElements><a:objectDefaults/><a:extraClrSchemeLst/></a:theme>"#
    )
}

// 六个版式，第二套母版的正文版式另有一个同类占位符。
fn layouts(pkg: &mut Package, master: usize, width: i32) {
    let t = [50, 35, width - 100, 95];
    let b = [50, 145, width - 100, 490];
    let names = ["封面", "章节", "标题和内容", "两栏", "仅标题", "空白"];
    let kinds = ["title", "secHead", "obj", "twoObj", "titleOnly", "blank"];
    let fields = [
        ("dt", 10, [50, 665, 280, 35]),
        ("ftr", 11, [350, 665, 300, 35]),
        ("sldNum", 12, [width - 130, 665, 80, 35]),
    ];
    let mut foot = String::new();
    for (i, (ty, idx, rect)) in fields.iter().enumerate() {
        foot.push_str(&placeholder(
            20 + i as u32,
            ty,
            &format!(r#"type="{ty}" idx="{idx}" sz="quarter""#),
            Some(*rect),
            "<a:p/>",
        ));
    }
    let master_path = format!("ppt/slideMasters/slideMaster{master}.xml");
    let mut list = String::new();
    for (i, name) in names.iter().enumerate() {
        let n = (master - 1) * 6 + i + 1;
        let rid = format!("rId{}", i + 1);
        list.push_str(&format!(
            r#"<p:sldLayoutId id="{}" r:id="{rid}"/>"#,
            2147483648u64 + master as u64 * 100 + i as u64
        ));
        let mut shapes = String::new();
        if i != 5 {
            let (ty, rect) = if i == 0 {
                ("ctrTitle", [50, 160, width - 100, 150])
            } else {
                ("title", t)
            };
            shapes.push_str(&placeholder(
                2,
                "标题",
                &format!(r#"type="{ty}""#),
                Some(rect),
                &para("标题", 0),
            ));
        }
        match i {
            0 => shapes.push_str(&placeholder(
                3,
                "副标题",
                r#"type="subTitle" idx="1""#,
                Some([50, 330, width - 100, 150]),
                &para("副标题", 0),
            )),
            1 => shapes.push_str(&placeholder(
                3,
                "章节正文",
                r#"type="body" idx="1""#,
                Some(b),
                &para("章节", 0),
            )),
            2 | 3 => {
                let two = i == 3 || master == 2;
                let rect = if two {
                    [50, 145, (width - 130) / 2, 490]
                } else {
                    b
                };
                shapes.push_str(&placeholder(
                    3,
                    "内容",
                    r#"idx="1""#,
                    Some(rect),
                    &para("正文", 0),
                ));
                if two {
                    shapes.push_str(&placeholder(
                        4,
                        "内容二",
                        r#"idx="2""#,
                        Some([width / 2 + 15, 145, (width - 130) / 2, 490]),
                        &para("正文", 0),
                    ));
                }
            }
            _ => {}
        }
        shapes.push_str(&foot);
        let path = format!("ppt/slideLayouts/slideLayout{n}.xml");
        pkg.ppt(
            &path,
            "slideLayout",
            root(
                "sldLayout",
                &format!(r#" type="{}" preserve="1" matchingName="{name}""#, kinds[i]),
                &(common(name, &shapes) + OVR),
            ),
        );
        pkg.rel(
            &path,
            "rId1",
            "slideMaster",
            &format!("../slideMasters/slideMaster{master}.xml"),
        );
        pkg.rel(
            &master_path,
            &rid,
            "slideLayout",
            &format!("../slideLayouts/slideLayout{n}.xml"),
        );
    }
    let shapes = placeholder(2, "标题", r#"type="title""#, Some(t), &para("标题", 0))
        + &placeholder(
            3,
            "正文",
            r#"type="body" idx="1""#,
            Some(b),
            &para("正文", 0),
        )
        + &foot;
    let body_levels: String = (1..=9).map(|n| level(n, 2600 - n * 150, true)).collect();
    let other_levels: String = (1..=9).map(|n| level(n, 1800, false)).collect();
    pkg.ppt(&master_path,"slideMaster",root("sldMaster","",&format!(r#"{}<p:clrMap {MAP}/><p:sldLayoutIdLst>{list}</p:sldLayoutIdLst><p:txStyles><p:titleStyle>{}</p:titleStyle><p:bodyStyle>{body_levels}</p:bodyStyle><p:otherStyle>{other_levels}</p:otherStyle></p:txStyles>"#, common(&format!("潮汐母版 {master}"),&shapes),level(1,3600,false))));
    pkg.xml(
        &format!("ppt/theme/theme{master}.xml"),
        &format!("{CT}.theme+xml"),
        theme(master),
    );
    pkg.rel(
        &master_path,
        "rId7",
        "theme",
        &format!("../theme/theme{master}.xml"),
    );
}

pub(super) struct Deck {
    pub pkg: Package,
    slides: usize,
    masters: usize,
    width: i32,
}

impl Deck {
    pub fn new(masters: usize, width: i32) -> Self {
        let mut pkg = Package::default();
        for m in 1..=masters {
            layouts(&mut pkg, m, width);
        }
        Self {
            pkg,
            slides: 0,
            masters,
            width,
        }
    }

    pub fn slide(
        &mut self,
        layout: usize,
        shapes: &str,
        attrs: &str,
        color_map: &str,
        extensions: &str,
    ) -> String {
        self.slides += 1;
        let n = self.slides;
        let path = format!("ppt/slides/slide{n}.xml");
        self.pkg.ppt(
            &path,
            "slide",
            root("sld", attrs, &(common("", shapes) + color_map + extensions)),
        );
        self.pkg.rel(
            &path,
            "rId1",
            "slideLayout",
            &format!("../slideLayouts/slideLayout{layout}.xml"),
        );
        self.pkg.rel(
            "ppt/presentation.xml",
            &format!("s{n}"),
            "slide",
            &format!("slides/slide{n}.xml"),
        );
        path
    }

    pub fn finish(
        mut self,
        template: bool,
        strict: bool,
        notes: bool,
        shows: &str,
        extensions: &str,
    ) -> Vec<u8> {
        let p = "ppt/presentation.xml";
        let mut masters = String::new();
        for m in 1..=self.masters {
            masters.push_str(&format!(
                r#"<p:sldMasterId id="{}" r:id="m{m}"/>"#,
                2147483648u64 + m as u64
            ));
            self.pkg.rel(
                p,
                &format!("m{m}"),
                "slideMaster",
                &format!("slideMasters/slideMaster{m}.xml"),
            );
        }
        let slides: String = (1..=self.slides)
            .map(|n| format!(r#"<p:sldId id="{}" r:id="s{n}"/>"#, 255 + n))
            .collect();
        let notes_list = if notes {
            r#"<p:notesMasterIdLst><p:notesMasterId r:id="notes"/></p:notesMasterIdLst>"#
        } else {
            ""
        };
        let size = self.width * 9525;
        self.pkg.ppt(p,if template {"template.main"} else {"presentation.main"},root("presentation","",&format!(r#"<p:sldMasterIdLst>{masters}</p:sldMasterIdLst>{notes_list}<p:sldIdLst>{slides}</p:sldIdLst><p:sldSz cx="{size}" cy="6858000"/><p:notesSz cx="6858000" cy="9144000"/>{shows}<p:defaultTextStyle/>{extensions}"#)));
        self.pkg.rel("", "rId1", "officeDocument", p);
        for (id, name, kind, xml) in [
            (
                "props",
                "presProps",
                "presProps",
                root("presentationPr", "", ""),
            ),
            ("view", "viewProps", "viewProps", root("viewPr", "", "")),
        ] {
            self.pkg.ppt(&format!("ppt/{name}.xml"), kind, xml);
            self.pkg.rel(p, id, kind, &format!("{name}.xml"));
        }
        self.pkg.xml(
            "ppt/tableStyles.xml",
            &format!("{CT}.presentationml.tableStyles+xml"),
            format!(r#"<a:tblStyleLst xmlns:a="{A}" def="{TABLE_STYLE}"/>"#),
        );
        self.pkg.rel(p, "tables", "tableStyles", "tableStyles.xml");
        self.pkg.xml("docProps/core.xml","application/vnd.openxmlformats-package.core-properties+xml",format!(r#"<cp:coreProperties xmlns:cp="{PKG}/metadata/core-properties" xmlns:dc="http://purl.org/dc/elements/1.1/"><dc:title>潮间带沉积物</dc:title><dc:creator>林小柚</dc:creator></cp:coreProperties>"#));
        self.pkg.relationship(
            "",
            "rId2",
            &format!("{PKG}/relationships/metadata/core-properties"),
            "docProps/core.xml",
            false,
        );
        self.pkg.xml("docProps/app.xml",&format!("{CT}.extended-properties+xml"),format!(r#"<Properties xmlns="http://schemas.openxmlformats.org/officeDocument/2006/extended-properties"><Application>engine-ppt</Application><Slides>{}</Slides></Properties>"#,self.slides));
        self.pkg
            .rel("", "rId3", "extended-properties", "docProps/app.xml");
        self.pkg.finish(strict)
    }
}
