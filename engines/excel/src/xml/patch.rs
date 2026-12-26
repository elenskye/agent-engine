//! 小元素树（图表用，按位置打补丁）：记下每个元素在原文里的位置（开始、内容、结束），改的时候按位置换掉一段，别的字节不动。
use super::unescape_raw;
use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};
use std::sync::Arc;

#[derive(Debug, Clone)]
pub(crate) struct El {
    /// 带前缀的名字（`c:ser`）。
    pub name: String,
    pub attrs: Vec<(String, String)>,
    /// 整个元素：`start..end`；内容：`inner..inner_end`（空元素两者都在 `end`）。
    pub start: usize,
    pub inner: usize,
    pub inner_end: usize,
    pub end: usize,
    pub empty: bool,
    pub children: Vec<El>,
    /// 图表解析时的命名空间和在此处生效的声明；别的 XML 不用这两项。没有新声明的和父节点共用一份：
    /// 十万个点的图一个点就是两个节点。
    pub namespace: Option<Arc<str>>,
    pub bindings: Arc<Vec<(String, String)>>,
}

fn local_of(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

impl El {
    pub fn local(&self) -> &str {
        let local = local_of(&self.name);
        match self.namespace.as_deref() {
            None => local,
            Some(crate::pkg::C_NS) if !drawing_name(local) && !chart_extension_name(local) => local,
            Some(crate::pkg::A_NS) if drawing_name(local) => local,
            Some("http://schemas.microsoft.com/office/drawing/2012/chart") if local == "ser" => {
                "filteredSer"
            }
            Some("http://schemas.microsoft.com/office/drawing/2012/chart")
                if chart_extension_name(local) || local == "f" =>
            {
                local
            }
            _ => "",
        }
    }

    /// 前缀（带冒号，没有是空串）。
    pub fn prefix(&self) -> &str {
        &self.name[..self.name.len() - local_of(&self.name).len()]
    }

    /// 属性（按本地名）。
    pub fn attr(&self, key: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| {
                if self.namespace.is_some() {
                    k == key
                } else {
                    local_of(k) == key && !k.starts_with("xmlns")
                }
            })
            .map(|(_, v)| v.as_str())
    }

    pub fn child(&self, local: &str) -> Option<&El> {
        self.children.iter().find(|c| c.local() == local)
    }

    pub fn kids<'a>(&'a self, local: &'a str) -> impl Iterator<Item = &'a El> + 'a {
        self.children.iter().filter(move |c| c.local() == local)
    }

    /// 按路径往下找（本地名）。
    pub fn path(&self, locals: &[&str]) -> Option<&El> {
        let mut at = self;
        for l in locals {
            at = at.child(l)?;
        }
        Some(at)
    }

    /// 所有叫 `local` 的后代（先序）。
    pub fn all<'a>(&'a self, local: &str, out: &mut Vec<&'a El>) {
        for c in &self.children {
            if c.local() == local {
                out.push(c);
            }
            c.all(local, out);
        }
    }

    /// 元素里的文字（反转义；子元素的字连起来）。
    pub fn text(&self, xml: &str) -> String {
        if self.empty {
            return String::new();
        }
        let mut r = Reader::from_str(&xml[self.inner..self.inner_end]);
        let mut out = String::new();
        loop {
            match r.read_event() {
                Ok(Event::Text(t)) => out.push_str(&unescape_raw(&t)),
                Ok(Event::GeneralRef(t)) => out.push_str(&unescape_raw(&format!("&{};", &*t))),
                Ok(Event::CData(t)) => out.push_str(&t),
                Ok(Event::Eof) | Err(_) => break,
                _ => {}
            }
        }
        out
    }

    /// 新的直属元素 `local` 照 `order` 的先后该插在哪：排在它前面的已有元素里最后一个的后面；一个都没有就插在
    /// 最前面。认不出的元素（不在 `order` 里）不算。同名的已有元素算在前面（插在它们后面）。
    pub fn place(&self, local: &str, order: &[&str]) -> usize {
        let rank = |n: &str| order.iter().position(|o| *o == n);
        let Some(mine) = rank(local) else {
            return self.inner_end;
        };
        self.children
            .iter()
            .filter(|c| rank(c.local()).is_some_and(|r| r <= mine))
            .map(|c| c.end)
            .max()
            .unwrap_or(self.inner)
    }

    /// 开始标签的原文（空元素是整段）。
    pub fn tag<'a>(&self, xml: &'a str) -> &'a str {
        if self.empty {
            &xml[self.start..self.end]
        } else {
            &xml[self.start..self.inner]
        }
    }

    /// 原文里的整段。
    pub fn raw<'a>(&self, xml: &'a str) -> &'a str {
        &xml[self.start..self.end]
    }

    /// 命名空间 `uri` 在这个元素上声明的前缀（带冒号；默认命名空间是空串）。
    pub fn prefix_for(&self, uri: &str) -> Option<String> {
        let attrs = if self.namespace.is_some() {
            &*self.bindings
        } else {
            &self.attrs
        };
        attrs.iter().find_map(|(k, v)| {
            (v == uri).then(|| {
                k.strip_prefix("xmlns:")
                    .map(|p| format!("{p}:"))
                    .or_else(|| (k == "xmlns").then(String::new))
            })?
        })
    }
}

