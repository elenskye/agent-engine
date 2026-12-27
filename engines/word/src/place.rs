//! 位置：正文、脚注、尾注、页眉页脚里的第几段（`docs/design.md` §12.1）。`word_edit` 和各写工具的 `ops` 共用同一组
//! 可选字段 `in`、`note`、`id`、`section`、`kind`；各容器自己从 1 编段，文本框里的段用它所在容器的编号。
//!
//! 部件一律按正文的关系找实际路径；一节没有自己的页眉页脚时照 Word 往前找同一类的引用。

use roxmltree::{Document as Tree, Node};

use crate::edit::In;
use crate::patch::{Rels, child, is};
use crate::read::{Container, HeaderKind, Para, Reading};
use crate::{NS_R, NS_W};

/// 在哪个容器里（`ops` 的 `in`、`note`、`id`、`section`、`kind`）
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Place {
    pub place: In,
    pub note: Option<usize>,
    pub id: Option<i64>,
    pub section: Option<usize>,
    pub kind: Option<HeaderKind>,
}

/// 找到的一段
pub(crate) struct Found {
    pub(crate) part: String,
    pub(crate) loc: Locator,
    pub(crate) info: Para,
    /// 页眉页脚：用同一个部件、同一类的各节（从 1 起）
    pub(crate) shared: Vec<usize>,
}

/// 一段在部件里的位置
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Locator {
    /// 正文：第几段（从 0 起，和「读」的编号差 1）
    Body(usize),
    /// 脚注、尾注：`w:id` 和这一条里的第几段（从 0 起）
    Note { endnote: bool, id: String, k: usize },
    /// 页眉页脚部件里的第几段（从 0 起）
    Part(usize),
}

impl Locator {
    pub(crate) fn node<'a, 'i>(&self, tree: &'a Tree<'i>) -> Option<Node<'a, 'i>> {
        match self {
            Locator::Body(i) => {
                let body = tree.descendants().find(|n| is(n, "body"))?;
                body.descendants().filter(|n| is(n, "p")).nth(*i)
            }
            Locator::Note { endnote, id, k } => {
                let tag = if *endnote { "endnote" } else { "footnote" };
                let note = tree
                    .descendants()
                    .find(|n| is(n, tag) && n.attribute((NS_W, "id")) == Some(id.as_str()))?;
                note.descendants().filter(|n| is(n, "p")).nth(*k)
            }
            Locator::Part(k) => tree.descendants().filter(|n| is(n, "p")).nth(*k),
        }
    }

    /// 同一个容器里，段号差 `by` 的那一段
    pub(crate) fn step(&self, by: usize) -> Locator {
        match self {
            Locator::Body(i) => Locator::Body(i + by),
            Locator::Note { endnote, id, k } => Locator::Note {
                endnote: *endnote,
                id: id.clone(),
                k: k + by,
            },
            Locator::Part(k) => Locator::Part(k + by),
        }
    }
}

