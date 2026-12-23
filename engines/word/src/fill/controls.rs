//! 内容控件（`w:sdt`）：按 `w:tag`、再按标题（`w:alias`）对上 `values` 的 key。纯文本、富文本换字（格式照第一个
//! run，占位文字的样式去掉），复选框、下拉、组合框、日期、重复区各照各的写；填了的去掉「占位文字」状态。
//! 对不上的往里填（里面的 `{{…}}` 照样认）。

use serde_json::Value;

use super::tokens::{child, child_mut, is, new_run, qn, run_like, val};
use super::values::{ControlFill, Level, Run, Scope};
use super::{Rejected, text_of};
use crate::Result;
use crate::xml::{El, Node};

/// 内容控件在哪一层
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(super) enum Where {
    /// 段里，内容是 run
    Inline,
    /// 正文里，内容是段、表格
    Block,
    /// 表格里，内容是行
    Row,
    /// 行里，内容是格子
    Cell,
}

/// 内容控件的种类（`w:sdtPr` 里认）
#[derive(Clone, Debug, PartialEq)]
enum Kind {
    Text {
        multi: bool,
    },
    Rich,
    Checkbox,
    /// 下拉（`free` 是组合框，可写列表外的字）：每项（显示的字，值）
    List {
        items: Vec<(String, String)>,
        free: bool,
    },
    Date {
        format: String,
        lid: String,
    },
    Repeating,
    /// 填不了的：图片、引文、目录这类，和它的名字
    Other(&'static str),
}

impl<'v> Run<'v> {
    /// 一个内容控件：对上 key 的照种类填，对不上的往里填
    pub(super) fn sdt(&mut self, mut el: El, at: Where, scope: &Scope<'v>) -> Result<Vec<Node>> {
        if self.frozen > 0 {
            return Ok(vec![Node::El(el)]);
        }
        let w = self.w.clone();
        let pr = child(&el, &w, "sdtPr");
        let tag = pr
            .and_then(|p| child(p, &w, "tag"))
            .and_then(|t| val(t, &w))
            .map(str::to_string);
        let alias = pr
            .and_then(|p| child(p, &w, "alias"))
            .and_then(|t| val(t, &w))
            .map(str::to_string);
        let kind = pr.map_or(Kind::Rich, |p| self.kind_of(p));
        let mut hit = None;
        for (name, by_tag) in [(&tag, true), (&alias, false)] {
            if let Some(n) = name.as_deref().filter(|n| !n.trim().is_empty())
                && let Some(v) = self.lookup(scope, n.trim())
            {
                hit = Some((n.trim().to_string(), by_tag, v));
                break;
            }
        }
        let Some((name, by_tag, v)) = hit else {
            // 没给值的只列还显示着占位文字的（空着等人填的）；本来就有内容的（引文、已选好的）不算
            let fillable =
                !matches!(kind, Kind::Other(_)) && pr.is_some_and(|p| placeholder(p, &w));
            if fillable
                && let Some(n) = tag
                    .as_deref()
                    .or(alias.as_deref())
                    .map(str::trim)
                    .filter(|n| !n.is_empty())
                && !n.starts_with("rl:")
            {
                let shown = self.shown(scope, n);
                self.unfilled.add(&shown, "control", self.place, 1);
            }
            self.inside(&mut el, at, scope)?;
            return Ok(vec![Node::El(el)]);
        };
        let shown = self.shown(scope, &name);
        let refuse = |run: &mut Run<'v>, why: String| {
            run.rejected.push(Rejected {
                key: shown.clone(),
                kind: "not_editable",
                why,
            });
            run.unfilled.add(&shown, "control", run.place, 1);
        };
        let mut record = ControlFill {
            part: self.part.clone(),
            by_tag,
            name: name.clone(),
            text: None,
            checked: None,
            items: None,
        };
        match &kind {
            Kind::Other(what) => {
                refuse(self, format!("「{name}」是{what}内容控件，填不了"));
                return Ok(vec![Node::El(el)]);
            }
            Kind::Repeating => {
                let Some(list) = v.as_array().filter(|a| !a.is_empty()) else {
                    refuse(
                        self,
                        format!(
                            "「{name}」是重复区，要给一组（非空数组）：Word 的重复区至少留一项"
                        ),
                    );
                    return Ok(vec![Node::El(el)]);
                };
                if !self.repeat(&mut el, &name, list, scope)? {
                    refuse(self, format!("「{name}」重复区里没有能照抄的一项"));
                    return Ok(vec![Node::El(el)]);
                }
                record.items = Some(list.len());
            }
            Kind::Checkbox => {
                let Some(on) = v.as_bool() else {
                    refuse(self, format!("「{name}」是复选框，值要写 true 或 false"));
                    return Ok(vec![Node::El(el)]);
                };
                let sym = self.check(&mut el, on);
                if at == Where::Row {
                    refuse(self, format!("「{name}」包着整行，填不了字"));
                    return Ok(vec![Node::El(el)]);
                }
                self.put_text(&mut el, at, &sym, false);
                record.checked = Some(on);
                record.text = Some(sym);
            }
            Kind::List { items, free } => {
                let Some(text) = text_of(v).filter(|_| !v.is_null()) else {
                    refuse(self, format!("「{name}」是下拉列表，值要写成字"));
                    return Ok(vec![Node::El(el)]);
                };
                let found = items
                    .iter()
                    .find(|(d, x)| *x == text || *d == text)
                    .cloned();
                let shown_text = match (&found, free) {
                    (Some((d, _)), _) => d.clone(),
                    (None, true) => text.clone(),
                    (None, false) => {
                        let opts: Vec<&str> =
                            items.iter().map(|(d, _)| d.as_str()).take(20).collect();
                        refuse(
                            self,
                            format!(
                                "「{text}」不在「{name}」的下拉列表里，可选：{}",
                                opts.join("、")
                            ),
                        );
                        return Ok(vec![Node::El(el)]);
                    }
                };
                if at == Where::Row {
                    refuse(self, format!("「{name}」包着整行，填不了字"));
                    return Ok(vec![Node::El(el)]);
                }
                let last = found.map_or(text.clone(), |f| f.1);
                if let Some(pr) = child_mut(&mut el, &w, "sdtPr")
                    && let Some(list) = pr
                        .els_mut()
                        .find(|e| is(e, &w, "dropDownList") || is(e, &w, "comboBox"))
                {
                    list.set_attr(&qn(&w, "lastValue"), &last);
                }
                self.put_text(&mut el, at, &shown_text, false);
                record.text = Some(shown_text);
            }
            Kind::Date { format, lid } => {
                let raw = v.as_str().unwrap_or("");
                let Some((y, m, d)) = parse_date(raw) else {
                    refuse(
                        self,
                        format!("「{name}」是日期，值要写成 2026-12-08 这样（年-月-日）"),
                    );
                    return Ok(vec![Node::El(el)]);
                };
                if at == Where::Row {
                    refuse(self, format!("「{name}」包着整行，填不了字"));
                    return Ok(vec![Node::El(el)]);
                }
                let text = format_date(format, lid, y, m, d);
                if let Some(pr) = child_mut(&mut el, &w, "sdtPr")
                    && let Some(date) = child_mut(pr, &w, "date")
                {
                    date.set_attr(
                        &qn(&w, "fullDate"),
                        &format!("{y:04}-{m:02}-{d:02}T00:00:00Z"),
                    );
                }
                self.put_text(&mut el, at, &text, false);
                record.text = Some(text);
            }
            Kind::Text { multi } => {
                let Some(mut text) = text_of(v) else {
                    refuse(self, format!("「{name}」要填字，给的是一组或对象"));
                    return Ok(vec![Node::El(el)]);
                };
                if at == Where::Row {
                    refuse(self, format!("「{name}」包着整行，填不了字"));
                    return Ok(vec![Node::El(el)]);
                }
                if !multi {
                    text = text.replace("\r\n", " ").replace(['\n', '\r'], " ");
                }
                self.put_text(&mut el, at, &text, false);
                record.text = Some(text);
            }
            Kind::Rich => {
                let Some(text) = text_of(v) else {
                    refuse(self, format!("「{name}」要填字，给的是一组或对象"));
                    return Ok(vec![Node::El(el)]);
                };
                if at == Where::Row {
                    refuse(self, format!("「{name}」包着整行，填不了字"));
                    return Ok(vec![Node::El(el)]);
                }
                self.put_text(&mut el, at, &text, true);
                record.text = Some(text);
            }
        }
        // 去掉「占位文字」状态
        if let Some(pr) = child_mut(&mut el, &w, "sdtPr") {
            pr.children
                .retain(|n| !matches!(n, Node::El(e) if is(e, &w, "showingPlcHdr")));
        }
        // 读回来的字由核对按控件逐个比（`check::control_ok`），不进按次数数的值
        self.filled.add(&shown, "control", self.place, 1);
        self.controls.push(record);
        Ok(vec![Node::El(el)])
    }