fn attrs_of(e: &BytesStart) -> Vec<(String, String)> {
    e.attributes()
        .flatten()
        .map(|a| {
            let k = AsRef::<str>::as_ref(&a.key).to_string();
            let v = unescape_raw(&a.value);
            (k, v)
        })
        .collect()
}

/// 解析整段 XML，交回根元素；读不懂交 `None`。
pub(crate) fn parse(xml: &str) -> Option<El> {
    let mut r = Reader::from_str(xml);
    let mut stack: Vec<El> = vec![];
    let mut root = None;
    loop {
        let at = r.buffer_position() as usize;
        match r.read_event().ok()? {
            Event::Start(e) => {
                let pos = r.buffer_position() as usize;
                stack.push(El {
                    name: AsRef::<str>::as_ref(&e.name()).to_string(),
                    attrs: attrs_of(&e),
                    start: at,
                    inner: pos,
                    inner_end: pos,
                    end: pos,
                    empty: false,
                    children: vec![],
                    namespace: None,
                    bindings: Arc::default(),
                });
            }
            Event::Empty(e) => {
                let pos = r.buffer_position() as usize;
                let el = El {
                    name: AsRef::<str>::as_ref(&e.name()).to_string(),
                    attrs: attrs_of(&e),
                    start: at,
                    inner: pos,
                    inner_end: pos,
                    end: pos,
                    empty: true,
                    children: vec![],
                    namespace: None,
                    bindings: Arc::default(),
                };
                match stack.last_mut() {
                    Some(p) => p.children.push(el),
                    None => root = Some(el),
                }
            }
            Event::End(_) => {
                let mut el = stack.pop()?;
                el.inner_end = at;
                el.end = r.buffer_position() as usize;
                match stack.last_mut() {
                    Some(p) => p.children.push(el),
                    None => root = Some(el),
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    if !stack.is_empty() {
        return None;
    }
    let mut root = root?;
    // 根自己属于图表命名空间才算：新式图表（ChartEx）的根可能只是顺带声明了它。
    let own = match root.prefix().strip_suffix(':') {
        Some(p) => format!("xmlns:{p}"),
        None => "xmlns".into(),
    };
    if local_of(&root.name) == "chartSpace"
        && root
            .attrs
            .iter()
            .any(|(k, v)| *k == own && v == crate::pkg::C_NS)
    {
        resolve_chart(&mut root, &Arc::default());
    }
    Some(root)
}

/// 图表的一段仍在原图的命名空间作用域里。
pub(crate) fn chart_fragment(xml: &str, scope: &El) -> Option<El> {
    let mut root = parse(xml)?;
    if scope.namespace.is_some() {
        resolve_chart(&mut root, &scope.bindings);
    }
    Some(root)
}

fn resolve_chart(el: &mut El, inherited: &Arc<Vec<(String, String)>>) {
    let mut bindings = inherited.clone();
    for (k, v) in &el.attrs {
        if k == "xmlns" || k.starts_with("xmlns:") {
            let bindings = Arc::make_mut(&mut bindings);
            bindings.retain(|(n, _)| n != k);
            bindings.insert(0, (k.clone(), v.clone()));
        }
    }
    let key = el
        .name
        .split_once(':')
        .map_or("xmlns".into(), |(p, _)| format!("xmlns:{p}"));
    el.namespace = Some(
        bindings
            .iter()
            .find(|(k, _)| k == &key)
            .map_or("".into(), |(_, v)| v.as_str().into()),
    );
    for child in &mut el.children {
        resolve_chart(child, &bindings);
    }
    el.bindings = bindings;
}

fn chart_extension_name(local: &str) -> bool {
    matches!(local, "fullRef" | "datalabelsRange")
        || (local.starts_with("filtered") && local.ends_with("Series"))
}

// 图表里会读写的 DrawingML 名称；其余图表名称属于 chart URI。
fn drawing_name(local: &str) -> bool {
    matches!(
        local,
        "bodyPr"
            | "lstStyle"
            | "p"
            | "pPr"
            | "r"
            | "rPr"
            | "t"
            | "defRPr"
            | "endParaRPr"
            | "latin"
            | "ea"
            | "cs"
            | "ln"
            | "noFill"
            | "solidFill"
            | "gradFill"
            | "blipFill"
            | "pattFill"
            | "grpFill"
            | "srgbClr"
            | "schemeClr"
            | "lumMod"
            | "lumOff"
            | "xfrm"
            | "custGeom"
            | "prstGeom"
            | "effectLst"
            | "effectDag"
            | "scene3d"
            | "sp3d"
            | "prstDash"
            | "custDash"
            | "round"
            | "bevel"
            | "miter"
            | "headEnd"
            | "tailEnd"
    )
}

/// 只解析根元素和它的直接子元素（子元素里面跳过不看），给很大的表 XML 用。
pub(crate) fn shallow(xml: &str) -> Option<El> {
    let mut r = Reader::from_str(xml);
    let mut root: Option<El> = None;
    loop {
        let at = r.buffer_position() as usize;
        match r.read_event().ok()? {
            Event::Start(e) => {
                let pos = r.buffer_position() as usize;
                let mut el = El {
                    name: AsRef::<str>::as_ref(&e.name()).to_string(),
                    attrs: attrs_of(&e),
                    start: at,
                    inner: pos,
                    inner_end: pos,
                    end: pos,
                    empty: false,
                    children: vec![],
                    namespace: None,
                    bindings: Arc::default(),
                };
                match root.as_mut() {
                    None => root = Some(el),
                    Some(p) => {
                        let end = e.to_end().into_owned();
                        let span = r.read_to_end(end.name()).ok()?;
                        el.inner_end = span.end as usize;
                        el.end = r.buffer_position() as usize;
                        p.children.push(el);
                    }
                }
            }
            Event::Empty(e) => {
                let pos = r.buffer_position() as usize;
                let el = El {
                    name: AsRef::<str>::as_ref(&e.name()).to_string(),
                    attrs: attrs_of(&e),
                    start: at,
                    inner: pos,
                    inner_end: pos,
                    end: pos,
                    empty: true,
                    children: vec![],
                    namespace: None,
                    bindings: Arc::default(),
                };
                match root.as_mut() {
                    None => return Some(el),
                    Some(p) => p.children.push(el),
                }
            }
            Event::End(_) => {
                let mut el = root?;
                el.inner_end = at;
                el.end = r.buffer_position() as usize;
                return Some(el);
            }
            Event::Eof => return None,
            _ => {}
        }
    }
}

/// 一组「把 `start..end` 换成 `text`」，一次做完（不重叠，按位置从后往前换）。
#[derive(Debug, Default)]
pub(crate) struct Patches(Vec<(usize, usize, String)>);

impl Patches {
    pub fn put(&mut self, start: usize, end: usize, text: impl Into<String>) {
        self.0.push((start, end, text.into()));
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    /// 换好的全文；有重叠的交 `None`。
    pub fn apply(mut self, xml: &str) -> Option<String> {
        self.0.sort_by_key(|(s, e, _)| (*s, *e));
        for w in self.0.windows(2) {
            if w[1].0 < w[0].1 {
                return None;
            }
        }
        let mut out = String::with_capacity(xml.len() + 256);
        let mut at = 0;
        for (s, e, t) in &self.0 {
            out.push_str(&xml[at..*s]);
            out.push_str(t);
            at = *e;
        }
        out.push_str(&xml[at..]);
        Some(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spans_and_patches() {
        let xml = r#"<c:a xmlns:c="u"><c:b v="1">x &amp; <c:i/>y</c:b><c:b/></c:a>"#;
        let root = parse(xml).unwrap();
        assert_eq!(root.local(), "a");
        assert_eq!(root.prefix(), "c:");
        assert_eq!(root.prefix_for("u").as_deref(), Some("c:"));
        let b = root.child("b").unwrap();
        assert_eq!((b.attr("v"), b.text(xml)), (Some("1"), "x & y".into()));
        assert_eq!(root.kids("b").count(), 2);
        let mut p = Patches::default();
        p.put(b.start, b.end, "<c:z/>");
        assert_eq!(
            p.apply(xml).unwrap(),
            r#"<c:a xmlns:c="u"><c:z/><c:b/></c:a>"#
        );
        assert!(parse("<a><b></a>").is_none());
        let top = shallow(xml).unwrap();
        assert_eq!(top.children.len(), 2);
        assert!(top.children[0].children.is_empty());
        assert_eq!(
            top.children[0].raw(xml),
            r#"<c:b v="1">x &amp; <c:i/>y</c:b>"#
        );
        assert_eq!(
            &xml[top.children[0].inner..top.children[0].inner_end],
            "x &amp; <c:i/>y"
        );
    }
}
