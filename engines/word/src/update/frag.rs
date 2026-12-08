//! 从 Word 存的文件里取出来的一截 XML，改成能放进原件的写法：前缀照原件（原件没声明、Word 标成可忽略的元素和属性去掉），
//! 样式按名字换成原件的 id（原件没有的样式照 Word 的补进原件），`w14:paraId` 这类 id 去掉（免得和原件重），
//! Word 自己的书签、批注范围这类标记去掉（原件的另外放回），书签名按 `renames` 换。碰到搬不了的（关系引用、
//! 图片、脚注引用、修订、编号）交回原因。分节属性（`w:sectPr`）换回原件的那一份。

use std::collections::{BTreeMap, HashMap};

use quick_xml::Reader;
use quick_xml::events::Event;

use super::scan::Scan;
use crate::xml::{escape_attr, unescape};
use crate::{NS_R, NS_W};

const NS_W14: &str = "http://schemas.microsoft.com/office/word/2010/wordml";

/// 两边的样式：Word 的 id → 原件的 id（按名字对，原件没有的照 Word 的补）
#[derive(Default)]
pub(crate) struct Styles {
    /// 原件：小写的名字 → id
    o_by_name: HashMap<String, String>,
    o_ids: Vec<String>,
    /// Word：id → (名字, 整个 w:style 元素)
    w_by_id: HashMap<String, (String, String)>,
    memo: BTreeMap<String, Option<String>>,
    /// 要补进原件的（Word 的 id，原件里用的 id）
    pub todo: Vec<(String, String)>,
}

impl Styles {
    pub fn new(o: Option<&str>, w: Option<&str>) -> Styles {
        let mut s = Styles::default();
        for (xml, mine) in [(o, true), (w, false)] {
            let Some(xml) = xml else { continue };
            let Ok(doc) = roxmltree::Document::parse(xml) else {
                continue;
            };
            for n in doc
                .descendants()
                .filter(|n| n.has_tag_name((NS_W, "style")))
            {
                let id = n.attribute((NS_W, "styleId")).unwrap_or("").to_string();
                let name = n
                    .children()
                    .find(|c| c.has_tag_name((NS_W, "name")))
                    .and_then(|c| c.attribute((NS_W, "val")))
                    .unwrap_or(&id)
                    .to_string();
                if mine {
                    s.o_by_name.entry(name.to_lowercase()).or_insert(id.clone());
                    s.o_ids.push(id);
                } else {
                    s.w_by_id.insert(id, (name, xml[n.range()].to_string()));
                }
            }
        }
        s
    }

    /// Word 的样式 id 在原件里叫什么；原件没有这个样式的记进 `todo`（之后补进原件）
    pub fn map(&mut self, wid: &str) -> Option<String> {
        if let Some(m) = self.memo.get(wid) {
            return m.clone();
        }
        let out = match self.w_by_id.get(wid) {
            Some((name, _)) => match self.o_by_name.get(&name.to_lowercase()) {
                Some(id) => Some(id.clone()),
                None => {
                    let mut id = wid.to_string();
                    let mut k = 1;
                    while self.o_ids.iter().any(|o| o.eq_ignore_ascii_case(&id)) {
                        id = format!("{wid}{k}");
                        k += 1;
                    }
                    self.o_ids.push(id.clone());
                    self.o_by_name.insert(name.to_lowercase(), id.clone());
                    self.todo.push((wid.to_string(), id.clone()));
                    Some(id)
                }
            },
            // Word 那边也没有：两边都照这个 id（原件里有同 id 的才算对得上）
            None => self.o_ids.iter().any(|o| o == wid).then(|| wid.to_string()),
        };
        self.memo.insert(wid.to_string(), out.clone());
        out
    }

    /// Word 那份样式的 XML
    pub fn raw(&self, wid: &str) -> Option<&str> {
        self.w_by_id.get(wid).map(|(_, x)| x.as_str())
    }
}

/// 清理时用到的两边
pub(crate) struct Cleaner<'a> {
    pub o: &'a Scan,
    pub w: &'a Scan,
    pub styles: &'a mut Styles,
    pub renames: &'a HashMap<String, String>,
    /// 原件这一截里的分节属性（`w:sectPr` 整个元素，按先后）：Word 那边的照顺序换成原件的（页眉页脚的关系引用
    /// 是原件的，更新域不会改分节）
    pub sects: Vec<String>,
}