    fn kind_of(&self, pr: &El) -> Kind {
        let w = &self.w;
        for e in pr.els() {
            let local = e.local();
            if e.prefix() == w.as_str() {
                match local {
                    "text" => {
                        let multi = e
                            .attr(&qn(w, "multiLine"))
                            .is_some_and(|v| matches!(v, "1" | "true" | "on"));
                        return Kind::Text { multi };
                    }
                    "richText" => return Kind::Rich,
                    "dropDownList" | "comboBox" => {
                        let items = e
                            .els()
                            .filter(|x| is(x, w, "listItem"))
                            .map(|x| {
                                let value = x.attr(&qn(w, "value")).map(crate::xml::unescape);
                                let shown = x
                                    .attr(&qn(w, "displayText"))
                                    .map(crate::xml::unescape)
                                    .or(value.clone())
                                    .unwrap_or_default();
                                (shown.clone(), value.unwrap_or(shown))
                            })
                            .collect();
                        return Kind::List {
                            items,
                            free: local == "comboBox",
                        };
                    }
                    "date" => {
                        let format = child(e, w, "dateFormat")
                            .and_then(|f| val(f, w))
                            .map(crate::xml::unescape)
                            .unwrap_or_else(|| "yyyy/M/d".into());
                        let lid = child(e, w, "lid")
                            .and_then(|f| val(f, w))
                            .unwrap_or("")
                            .to_string();
                        return Kind::Date { format, lid };
                    }
                    "picture" => return Kind::Other("图片"),
                    "citation" => return Kind::Other("引文"),
                    "bibliography" => return Kind::Other("参考文献"),
                    "docPartObj" | "docPartList" => {
                        return Kind::Other("文档部件（目录、封面这类）");
                    }
                    "group" => return Kind::Other("组合"),
                    "equation" => return Kind::Other("公式"),
                    _ => {}
                }
            }
            if self.w14.as_deref() == Some(e.prefix()) && local == "checkbox" {
                return Kind::Checkbox;
            }
            if self.w15.as_deref() == Some(e.prefix()) && local == "repeatingSection" {
                return Kind::Repeating;
            }
        }
        Kind::Rich
    }

