//! 一个部件的 XML 按字节位置过一遍（quick-xml）：段落、域（复杂域的 begin / separate / end 在哪个 run、
//! `fldSimple`）、书签这类标记、修订、每段的字。搬结果（`graft`）和假 Word（`fake`）用；核对另走 roxmltree（`check`）。

use quick_xml::Reader;
use quick_xml::events::Event;

use crate::xml::unescape;
use crate::{Error, NS_W, Result};

/// 标记的 mc 命名空间
pub(crate) use crate::dom::NS_MC;

#[derive(Clone, Debug, Default)]
pub(crate) struct Para {
    /// `<w:p` 开头
    pub start: usize,
    /// `</w:p>` 后面
    pub end: usize,
    /// 内容开始处（`</w:pPr>` 后面，没有 pPr 是开始标签后面）
    pub content: usize,
    /// `</w:p>` 前面（自闭合的段是 `start`）
    pub close: usize,
    /// 父元素的开头
    pub parent: usize,
    /// 套在别的段里（文本框）
    pub nested: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct Text {
    pub at: usize,
    pub para: Option<usize>,
    pub s: String,
}

/// `fldChar` 所在的 run
#[derive(Clone, Debug, Default)]
pub(crate) struct Fld {
    /// `fldChar` 元素本身
    pub at: (usize, usize),
    /// 包着它的 run
    pub run: (usize, usize),
    /// run 里只有 rPr 和这一个 fldChar
    pub alone: bool,
    /// run 的父元素的开头
    pub parent: usize,
    pub para: Option<usize>,
}

#[derive(Clone, Debug)]
pub(crate) enum Kind {
    Complex,
    /// `fldSimple`：开始标签；`close` 是结束标签（自闭合的没有）
    Simple {
        open: (usize, usize),
        close: Option<(usize, usize)>,
    },
}

#[derive(Clone, Debug)]
pub(crate) struct Field {
    pub kind: Kind,
    /// 域代码（instrText 拼起来，没去空白）
    pub code: String,
    pub parent: Option<usize>,
    /// 在 `mc:Fallback` 里（兼容副本）
    pub copy: bool,
    pub begin: Fld,
    pub sep: Option<Fld>,
    pub end: Option<Fld>,
}

impl Field {
    /// 结果的字所在的那一截（字节）：复杂域是 separate 后面到 end 前面，fldSimple 是里面
    pub fn span(&self) -> Option<(usize, usize)> {
        match &self.kind {
            Kind::Simple { open, close } => Some((open.1, close.map_or(open.1, |c| c.0))),
            Kind::Complex => match (&self.sep, &self.end) {
                (Some(s), Some(e)) if s.at.1 <= e.at.0 => Some((s.at.1, e.at.0)),
                _ => None,
            },
        }
    }

    pub fn begin_para(&self) -> Option<usize> {
        self.begin.para
    }