/// 位置 → 部件、段、「读」给的这一段；不行交（给人看的位置，原因），都是 `bad_range`
pub(crate) fn resolve(
    at: &Place,
    para: usize,
    reading: &Reading,
    main_tree: &Tree,
    main: &str,
    rels: &Rels,
) -> std::result::Result<Found, (String, String)> {
    match at.place {
        In::Body => {
            let label = format!("第 {} 段", para);
            if para == 0 || para > reading.total {
                return Err((
                    label,
                    format!("没有第 {} 段：正文一共 {} 段", para, reading.total),
                ));
            }
            let info = reading.paras[para - 1].clone();
            Ok(Found {
                part: main.to_string(),
                loc: Locator::Body(para - 1),
                info,
                shared: Vec::new(),
            })
        }
        In::Footnote | In::Endnote => {
            let endnote = at.place == In::Endnote;
            let name = if endnote { "尾注" } else { "脚注" };
            // 正文里第几次引用的是哪一条（和「读」的编号一样）
            let tag = if endnote {
                "endnoteReference"
            } else {
                "footnoteReference"
            };
            let mut order: Vec<&str> = Vec::new();
            for r in main_tree.descendants().filter(|d| is(d, tag)) {
                let id = r.attribute((NS_W, "id")).unwrap_or("");
                if !order.contains(&id) {
                    order.push(id);
                }
            }
            let (id, label) = match (at.note.filter(|n| *n > 0), at.id) {
                (Some(n), _) => match order.get(n - 1) {
                    Some(id) => (id.to_string(), format!("{name} {n}")),
                    None => {
                        return Err((
                            format!("{name} {n}"),
                            format!("没有{name} {n}：正文里一共引用了 {} 条", order.len()),
                        ));
                    }
                },
                (None, Some(id)) => {
                    let id = id.to_string();
                    let label = match order.iter().position(|x| *x == id) {
                        Some(k) => format!("{name} {}", k + 1),
                        None => format!("{name}（id {id}）"),
                    };
                    (id, label)
                }
                (None, None) => {
                    return Err((
                        name.into(),
                        format!("改{name}要写 note：第几条（和读出的「{name} N」一样）"),
                    ));
                }
            };
            let id_num: i64 = id.parse().unwrap_or(0);
            let paras: Vec<&Para> = reading
                .notes
                .iter()
                .filter(|p| match p.container {
                    Container::Footnote { id } => !endnote && id == id_num,
                    Container::Endnote { id } => endnote && id == id_num,
                    _ => false,
                })
                .collect();
            let Some(info) = paras.get(para.wrapping_sub(1)) else {
                let why = format!("{label}没有第 {} 段：一共 {} 段", para, paras.len());
                return Err((label, why));
            };
            let part = rels
                .by_type(if endnote { "endnotes" } else { "footnotes" })
                .unwrap_or(if endnote {
                    "word/endnotes.xml"
                } else {
                    "word/footnotes.xml"
                })
                .to_string();
            Ok(Found {
                part,
                loc: Locator::Note {
                    endnote,
                    id,
                    k: para - 1,
                },
                info: (*info).clone(),
                shared: Vec::new(),
            })
        }
        In::Header | In::Footer => {
            let footer = at.place == In::Footer;
            let kind = at.kind.unwrap_or_default();
            let s = at.section.unwrap_or(1);
            let what = match (footer, kind) {
                (false, HeaderKind::Default) => "页眉",
                (false, HeaderKind::First) => "首页页眉",
                (false, HeaderKind::Even) => "偶数页页眉",
                (true, HeaderKind::Default) => "页脚",
                (true, HeaderKind::First) => "首页页脚",
                (true, HeaderKind::Even) => "偶数页页脚",
            };
            let label = format!("第 {s} 节{what}");
            let Some(body) = main_tree.descendants().find(|n| is(n, "body")) else {
                return Err((label, "正文找不到".into()));
            };
            let mut sects: Vec<Node> = body
                .children()
                .filter(|c| is(c, "p"))
                .filter_map(|p| child(p, "pPr").and_then(|pp| child(pp, "sectPr")))
                .collect();
            sects.extend(child(body, "sectPr"));
            let refname = if footer {
                "footerReference"
            } else {
                "headerReference"
            };
            let part_of = |sect: Node| -> Option<String> {
                sect.children()
                    .filter(|c| is(c, refname))
                    .find(|r| {
                        let k = match r.attribute((NS_W, "type")) {
                            Some("first") => HeaderKind::First,
                            Some("even") => HeaderKind::Even,
                            _ => HeaderKind::Default,
                        };
                        k == kind
                    })
                    .and_then(|r| r.attribute((NS_R, "id")))
                    .and_then(|id| rels.by_id(id))
                    .map(str::to_string)
            };
            if s == 0 || s > sects.len() {
                return Err((label, format!("没有第 {s} 节：一共 {} 节", sects.len())));
            }
            // 每节实际用的部件：自己没有就照前面一节的
            let mut used: Vec<Option<String>> = Vec::new();
            for sect in &sects {
                let own = part_of(*sect).or_else(|| used.last().cloned().flatten());
                used.push(own);
            }
            let Some(part) = used[s - 1].clone() else {
                return Err((label, format!("第 {s} 节没有{what}（前面的节也没有）")));
            };
            let shared: Vec<usize> = (1..=sects.len())
                .filter(|i| used[i - 1].as_deref() == Some(part.as_str()))
                .collect();
            // 「读」把一个部件记在用它的第一节下面
            let first = sects
                .iter()
                .position(|x| part_of(*x).as_deref() == Some(part.as_str()))
                .map(|i| i + 1)
                .unwrap_or(s);
            let want = if footer {
                Container::Footer {
                    section: first,
                    kind,
                }
            } else {
                Container::Header {
                    section: first,
                    kind,
                }
            };
            let paras: Vec<&Para> = reading
                .headers
                .iter()
                .filter(|p| p.container == want)
                .collect();
            let Some(info) = paras.get(para.wrapping_sub(1)) else {
                return Err((
                    label,
                    format!("第 {s} 节{what}没有第 {} 段：一共 {} 段", para, paras.len()),
                ));
            };
            Ok(Found {
                part,
                loc: Locator::Part(para - 1),
                info: (*info).clone(),
                shared,
            })
        }
    }
}

/// 一个页眉页脚部件怎么用的
pub(crate) struct HeaderUse {
    pub(crate) part: String,
    pub(crate) footer: bool,
    pub(crate) kind: HeaderKind,
    /// 第一个写了引用的节（「读」把部件记在它下面）
    pub(crate) first: usize,
    /// 实际用它的各节（没有自己的照前面一节）
    pub(crate) sections: Vec<usize>,
}

/// 各节的页眉页脚，按「读」的先后（同一个部件按不同的类用几次就列几次）
pub(crate) fn header_uses(main_tree: &Tree, rels: &Rels) -> Vec<HeaderUse> {
    let Some(body) = main_tree.descendants().find(|n| is(n, "body")) else {
        return Vec::new();
    };
    let mut sects: Vec<Node> = body
        .children()
        .filter(|c| is(c, "p"))
        .filter_map(|p| child(p, "pPr").and_then(|pp| child(pp, "sectPr")))
        .collect();
    sects.extend(child(body, "sectPr"));
    let mut out: Vec<HeaderUse> = Vec::new();
    let mut now: Vec<(bool, HeaderKind, String)> = Vec::new();
    for (i, s) in sects.iter().enumerate() {
        for r in s
            .children()
            .filter(|c| is(c, "headerReference") || is(c, "footerReference"))
        {
            let footer = is(&r, "footerReference");
            let kind = match r.attribute((NS_W, "type")) {
                Some("first") => HeaderKind::First,
                Some("even") => HeaderKind::Even,
                _ => HeaderKind::Default,
            };
            let Some(part) = r.attribute((NS_R, "id")).and_then(|id| rels.by_id(id)) else {
                continue;
            };
            now.retain(|x| (x.0, x.1) != (footer, kind));
            now.push((footer, kind, part.to_string()));
            if !out
                .iter()
                .any(|u| u.part == part && u.footer == footer && u.kind == kind)
            {
                out.push(HeaderUse {
                    part: part.to_string(),
                    footer,
                    kind,
                    first: i + 1,
                    sections: Vec::new(),
                });
            }
        }
        for (footer, kind, part) in &now {
            if let Some(u) = out
                .iter_mut()
                .find(|u| u.part == *part && u.footer == *footer && u.kind == *kind)
            {
                u.sections.push(i + 1);
            }
        }
    }
    out
}