/// 样式引用的元素（属性 w:val）
const STYLE_REFS: [&str; 6] = ["pStyle", "rStyle", "tblStyle", "basedOn", "next", "link"];

impl Cleaner<'_> {
    /// 清理一截 XML（几个完整的元素）。搬不了交回原因
    pub fn clean(&mut self, frag: &str) -> Result<String, String> {
        let mut reader = Reader::from_str(frag);
        reader.config_mut().trim_text(false);
        let mut out = String::with_capacity(frag.len());
        // 每层：改过的名字（去掉的元素是 None）
        let mut names: Vec<Option<String>> = Vec::new();
        let mut skip = 0usize;
        let mut in_instr = false;
        loop {
            let start = reader.buffer_position() as usize;
            let ev = reader
                .read_event()
                .map_err(|_| "Word 存的这一截读不出来".to_string())?;
            let end = reader.buffer_position() as usize;
            let raw = &frag[start..end];
            match ev {
                Event::Start(e) | Event::Empty(e) => {
                    let empty = raw.ends_with("/>");
                    if skip > 0 {
                        if !empty {
                            skip += 1;
                        }
                        continue;
                    }
                    let name = e.name().as_ref().to_string();
                    let (prefix, local) = split(&name);
                    let uri = self.uri_w(prefix)?;
                    let mapped = match self.prefix_o(prefix, uri.as_deref()) {
                        Mapped::Keep(p) => join(&p, local),
                        Mapped::Drop => {
                            if !empty {
                                skip = 1;
                            }
                            continue;
                        }
                        Mapped::Fail => {
                            return Err(format!("原件里没有「{prefix}」这类写法"));
                        }
                    };
                    if uri.as_deref() == Some(NS_W) {
                        match local {
                            "footnoteReference" | "endnoteReference" | "commentReference" => {
                                return Err("结果里有脚注、尾注或批注的引用".into());
                            }
                            "drawing" | "pict" | "object" => {
                                return Err("结果里有图片或嵌入的对象".into());
                            }
                            "ins" | "del" | "moveFrom" | "moveTo" => {
                                return Err("结果里有修订".into());
                            }
                            "numId" => return Err("结果里有自动编号".into()),
                            "sectPr" => {
                                if self.sects.is_empty() {
                                    return Err("分节符两边对不上".into());
                                }
                                out.push_str(&self.sects.remove(0));
                                if !empty {
                                    skip = 1;
                                }
                                continue;
                            }
                            "bookmarkStart" | "bookmarkEnd" | "commentRangeStart"
                            | "commentRangeEnd" | "permStart" | "permEnd" | "proofErr" => {
                                if !empty {
                                    skip = 1;
                                }
                                continue;
                            }
                            _ => {}
                        }
                    }
                    let style_ref = uri.as_deref() == Some(NS_W) && STYLE_REFS.contains(&local);
                    let is_style = uri.as_deref() == Some(NS_W) && local == "style";
                    let anchor_el = uri.as_deref() == Some(NS_W) && local == "hyperlink";
                    let mut changed = mapped != name;
                    let mut attrs: Vec<(String, String)> = Vec::new();
                    for a in e.attributes().with_checks(false) {
                        let a = a.map_err(|_| "Word 存的这一截读不出来".to_string())?;
                        let key = a.key.as_ref().to_string();
                        let value = unescape(&a.value);
                        if key == "xmlns" || key.starts_with("xmlns:") {
                            return Err("这一截里另外声明了命名空间".into());
                        }
                        let (ap, al) = split(&key);
                        let auri = if ap.is_empty() || ap == "xml" {
                            None
                        } else {
                            self.uri_w(ap)?
                        };
                        if auri.as_deref() == Some(NS_R) {
                            return Err("结果里有图片、链接这类关系引用".into());
                        }
                        if auri.as_deref() == Some(NS_W14) && matches!(al, "paraId" | "textId") {
                            changed = true;
                            continue;
                        }
                        let akey = if ap.is_empty() || ap == "xml" {
                            key.clone()
                        } else {
                            match self.prefix_o(ap, auri.as_deref()) {
                                Mapped::Keep(p) => join(&p, al),
                                Mapped::Drop => {
                                    changed = true;
                                    continue;
                                }
                                Mapped::Fail => {
                                    return Err(format!("原件里没有「{ap}」这类写法"));
                                }
                            }
                        };
                        changed |= akey != key;
                        let mut v = value.clone();
                        let w_attr = auri.as_deref() == Some(NS_W);
                        if w_attr && ((style_ref && al == "val") || (is_style && al == "styleId")) {
                            v = self
                                .styles
                                .map(&value)
                                .ok_or_else(|| format!("样式「{value}」在原件里对不上"))?;
                        }
                        if w_attr
                            && anchor_el
                            && al == "anchor"
                            && let Some(n) = self.renames.get(&value)
                        {
                            v = n.clone();
                        }
                        changed |= v != value;
                        attrs.push((akey, v));
                    }
                    if uri.as_deref() == Some(NS_W) && local == "instrText" {
                        in_instr = !empty;
                    }
                    if changed {
                        out.push('<');
                        out.push_str(&mapped);
                        for (k, v) in &attrs {
                            out.push_str(&format!(" {k}=\"{}\"", escape_attr(v)));
                        }
                        out.push_str(if empty { "/>" } else { ">" });
                    } else {
                        out.push_str(raw);
                    }
                    if !empty {
                        names.push(Some(mapped));
                    }
                }
                Event::End(_) => {
                    if skip > 0 {
                        skip -= 1;
                        continue;
                    }
                    in_instr = false;
                    match names.pop() {
                        Some(Some(n)) => {
                            out.push_str("</");
                            out.push_str(&n);
                            out.push('>');
                        }
                        _ => return Err("Word 存的这一截读不出来".into()),
                    }
                }
                Event::Eof => break,
                _ => {
                    if skip > 0 {
                        continue;
                    }
                    if in_instr && !self.renames.is_empty() {
                        out.push_str(&rename_tokens(raw, self.renames));
                    } else {
                        out.push_str(raw);
                    }
                }
            }
        }
        if !names.is_empty() || skip > 0 {
            return Err("Word 存的这一截不完整".into());
        }
        Ok(out)
    }

    fn uri_w(&self, prefix: &str) -> Result<Option<String>, String> {
        if prefix.is_empty() {
            return Ok(self.w.uri("").map(str::to_string));
        }
        match self.w.uri(prefix) {
            Some(u) => Ok(Some(u.to_string())),
            None => Err(format!("Word 存的文件里「{prefix}」没有声明")),
        }
    }

    fn prefix_o(&self, prefix: &str, uri: Option<&str>) -> Mapped {
        let Some(uri) = uri else {
            return Mapped::Keep(prefix.to_string());
        };
        match self.o.prefix_of(uri) {
            Some(p) => Mapped::Keep(p.to_string()),
            None if self.w.ignorable.iter().any(|i| i == prefix) => Mapped::Drop,
            None => Mapped::Fail,
        }
    }
}

