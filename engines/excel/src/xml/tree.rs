//! 小元素树（设格式用，整棵重写）：样式表里的一个 `font`、`fill`、`border`、`xf`，或一个 `sheetView`。属性值留原样（转义过的），
//! 没动的子元素写回时照原样。
use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Kid {
    El(Node),
    /// 字、注释这类，原样。
    Raw(String),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Node {
    /// 带前缀的名字（`x:font`）。
    pub(crate) name: String,
    /// 属性：名字（带前缀）、转义过的值。
    pub(crate) attrs: Vec<(String, String)>,
    pub(crate) kids: Vec<Kid>,
}

/// 开始标签的属性，值留转义过的写法（单引号里的 `"` 换成 `&quot;`）。
pub(crate) fn raw_attrs(e: &BytesStart) -> Vec<(String, String)> {
    e.attributes()
        .with_checks(false)
        .flatten()
        .map(|a| (a.key.as_ref().to_string(), a.value.replace('"', "&quot;")))
        .collect()
}

fn local(name: &str) -> &str {
    name.rsplit(':').next().unwrap_or(name)
}

impl Node {
    pub(crate) fn new(name: &str) -> Node {
        Node {
            name: name.into(),
            attrs: vec![],
            kids: vec![],
        }
    }

    /// 解析一段只有一个根元素的 XML。
    pub(crate) fn parse(xml: &str) -> Option<Node> {
        let mut r = Reader::from_str(xml);
        let mut stack: Vec<Node> = vec![];
        loop {
            let at = r.buffer_position() as usize;
            match r.read_event().ok()? {
                Event::Start(e) => stack.push(Node {
                    name: e.name().as_ref().to_string(),
                    attrs: raw_attrs(&e),
                    kids: vec![],
                }),
                Event::Empty(e) => {
                    let node = Node {
                        name: e.name().as_ref().to_string(),
                        attrs: raw_attrs(&e),
                        kids: vec![],
                    };
                    match stack.last_mut() {
                        Some(parent) => parent.kids.push(Kid::El(node)),
                        None => return Some(node),
                    }
                }
                Event::End(_) => {
                    let node = stack.pop()?;
                    match stack.last_mut() {
                        Some(parent) => parent.kids.push(Kid::El(node)),
                        None => return Some(node),
                    }
                }
                Event::Eof => return None,
                _ => {
                    if let Some(parent) = stack.last_mut() {
                        let raw = &xml[at..r.buffer_position() as usize];
                        if !raw.trim().is_empty() {
                            parent.kids.push(Kid::Raw(raw.to_string()));
                        }
                    }
                }
            }
        }
    }

    pub(crate) fn local(&self) -> &str {
        local(&self.name)
    }

    /// 前缀（带冒号，没有是空串）。
    pub(crate) fn prefix(&self) -> &str {
        &self.name[..self.name.len() - self.local().len()]
    }

    pub(crate) fn get(&self, key: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| local(k) == key)
            .map(|(_, v)| v.as_str())
    }

    /// 改或加一个属性（`value` 要已转义）。
    pub(crate) fn set(&mut self, key: &str, value: &str) {
        match self.attrs.iter_mut().find(|(k, _)| local(k) == key) {
            Some((_, v)) => *v = value.to_string(),
            None => self.attrs.push((key.into(), value.into())),
        }
    }

    pub(crate) fn unset(&mut self, key: &str) {
        self.attrs.retain(|(k, _)| local(k) != key);
    }

    pub(crate) fn kid(&self, name: &str) -> Option<&Node> {
        self.kids.iter().find_map(|k| match k {
            Kid::El(n) if n.local() == name => Some(n),
            _ => None,
        })
    }

    pub(crate) fn remove(&mut self, name: &str) {
        self.kids
            .retain(|k| !matches!(k, Kid::El(n) if n.local() == name));
    }

    /// 放进一个子元素，按 `order` 里的先后排（不在 `order` 里的排在最后，彼此照旧）。
    pub(crate) fn put(&mut self, node: Node, order: &[&str]) {
        self.remove(node.local());
        self.kids.push(Kid::El(node));
        let rank = |k: &Kid| match k {
            Kid::El(n) => order
                .iter()
                .position(|o| *o == n.local())
                .unwrap_or(order.len()),
            Kid::Raw(_) => order.len(),
        };
        self.kids.sort_by_key(rank);
    }

    /// 同一前缀的新元素。
    pub(crate) fn child(&self, local: &str) -> Node {
        Node::new(&format!("{}{local}", self.prefix()))
    }

    pub(crate) fn xml(&self) -> String {
        let mut out = format!("<{}", self.name);
        for (k, v) in &self.attrs {
            out.push_str(&format!(" {k}=\"{v}\""));
        }
        if self.kids.is_empty() {
            out.push_str("/>");
            return out;
        }
        out.push('>');
        for k in &self.kids {
            match k {
                Kid::El(n) => out.push_str(&n.xml()),
                Kid::Raw(s) => out.push_str(s),
            }
        }
        out.push_str(&format!("</{}>", self.name));
        out
    }

    /// 比较用的写法：本地名、属性按名字排、子元素照顺序。前缀、属性先后不同的算一样。
    pub(crate) fn canon(&self) -> String {
        let mut attrs: Vec<(&str, &str)> = self
            .attrs
            .iter()
            .filter(|(k, _)| !k.starts_with("xmlns"))
            .map(|(k, v)| (local(k), v.as_str()))
            .collect();
        attrs.sort_unstable();
        let mut out = format!("<{}", self.local());
        for (k, v) in attrs {
            out.push_str(&format!(" {k}={v:?}"));
        }
        out.push('>');
        for k in &self.kids {
            match k {
                Kid::El(n) => out.push_str(&n.canon()),
                Kid::Raw(s) => out.push_str(s.trim()),
            }
        }
        out.push_str("</>");
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn round_trips_and_compares_loosely() {
        let xml = r#"<x:font><x:b/><x:sz val="11"/><x:name val='A"B'/></x:font>"#;
        let mut n = Node::parse(xml).unwrap();
        assert_eq!(n.prefix(), "x:");
        assert_eq!(n.kid("sz").unwrap().get("val"), Some("11"));
        assert_eq!(n.kid("name").unwrap().get("val"), Some("A&quot;B"));
        let mut i = n.child("i");
        i.set("val", "1");
        n.put(i, &["b", "i", "sz", "name"]);
        assert_eq!(
            n.xml(),
            r#"<x:font><x:b/><x:i val="1"/><x:sz val="11"/><x:name val="A&quot;B"/></x:font>"#
        );
        let a = Node::parse(r#"<xf b="1" a="2"/>"#).unwrap();
        let b = Node::parse(r#"<s:xf a="2" b="1"></s:xf>"#).unwrap();
        assert_eq!(a.canon(), b.canon());
    }
}