    pub fn end_para(&self) -> Option<usize> {
        match &self.kind {
            Kind::Simple { .. } => self.begin.para,
            Kind::Complex => self.end.as_ref().and_then(|e| e.para),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum MarkKind {
    BookStart,
    BookEnd,
    /// 批注范围、权限、移动范围这类成对的标记
    Other,
}

#[derive(Clone, Debug)]
pub(crate) struct Mark {
    pub kind: MarkKind,
    pub name: String,
    /// 书签的 w:id（开头、结尾配对用）
    pub id: String,
    pub range: (usize, usize),
    pub para: Option<usize>,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Scan {
    pub paras: Vec<Para>,
    pub fields: Vec<Field>,
    pub marks: Vec<Mark>,
    pub texts: Vec<Text>,
    /// 修订（ins、del、moveFrom、moveTo）的范围
    pub revs: Vec<(usize, usize)>,
    /// 根元素上声明的前缀 → 命名空间
    pub ns: Vec<(String, String)>,
    /// 根元素 `mc:Ignorable` 里的前缀
    pub ignorable: Vec<String>,
    /// 正文命名空间的前缀（一般是 w）
    pub w: String,
}

impl Scan {
    pub fn uri(&self, prefix: &str) -> Option<&str> {
        self.ns
            .iter()
            .find(|(p, _)| p == prefix)
            .map(|(_, u)| u.as_str())
    }

    pub fn prefix_of(&self, uri: &str) -> Option<&str> {
        self.ns
            .iter()
            .find(|(_, u)| u == uri)
            .map(|(p, _)| p.as_str())
    }

    /// 第 `para` 段在 `[from, to)` 里的字
    pub fn text_in(&self, from: usize, to: usize) -> String {
        let i = self.texts.partition_point(|t| t.at < from);
        self.texts[i..]
            .iter()
            .take_while(|t| t.at < to)
            .map(|t| t.s.as_str())
            .collect()
    }

    /// 结果里显示的字（`span` 里的 w:t、w:tab、w:br）
    pub fn shown(&self, f: &Field) -> String {
        f.span()
            .map_or_else(String::new, |(a, b)| self.text_in(a, b))
    }

    /// 每段去掉域结果以后的字（对齐段落用）
    pub fn keys(&self) -> Vec<String> {
        let mut spans: Vec<(usize, usize)> = self.fields.iter().filter_map(Field::span).collect();
        spans.sort_unstable();
        let mut merged: Vec<(usize, usize)> = Vec::new();
        for s in spans {
            match merged.last_mut() {
                Some(m) if s.0 <= m.1 => m.1 = m.1.max(s.1),
                _ => merged.push(s),
            }
        }
        let mut keys = vec![String::new(); self.paras.len()];
        for t in &self.texts {
            let Some(p) = t.para else { continue };
            let i = merged.partition_point(|m| m.1 <= t.at);
            if merged.get(i).is_some_and(|m| m.0 <= t.at && t.at < m.1) {
                continue;
            }
            keys[p].push_str(&t.s);
        }
        keys
    }

    /// 某段里从第一个字的位置（没有字是段尾）
    pub fn first_text_at(&self, from: usize, to: usize) -> Option<usize> {
        let i = self.texts.partition_point(|t| t.at < from);
        self.texts.get(i).filter(|t| t.at < to).map(|t| t.at)
    }

    /// `[from, to)` 里最后一个字之后的位置
    pub fn last_text_end(&self, from: usize, to: usize) -> Option<usize> {
        let i = self.texts.partition_point(|t| t.at < to);
        self.texts[..i]
            .iter()
            .rev()
            .find(|t| t.at >= from)
            .map(|t| t.at)
    }
}

struct Open {
    name: String,
    start: usize,
}

struct RunState {
    start: usize,
    parent: usize,
    depth: usize,
    other: bool,
    fld: usize,
    /// 在这个 run 里的 fldChar：(域, 0 begin / 1 separate / 2 end)
    pending: Vec<(usize, u8)>,
}

/// 读一个部件
pub(crate) fn scan(src: &str) -> Result<Scan> {
    let mut out = Scan::default();
    let mut reader = Reader::from_str(src);
    reader.config_mut().trim_text(false);
    let mut stack: Vec<Open> = Vec::new();
    let mut paras: Vec<usize> = Vec::new();
    let mut runs: Vec<RunState> = Vec::new();
    let mut fields: Vec<usize> = Vec::new();
    let mut fallback = 0usize;
    // 正在读的 w:t / w:instrText：(哪种, 开头, 已读的字)
    let mut text: Option<(bool, usize, String)> = None;
    let mut revs: Vec<usize> = Vec::new();
    let mut w = String::from("w");
    let mut math = String::from("m");
    let mut mc = String::new();
    loop {
        let start = reader.buffer_position() as usize;
        let ev = reader
            .read_event()
            .map_err(|e| Error::damaged(format!("第 {start} 字节附近：{e}")))?;
        let end = reader.buffer_position() as usize;
        let raw = &src[start..end];
        match ev {
            Event::Start(e) | Event::Empty(e) => {
                let empty = raw.ends_with("/>");
                let name = e.name().as_ref().to_string();
                if stack.is_empty() && out.ns.is_empty() {
                    for a in e.attributes().with_checks(false).flatten() {
                        let k = a.key.as_ref();
                        let v = unescape(&a.value);
                        if let Some(p) = k.strip_prefix("xmlns:") {
                            out.ns.push((p.to_string(), v));
                        } else if k == "xmlns" {
                            out.ns.push((String::new(), v));
                        }
                    }
                    if let Some(p) = out.prefix_of(NS_W) {
                        w = p.to_string();
                    }
                    if let Some(p) = out.prefix_of(crate::NS_M) {
                        math = p.to_string();
                    }
                    if let Some(p) = out.prefix_of(NS_MC) {
                        mc = p.to_string();
                        let key = format!("{mc}:Ignorable");
                        for a in e.attributes().with_checks(false).flatten() {
                            if a.key.as_ref() == key {
                                out.ignorable =
                                    a.value.split_whitespace().map(str::to_string).collect();
                            }
                        }
                    }
                }
                let local = local_w(&name, &w)
                    .or_else(|| local_w(&name, &math).filter(|x| matches!(*x, "t" | "r" | "rPr")));
                let parent = stack.last().map_or(0, |o| o.start);
                // run 的直接子元素
                if let Some(r) = runs.last_mut()
                    && stack.len() == r.depth + 1
                    && !matches!(local, Some("rPr") | Some("fldChar"))
                {
                    r.other = true;
                }
                let para = paras.last().copied();
                match local {
                    Some("p") => {
                        let i = out.paras.len();
                        out.paras.push(Para {
                            start,
                            end,
                            content: end,
                            close: start,
                            parent,
                            nested: !paras.is_empty(),
                        });
                        if !empty {
                            paras.push(i);
                        }
                    }
                    Some("pPr") if empty => {
                        if let Some(&p) = paras.last() {
                            out.paras[p].content = end;
                        }
                    }
                    Some("r") if !empty => runs.push(RunState {
                        start,
                        parent,
                        depth: stack.len(),
                        other: false,
                        fld: 0,
                        pending: Vec::new(),
                    }),
                    Some("t") | Some("instrText") if !empty => {
                        text = Some((
                            local == Some("instrText")
                                || (local_w(&name, &math) == Some("t")
                                    && fields.last().is_some_and(|i| out.fields[*i].sep.is_none())),
                            start,
                            String::new(),
                        ));
                    }
                    Some("tab") | Some("br") | Some("cr")
                        if runs.last().is_some_and(|r| stack.len() == r.depth + 1) =>
                    {
                        out.texts.push(Text {
                            at: start,
                            para,
                            s: if local == Some("tab") { "\t" } else { "\n" }.into(),
                        });
                    }
                    Some("fldChar") => {
                        let kind = e
                            .attributes()
                            .with_checks(false)
                            .flatten()
                            .find(|a| a.key.as_ref() == format!("{w}:fldCharType"))
                            .map(|a| a.value.to_string())
                            .unwrap_or_default();
                        let fld = Fld {
                            at: (start, end),
                            run: (start, end),
                            alone: false,
                            parent,
                            para,
                        };
                        if let Some(r) = runs.last_mut() {
                            r.fld += 1;
                        }
                        match kind.as_str() {
                            "begin" => {
                                let i = out.fields.len();
                                let par = fields.last().copied();
                                out.fields.push(Field {
                                    kind: Kind::Complex,
                                    code: String::new(),
                                    parent: par,
                                    copy: fallback > 0,
                                    begin: fld,
                                    sep: None,
                                    end: None,
                                });
                                fields.push(i);
                                if let Some(r) = runs.last_mut() {
                                    r.pending.push((i, 0));
                                }
                            }
                            "separate" => {
                                if let Some(&i) = fields.last()
                                    && matches!(out.fields[i].kind, Kind::Complex)
                                {
                                    out.fields[i].sep = Some(fld);
                                    if let Some(r) = runs.last_mut() {
                                        r.pending.push((i, 1));
                                    }
                                }
                            }
                            "end" => {
                                if let Some(&i) = fields.last()
                                    && matches!(out.fields[i].kind, Kind::Complex)
                                {
                                    fields.pop();
                                    out.fields[i].end = Some(fld);
                                    if let Some(r) = runs.last_mut() {
                                        r.pending.push((i, 2));
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                    Some("fldSimple") => {
                        let code = e
                            .attributes()
                            .with_checks(false)
                            .flatten()
                            .find(|a| a.key.as_ref() == format!("{w}:instr"))
                            .map(|a| unescape(&a.value))
                            .unwrap_or_default();
                        let i = out.fields.len();
                        let par = fields.last().copied();
                        out.fields.push(Field {
                            kind: Kind::Simple {
                                open: (start, end),
                                close: None,
                            },
                            code,
                            parent: par,
                            copy: fallback > 0,
                            begin: Fld {
                                at: (start, end),
                                run: (start, end),
                                alone: false,
                                parent,
                                para,
                            },
                            sep: None,
                            end: None,
                        });
                        if !empty {
                            fields.push(i);
                        }
                    }
                    Some(k @ ("bookmarkStart" | "bookmarkEnd")) => {
                        let attr = |n: &str| {
                            e.attributes()
                                .with_checks(false)
                                .flatten()
                                .find(|a| a.key.as_ref() == format!("{w}:{n}"))
                                .map(|a| unescape(&a.value))
                                .unwrap_or_default()
                        };
                        out.marks.push(Mark {
                            kind: if k == "bookmarkStart" {
                                MarkKind::BookStart
                            } else {
                                MarkKind::BookEnd
                            },
                            name: attr("name"),
                            id: attr("id"),
                            range: (start, end),
                            para,
                        });
                    }
                    Some(
                        "commentRangeStart" | "commentRangeEnd" | "permStart" | "permEnd"
                        | "moveFromRangeStart" | "moveFromRangeEnd" | "moveToRangeStart"
                        | "moveToRangeEnd",
                    ) => out.marks.push(Mark {
                        kind: MarkKind::Other,
                        name: String::new(),
                        id: String::new(),
                        range: (start, end),
                        para,
                    }),
                    Some("ins" | "del" | "moveFrom" | "moveTo") if !empty => revs.push(start),
                    _ => {}
                }
                if !mc.is_empty() && name == format!("{mc}:Fallback") && !empty {
                    fallback += 1;
                }
                if !empty {
                    stack.push(Open { name, start });
                }
            }
            Event::End(_) => {
                let Some(open) = stack.pop() else {
                    return Err(Error::damaged("多余的结束标签"));
                };
                match local_w(&open.name, &w)
                    .or_else(|| local_w(&open.name, &math).filter(|x| matches!(*x, "r" | "t")))
                {
                    Some("p") => {
                        if let Some(p) = paras.pop() {
                            out.paras[p].end = end;
                            out.paras[p].close = start;
                        }
                    }
                    Some("pPr") => {
                        if let Some(&p) = paras.last()
                            && out.paras[p].start == stack.last().map_or(usize::MAX, |o| o.start)
                        {
                            out.paras[p].content = end;
                        }
                    }
                    Some("r") => {
                        if let Some(r) = runs.pop() {
                            let alone = !r.other && r.fld == 1;
                            for (i, which) in r.pending {
                                let f = &mut out.fields[i];
                                let slot = match which {
                                    0 => Some(&mut f.begin),
                                    1 => f.sep.as_mut(),
                                    _ => f.end.as_mut(),
                                };
                                if let Some(s) = slot {
                                    s.run = (r.start, end);
                                    s.alone = alone;
                                    s.parent = r.parent;
                                }
                            }
                        }
                    }
                    Some("t") | Some("instrText") => {
                        if let Some((instr, at, s)) = text.take() {
                            if instr {
                                if let Some(&i) = fields.last()
                                    && matches!(out.fields[i].kind, Kind::Complex)
                                    && out.fields[i].sep.is_none()
                                {
                                    out.fields[i].code.push_str(&s);
                                }
                            } else {
                                out.texts.push(Text {
                                    at,
                                    para: paras.last().copied(),
                                    s,
                                });
                            }
                        }
                    }
                    Some("fldSimple") => {
                        if let Some(&i) = fields.last()
                            && let Kind::Simple { close, .. } = &mut out.fields[i].kind
                        {
                            *close = Some((start, end));
                            fields.pop();
                        }
                    }
                    Some("ins" | "del" | "moveFrom" | "moveTo") => {
                        if let Some(s) = revs.pop() {
                            out.revs.push((s, end));
                        }
                    }
                    _ => {}
                }
                if !mc.is_empty() && open.name == format!("{mc}:Fallback") {
                    fallback = fallback.saturating_sub(1);
                }
            }
            Event::Text(_) | Event::GeneralRef(_) | Event::CData(_) => {
                if let Some((_, _, s)) = text.as_mut() {
                    if matches!(ev, Event::CData(_)) {
                        s.push_str(raw.trim_start_matches("<![CDATA[").trim_end_matches("]]>"));
                    } else {
                        s.push_str(&unescape(raw));
                    }
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    if !stack.is_empty() {
        return Err(Error::damaged("元素未闭合"));
    }
    out.texts.sort_by_key(|t| t.at);
    out.revs.sort_unstable();
    out.w = w;
    Ok(out)
}

/// `w:xxx` → `xxx`（别的前缀是 None）
fn local_w<'a>(name: &'a str, w: &str) -> Option<&'a str> {
    name.strip_prefix(w)?.strip_prefix(':')
}

/// 域代码去掉两头空白、中间的空白并成一个（Word 会把 instrText 拆开、改空白）
pub(crate) fn norm(code: &str) -> String {
    code.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 域的种类（代码第一个词，大写）
pub(crate) fn word_of(code: &str) -> String {
    code.split_whitespace()
        .next()
        .unwrap_or("")
        .to_ascii_uppercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOC: &str = r#"<?xml version="1.0"?><w:document xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main"><w:body><w:p><w:pPr><w:pStyle w:val="a"/></w:pPr><w:r><w:t>见</w:t></w:r><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> PAGE</w:instrText></w:r><w:r><w:instrText> \* ARABIC </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>3</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r><w:fldSimple w:instr=" NUMPAGES "><w:r><w:t>9</w:t></w:r></w:fldSimple><w:bookmarkStart w:id="1" w:name="b"/><w:r><w:t>页 &amp; 末</w:t></w:r></w:p></w:body></w:document>"#;

    #[test]
    fn fields_runs_and_texts() {
        let s = scan(DOC).unwrap();
        assert_eq!(s.paras.len(), 1);
        assert_eq!(s.fields.len(), 2);
        let f = &s.fields[0];
        assert_eq!(norm(&f.code), "PAGE \\* ARABIC");
        assert!(f.sep.as_ref().unwrap().alone && f.end.as_ref().unwrap().alone);
        assert_eq!(s.shown(f), "3");
        assert_eq!(s.shown(&s.fields[1]), "9");
        assert_eq!(word_of(&s.fields[1].code), "NUMPAGES");
        assert_eq!(s.keys(), vec!["见页 & 末".to_string()]);
        assert_eq!(s.marks.len(), 1);
        assert_eq!(&DOC[s.paras[0].content..s.paras[0].content + 5], "<w:r>");
    }
}
