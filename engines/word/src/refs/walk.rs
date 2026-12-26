//! 另一条读法（roxmltree，和改的那条 `patch::Analyzed` 不共用）：正文部件里每段的字、域、书签、超链接。
//! `word_outline` 列书签、交叉引用、超链接用它，`refs::check` 写出后独立核对也用它。
//!
//! - 段落和 `patch::body_paras` 一样：`w:body` 下所有 `w:p` 的先序（表格、文本框、兼容副本里的都算）。
//! - 每段两种字：`shown`（Word 显示的：域只算结果）、`plain`（去掉域：域代码和结果都不算）。删除修订里的、公式不算。
//! - 域：复杂域（`fldChar` 可以跨 run、跨段、套着）和 `fldSimple`，记代码、结果、所在段（开头那段）。
//! - 书签：名字、id、所在段、包着的字（`shown`，同一段里的）；超链接：所在段、字、`r:id` 或 `w:anchor`、提示。

use std::collections::HashMap;

use roxmltree::Node;

use crate::{NS_R, NS_W};

use crate::dom::NS_MC;

#[derive(Clone, Debug, Default)]
pub(crate) struct WPara {
    /// Word 显示的字（域只算结果）
    pub(crate) shown: String,
    /// 去掉域（代码和结果）的字
    pub(crate) plain: String,
}

#[derive(Clone, Debug)]
pub(crate) struct WField {
    /// 开头所在段（1 起）
    pub(crate) para: usize,
    /// 结尾所在段
    pub(crate) end_para: usize,
    pub(crate) code: String,
    pub(crate) result: String,
    /// 在兼容副本（`mc:Fallback`）里
    pub(crate) copy: bool,
}

impl WField {
    /// 代码的第一个词（大写）
    pub(crate) fn word(&self) -> String {
        self.code
            .split_whitespace()
            .next()
            .unwrap_or("")
            .to_uppercase()
    }

    /// 指着的书签（`REF`、`NOTEREF`、`PAGEREF` 的第一个参数；`REF` 可以不写关键词）
    pub(crate) fn target(&self) -> Option<String> {
        let mut it = self.code.split_whitespace();
        let first = it.next()?;
        let name = match first.to_uppercase().as_str() {
            "REF" | "NOTEREF" | "PAGEREF" => it.next()?,
            _ if first.starts_with('_') => first,
            _ => return None,
        };
        let name = name.trim_matches('"');
        (!name.starts_with('\\') && !name.is_empty()).then(|| name.to_string())
    }
}

#[derive(Clone, Debug)]
pub(crate) struct WMark {
    pub(crate) name: String,
    pub(crate) id: String,
    pub(crate) para: usize,
    /// 结尾所在段（没有结尾是 None）
    pub(crate) end_para: Option<usize>,
    /// 包着的字（显示的）
    pub(crate) text: String,
    pub(crate) copy: bool,
}

#[derive(Clone, Debug)]
pub(crate) struct WLink {
    pub(crate) para: usize,
    /// 元素在原文里的字节范围
    pub(crate) range: (usize, usize),
    pub(crate) text: String,
    pub(crate) rid: Option<String>,
    pub(crate) anchor: Option<String>,
    pub(crate) tooltip: Option<String>,
    /// 在域里（目录这类）
    pub(crate) in_field: bool,
    pub(crate) copy: bool,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Walk {
    pub(crate) paras: Vec<WPara>,
    pub(crate) fields: Vec<WField>,
    pub(crate) marks: Vec<WMark>,
    pub(crate) links: Vec<WLink>,
}

impl Walk {
    /// 不在兼容副本、不在域里的超链接（「超链接 N」的 N - 1 是下标）
    pub(crate) fn numbered_links(&self) -> Vec<&WLink> {
        self.links
            .iter()
            .filter(|l| !l.copy && !l.in_field)
            .collect()
    }

    /// 名字（不分大小写）是 `name` 的书签（兼容副本里的不算）
    pub(crate) fn mark(&self, name: &str) -> Option<&WMark> {
        self.marks
            .iter()
            .find(|m| !m.copy && m.name.eq_ignore_ascii_case(name))
    }
}

struct Open {
    field: usize,
    in_result: bool,
}

struct State<'o> {
    out: Walk,
    /// 现在在第几段（下标；嵌套的段先进先出）
    cur: Vec<usize>,
    fields: Vec<Open>,
    marks: HashMap<String, usize>,
    links: Vec<usize>,
    /// 超链接（按开头的字节）换成这些字：核对时算「改完该是什么」
    over: &'o HashMap<usize, String>,
}

