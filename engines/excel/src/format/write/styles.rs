//! 样式表：在格子原来的 `xf` 上叠加请求的样子，按需加 `numFmt`、`font`、`fill`、`border`、`xf`，同样的组合用同一个。
//! 原有的条目一个不改、不删，新的接在各段末尾，改各段的 `count`；`cellStyleXfs` 这些不动。条件格式的差异格式
//! （`dxfs`）也只在末尾加，一样的复用。
use super::{Fail, Overlay, SIDE_BOTTOM, SIDE_LEFT, SIDE_RIGHT, SIDE_TOP};
use crate::xml::tree::Node;
use crate::xml::{attr, esc_attr};
use quick_xml::Reader;
use quick_xml::events::Event;
use std::collections::HashMap;

/// 没有样式表的工作簿用的最小样式表（Excel 新建时的样子）。
pub(super) const MINIMAL: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><fonts count="1"><font><sz val="11"/><name val="Calibri"/><family val="2"/></font></fonts><fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills><borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders><cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs><cellXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/></cellXfs><cellStyles count="1"><cellStyle name="Normal" xfId="0" builtinId="0"/></cellStyles></styleSheet>"#;

/// 样式表顶层各段的先后（ECMA-376 CT_Stylesheet）。
const ORDER: &[&str] = &[
    "numFmts",
    "fonts",
    "fills",
    "borders",
    "cellStyleXfs",
    "cellXfs",
    "cellStyles",
    "dxfs",
    "tableStyles",
    "colors",
    "extLst",
];

pub(super) const FONT_ORDER: &[&str] = &[
    "b",
    "i",
    "strike",
    "condense",
    "extend",
    "outline",
    "shadow",
    "u",
    "vertAlign",
    "sz",
    "color",
    "name",
    "family",
    "charset",
    "scheme",
];
const BORDER_ORDER: &[&str] = &[
    "left",
    "start",
    "right",
    "end",
    "top",
    "bottom",
    "diagonal",
    "vertical",
    "horizontal",
];
const XF_ORDER: &[&str] = &["alignment", "protection", "extLst"];

/// 内置的数字格式（不随地区变的那些）。14–22 的日期、时间随系统地区显示，不认回去，写成自定义的。
pub(super) const BUILTIN: &[(u32, &str)] = &[
    (0, "General"),
    (1, "0"),
    (2, "0.00"),
    (3, "#,##0"),
    (4, "#,##0.00"),
    (9, "0%"),
    (10, "0.00%"),
    (11, "0.00E+00"),
    (12, "# ?/?"),
    (13, "# ??/??"),
    (37, "#,##0 ;(#,##0)"),
    (38, "#,##0 ;[Red](#,##0)"),
    (39, "#,##0.00;(#,##0.00)"),
    (40, "#,##0.00;[Red](#,##0.00)"),
    (45, "mm:ss"),
    (46, "[h]:mm:ss"),
    (47, "mmss.0"),
    (48, "##0.0E+0"),
    (49, "@"),
];

/// 一段条目（`fonts` 里的 `font`……）：原有的照原样，新加的接在后面。
struct List {
    section: &'static str,
    items: Vec<Node>,
    canon: HashMap<String, u32>,
    /// 原有几条。
    read: usize,
    /// 原来这一段在样式表里的位置；`(开始, 结束, 是不是自闭合)`。
    span: Option<(usize, usize, bool)>,
}

impl List {
    fn new(section: &'static str) -> List {
        List {
            section,
            items: vec![],
            canon: HashMap::new(),
            read: 0,
            span: None,
        }
    }

    fn intern(&mut self, node: Node) -> u32 {
        let key = node.canon();
        if let Some(&i) = self.canon.get(&key) {
            return i;
        }
        self.items.push(node);
        let i = self.items.len() as u32 - 1;
        self.canon.insert(key, i);
        i
    }

    fn added(&self) -> bool {
        self.items.len() > self.read
    }
}

pub(super) struct StyleSheet {
    xml: String,
    /// 原来没有样式表，用的是 [`MINIMAL`]。
    pub(super) created: bool,
    pfx: String,
    /// 自定义格式：id → 格式码（反转义过）。
    fmts: Vec<(u32, String)>,
    fmts_read: usize,
    fmts_span: Option<(usize, usize, bool)>,
    fonts: List,
    fills: List,
    borders: List,
    xfs: List,
    dxfs: List,
    /// 顶层各段的开始位置。
    starts: HashMap<String, usize>,
    root_end: usize,
    memo: HashMap<(u32, usize, u8), u32>,
    /// 文件里别处（条件格式、表格对象……）指到的最大差异格式号 + 1：新加的接在它后面
    dxf_floor: usize,
}