enum Mapped {
    Keep(String),
    Drop,
    Fail,
}

fn split(name: &str) -> (&str, &str) {
    match name.split_once(':') {
        Some((p, l)) => (p, l),
        None => ("", name),
    }
}

fn join(prefix: &str, local: &str) -> String {
    if prefix.is_empty() {
        local.to_string()
    } else {
        format!("{prefix}:{local}")
    }
}

/// 换掉文字里的书签名（整个名字，后面不接字母数字下划线）
pub(crate) fn rename_tokens(text: &str, renames: &HashMap<String, String>) -> String {
    let mut out = text.to_string();
    for (from, to) in renames {
        let mut s = String::with_capacity(out.len());
        let mut rest = out.as_str();
        while let Some(i) = rest.find(from.as_str()) {
            let after = &rest[i + from.len()..];
            let whole = !after
                .chars()
                .next()
                .is_some_and(|c| c.is_alphanumeric() || c == '_');
            s.push_str(&rest[..i]);
            s.push_str(if whole { to } else { from });
            rest = after;
        }
        s.push_str(rest);
        out = s;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokens() {
        let mut m = HashMap::new();
        m.insert("_Toc1".to_string(), "_Toc9".to_string());
        assert_eq!(
            rename_tokens(" PAGEREF _Toc1 \\h _Toc12", &m),
            " PAGEREF _Toc9 \\h _Toc12"
        );
    }
}