    /// 没对上 key 的内容控件：里面照这一层往下填
    fn inside(&mut self, el: &mut El, at: Where, scope: &Scope<'v>) -> Result<()> {
        let w = self.w.clone();
        let Some(content) = child_mut(el, &w, "sdtContent") else {
            return Ok(());
        };
        match at {
            Where::Inline => {
                self.inline(content, scope)?;
            }
            Where::Block => self.container(content, Level::Body, scope)?,
            Where::Row => self.container(content, Level::Table, scope)?,
            Where::Cell => {
                for tc in content.els_mut() {
                    if is(tc, &w, "tc") {
                        self.container(tc, Level::Body, scope)?;
                    }
                }
            }
        }
        Ok(())
    }

    /// 复选框：改 `w14:checked`，交回要显示的符号
    fn check(&mut self, el: &mut El, on: bool) -> String {
        let w = self.w.clone();
        let w14 = self.w14.clone().unwrap_or_else(|| "w14".into());
        let mut sym = if on { '\u{2612}' } else { '\u{2610}' };
        if let Some(pr) = child_mut(el, &w, "sdtPr")
            && let Some(cb) = pr
                .els_mut()
                .find(|e| e.prefix() == w14 && e.local() == "checkbox")
        {
            let state = if on { "checkedState" } else { "uncheckedState" };
            if let Some(code) = cb
                .els()
                .find(|e| e.prefix() == w14 && e.local() == state)
                .and_then(|e| e.attr(&format!("{w14}:val")))
                .and_then(|v| u32::from_str_radix(v, 16).ok())
                .and_then(char::from_u32)
            {
                sym = code;
            }
            let flag = if on { "1" } else { "0" };
            if let Some(c) = cb
                .els_mut()
                .find(|e| e.prefix() == w14 && e.local() == "checked")
            {
                c.set_attr(&format!("{w14}:val"), flag);
            } else {
                cb.children.insert(
                    0,
                    Node::El(
                        El::new(format!("{w14}:checked")).with_attr(&format!("{w14}:val"), flag),
                    ),
                );
            }
        }
        sym.to_string()
    }

