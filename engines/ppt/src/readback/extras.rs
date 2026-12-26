//! 语义模型以外的内容。关系按所属部件解析，包装的空节点不留。
use crate::{
    Error, Result,
    model::Deck,
    pkg::{Package, Rel},
    xml::El,
};
use engine_core::Cancel;
use engine_image::sniff;
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet, HashMap};

pub(super) struct Reader<'a> {
    pub pkg: Package,
    pub cancel: &'a Cancel,
    refs: HashMap<String, Value>,
    axes: HashMap<String, usize>,
    pub element_refs: BTreeMap<u32, usize>,
    pub element_kind: String,
    numeric_cache: bool,
    edges_left: usize,
    active_parts: BTreeSet<String>,
    binaries: HashMap<String, String>,
    pub image_sizes: HashMap<String, (u32, u32)>,
    pub incomplete: Vec<String>,
    pub uncovered: Vec<String>,
}
impl<'a> Reader<'a> {
    pub fn new(pkg: Package, deck: &Deck, cancel: &'a Cancel) -> Self {
        let mut refs = HashMap::new();
        for page in &deck.pages {
            refs.insert(page.part.clone(), json!({"page":page.number}));
        }
        for (i, m) in deck.masters.iter().enumerate() {
            refs.insert(m.part.clone(), json!({"master": i}));
            for (j, l) in m.layouts.iter().enumerate() {
                refs.insert(l.part.clone(), json!({"layout":[i,j]}));
            }
        }
        Self {
            pkg,
            cancel,
            refs,
            axes: HashMap::new(),
            element_refs: BTreeMap::new(),
            element_kind: String::new(),
            numeric_cache: false,
            edges_left: 1_048_576,
            active_parts: BTreeSet::new(),
            binaries: HashMap::new(),
            image_sizes: HashMap::new(),
            incomplete: Vec::new(),
            uncovered: Vec::new(),
        }
    }
    pub fn binary(&mut self, part: &str) -> Result<Value> {
        self.cancel.check()?;
        if let Some(hash) = self.binaries.get(part) {
            return Ok(json!(hash));
        }
        let bytes = match self.pkg.media(part) {
            Ok(v) => v,
            Err(Error::Damaged(_)) => {
                self.incomplete.push(format!("部件 {part} 无法读取"));
                return Ok(Value::Null);
            }
            Err(e) => return Err(e),
        };
        let hash = super::digest(&bytes);
        if let Ok(image) = sniff::probe(&bytes)
            && let Some(size) = image.raw_size
        {
            self.image_sizes.insert(part.into(), size);
        }
        self.binaries.insert(part.into(), hash.clone());
        Ok(json!(hash))
    }
    /// `a:blip` 上有没有真是 SVG 的矢量；指空了、指到别的东西的不算。
    fn vector(&mut self, blip: &El, rels: &[Rel]) -> Result<bool> {
        let part = blip
            .descendants()
            .find(|n| n.name == "asvg:svgBlip")
            .and_then(|n| n.attr("r:embed"))
            .and_then(|id| rels.iter().find(|r| r.id == id && !r.external));
        let Some(part) = part else { return Ok(false) };
        match self.pkg.media(&part.target) {
            Ok(bytes) => Ok(sniff::image_format(&bytes) == Some(sniff::Format::Svg)),
            Err(Error::Damaged(_)) => Ok(false),
            Err(e) => Err(e),
        }
    }
    pub fn related(&mut self, rel: &Rel) -> Result<Value> {
        if rel.external {
            return Ok(json!({"external":rel.target,"kind":rel.kind}));
        }
        if let Some(reference) = self.refs.get(&rel.target) {
            return Ok(reference.clone());
        }
        if matches!(
            rel.kind.as_str(),
            "image"
                | "audio"
                | "video"
                | "media"
                | "oleObject"
                | "package"
                | "font"
                | "ink"
                | "model3d"
        ) {
            return self.binary(&rel.target);
        }
        if matches!(
            rel.kind.as_str(),
            "chartUserShapes" | "themeOverride" | "chartStyle" | "chartColorStyle"
        ) || self.element_kind == "notes"
            && matches!(
                rel.kind.as_str(),
                "chart"
                    | "chartEx"
                    | "diagramData"
                    | "diagramLayout"
                    | "diagramQuickStyle"
                    | "diagramColors"
            )
        {
            // 这些部件的 XML 是图表实际的设计内容。
            if self.active_parts.contains(&rel.target) {
                self.incomplete
                    .push(format!("部件 {} 的关系成环", rel.target));
                return Ok(Value::Null);
            }
            return self.part(&rel.target, false);
        }
        // 已独立收录的 XML，或只作预览、编辑视图、身份元数据的部件。
        if matches!(
            rel.kind.as_str(),
            "chart"
                | "chartEx"
                | "diagramData"
                | "diagramLayout"
                | "diagramQuickStyle"
                | "diagramColors"
                | "diagramDrawing"
                | "notesMaster"
                | "notesSlide"
                | "comments"
                | "authors"
                | "commentAuthors"
                | "theme"
                | "tableStyles"
                | "presProps"
                | "viewProps"
                | "vmlDrawing"
                | "thumbnail"
                | "core-properties"
                | "extended-properties"
                | "custom-properties"
                | "customXml"
                | "customXmlProps"
                | "handoutMaster"
        ) {
            return Ok(json!({"kind":rel.kind}));
        }
        self.binary(&rel.target)
    }
    pub fn part(&mut self, part: &str, residual: bool) -> Result<Value> {
        if part.is_empty() {
            return Ok(Value::Null);
        }
        let root = match self.pkg.xml(part) {
            Ok(v) => v,
            Err(Error::Damaged(_)) => {
                self.incomplete.push(format!("部件 {part} 无法读取"));
                return Ok(Value::Null);
            }
            Err(e) => return Err(e),
        };
        let rels = self.pkg.rels(part)?;
        self.active_parts.insert(part.into());
        let saved_axes = std::mem::take(&mut self.axes);
        if matches!(root.name.as_str(), "c:chartSpace" | "cx:chartSpace") {
            self.axes.clear();
            for axis in root.descendants().filter(|n| {
                matches!(
                    n.name.as_str(),
                    "c:catAx" | "c:valAx" | "c:dateAx" | "c:serAx" | "cx:axis"
                )
            }) {
                if let Some(id) = axis
                    .attr("id")
                    .or_else(|| axis.child("c:axId").and_then(|n| n.attr("val")))
                {
                    let index = self.axes.len();
                    self.axes.insert(id.into(), index);
                }
            }
        }
        let result = self.node(&root, "", &rels, residual).and_then(|v| {
            let implicit = self.implicit(&root, &rels)?;
            if implicit.is_null() {
                Ok(v)
            } else {
                Ok(json!({"xml":v,"relations":implicit}))
            }
        });
        self.axes = saved_axes;
        self.active_parts.remove(part);
        result
    }
    /// 未在 XML 属性里写编号、但实际具有设计意义的关系。
    pub fn implicit(&mut self, root: &El, rels: &[Rel]) -> Result<Value> {
        let mut values: BTreeMap<String, Vec<Value>> = BTreeMap::new();
        for r in rels {
            if matches!(
                r.kind.as_str(),
                "slide"
                    | "slideLayout"
                    | "slideMaster"
                    | "chart"
                    | "chartEx"
                    | "diagramData"
                    | "diagramLayout"
                    | "diagramQuickStyle"
                    | "diagramColors"
                    | "diagramDrawing"
                    | "notesMaster"
                    | "notesSlide"
                    | "comments"
                    | "authors"
                    | "commentAuthors"
                    | "theme"
                    | "tableStyles"
                    | "presProps"
                    | "viewProps"
                    | "vmlDrawing"
                    | "thumbnail"
                    | "core-properties"
                    | "extended-properties"
                    | "custom-properties"
                    | "customXml"
                    | "customXmlProps"
                    | "handoutMaster"
                    | "image"
                    | "audio"
                    | "video"
                    | "media"
                    | "oleObject"
                    | "package"
                    | "font"
                    | "ink"
                    | "model3d"
                    | "hyperlink"
            ) {
                continue;
            }
            if root.descendants().any(|n| {
                n.attrs
                    .iter()
                    .any(|(k, v)| (k.starts_with("r:") || k == "relId") && v == &r.id)
            }) {
                continue;
            }
            values
                .entry(r.kind.clone())
                .or_default()
                .push(self.related(r)?);
        }
        for list in values.values_mut() {
            list.sort_by_key(Value::to_string);
        }
        Ok(if values.is_empty() {
            Value::Null
        } else {
            json!(values)
        })
    }
    pub fn drawing(&mut self, part: &str) -> Result<Value> {
        let root = self.pkg.xml(part)?;
        let mut shapes = Vec::new();
        for shape in root.descendants().filter(|n| n.name == "dsp:sp") {
            self.cancel.check()?;
            let frame = shape.path(&["dsp:spPr", "a:xfrm"]);
            let off = frame.and_then(|f| f.child("a:off"));
            let ext = frame.and_then(|f| f.child("a:ext"));
            let text: Vec<_> = shape
                .child("dsp:txBody")
                .into_iter()
                .flat_map(|body| body.kids("a:p"))
                .map(|p| {
                    p.descendants()
                        .filter(|v| v.name == "a:t")
                        .map(|v| v.text.as_str())
                        .collect::<String>()
                })
                .filter(|s| !s.is_empty())
                .collect();
            shapes.push(json!({"text":text,"x":off.and_then(|v|v.val::<i64>("x")),"y":off.and_then(|v|v.val::<i64>("y")),"width":ext.and_then(|v|v.val::<i64>("cx")),"height":ext.and_then(|v|v.val::<i64>("cy"))}));
        }
        Ok(json!(shapes))
    }
    pub fn note_part(&mut self, part: &str, master: bool) -> Result<Value> {
        let root = self.pkg.xml(part)?;
        let rels = self.pkg.rels(part)?;
        self.element_kind = "notes".into();
        let mut others = Vec::new();
        let mut body_read = false;
        if let Some(tree) = root.path(&["p:cSld", "p:spTree"]) {
            for child in &tree.children {
                self.cancel.check()?;
                if !matches!(
                    child.name.as_str(),
                    "p:sp" | "p:pic" | "p:cxnSp" | "p:grpSp" | "p:graphicFrame"
                ) {
                    continue;
                }
                let role = child
                    .descendants()
                    .find(|n| n.name == "p:ph")
                    .and_then(|n| n.attr("type"));
                if role == Some("sldImg") {
                    continue;
                }
                let body = !master && !body_read && role == Some("body") && child.name == "p:sp";
                body_read |= body;
                let value = self.node(child, "", &rels, body)?;
                if !value.is_null() {
                    others.push(value);
                }
            }
        }
        let mut value = json!({"page":self.node(&root,"",&rels,true)?});
        self.element_kind.clear();
        for rel in rels
            .iter()
            .filter(|r| !r.external && r.kind == "diagramDrawing")
        {
            others.push(self.drawing(&rel.target)?);
        }
        value["shapes"] = Value::Array(others);
        if master {
            if let Some(style) = root.child("p:notesStyle") {
                value["style"] = self.node(style, "", &rels, false)?;
            }
            if let Some(rel) = rels.iter().find(|r| r.kind == "theme") {
                value["theme"] = self.part(&rel.target, false)?;
            }
        }
        Ok(value)
    }
    /// 一条共享边只保留一次。相邻格子的可见边覆盖没有填充的边。
    pub fn table_borders(&mut self, table: &El, rels: &[Rel]) -> Result<Value> {
        let rows: Vec<Vec<&El>> = table
            .kids("a:tr")
            .map(|row| row.kids("a:tc").collect())
            .collect();
        let grid = table
            .child("a:tblGrid")
            .map_or(0, |g| g.kids("a:gridCol").count());
        let cols = rows.iter().map(Vec::len).max().unwrap_or(0).max(grid);
        // 不规则表也按矩形展开；在分配两组共享边之前扣整份文稿的预算。
        let edges = rows
            .len()
            .saturating_mul(cols)
            .saturating_mul(2)
            .saturating_add(rows.len())
            .saturating_add(cols);
        self.edges_left = self.edges_left.checked_sub(edges).ok_or(Error::TooLarge)?;
        let edge = |row: usize, col: usize, side: &str| {
            rows.get(row)
                .and_then(|r| r.get(col))
                .and_then(|c| c.path(&["a:tcPr", side]))
        };
        let mut horizontal = Vec::new();
        let mut vertical = Vec::new();
        for r in 0..=rows.len() {
            self.cancel.check()?;
            for c in 0..cols {
                let from = r.checked_sub(1).and_then(|r| edge(r, c, "a:lnB"));
                let to = edge(r, c, "a:lnT");
                horizontal.push(self.shared_line(from, to, rels)?);
            }
        }
        for r in 0..rows.len() {
            self.cancel.check()?;
            for c in 0..=cols {
                let from = c.checked_sub(1).and_then(|c| edge(r, c, "a:lnR"));
                let to = edge(r, c, "a:lnL");
                vertical.push(self.shared_line(from, to, rels)?);
            }
        }
        Ok(json!({"horizontal":horizontal,"vertical":vertical}))
    }
    fn shared_line(&mut self, a: Option<&El>, b: Option<&El>, rels: &[Rel]) -> Result<Value> {
        let visible = |e: &&El| e.child("a:noFill").is_none() && e.attr("w") != Some("0");
        let mut lines = Vec::new();
        for line in [a.filter(visible), b.filter(visible)].into_iter().flatten() {
            let mut value = self.node(line, "a:tcPr", rels, false)?;
            value[0] = json!("a:ln");
            if let Some(attrs) = value[1].as_object_mut() {
                for (k, default) in [("cap", "flat"), ("cmpd", "sng"), ("algn", "ctr")] {
                    if attrs.get(k) == Some(&json!(default)) {
                        attrs.remove(k);
                    }
                }
            }
            if let Some(children) = value[3].as_array_mut() {
                children.retain(|v| {
                    !(v[0] == "a:round" && v[1].as_object().is_some_and(|a| a.is_empty())
                        || v[0] == "a:prstDash" && v[1]["val"] == "solid"
                        || matches!(v[0].as_str(), Some("a:headEnd" | "a:tailEnd"))
                            && v[1]["type"] == "none"
                            && v[1]["w"] == "med"
                            && v[1]["len"] == "med")
                });
            }
            if !lines.contains(&value) {
                lines.push(value);
            }
        }
        // 分不出两种可见声明的优先级时，两种都留；免得漏掉边框手改。
        Ok(match lines.len() {
            0 if a.is_some() || b.is_some() => json!("noFill"),
            0 => Value::Null,
            1 => lines.remove(0),
            _ => json!(lines),
        })
    }
    // 纯色的数值已进入 Color；留下未知色彩写法、额外属性和变换中的残项。
    fn solid_residual(&mut self, el: &El, rels: &[Rel]) -> Result<Value> {
        let mut colors = Vec::new();
        for color in &el.children {
            let keys: &[&str] = match color.name.as_str() {
                "a:schemeClr" | "a:srgbClr" | "a:prstClr" => &["val"],
                "a:sysClr" => &["lastClr"],
                "a:scrgbClr" => &["r", "g", "b"],
                "a:hslClr" => &["hue", "sat", "lum"],
                _ => {
                    colors.push(self.node(color, "", rels, false)?);
                    continue;
                }
            };
            let attrs: BTreeMap<_, _> = color
                .attrs
                .iter()
                .filter(|(k, _)| !keys.contains(&k.as_str()))
                .collect();
            let mut changes = Vec::new();
            for c in &color.children {
                let mut value = self.node(c, "", rels, false)?;
                if c.name.starts_with("a:")
                    && let Some(attrs) = value[1].as_object_mut()
                {
                    attrs.remove("val");
                    if attrs.is_empty()
                        && value[2].as_str().unwrap_or("").is_empty()
                        && value[3].as_array().is_some_and(|v| v.is_empty())
                    {
                        continue;
                    }
                }
                if !value.is_null() {
                    changes.push(value);
                }
            }
            if !attrs.is_empty() || !changes.is_empty() {
                colors.push(json!([color.name, attrs, "", changes]));
            }
        }
        if colors.is_empty() && el.attrs.is_empty() {
            Ok(Value::Null)
        } else {
            Ok(json!([el.name, el.attrs, "", colors]))
        }
    }
    /// 原始 XML 中保留的部分。`residual` 时扣去已经求值的属性。
    pub fn node(&mut self, el: &El, parent: &str, rels: &[Rel], residual: bool) -> Result<Value> {
        self.node_in(el, parent, rels, residual, "")
    }
    fn node_in(
        &mut self,
        el: &El,
        parent: &str,
        rels: &[Rel],
        residual: bool,
        plot: &str,
    ) -> Result<Value> {
        self.cancel.check()?;
        let name = el.name.as_str();
        if name == "p:defaultTextStyle"
            && (el.exact(name, &[], 0) || crate::model::deck::office_defaults(el))
        {
            return Ok(Value::Null);
        }
        let residual = residual && name != "p:defaultTextStyle";
        let local = name
            .rsplit('}')
            .next()
            .unwrap_or(name)
            .rsplit(':')
            .next()
            .unwrap_or(name);
        if matches!(
            name,
            "a16:creationId"
                | "p14:creationId"
                | "p14:modId"
                | "a16:rowId"
                | "a16:colId"
                | "p188:commentRel"
                | "dsp:dataModelExt"
                | "p15:sldGuideLst"
                | "p15:notesGuideLst"
        ) || name.contains("/drawing/2014/chart}") && local == "uniqueId"
        {
            return Ok(Value::Null);
        }
        if matches!(name, "dgm:sampData" | "dgm:styleData" | "dgm:clrData")
            && matches!(el.attr("useDef"), Some("1" | "true"))
            && el.descendants().all(|n| {
                std::ptr::eq(n, el)
                    || n.attrs.is_empty()
                        && n.text.trim().is_empty()
                        && matches!(
                            n.name.as_str(),
                            "dgm:dataModel" | "dgm:ptLst" | "dgm:cxnLst" | "dgm:bg" | "dgm:whole"
                        )
            })
        {
            return Ok(Value::Null);
        }
        if name == "dgm:scene3d"
            && el.children.len() == 2
            && el.child("a:camera").is_some_and(|v| {
                v.attr("prst") == Some("orthographicFront")
                    && v.attrs.len() == 1
                    && v.children.is_empty()
            })
            && el.child("a:lightRig").is_some_and(|v| {
                v.attr("dir") == Some("t")
                    && v.attr("rig") == Some("threePt")
                    && v.attrs.len() == 2
                    && v.children.is_empty()
            })
        {
            return Ok(Value::Null);
        }
        if name == "p15:chartTrackingRefBased" && el.attr("val") == Some("0")
            || name == "p14:defaultImageDpi" && el.attr("val") == Some("220")
            || name == "p14:discardImageEditData" && el.attr("val") == Some("0")
        {
            return Ok(Value::Null);
        }
        if name == "p14:showMediaCtrls" && el.attr("val") == Some("1")
            || name == "p14:laserClr"
                && el
                    .child("a:srgbClr")
                    .is_some_and(|n| n.attr("val") == Some("FF0000"))
        {
            return Ok(Value::Null);
        }
        if name == "p:timing"
            && !el.descendants().any(|n| {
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
                        | "p:seq"
                        | "p:bldP"
                        | "p:bldGraphic"
                        | "p:bldDgm"
                        | "p:bldOleChart"
                ) || n.name == "p:cTn" && n.attr("nodeType") != Some("tmRoot")
            })
        {
            return Ok(Value::Null);
        }
        if name == "a:xfrm"
            && parent == "p:grpSpPr"
            && el
                .children
                .iter()
                .all(|n| n.attrs.values().all(|v| v == "0"))
        {
            return Ok(Value::Null);
        }
        if matches!(
            name,
            "p:sldIdLst"
                | "p:sldMasterIdLst"
                | "p:sldLayoutIdLst"
                | "p:notesMasterIdLst"
                | "p:handoutMasterIdLst"
                | "p14:sectionLst"
                | "p:custShowLst"
                | "p:sldSz"
        ) && residual
        {
            return Ok(Value::Null);
        }
        if matches!(
            name,
            "p:sp" | "p:pic" | "p:cxnSp" | "p:graphicFrame" | "p:grpSp"
        ) && parent == "p:spTree"
            && residual
        {
            return Ok(Value::Null);
        }
        // 文字内容、空段末字号与自动排版模式已由模型收录。
        if residual && matches!(name, "a:t" | "a:endParaRPr" | "a:buNone") {
            return Ok(Value::Null);
        }
        if name == "a:r" && el.child("a:t").is_some_and(|n| n.text.is_empty()) {
            return Ok(Value::Null);
        }
        // 公式保留结构，数学斜体拉丁字母的两种编码等价。
        if name == "m:r" {
            let text: String = el
                .descendants()
                .filter(|n| n.name == "m:t")
                .map(|n| math_text(&n.text))
                .collect();
            let mut props = Vec::new();
            for child in &el.children {
                if child.name == "m:rPr" {
                    let value = self.node(child, name, rels, false)?;
                    if !value.is_null() {
                        props.push(value);
                    }
                } else if child.name == "a:rPr" {
                    let mut value = self.node(child, name, rels, false)?;
                    if let Some(children) = value.get_mut(3).and_then(Value::as_array_mut) {
                        children.retain(|n| {
                            !(n[0] == "a:latin"
                                && n[1]["typeface"] == "Cambria Math"
                                && n[1].as_object().is_some_and(|attrs| {
                                    attrs.iter().all(|(k, v)| {
                                        matches!(
                                            (k.as_str(), v.as_str()),
                                            ("typeface", Some("Cambria Math"))
                                                | ("charset", Some("0"))
                                                | ("panose", Some("02040503050406030204"))
                                                | ("pitchFamily", Some("18"))
                                        )
                                    })
                                }))
                        });
                        if children.is_empty() && value[1].as_object().is_some_and(|m| m.is_empty())
                        {
                            value = Value::Null;
                        }
                    }
                    if !value.is_null() {
                        props.push(value);
                    }
                }
            }
            return Ok(json!(["m:r", text, props]));
        }
        // 挂着读得出的矢量：位图只是它的后备，PowerPoint 另存会重画，不算内容。
        let fallback = name == "a:blip" && el.attr("r:link").is_none() && self.vector(el, rels)?;
        let mut attrs = BTreeMap::new();
        for (key, val) in &el.attrs {
            let k = key.as_str();
            if fallback && k == "r:embed" {
                continue;
            }
            if parent == "m:r" && name == "a:rPr" && k == "lang" {
                continue;
            }
            if matches!(k, "dirty" | "err" | "smtClean" | "altLang")
                && (name.starts_with("a:") || name.starts_with("m:"))
            {
                continue;
            }
            if matches!(name, "p:cNvPr" | "a:fld") && k == "id"
                || name == "p:oleObj" && k == "spid"
                || name == "p:cSld" && k == "name" && val.is_empty()
                || name == "a:normAutofit" && matches!(k, "fontScale" | "lnSpcReduction")
            {
                continue;
            }
            if (matches!(name, "c:axId" | "c:crossAx" | "cx:axisId") && k == "val"
                || name == "cx:axis" && k == "id")
                && let Some(index) = self.axes.get(val)
            {
                attrs.insert(k, json!(index));
                continue;
            }
            if k == "spid"
                && name.starts_with("p:")
                && let Some(index) = val
                    .parse::<u32>()
                    .ok()
                    .and_then(|id| self.element_refs.get(&id))
            {
                attrs.insert(k, json!({"element":index}));
                continue;
            }
            if residual
                && (covered_attr(name, k)
                    && (name != "a:prstGeom"
                        || parent == "p:spPr"
                            && matches!(self.element_kind.as_str(), "shape" | "connector"))
                    && (!matches!(name, "a:xfrm" | "p:xfrm") || !self.element_kind.is_empty())
                    || name == "a:srcRect"
                        && parent == "p:blipFill"
                        && self.element_kind == "picture"
                        && matches!(k, "l" | "t" | "r" | "b")
                    || matches!(name, "a:spcPct" | "a:spcPts")
                        && matches!(parent, "a:lnSpc" | "a:spcBef" | "a:spcAft")
                        && k == "val"
                    || matches!(name, "a:off" | "a:ext")
                        && matches!(parent, "a:xfrm" | "p:xfrm")
                        && !self.element_kind.is_empty()
                        && matches!(k, "x" | "y" | "cx" | "cy")
                    || matches!(name, "a:stCxn" | "a:endCxn")
                        && self.element_kind == "connector"
                        && matches!(k, "id" | "idx")
                    || name == "a:blip"
                        && parent == "p:blipFill"
                        && k == "r:embed"
                        && self.element_kind == "picture"
                        && el.attr("r:link").is_none()
                        && !el.descendants().any(|n| n.name == "asvg:svgBlip"))
            {
                continue;
            }
            if name == "a:tblStyleLst"
                && k == "def"
                && val == crate::build::TABLE_STYLE
                && el.children.is_empty()
            {
                continue;
            }
            if name == "p:ph"
                && matches!(
                    (k, val.as_str()),
                    ("sz", "full") | ("orient", "horz") | ("hasCustomPrompt", "0" | "false")
                )
            {
                continue;
            }
            if name == "p:oleObj" && k == "id" {
                continue;
            }
            if k.starts_with("r:") || k == "relId" {
                if let Some(r) = rels.iter().find(|r| r.id == *val) {
                    let target = if name == "c:externalData"
                        && !r.external
                        && self.element_kind != "notes"
                    {
                        json!({"kind":"workbook"})
                    } else {
                        self.related(r)?
                    };
                    attrs.insert(k, target);
                } else if !val.is_empty() {
                    attrs.insert(k, json!(val));
                }
            } else {
                attrs.insert(
                    k,
                    json!(if k == "val" {
                        chart_bool(name, val)
                    } else if (name == "c:numFmt" && k == "sourceLinked")
                        || name == "cx:externalData" && k == "cx:autoUpdate"
                    {
                        bool_value(val)
                    } else {
                        val
                    }),
                );
            }
        }
        let mut children: Vec<Value> = Vec::new();
        let mut char_offset = 0usize;
        let mut para = 0;
        for child in &el.children {
            if name == "a:p"
                && child.name == "a:endParaRPr"
                && (child.attrs.is_empty() && child.children.is_empty()
                    || el.children.iter().any(|n| {
                        n.name == "a:r" && n.child("a:t").is_some_and(|t| !t.text.is_empty())
                    }))
            {
                continue;
            }
            if residual
                && (name == "a:tbl" && child.name == "a:tr"
                    || name == "a:tr" && child.name == "a:tc"
                    || name == "a:tblGrid" && child.name == "a:gridCol")
            {
                continue;
            }
            if name == "p:oleObj" && child.name == "p:pic" {
                continue;
            }
            if name == "p:bg"
                && child.name == "p:bgRef"
                && child.attr("idx") == Some("1001")
                && child
                    .child("a:schemeClr")
                    .is_some_and(|n| n.attr("val") == Some("bg1"))
            {
                continue;
            }
            if residual
                && name == "p:grpSp"
                && matches!(
                    child.name.as_str(),
                    "p:sp" | "p:pic" | "p:cxnSp" | "p:grpSp" | "p:graphicFrame"
                )
            {
                continue;
            }
            if name == "a:fld" && child.name == "a:t" {
                continue;
            }
            if residual
                && child.name == "a:solidFill"
                && matches!(
                    name,
                    "a:rPr" | "a:defRPr" | "a:endParaRPr" | "p:spPr" | "a:tcPr" | "p:bgPr"
                )
            {
                let extra = self.solid_residual(child, rels)?;
                if !extra.is_null() {
                    children.push(extra);
                }
                continue;
            }
            if residual
                && child.name == "a:noFill"
                && matches!(name, "p:spPr" | "a:tcPr" | "p:bgPr")
                && child.attrs.is_empty()
                && child.children.is_empty()
            {
                continue;
            }
            if residual
                && child.name == "a:hlinkClick"
                && matches!(name, "p:cNvPr" | "a:rPr")
                && child.attrs.keys().all(|k| k == "r:id")
                && child.children.is_empty()
            {
                continue;
            }
            if residual
                && name == "a:graphicData"
                && matches!(child.name.as_str(), "c:chart" | "cx:chart")
                && child.attrs.keys().all(|k| k == "r:id")
                && child.children.is_empty()
            {
                continue;
            }

            if residual
                && name == "a:tcPr"
                && matches!(child.name.as_str(), "a:lnT" | "a:lnB" | "a:lnL" | "a:lnR")
            {
                continue;
            }
            if name == "c:catAx"
                && el.child("c:delete").is_some_and(|n| n.flag("val"))
                && child.name == "c:spPr"
                && faint_axis(child)
            {
                continue;
            }
            if name == "c:dLbls"
                && silent_label(
                    child,
                    matches!(
                        plot,
                        "c:barChart"
                            | "c:lineChart"
                            | "c:scatterChart"
                            | "c:areaChart"
                            | "c:radarChart"
                            | "c:bubbleChart"
                            | "c:stockChart"
                    ),
                )
            {
                continue;
            }
            if name == "c:catAx"
                && child.name == "c:axPos"
                && el.child("c:delete").is_some_and(|n| n.flag("val"))
            {
                continue;
            }
            if matches!(name, "c:catAx" | "c:valAx")
                && child.name == "c:numFmt"
                && child.attr("formatCode") == Some("General")
                && child.attr("sourceLinked").map(bool_value)
                    == Some(
                        if name == "c:catAx" && el.child("c:delete").is_none_or(|v| !v.flag("val"))
                        {
                            "0"
                        } else {
                            "1"
                        },
                    )
            {
                continue;
            }
            if chart_default(name, child) {
                continue;
            }
            let numeric_cache = self.numeric_cache;
            self.numeric_cache =
                numeric_cache || matches!(name, "c:numCache" | "c:numLit" | "cx:numDim");
            let covered = residual
                && !(self.element_kind == "notes"
                    && (name == "p:bg" || name == "p:sp" && child.name != "p:txBody"));
            let chart = if name == "c:ser" { parent } else { name };
            let mut val = self.node_in(child, name, rels, covered, chart)?;
            self.numeric_cache = numeric_cache;
            if residual && name == "a:p" && child.name == "a14:m" {
                char_offset += child
                    .descendants()
                    .filter(|n| n.name == "m:t")
                    .map(|n| math_text(&n.text).chars().count())
                    .sum::<usize>();
            }
            if residual && child.name == "a:p" {
                para += 1;
                if !val.is_null() {
                    val[1]["para"] = json!(para);
                }
            }
            if residual && name == "a:p" && matches!(child.name.as_str(), "a:r" | "a:fld" | "a:br")
            {
                let len = match child.name.as_str() {
                    "a:br" => 1,
                    "a:fld" => child.attr("type").unwrap_or("").chars().count() + 2,
                    _ => child.child("a:t").map_or(0, |t| t.text.chars().count()),
                };
                let start = char_offset;
                char_offset += len;
                if !val.is_null() {
                    if let Some(last) = children.last_mut()
                        && last[0] == "chars"
                        && last[2] == json!(start)
                        && last[3] == val
                    {
                        last[2] = json!(char_offset);
                        continue;
                    }
                    val = json!(["chars", start, char_offset, val]);
                }
            }
            if val.is_null() {
                continue;
            }
            if child.name == "m:r"
                && let Some(last) = children.last_mut()
                && let Some(old) = last.as_array_mut()
                && old.first() == Some(&json!("m:r"))
                && old[2] == val[2]
            {
                old[1] = json!(format!(
                    "{}{}",
                    old[1].as_str().unwrap_or(""),
                    val[1].as_str().unwrap_or("")
                ));
            } else {
                children.push(val);
            }
        }
        let mut text = if el.text.trim().is_empty()
            && !matches!(name, "a:t" | "m:t" | "c:v" | "c:f" | "cx:v")
        {
            String::new()
        } else {
            el.text.clone()
        };
        if (name == "c:v" && parent == "c:pt" || name == "cx:pt") && self.numeric_cache {
            text = crate::model::chart::canonical_number(&text);
        }
        // 空容器只包着已经收录的内容或另存时补的默认项。
        if attrs.is_empty()
            && children.is_empty()
            && text.is_empty()
            && (residual
                && !name.starts_with('{')
                && !matches!(parent, "p:transition" | "p:ext" | "a:ext" | "c:ext")
                && !matches!(
                    name,
                    "a:noFill"
                        | "a:round"
                        | "a:bevel"
                        | "a:ln"
                        | "a:highlight"
                        | "p:cut"
                        | "p:fade"
                )
                || matches!(
                    local,
                    "extLst"
                        | "ext"
                        | "pPr"
                        | "rPr"
                        | "layout"
                        | "catLst"
                        | "prSet"
                        | "spPr"
                        | "adjLst"
                        | "txPr"
                        | "sp3d"
                ))
        {
            return Ok(Value::Null);
        }
        if matches!(local, "ext")
            && children.is_empty()
            && text.is_empty()
            && attrs.keys().all(|k| *k == "uri")
        {
            return Ok(Value::Null);
        }
        if name == "cx:title" {
            // 只复制了标题文字的 txPr 没有额外格式；独立字号、填充等任何声明都要保留。
            let plain = |v: &El| {
                v.descendants().all(|n| {
                    n.attrs.is_empty()
                        && matches!(
                            n.name.as_str(),
                            "cx:rich"
                                | "cx:txPr"
                                | "a:bodyPr"
                                | "a:lstStyle"
                                | "a:p"
                                | "a:r"
                                | "a:t"
                                | "a:br"
                        )
                })
            };
            if let Some(style) = el.child("cx:txPr")
                && plain(style)
                && let Some(v) = el.path(&["cx:tx", "cx:txData", "cx:v"])
                && crate::model::chart::rich_text(style).as_ref() == Some(&v.text)
            {
                children.retain(|n| n[0] != "cx:txPr");
            }
            if let Some(rich) = el.path(&["cx:tx", "cx:rich"])
                && let Some(text) = crate::model::chart::rich_text(rich)
                && let Some(tx) = children.iter_mut().find(|n| n[0] == "cx:tx")
                && let Some(node) = tx[3]
                    .as_array_mut()
                    .and_then(|v| v.iter_mut().find(|n| n[0] == "cx:rich"))
            {
                // 把 rich 的字与格式分开，保留标题的外框、扩展和已有的独立文字样式。
                let mut format =
                    std::mem::replace(node, json!(["cx:txData", {}, "", [["cx:v", {}, text, []]]]));
                format[0] = json!("cx:txPr");
                let at = children
                    .iter()
                    .position(|v| matches!(v[0].as_str(), Some("cx:txPr" | "cx:extLst")))
                    .unwrap_or(children.len());
                if !plain(rich) {
                    children.insert(at, format);
                }
            }
        }
        if name == "dgm:cxnLst" {
            children.sort_by_key(Value::to_string);
        }
        if name == "m:oMathPara" && children.len() == 1 {
            return Ok(children.remove(0));
        }
        Ok(json!([name, attrs, text, children]))
    }
}