impl State<'_> {
    fn emit(&mut self, c: char, deleted: bool) {
        if deleted {
            return;
        }
        let shown = self.fields.iter().all(|f| f.in_result);
        let Some(&p) = self.cur.last() else { return };
        if shown {
            self.out.paras[p].shown.push(c);
            for f in &self.fields {
                self.out.fields[f.field].result.push(c);
            }
            for i in self.marks.values() {
                self.out.marks[*i].text.push(c);
            }
            for i in &self.links {
                self.out.links[*i].text.push(c);
            }
        }
        if self.fields.is_empty() {
            self.out.paras[p].plain.push(c);
        }
    }

    fn math_text(&mut self, text: &str, deleted: bool) {
        if deleted {
            return;
        }
        if self.fields.is_empty() {
            for i in self.marks.values() {
                self.out.marks[*i].text.push_str(text);
            }
        } else {
            for ch in text.chars() {
                self.emit(ch, false);
            }
        }
    }

    fn para(&self) -> usize {
        self.cur.last().map_or(0, |p| p + 1)
    }

    fn walk(&mut self, n: Node, deleted: bool, copy: bool) {
        for c in n.children().filter(|c| c.is_element()) {
            let name = c.tag_name().name();
            let ns = c.tag_name().namespace();
            if ns == Some(NS_MC) && name == "Fallback" {
                self.walk(c, deleted, true);
                continue;
            }
            if ns == Some(crate::NS_M)
                && name == "t"
                && self.fields.is_empty()
                && self.marks.is_empty()
            {
                continue;
            }
            if ns == Some(crate::NS_M) && name == "d" {
                let props = c.children().find(|n| n.has_tag_name((crate::NS_M, "dPr")));
                for (k, arg) in c
                    .children()
                    .filter(|n| n.has_tag_name((crate::NS_M, "e")))
                    .map(Some)
                    .chain(std::iter::once(None))
                    .enumerate()
                {
                    let (key, default) = match (arg, k) {
                        (None, _) => ("endChr", ")"),
                        (Some(_), 0) => ("begChr", "("),
                        _ => ("sepChr", "|"),
                    };
                    let val = props
                        .and_then(|p| p.children().find(|n| n.has_tag_name((crate::NS_M, key))))
                        .map_or(default, |n| n.attribute((crate::NS_M, "val")).unwrap_or(""));
                    self.math_text(val, deleted);
                    if let Some(e) = arg {
                        self.walk(e, deleted, copy);
                    }
                }
                continue;
            }
            if ns == Some(crate::NS_M) && name != "t" {
                self.walk(c, deleted, copy);
                continue;
            }
            let name = if c.has_tag_name((crate::NS_M, "t"))
                && self.fields.last().is_some_and(|f| !f.in_result)
            {
                "instrText"
            } else {
                name
            };
            if ns != Some(NS_W) && ns != Some(crate::NS_M) {
                self.walk(c, deleted, copy);
                continue;
            }
            match name {
                "p" => {
                    self.out.paras.push(WPara::default());
                    self.cur.push(self.out.paras.len() - 1);
                    self.walk(c, deleted, copy);
                    self.cur.pop();
                }
                "t" if ns == Some(crate::NS_M) => self.math_text(c.text().unwrap_or(""), deleted),
                "t" => {
                    for ch in c.text().unwrap_or("").chars() {
                        self.emit(ch, deleted);
                    }
                }
                "tab" => self.emit('\t', deleted),
                "br" | "cr" => self.emit('\n', deleted),
                "noBreakHyphen" => self.emit('-', deleted),
                "del" | "moveFrom" => self.walk(c, true, copy),
                "instrText" => {
                    if let Some(top) = self.fields.last()
                        && !top.in_result
                        && !deleted
                    {
                        let i = top.field;
                        self.out.fields[i].code.push_str(c.text().unwrap_or(""));
                    }
                }
                "fldChar" => match c.attribute((NS_W, "fldCharType")) {
                    Some("begin") => {
                        let para = self.para();
                        self.out.fields.push(WField {
                            para,
                            end_para: para,
                            code: String::new(),
                            result: String::new(),
                            copy,
                        });
                        self.fields.push(Open {
                            field: self.out.fields.len() - 1,
                            in_result: false,
                        });
                    }
                    Some("separate") => {
                        if let Some(top) = self.fields.last_mut() {
                            top.in_result = true;
                        }
                    }
                    Some("end") => {
                        if let Some(top) = self.fields.pop() {
                            self.out.fields[top.field].end_para = self.para();
                        }
                    }
                    _ => {}
                },
                "fldSimple" => {
                    let para = self.para();
                    self.out.fields.push(WField {
                        para,
                        end_para: para,
                        code: c.attribute((NS_W, "instr")).unwrap_or("").to_string(),
                        result: String::new(),
                        copy,
                    });
                    self.fields.push(Open {
                        field: self.out.fields.len() - 1,
                        in_result: true,
                    });
                    self.walk(c, deleted, copy);
                    if let Some(top) = self.fields.pop() {
                        self.out.fields[top.field].end_para = self.para();
                    }
                }
                "bookmarkStart" => {
                    let id = c.attribute((NS_W, "id")).unwrap_or("").to_string();
                    self.out.marks.push(WMark {
                        name: c.attribute((NS_W, "name")).unwrap_or("").to_string(),
                        id: id.clone(),
                        para: self.para(),
                        end_para: None,
                        text: String::new(),
                        copy,
                    });
                    self.marks.insert(id, self.out.marks.len() - 1);
                }
                "bookmarkEnd" => {
                    let id = c.attribute((NS_W, "id")).unwrap_or("");
                    if let Some(i) = self.marks.remove(id) {
                        self.out.marks[i].end_para = Some(self.para());
                    }
                }
                "hyperlink" => {
                    let r = c.range();
                    self.out.links.push(WLink {
                        para: self.para(),
                        range: (r.start, r.end),
                        text: String::new(),
                        rid: c.attribute((NS_R, "id")).map(String::from),
                        anchor: c.attribute((NS_W, "anchor")).map(String::from),
                        tooltip: c.attribute((NS_W, "tooltip")).map(String::from),
                        in_field: !self.fields.is_empty(),
                        copy,
                    });
                    let i = self.out.links.len() - 1;
                    self.links.push(i);
                    match self.over.get(&r.start) {
                        Some(text) => {
                            let text = text.clone();
                            for ch in text.chars() {
                                self.emit(ch, deleted);
                            }
                        }
                        None => self.walk(c, deleted, copy),
                    }
                    self.links.pop();
                }
                // 属性不取；图片、文本框照样往里走（文本框里的段也算段）
                "pPr" | "rPr" => {}
                _ => self.walk(c, deleted, copy),
            }
        }
    }
}