    /// 内容控件里换成 `text`：格式照第一个 run（占位文字状态时先看 `sdtPr` 里的 rPr，再去掉占位文字样式）。
    /// 段里的换 run；正文里的留第一段、换它的 run（`rich` 时每行一段）；格子里的照正文
    fn put_text(&mut self, el: &mut El, at: Where, text: &str, rich: bool) {
        let w = self.w.clone();
        let showing = child(el, &w, "sdtPr").is_some_and(|p| placeholder(p, &w));
        let own_rpr = child(el, &w, "sdtPr")
            .and_then(|p| child(p, &w, "rPr"))
            .cloned();
        let ph = self.ph_style.clone();
        let Some(content) = child_mut(el, &w, "sdtContent") else {
            return;
        };
        let pick = |first: Option<&El>| -> Option<El> {
            if showing && own_rpr.is_some() {
                return own_rpr.clone();
            }
            let mut rpr = first.and_then(|r| child(r, &w, "rPr")).cloned()?;
            if showing {
                rpr.children.retain(|n| {
                    !matches!(n, Node::El(e) if is(e, &w, "rStyle") && (val(e, &w) == ph.as_deref() || val(e, &w) == Some("PlaceholderText")))
                });
                if rpr.children.iter().all(|n| matches!(n, Node::Raw(_))) {
                    return None;
                }
            }
            Some(rpr)
        };
        match at {
            Where::Inline => {
                let first = first_run(content, &w).cloned();
                let run = match (&first, showing) {
                    (Some(r), false) => run_like(r, &w, text),
                    _ => new_run(&w, pick(first.as_ref()).as_ref(), text),
                };
                replace_runs(content, &w, run);
            }
            Where::Block | Where::Row => fill_paras(content, &w, text, rich, &pick),
            Where::Cell => {
                if let Some(tc) = content.els_mut().find(|e| is(e, &w, "tc")) {
                    fill_paras(tc, &w, text, rich, &pick);
                }
            }
        }
    }

    /// 重复区：照第一项抄，每个元素一项（第二项起 id 换新的）；没有能抄的一项交回 false
    fn repeat(
        &mut self,
        el: &mut El,
        name: &str,
        list: &'v [Value],
        scope: &Scope<'v>,
    ) -> Result<bool> {
        let w = self.w.clone();
        let w15 = self.w15.clone().unwrap_or_else(|| "w15".into());
        let is_item = |e: &El| {
            is(e, &w, "sdt")
                && child(e, &w, "sdtPr").is_some_and(|p| {
                    p.els()
                        .any(|x| x.prefix() == w15 && x.local() == "repeatingSectionItem")
                })
        };
        let Some(content) = child_mut(el, &w, "sdtContent") else {
            return Ok(false);
        };
        let Some(first) = content
            .children
            .iter()
            .position(|n| matches!(n, Node::El(e) if is_item(e)))
        else {
            return Ok(false);
        };
        let Node::El(template) = content.children[first].clone() else {
            return Ok(false);
        };
        let level = if template.has_descendant(&|e: &El| is(e, &w, "tr")) {
            Level::Table
        } else {
            Level::Body
        };
        let mut made = Vec::new();
        for (k, v) in list.iter().enumerate() {
            let mut item = template.clone();
            let inner = scope.push(v, name);
            if let Some(c) = child_mut(&mut item, &w, "sdtContent") {
                self.container(c, level, &inner)?;
            }
            let mut nodes = vec![Node::El(item)];
            if k > 0 {
                self.fresh(&mut nodes)?;
            }
            made.extend(nodes);
        }
        let Some(content) = child_mut(el, &w, "sdtContent") else {
            return Ok(false);
        };
        let kids = std::mem::take(&mut content.children);
        let mut out = Vec::new();
        for (i, n) in kids.into_iter().enumerate() {
            if i == first {
                out.append(&mut made);
            } else if !matches!(&n, Node::El(e) if is_item(e)) {
                out.push(n);
            }
        }
        content.children = out;
        Ok(true)
    }
}