fn covered_attr(name: &str, key: &str) -> bool {
    match name {
        "p:cNvPr" => matches!(key, "id" | "name" | "descr" | "hidden"),
        "p:sld" => matches!(key, "show" | "showMasterSp"),
        "p:sldLayout" => matches!(key, "type" | "showMasterSp"),
        "p:cSld" => false,
        "p:ph" => matches!(key, "type" | "idx"),
        "a:latin" | "a:ea" | "a:cs" => key == "typeface",
        "a:buAutoNum" => matches!(key, "type" | "startAt"),
        "a:buChar" => key == "char",
        "a:pPr" => matches!(key, "lvl" | "algn" | "marL" | "indent"),
        "a:rPr" | "a:defRPr" => matches!(
            key,
            "sz" | "b" | "i" | "u" | "strike" | "baseline" | "cap" | "spc" | "lang"
        ),
        "a:bodyPr" => matches!(
            key,
            "lIns" | "tIns" | "rIns" | "bIns" | "anchor" | "vert" | "wrap" | "numCol"
        ),
        "a:xfrm" | "p:xfrm" => matches!(key, "rot" | "flipH" | "flipV"),
        "a:prstGeom" => key == "prst",
        "a:tr" => key == "h",
        "a:gridCol" => key == "w",
        "a:tc" => matches!(key, "rowSpan" | "gridSpan" | "vMerge" | "hMerge"),
        "a:tcPr" => matches!(key, "marL" | "marT" | "marR" | "marB" | "anchor"),
        "a:fld" => matches!(key, "type" | "id"),
        _ => false,
    }
}
fn bool_value(value: &str) -> &str {
    match value {
        "true" => "1",
        "false" => "0",
        _ => value,
    }
}
fn chart_bool<'a>(name: &str, value: &'a str) -> &'a str {
    if name.starts_with("c:show")
        || matches!(
            name,
            "c:auto"
                | "c:rAngAx"
                | "c:noEndCap"
                | "c:applyToFront"
                | "c:applyToSides"
                | "c:applyToEnd"
                | "c:chartObject"
                | "c:data"
                | "c:formatting"
                | "c:selection"
                | "c:userInterface"
                | "c:date1904"
                | "c:roundedCorners"
                | "c:overlay"
                | "c:varyColors"
                | "c:invertIfNegative"
                | "c:smooth"
                | "c:marker"
                | "c:noMultiLvlLbl"
                | "c:delete"
                | "c:autoTitleDeleted"
                | "c:plotVisOnly"
                | "c:autoUpdate"
                | "c:bubble3D"
                | "c:wireframe"
                | "c:showNegBubbles"
                | "c:dispRSqr"
                | "c:dispEq"
                | "c:showMarker"
                | "c:showLegendKey"
                | "c:showLeaderLines"
                | "c:showPercent"
                | "c:showCatName"
                | "c:showSerName"
                | "c:showVal"
        )
    {
        bool_value(value)
    } else {
        value
    }
}
fn faint_axis(el: &El) -> bool {
    if !el.exact("c:spPr", &[], 1) {
        return false;
    }
    let line = &el.children[0];
    if !line.exact("a:ln", &[("w", "9525"), ("cap", "flat")], 2)
        || !line.children[1].exact("a:round", &[], 0)
    {
        return false;
    }
    let fill = &line.children[0];
    if !fill.exact("a:solidFill", &[], 1) {
        return false;
    }
    let color = &fill.children[0];
    color.exact("a:schemeClr", &[("val", "tx1")], 3)
        && color.children[0].exact("a:lumMod", &[("val", "50000")], 0)
        && color.children[1].exact("a:lumOff", &[("val", "50000")], 0)
        && color.children[2].exact("a:alpha", &[("val", "60000")], 0)
}
/// PowerPoint 存盘时给数据标签补的默认项：全空的框、引导线（饼图、圆环图默认有，别的没有）和它的扩展。
fn silent_label(el: &El, non_pie: bool) -> bool {
    if el.name == "c:spPr" {
        let [fill, line, rest @ ..] = &el.children[..] else {
            return false;
        };
        return el.exact("c:spPr", &[], el.children.len())
            && fill.exact("a:noFill", &[], 0)
            && line.exact("a:ln", &[], 1)
            && line.children[0].exact("a:noFill", &[], 0)
            && match rest {
                [] => true,
                [effects] => effects.exact("a:effectLst", &[], 0),
                _ => false,
            };
    }
    let leaders = [("val", if non_pie { "0" } else { "1" })];
    if el.exact("c:showLeaderLines", &leaders, 0) {
        return true;
    }
    if !el.exact("c:extLst", &[], 1) {
        return false;
    }
    let ext = &el.children[0];
    let uri = [("uri", "{CE6537A1-D6FC-4f65-9D91-7224C49458BB}")];
    ext.exact("c:ext", &uri, 0)
        || ext.exact("c:ext", &uri, 1)
            && ext.children[0].exact(
                "{http://schemas.microsoft.com/office/drawing/2012/chart}showLeaderLines",
                &leaders,
                0,
            )
}