impl StyleSheet {
    pub(super) fn parse(xml: Option<String>) -> Result<StyleSheet, Fail> {
        let created = xml.is_none();
        let xml = xml.unwrap_or_else(|| MINIMAL.to_string());
        let bad = || Fail::Reject("样式表里有读不懂的 XML，不能设格式".into());
        let mut out = StyleSheet {
            xml: String::new(),
            created,
            pfx: String::new(),
            fmts: vec![],
            fmts_read: 0,
            fmts_span: None,
            fonts: List::new("fonts"),
            fills: List::new("fills"),
            borders: List::new("borders"),
            xfs: List::new("cellXfs"),
            dxfs: List::new("dxfs"),
            starts: HashMap::new(),
            root_end: 0,
            memo: HashMap::new(),
            dxf_floor: 0,
        };
        let mut r = Reader::from_str(&xml);
        let mut depth = 0usize;
        loop {
            let at = r.buffer_position() as usize;
            match r.read_event().map_err(|_| bad())? {
                Event::Start(e) => {
                    let name = e.local_name().as_ref().to_string();
                    if depth == 0 {
                        let full = e.name().as_ref().to_string();
                        out.pfx = full[..full.len() - name.len()].to_string();
                        depth = 1;
                        continue;
                    }
                    out.starts.entry(name.clone()).or_insert(at);
                    let list = match name.as_str() {
                        "fonts" => Some(&mut out.fonts),
                        "fills" => Some(&mut out.fills),
                        "borders" => Some(&mut out.borders),
                        "cellXfs" => Some(&mut out.xfs),
                        "dxfs" => Some(&mut out.dxfs),
                        _ => None,
                    };
                    let end = e.to_end().into_owned();
                    if name == "numFmts" {
                        let span = r.read_to_end(end.name()).map_err(|_| bad())?;
                        let inner = &xml[span.start as usize..span.end as usize];
                        let mut f = Reader::from_str(inner);
                        loop {
                            match f.read_event().map_err(|_| bad())? {
                                Event::Start(e) | Event::Empty(e)
                                    if e.local_name().as_ref() == "numFmt" =>
                                {
                                    if let (Some(id), Some(code)) = (
                                        attr(&e, "numFmtId").and_then(|v| v.parse().ok()),
                                        attr(&e, "formatCode"),
                                    ) {
                                        out.fmts.push((id, code));
                                    }
                                }
                                Event::Eof => break,
                                _ => {}
                            }
                        }
                        out.fmts_span = Some((at, r.buffer_position() as usize, false));
                    } else if let Some(list) = list {
                        let span = r.read_to_end(end.name()).map_err(|_| bad())?;
                        let inner = &xml[span.start as usize..span.end as usize];
                        list.items = items(inner).ok_or_else(bad)?;
                        list.span = Some((at, r.buffer_position() as usize, false));
                    } else {
                        r.read_to_end(end.name()).map_err(|_| bad())?;
                    }
                }
                Event::Empty(e) if depth == 1 => {
                    let name = e.local_name().as_ref().to_string();
                    out.starts.entry(name.clone()).or_insert(at);
                    let span = Some((at, r.buffer_position() as usize, true));
                    match name.as_str() {
                        "numFmts" => out.fmts_span = span,
                        "fonts" => out.fonts.span = span,
                        "fills" => out.fills.span = span,
                        "borders" => out.borders.span = span,
                        "cellXfs" => out.xfs.span = span,
                        "dxfs" => out.dxfs.span = span,
                        _ => {}
                    }
                }
                Event::End(_) if depth == 1 => {
                    out.root_end = at;
                    depth = 0;
                }
                Event::Eof => break,
                _ => {}
            }
        }
        if out.root_end == 0 {
            return Err(bad());
        }
        // 缺了的段先补上默认的第一条，格子里的 0 号才有着落。
        let p = out.pfx.clone();
        let defaults: [(&mut List, &[&str]); 4] = [
            (
                &mut out.fonts,
                &[r#"<font><sz val="11"/><name val="Calibri"/></font>"#],
            ),
            (
                &mut out.fills,
                &[
                    r#"<fill><patternFill patternType="none"/></fill>"#,
                    r#"<fill><patternFill patternType="gray125"/></fill>"#,
                ],
            ),
            (
                &mut out.borders,
                &[r#"<border><left/><right/><top/><bottom/><diagonal/></border>"#],
            ),
            (
                &mut out.xfs,
                &[r#"<xf numFmtId="0" fontId="0" fillId="0" borderId="0"/>"#],
            ),
        ];
        for (list, items) in defaults {
            list.read = list.items.len();
            for (i, n) in list.items.iter().enumerate() {
                list.canon.entry(n.canon()).or_insert(i as u32);
            }
            if list.items.is_empty() {
                for x in items {
                    let mut node = Node::parse(x).ok_or_else(bad)?;
                    prefixed(&mut node, &p);
                    list.intern(node);
                }
            }
        }
        out.dxfs.read = out.dxfs.items.len();
        for (i, n) in out.dxfs.items.iter().enumerate() {
            out.dxfs.canon.entry(n.canon()).or_insert(i as u32);
        }
        out.fmts_read = out.fmts.len();
        out.xml = xml;
        Ok(out)
    }

    /// 样式表根元素的前缀（新写的条目用同一个）。
    pub(super) fn prefix(&self) -> &str {
        &self.pfx
    }

    /// `dxfs` 里的第 `i` 条。
    pub(super) fn dxf(&self, i: u32) -> Option<&Node> {
        self.dxfs.items.get(i as usize)
    }

    /// 文件里别处指到的差异格式号（可能比 `dxfs` 的条数大：别的程序拼的文件）。
    pub(super) fn dxf_used(&mut self, ids: impl IntoIterator<Item = u32>) {
        if let Some(max) = ids.into_iter().max() {
            self.dxf_floor = self.dxf_floor.max(max as usize + 1);
        }
    }

    /// 一条差异格式的编号：一样的（原有的或这一批加过的）复用，没有就接在 `dxfs` 末尾。别处指着不存在的号时，
    /// 先补空的 `<dxf/>` 到那一号（空的 = 没有样子，和原来指空号一样），新的接在后面，不占别人指着的号。
    pub(super) fn add_dxf(&mut self, node: Node) -> u32 {
        if !self.dxfs.canon.contains_key(&node.canon()) {
            while self.dxfs.items.len() < self.dxf_floor {
                let Some(mut empty) = Node::parse("<dxf/>") else {
                    break;
                };
                prefixed(&mut empty, &self.pfx);
                let i = self.dxfs.items.len() as u32;
                self.dxfs.canon.entry(empty.canon()).or_insert(i);
                self.dxfs.items.push(empty);
            }
        }
        self.dxfs.intern(node)
    }

    /// 透视表的值字段用：格式码 → numFmtId（同 `fmt_id`）。
    pub(super) fn number_format(&mut self, code: &str) -> u32 {
        self.fmt_id(code)
    }

    /// 加了自定义格式。
    pub(super) fn added_formats(&self) -> bool {
        self.fmts.len() > self.fmts_read
    }

    /// 格式码 → numFmtId：已有的自定义格式同码的用它，再认内置的，都没有就新加一个（164 起不撞）。
    fn fmt_id(&mut self, code: &str) -> u32 {
        if let Some((id, _)) = self.fmts.iter().find(|(_, c)| c == code) {
            return *id;
        }
        let builtin = if code == "General" {
            Some(0)
        } else {
            BUILTIN.iter().find(|(_, c)| *c == code).map(|(id, _)| *id)
        };
        if let Some(id) = builtin
            && !self.fmts.iter().any(|(i, _)| *i == id)
        {
            return id;
        }
        let id = self
            .fmts
            .iter()
            .map(|(i, _)| *i + 1)
            .max()
            .unwrap_or(0)
            .max(164);
        self.fmts.push((id, code.to_string()));
        id
    }

    fn get_or_default(list: &List, id: Option<&str>) -> Node {
        let i = id.and_then(|v| v.parse::<usize>().ok()).unwrap_or(0);
        list.items
            .get(i)
            .or_else(|| list.items.first())
            .cloned()
            .expect("每段至少有一条")
    }

    /// 在样式 `base` 上叠加第 `op` 处的样子（`sides` 是这一格要画的边），交回新样式号。
    pub(super) fn restyle(&mut self, base: u32, op: usize, o: &Overlay, sides: u8) -> u32 {
        if let Some(&s) = self.memo.get(&(base, op, sides)) {
            return s;
        }
        let mut xf = self
            .xfs
            .items
            .get(base as usize)
            .cloned()
            .unwrap_or_else(|| self.xfs.items[0].clone());
        if let Some(code) = &o.fmt {
            let id = self.fmt_id(code);
            xf.set("numFmtId", &id.to_string());
            xf.set("applyNumberFormat", "1");
        }
        if o.touches_font() {
            let mut font = Self::get_or_default(&self.fonts, xf.get("fontId"));
            for (flag, name) in [(o.bold, "b"), (o.italic, "i")] {
                match flag {
                    Some(true) => {
                        if !font.kid(name).is_some_and(truthy) {
                            font.put(font.child(name), FONT_ORDER)
                        }
                    }
                    Some(false) => font.remove(name),
                    None => {}
                }
            }
            match o.underline {
                Some(true) => {
                    let on = font
                        .kid("u")
                        .is_some_and(|u| u.get("val").is_none_or(|v| v != "none"));
                    if !on {
                        font.put(font.child("u"), FONT_ORDER)
                    }
                }
                Some(false) => font.remove("u"),
                None => {}
            }
            if let Some(size) = o.size {
                let mut sz = font.child("sz");
                sz.set("val", &size.to_string());
                font.put(sz, FONT_ORDER);
            }
            match o.color.as_deref() {
                Some("") => font.remove("color"),
                Some(rgb) => {
                    let mut c = font.child("color");
                    c.set("rgb", rgb);
                    font.put(c, FONT_ORDER);
                }
                None => {}
            }
            let id = self.fonts.intern(font);
            xf.set("fontId", &id.to_string());
            xf.set("applyFont", "1");
        }
        if let Some(rgb) = &o.fill {
            let p = &self.pfx;
            let fill = if rgb.is_empty() {
                format!(r#"<{p}fill><{p}patternFill patternType="none"/></{p}fill>"#)
            } else {
                format!(
                    r#"<{p}fill><{p}patternFill patternType="solid"><{p}fgColor rgb="{rgb}"/><{p}bgColor indexed="64"/></{p}patternFill></{p}fill>"#
                )
            };
            let id = self.fills.intern(Node::parse(&fill).expect("自己写的 XML"));
            xf.set("fillId", &id.to_string());
            xf.set("applyFill", "1");
        }
        if let Some(clear) = o.border_clears() {
            let mut border = if clear {
                let p = &self.pfx;
                Node::parse(&format!(
                    "<{p}border><{p}left/><{p}right/><{p}top/><{p}bottom/><{p}diagonal/></{p}border>"
                ))
                .expect("自己写的 XML")
            } else {
                Self::get_or_default(&self.borders, xf.get("borderId"))
            };
            for (bit, side, old) in [
                (SIDE_LEFT, "left", "start"),
                (SIDE_RIGHT, "right", "end"),
                (SIDE_TOP, "top", ""),
                (SIDE_BOTTOM, "bottom", ""),
            ] {
                if sides & bit != 0 {
                    if !old.is_empty() {
                        border.remove(old);
                    }
                    let mut line = border.child(side);
                    line.set("style", "thin");
                    let mut color = border.child("color");
                    color.set("indexed", "64");
                    line.kids.push(crate::xml::tree::Kid::El(color));
                    border.put(line, BORDER_ORDER);
                }
            }
            let id = self.borders.intern(border);
            xf.set("borderId", &id.to_string());
            xf.set("applyBorder", "1");
        }
        if o.align.is_some() || o.valign.is_some() || o.wrap.is_some() {
            let mut a = xf
                .kid("alignment")
                .cloned()
                .unwrap_or_else(|| xf.child("alignment"));
            if let Some(h) = &o.align {
                a.set("horizontal", h);
            }
            if let Some(v) = &o.valign {
                a.set("vertical", v);
            }
            match o.wrap {
                Some(true) => a.set("wrapText", "1"),
                Some(false) => a.unset("wrapText"),
                None => {}
            }
            if a.attrs.is_empty() && a.kids.is_empty() {
                xf.remove("alignment");
            } else {
                xf.put(a, XF_ORDER);
            }
            xf.set("applyAlignment", "1");
        }
        let s = self.xfs.intern(xf);
        self.memo.insert((base, op, sides), s);
        s
    }

    pub(super) fn changed(&self) -> bool {
        self.created
            || self.fmts.len() > self.fmts_read
            || [
                &self.fonts,
                &self.fills,
                &self.borders,
                &self.xfs,
                &self.dxfs,
            ]
            .iter()
            .any(|l| l.added())
    }

    /// 写回：只动加了条目的段（接在末尾、改 `count`），缺的段插在该在的位置。
    pub(super) fn xml(&self) -> String {
        let p = &self.pfx;
        // (开始, 结束, 新内容)
        let mut edits: Vec<(usize, usize, String)> = vec![];
        let mut section =
            |name: &str, span: Option<(usize, usize, bool)>, new_items: String, count: usize| {
                match span {
                    Some((start, end, false)) => {
                        let text = &self.xml[start..end];
                        let close = text.rfind("</").unwrap_or(text.len());
                        let mut body = format!("{}{new_items}{}", &text[..close], &text[close..]);
                        with_count(&mut body, count);
                        edits.push((start, end, body));
                    }
                    Some((start, end, true)) => {
                        let text = self.xml[start..end].trim_end_matches("/>").trim_end();
                        let mut body = format!("{text}>{new_items}</{p}{name}>");
                        with_count(&mut body, count);
                        edits.push((start, end, body));
                    }
                    None => {
                        // 插在后面第一个已有的段前面
                        let later = ORDER
                            .iter()
                            .skip_while(|n| **n != name)
                            .skip(1)
                            .find_map(|n| self.starts.get(*n).copied())
                            .unwrap_or(self.root_end);
                        edits.push((
                            later,
                            later,
                            format!("<{p}{name} count=\"{count}\">{new_items}</{p}{name}>"),
                        ));
                    }
                }
            };
        if self.fmts.len() > self.fmts_read {
            let added: String = self.fmts[self.fmts_read..]
                .iter()
                .map(|(id, code)| {
                    format!(
                        "<{p}numFmt numFmtId=\"{id}\" formatCode=\"{}\"/>",
                        esc_attr(code)
                    )
                })
                .collect();
            section("numFmts", self.fmts_span, added, self.fmts.len());
        }
        for list in [
            &self.fonts,
            &self.fills,
            &self.borders,
            &self.xfs,
            &self.dxfs,
        ] {
            if list.added() {
                let added: String = list.items[list.read..].iter().map(Node::xml).collect();
                section(list.section, list.span, added, list.items.len());
            }
        }
        edits.sort_by_key(|e| (e.0, e.1));
        let mut out = String::with_capacity(self.xml.len() + 1024);
        let mut at = 0;
        for (start, end, text) in edits {
            out.push_str(&self.xml[at..start]);
            out.push_str(&text);
            at = end;
        }
        out.push_str(&self.xml[at..]);
        out
    }
}

/// 一段里的每个子元素。
fn items(inner: &str) -> Option<Vec<Node>> {
    let mut r = Reader::from_str(inner);
    let mut out = vec![];
    loop {
        let at = r.buffer_position() as usize;
        match r.read_event().ok()? {
            Event::Start(e) => {
                let end = e.to_end().into_owned();
                r.read_to_end(end.name()).ok()?;
                out.push(Node::parse(&inner[at..r.buffer_position() as usize])?);
            }
            Event::Empty(_) => out.push(Node::parse(&inner[at..r.buffer_position() as usize])?),
            Event::Eof => return Some(out),
            _ => {}
        }
    }
}

/// `b`、`i` 这类开关：没写 val 或 val 不是 0 / false。
fn truthy(n: &Node) -> bool {
    !matches!(n.get("val"), Some("0" | "false"))
}

fn prefixed(n: &mut Node, p: &str) {
    n.name = format!("{p}{}", n.local());
    for k in &mut n.kids {
        if let crate::xml::tree::Kid::El(c) = k {
            prefixed(c, p);
        }
    }
}

/// 改开始标签里的 `count`（没有就加上）：按元素改属性，单引号、双引号、别的属性里的 `count="` 都不会认错。
fn with_count(body: &mut String, count: usize) {
    let mut quote = None;
    let Some(end) = body.char_indices().find_map(|(i, c)| match (quote, c) {
        (None, '"' | '\'') => {
            quote = Some(c);
            None
        }
        (Some(q), c) if c == q => {
            quote = None;
            None
        }
        (None, '>') => Some(i),
        _ => None,
    }) else {
        return;
    };
    let tag = &body[..=end];
    if let Some(now) = super::objects::retag(tag, "count", Some(&count.to_string())) {
        body.replace_range(..=end, &now);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn overlay() -> Overlay {
        Overlay::default()
    }

    #[test]
    fn adds_once_and_reuses() {
        let xml = r#"<styleSheet xmlns="m"><numFmts count="1"><numFmt numFmtId="164" formatCode="yyyy&quot;年&quot;"/></numFmts><fonts count="1"><font><sz val="12"/></font></fonts><fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills><borders count="1"><border/></borders><cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs><cellXfs count="2"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"><alignment horizontal="center"/></xf></cellXfs><dxfs count="1"><dxf><font><b/></font></dxf></dxfs></styleSheet>"#;
        let mut s = StyleSheet::parse(Some(xml.into())).unwrap();
        let bold = Overlay {
            bold: Some(true),
            fmt: Some("0.0%".into()),
            ..overlay()
        };
        let a = s.restyle(1, 0, &bold, 0);
        let b = s.restyle(1, 1, &bold, 0);
        assert_eq!((a, b), (2, 2));
        // 内置的码认回内置号；已有的自定义码用原来的号
        let pct = Overlay {
            fmt: Some("0%".into()),
            ..overlay()
        };
        let c = s.restyle(0, 2, &pct, 0);
        let year = Overlay {
            fmt: Some("yyyy\"年\"".into()),
            ..overlay()
        };
        let d = s.restyle(0, 3, &year, 0);
        let out = s.xml();
        assert!(out.contains(r#"<numFmts count="2">"#), "{out}");
        assert!(out.contains(r#"<numFmt numFmtId="165" formatCode="0.0%"/>"#));
        assert!(out.contains(
            r#"<fonts count="2"><font><sz val="12"/></font><font><b/><sz val="12"/></font></fonts>"#
        ));
        assert!(out.contains(r#"<cellXfs count="5">"#), "{out}");
        assert!(out.contains(r#"<xf numFmtId="9" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/>"#));
        assert!(out.contains(r#"<xf numFmtId="164" fontId="0""#));
        assert_eq!((c, d), (3, 4));
        // dxfs 里的 font 不算
        assert!(out.contains(r#"<dxfs count="1"><dxf><font><b/></font></dxf></dxfs>"#));
    }

    #[test]
    fn counts_are_set_on_the_element() {
        let mut body = "<fonts count='2' x14ac:knownFonts=\"1\"><font/></fonts>".to_string();
        with_count(&mut body, 3);
        assert_eq!(
            body,
            "<fonts count=\"3\" x14ac:knownFonts=\"1\"><font/></fonts>"
        );
        let mut body = "<dxfs><dxf/></dxfs>".to_string();
        with_count(&mut body, 1);
        assert_eq!(body, "<dxfs count=\"1\"><dxf/></dxfs>");
        let mut body = "<x:dxfs a=\"x>y count=&quot;9&quot;\"><x:dxf/></x:dxfs>".to_string();
        with_count(&mut body, 1);
        assert_eq!(
            body,
            "<x:dxfs a=\"x>y count=&quot;9&quot;\" count=\"1\"><x:dxf/></x:dxfs>"
        );
    }

    #[test]
    fn missing_sections_go_where_they_belong() {
        let xml = r#"<x:styleSheet xmlns:x="m"><x:fonts count="1"><x:font/></x:fonts><x:cellXfs count="1"><x:xf numFmtId="0" fontId="0"/></x:cellXfs></x:styleSheet>"#;
        let mut s = StyleSheet::parse(Some(xml.into())).unwrap();
        let o = Overlay {
            fill: Some("FFFF0000".into()),
            border: Some(super::super::Border::All),
            fmt: Some("0.0".into()),
            ..overlay()
        };
        s.restyle(0, 0, &o, 15);
        let out = s.xml();
        let at = |t: &str| out.find(t).unwrap_or_else(|| panic!("{t} 不在 {out}"));
        assert!(at("<x:numFmts") < at("<x:fonts"));
        assert!(at("<x:fonts") < at("<x:fills"));
        assert!(at("<x:fills") < at("<x:borders"));
        assert!(at("<x:borders") < at("<x:cellXfs"));
        assert!(out.contains(r#"<x:fgColor rgb="FFFF0000"/>"#));
        assert!(out.contains(r#"<x:left style="thin"><x:color indexed="64"/></x:left>"#));
    }

    #[test]
    fn a_workbook_without_styles_gets_the_minimal_sheet() {
        let mut s = StyleSheet::parse(None).unwrap();
        assert!(s.created && s.changed());
        let o = Overlay {
            bold: Some(true),
            ..overlay()
        };
        assert_eq!(s.restyle(0, 0, &o, 0), 1);
        let out = s.xml();
        assert!(out.contains(r#"<cellXfs count="2">"#));
        assert!(out.contains(r#"<font><b/><sz val="11"/>"#));
    }
}