/// 读一个部件（`src` 是原文）：正文部件读 `w:body`，别的整个读。`over`：超链接（按开头的字节）读成这些字
pub(crate) fn read(src: &str, over: &HashMap<usize, String>) -> crate::Result<Walk> {
    let tree = crate::outline::parse(src)?;
    let body = tree
        .root_element()
        .children()
        .find(|n| {
            n.is_element()
                && n.tag_name().name() == "body"
                && n.tag_name().namespace() == Some(NS_W)
        })
        .unwrap_or(tree.root_element());
    let mut st = State {
        out: Walk::default(),
        cur: Vec::new(),
        fields: Vec::new(),
        marks: HashMap::new(),
        links: Vec::new(),
        over,
    };
    st.walk(body, false, false);
    Ok(st.out)
}

/// 同 [`read`]，不换字
pub(crate) fn plain(src: &str) -> crate::Result<Walk> {
    read(src, &HashMap::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships""#;

    #[test]
    fn fields_marks_and_links() {
        let xml = format!(
            r#"<w:document {W}><w:body><w:p><w:bookmarkStart w:id="1" w:name="_Ref1"/><w:r><w:t>图 </w:t></w:r><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText> SEQ 图 </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>2</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r><w:bookmarkEnd w:id="1"/><w:r><w:t> 标题</w:t></w:r></w:p><w:p><w:r><w:t>见</w:t></w:r><w:fldSimple w:instr=" REF _Ref1 \h "><w:r><w:t>图 2</w:t></w:r></w:fldSimple><w:hyperlink r:id="rId5"><w:r><w:t>链接</w:t></w:r></w:hyperlink><w:del><w:r><w:delText>删</w:delText><w:t>x</w:t></w:r></w:del></w:p></w:body></w:document>"#
        );
        let w = plain(&xml).unwrap();
        assert_eq!(w.paras[0].shown, "图 2 标题");
        assert_eq!(w.paras[0].plain, "图  标题");
        assert_eq!(w.paras[1].shown, "见图 2链接");
        assert_eq!(w.paras[1].plain, "见链接");
        assert_eq!(w.fields.len(), 2);
        assert_eq!(w.fields[1].target().as_deref(), Some("_Ref1"));
        assert_eq!(w.fields[1].result, "图 2");
        assert_eq!(w.marks[0].text, "图 2");
        assert_eq!(w.links[0].text, "链接");
        assert_eq!(w.links[0].rid.as_deref(), Some("rId5"));
        let start = xml.find("<w:hyperlink").unwrap();
        let over: HashMap<usize, String> = [(start, "新".to_string())].into_iter().collect();
        assert_eq!(read(&xml, &over).unwrap().paras[1].plain, "见新");
    }
}