fn chart_default(parent: &str, child: &El) -> bool {
    let name = child.name.as_str();
    let v = child.attr("val").map(|v| chart_bool(name, v));
    (child.attrs.len() == 1
        && child.children.is_empty()
        && matches!(
            (parent, name, v),
            ("c:chartSpace", "c:date1904" | "c:roundedCorners", Some("1"))
                | ("c:chartSpace", "c:lang", Some("en-US"))
                | ("c:chartSpace", "c:style", Some("2"))
                | ("c:chart", "c:dispBlanksAs", Some("zero"))
                | ("c:chart", "c:showDLblsOverMax", Some("1"))
                | ("c:legend", "c:overlay", Some("1"))
                | ("c:barChart", "c:gapWidth", Some("150"))
                | ("c:barChart" | "c:lineChart", "c:varyColors", Some("1"))
                | ("c:ser", "c:invertIfNegative" | "c:smooth", Some("1"))
                | ("c:lineChart", "c:marker", Some("1"))
                | ("c:lineChart", "c:smooth", Some("0"))
                | (
                    "c:valAx" | "c:catAx",
                    "c:majorTickMark" | "c:minorTickMark",
                    Some("cross")
                )
                | ("c:catAx", "c:noMultiLvlLbl", Some("1"))
                | ("c:catAx" | "c:valAx", "c:crosses", Some("autoZero"))
        ))
        || name == "c:dLbls"
            && child.attrs.is_empty()
            && child.children.iter().all(|n| {
                n.name.starts_with("c:show")
                    && (n.attr("val").map(|v| chart_bool(&n.name, v)) == Some("0")
                        || n.name == "c:showLeaderLines" && n.flag("val"))
            })
}
pub(super) fn math_text(text: &str) -> String {
    text.chars()
        .map(|c| match c as u32 {
            x @ 0x1D44E..=0x1D467 => char::from_u32(x - 0x1D44E + u32::from('a')).unwrap_or(c),
            x @ 0x1D434..=0x1D44D => char::from_u32(x - 0x1D434 + u32::from('A')).unwrap_or(c),
            0x210E => 'h',
            _ => c,
        })
        .collect()
}

#[cfg(all(test, feature = "samples"))]
mod tests {
    use super::*;
    #[test]
    fn unknown_and_design_relations() {
        let doc = crate::Document::open(crate::samples::report(), &crate::Open::default()).unwrap();
        let c = Cancel::new();
        let mut reader = Reader::new(doc.readback_package().unwrap(), doc.deck(), &c);
        let mut rel = Rel {
            id: "test".into(),
            kind: "unknown".into(),
            target: "ppt/theme/theme1.xml".into(),
            external: false,
        };
        assert!(reader.related(&rel).unwrap().as_str().is_some());
        rel.kind = "themeOverride".into();
        assert!(reader.related(&rel).unwrap().is_array());
    }
}