/// 还显示着占位文字（`w:showingPlcHdr`）
fn placeholder(pr: &El, w: &str) -> bool {
    child(pr, w, "showingPlcHdr").is_some_and(|e| !matches!(val(e, w), Some("0" | "false" | "off")))
}

/// 第一个 run（往下找，文本框里的不算）
fn first_run<'a>(el: &'a El, w: &str) -> Option<&'a El> {
    for e in el.els() {
        if is(e, w, "r") {
            return Some(e);
        }
        if is(e, w, "txbxContent") {
            continue;
        }
        if let Some(r) = first_run(e, w) {
            return Some(r);
        }
    }
    None
}

/// 一层里装字的（run、超链接这类）换成一个 run，书签这类留着
fn replace_runs(content: &mut El, w: &str, run: El) {
    let kids = std::mem::take(&mut content.children);
    let mut out = Vec::new();
    let mut put = false;
    for n in kids {
        let holds_text = matches!(&n, Node::El(e) if is(e, w, "r") || super::tokens::is_inline_box(e, w) || is(e, w, "sdt") || is(e, w, "del"));
        if holds_text {
            if !put {
                out.push(Node::El(run.clone()));
                put = true;
            }
        } else {
            out.push(n);
        }
    }
    if !put {
        out.push(Node::El(run));
    }
    content.children = out;
}

/// 块级：留第一段（没有就新起一段）换它的 run，别的段、表格去掉；`rich` 时每行一段
fn fill_paras(
    content: &mut El,
    w: &str,
    text: &str,
    rich: bool,
    pick: &dyn Fn(Option<&El>) -> Option<El>,
) {
    let first_p = content
        .els()
        .find(|e| is(e, w, "p"))
        .cloned()
        .unwrap_or_else(|| El::new(qn(w, "p")));
    let first = first_run(&first_p, w).cloned();
    let rpr = pick(first.as_ref());
    let lines: Vec<String> = if rich {
        text.replace("\r\n", "\n")
            .split('\n')
            .map(str::to_string)
            .collect()
    } else {
        vec![text.to_string()]
    };
    let mut paras = Vec::new();
    for line in &lines {
        let mut p = first_p.clone();
        // 段落属性、书签这类留着，装字的换掉
        replace_runs(&mut p, w, new_run(w, rpr.as_ref(), line));
        if line.is_empty() {
            p.children
                .retain(|n| !matches!(n, Node::El(e) if is(e, w, "r")));
        }
        paras.push(Node::El(p));
    }
    let kids = std::mem::take(&mut content.children);
    let mut out = Vec::new();
    let mut put = false;
    for n in kids {
        let block =
            matches!(&n, Node::El(e) if is(e, w, "p") || is(e, w, "tbl") || is(e, w, "sdt"));
        if block {
            if !put {
                out.append(&mut paras);
                put = true;
            }
        } else {
            out.push(n);
        }
    }
    if !put {
        out.append(&mut paras);
    }
    content.children = out;
}

/// 「2026-12-08」「2026-12-08T09:30:00Z」→ 年月日
pub(crate) fn parse_date(s: &str) -> Option<(i32, u32, u32)> {
    let s = s.trim();
    let day = s.split(['T', ' ']).next()?;
    let mut it = day.split(['-', '/', '.']);
    let y: i32 = it.next()?.parse().ok()?;
    let m: u32 = it.next()?.parse().ok()?;
    let d: u32 = it.next()?.parse().ok()?;
    if it.next().is_some() || !(1..=12).contains(&m) || d == 0 || d > days_in(y, m) {
        return None;
    }
    Some((y, m, d))
}

