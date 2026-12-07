//! 读用的小元素树（概况列条件格式、数据验证、备注这些用）：本地名、反转义过的属性和字，整棵读进来、不写回。

use crate::xml::{esc, unescape_text};
use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};
use std::io::BufRead;

/// 读用的小元素树：本地名（不带前缀）、反转义过的属性和字。
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct El {
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub text: String,
    pub kids: Vec<El>,
}

impl El {
    pub(crate) fn of(e: &BytesStart) -> El {
        let name = e.local_name();
        El {
            name: AsRef::<str>::as_ref(&name).to_string(),
            attrs: e
                .attributes()
                .with_checks(false)
                .flatten()
                .map(|a| {
                    let key = AsRef::<str>::as_ref(&a.key.local_name()).to_string();
                    let value =
                        crate::xml::attr_value(&a.value).unwrap_or_else(|| a.value.to_string());
                    (key, value)
                })
                .collect(),
            text: String::new(),
            kids: vec![],
        }
    }

    /// 解析一段 XML 的根元素。
    pub(crate) fn parse(xml: &str) -> Option<El> {
        let mut r = Reader::from_str(xml);
        let mut buf = vec![];
        loop {
            buf.clear();
            match r.read_event_into(&mut buf).ok()? {
                Event::Start(e) => {
                    let e = e.into_owned();
                    return capture(&mut r, &e).ok();
                }
                Event::Empty(e) => return Some(El::of(&e)),
                Event::Eof => return None,
                _ => {}
            }
        }
    }

    pub(crate) fn attr(&self, key: &str) -> Option<&str> {
        self.attrs
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v.as_str())
    }

    pub(crate) fn flag(&self, key: &str) -> Option<bool> {
        self.attr(key).map(|v| matches!(v, "1" | "true"))
    }

    pub(crate) fn kid(&self, name: &str) -> Option<&El> {
        self.kids.iter().find(|k| k.name == name)
    }

    pub(crate) fn all<'a>(&'a self, name: &'a str) -> impl Iterator<Item = &'a El> + 'a {
        self.kids.iter().filter(move |k| k.name == name)
    }

    /// 公式的字：主命名空间的直接写字，x14 的包在 `xm:f` 里。
    pub(crate) fn formula(&self) -> String {
        self.kid("f")
            .map_or_else(|| self.text.clone(), |f| f.text.clone())
    }
}

/// 读完 `start` 这个元素（`start` 已经读过了），交回整棵树。
pub(crate) fn capture<R: BufRead>(
    r: &mut Reader<R>,
    start: &BytesStart,
) -> Result<El, quick_xml::Error> {
    let mut stack = vec![El::of(start)];
    let mut buf = vec![];
    loop {
        buf.clear();
        match r.read_event_into(&mut buf)? {
            Event::Start(e) => stack.push(El::of(&e)),
            Event::Empty(e) => {
                let el = El::of(&e);
                if let Some(top) = stack.last_mut() {
                    top.kids.push(el);
                }
            }
            Event::End(_) => {
                let Some(mut el) = stack.pop() else {
                    return Err(unclosed());
                };
                el.text = unescape_text(&el.text);
                match stack.last_mut() {
                    Some(parent) => parent.kids.push(el),
                    None => return Ok(el),
                }
            }
            Event::Text(t) => {
                if let Some(top) = stack.last_mut() {
                    top.text.push_str(&t);
                }
            }
            Event::GeneralRef(g) => {
                if let Some(top) = stack.last_mut() {
                    top.text.push('&');
                    top.text.push_str(&g);
                    top.text.push(';');
                }
            }
            Event::CData(c) => {
                if let Some(top) = stack.last_mut() {
                    top.text.push_str(&esc(&c));
                }
            }
            Event::Eof => return Err(unclosed()),
            _ => {}
        }
    }
}

fn unclosed() -> quick_xml::Error {
    quick_xml::Error::Syntax(quick_xml::errors::SyntaxError::UnclosedTag)
}