fn days_in(y: i32, m: u32) -> u32 {
    match m {
        2 if (y % 4 == 0 && y % 100 != 0) || y % 400 == 0 => 29,
        2 => 28,
        4 | 6 | 9 | 11 => 30,
        _ => 31,
    }
}

/// 星期几（0 = 星期日）
fn weekday(y: i32, m: u32, d: u32) -> usize {
    const T: [i32; 12] = [0, 3, 2, 5, 0, 3, 5, 1, 4, 6, 2, 4];
    let y = if m < 3 { y - 1 } else { y };
    ((y + y / 4 - y / 100 + y / 400 + T[m as usize - 1] + d as i32).rem_euclid(7)) as usize
}

/// 照内容控件的 `dateFormat` 写日期：yyyy、yy、MMMM、MMM、MM、M、dddd、ddd、dd、d，单引号里的照抄；
/// 中文（`lid` 是 zh 开头）的月份、星期写中文
pub(crate) fn format_date(format: &str, lid: &str, y: i32, m: u32, d: u32) -> String {
    const MONTHS: [&str; 12] = [
        "January",
        "February",
        "March",
        "April",
        "May",
        "June",
        "July",
        "August",
        "September",
        "October",
        "November",
        "December",
    ];
    const CN_MONTHS: [&str; 12] = [
        "一月",
        "二月",
        "三月",
        "四月",
        "五月",
        "六月",
        "七月",
        "八月",
        "九月",
        "十月",
        "十一月",
        "十二月",
    ];
    const DAYS: [&str; 7] = [
        "Sunday",
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
    ];
    const CN_DAYS: [&str; 7] = [
        "星期日",
        "星期一",
        "星期二",
        "星期三",
        "星期四",
        "星期五",
        "星期六",
    ];
    let cn = lid.to_ascii_lowercase().starts_with("zh");
    let chars: Vec<char> = format.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if c == '\'' {
            i += 1;
            while i < chars.len() && chars[i] != '\'' {
                out.push(chars[i]);
                i += 1;
            }
            i += 1;
            continue;
        }
        let n = chars[i..].iter().take_while(|x| **x == c).count();
        match c {
            'y' => {
                if n <= 2 {
                    out.push_str(&format!("{:02}", y.rem_euclid(100)));
                } else {
                    out.push_str(&format!("{y:04}"));
                }
            }
            'M' => match n {
                1 => out.push_str(&m.to_string()),
                2 => out.push_str(&format!("{m:02}")),
                3 if cn => out.push_str(&format!("{m}月")),
                3 => out.push_str(&MONTHS[m as usize - 1][..3]),
                _ if cn => out.push_str(CN_MONTHS[m as usize - 1]),
                _ => out.push_str(MONTHS[m as usize - 1]),
            },
            'd' => match n {
                1 => out.push_str(&d.to_string()),
                2 => out.push_str(&format!("{d:02}")),
                3 if cn => out.push_str(&CN_DAYS[weekday(y, m, d)][6..]),
                3 => out.push_str(&DAYS[weekday(y, m, d)][..3]),
                _ if cn => out.push_str(CN_DAYS[weekday(y, m, d)]),
                _ => out.push_str(DAYS[weekday(y, m, d)]),
            },
            c => {
                for _ in 0..n {
                    out.push(c);
                }
            }
        }
        i += n;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_follow_their_format() {
        assert_eq!(
            format_date("yyyy年M月d日", "zh-CN", 2026, 12, 8),
            "2026年12月8日"
        );
        assert_eq!(format_date("yyyy/MM/dd", "", 2026, 3, 5), "2026/03/05");
        assert_eq!(
            format_date("dddd, MMMM d, yyyy", "en-US", 2026, 12, 8),
            "Tuesday, December 8, 2026"
        );
        assert_eq!(
            format_date("yyyy'年'M'月'd'日' dddd", "zh-CN", 2026, 12, 8),
            "2026年12月8日 星期二"
        );
        assert_eq!(parse_date("2026-12-08T09:00:00Z"), Some((2026, 12, 8)));
        assert_eq!(parse_date("2026-02-30"), None);
    }
}
