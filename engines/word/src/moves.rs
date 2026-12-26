//! 先按原稿安排正文块，再把不相交的文字编辑映到新段号。表格和文本框随宿主一起走。
use crate::{
    Document, Error, Result,
    dom::{is, wattr},
    edit::{Edit, In},
    patch,
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Move {
    para: usize,
    starts_with: String,
    end_para: Option<usize>,
    #[serde(default)]
    subtree: bool,
    before: Option<usize>,
    after: Option<usize>,
    target_starts_with: String,
}
#[derive(Serialize)]
pub(crate) struct Moved {
    pub para: usize,
    pub end_para: usize,
    pub new_para: usize,
}
pub(crate) struct Plan {
    pub doc: Document,
    pub moves: Vec<Moved>,
    pub numbers: Vec<usize>,
}

/// 一对范围标记（书签、批注、可编辑区）各在正文的第几块。
struct Span<'a> {
    key: &'a str,
    id: &'a str,
    name: &'a str,
    start: usize,
    end: Option<usize>,
}
impl Span<'_> {
    /// Word 复制粘贴时自己留的书签，常常横跨好几页，没人看也没人引用。
    fn automatic(&self) -> bool {
        self.key == "bookmark" && (self.name.starts_with("OLE_LINK") || self.name == "_GoBack")
    }
    fn cut(&self) -> Error {
        let what = match self.key {
            "bookmark" => format!("书签「{}」", self.name),
            "commentRange" => "一条批注圈住的范围".into(),
            _ => "一处可编辑区域".into(),
        };
        Error::BadRange(format!(
            "只搬走了{what}的一头，把它盖住的段落一起搬，或换个位置"
        ))
    }
}

pub(crate) fn apply(doc: &Document, requests: &[Move], edits: &mut [Edit]) -> Result<Plan> {
    if requests.len() > 500 {
        return Err(Error::BadRange("一次最多移动 500 处".into()));
    }
    let reading = patch::read_all(doc)?;
    let main = doc.main_part();
    let src = doc.package().get_str(main)?;
    let tree = crate::outline::parse(&src)?;
    let body = tree
        .descendants()
        .find(|n| is(n, "body"))
        .ok_or_else(|| Error::BadRange("正文为空".into()))?;
    let blocks: Vec<_> = body
        .children()
        .filter(|n| n.is_element() && !is(n, "sectPr"))
        .collect();
    let paras = patch::body_paras(&tree);
    let mut indices = HashMap::new();
    let mut offsets = vec![1];
    let mut cuts = vec![true];
    let mut section = vec![0];
    let mut ranges = HashSet::new();
    let mut spans: Vec<Span> = Vec::new();
    let mut fields = 0i32;
    let mut joins = false;
    let mut move_pairs = HashMap::new();
    for (i, b) in blocks.iter().enumerate() {
        indices.insert(b.id(), i);
        let mut count = 0;
        for n in b
            .descendants()
            .filter(|n| n.tag_name().namespace() == Some(crate::NS_W))
        {
            let name = n.tag_name().name();
            if name == "p" {
                count += 1;
            }
            if name == "fldChar" {
                match wattr(n, "fldCharType") {
                    Some("begin") => fields += 1,
                    Some("end") => fields -= 1,
                    _ => {}
                }
                if fields < 0 {
                    return Err(Error::NotEditable("原文域不配对".into()));
                }
            }
            if let Some(key @ ("bookmark" | "commentRange" | "perm")) = name
                .strip_suffix("Start")
                .or_else(|| name.strip_suffix("End"))
            {
                let id = wattr(n, "id").unwrap_or_default();
                if name.ends_with("Start") {
                    spans.push(Span {
                        key,
                        id,
                        name: wattr(n, "name").unwrap_or_default(),
                        start: i,
                        end: None,
                    });
                } else if let Some(open) = spans
                    .iter_mut()
                    .rev()
                    .find(|s| s.key == key && s.id == id && s.end.is_none())
                {
                    open.end = Some(i);
                }
            } else if let Some(key) = name
                .strip_suffix("Start")
                .or_else(|| name.strip_suffix("End"))
                && matches!(
                    key,
                    "moveFromRange"
                        | "moveToRange"
                        | "customXmlInsRange"
                        | "customXmlDelRange"
                        | "customXmlMoveFromRange"
                        | "customXmlMoveToRange"
                )
            {
                let id = wattr(n, "id").unwrap_or_default();
                if name.ends_with("Start") {
                    ranges.insert((key, id));
                } else if !ranges.remove(&(key, id)) {
                    return Err(Error::NotEditable("原文范围不配对".into()));
                }
            }
            if matches!(name, "moveFromRangeStart" | "moveToRangeStart")
                && let Some(id) = wattr(n, "name")
            {
                move_pairs.entry(id).or_insert(Vec::new()).push(i);
            }
        }
        if is(b, "p") {
            joins = b
                .children()
                .filter(|n| is(n, "pPr"))
                .flat_map(|n| n.children())
                .filter(|n| is(n, "rPr"))
                .flat_map(|n| n.children())
                .any(|n| is(&n, "del") || is(&n, "ins") || is(&n, "moveFrom") || is(&n, "moveTo"));
        }
        cuts.push(fields == 0 && ranges.is_empty() && !joins);
        offsets.push(offsets[i] + count);
        section.push(section[i] + usize::from(b.descendants().any(|n| is(&n, "sectPr"))));
    }
    if offsets.last().copied() != Some(paras.len() + 1) || reading.paras.len() != paras.len() {
        return Err(Error::NotEditable("正文块与段落编号不一致".into()));
    }
    let locate = |num: usize, prefix: &str| -> Result<usize> {
        if num == 0 || prefix.trim().is_empty() {
            return Err(Error::BadRange("移动要写源段和目标段开头".into()));
        }
        patch::locate(&reading, num, prefix).map_err(|(kind, msg)| {
            if kind == "para_mismatch" {
                Error::ParaMismatch(msg)
            } else {
                Error::BadRange(msg)
            }
        })?;
        let p = paras
            .get(num - 1)
            .ok_or_else(|| Error::BadRange("段号超出正文".into()))?;
        indices
            .get(&p.id())
            .copied()
            .ok_or_else(|| Error::BadRange("只能定位正文顶层段落，表格、文本框随整节移动".into()))
    };
    if fields != 0 || !ranges.is_empty() {
        return Err(Error::NotEditable("原文范围或域没有配对".into()));
    }
    let mut sources = vec![None; blocks.len()];
    let mut targets = Vec::new();
    let mut insert = vec![Vec::new(); blocks.len() + 1];
    let mut moves = Vec::new();
    for (index, m) in requests.iter().enumerate() {
        let a = locate(m.para, &m.starts_with)?;
        let b = match (m.subtree, m.end_para) {
            (true, None) => {
                let level = reading.paras[m.para - 1].heading;
                if level == 0 {
                    return Err(Error::BadRange("subtree 要从标题开始".into()));
                }
                (a + 1..blocks.len())
                    .find(|&j| {
                        is(&blocks[j], "p")
                            && matches!(reading.paras[offsets[j]-1].heading,h if h>0 && h<=level)
                    })
                    .unwrap_or(blocks.len())
            }
            (true, Some(_)) => {
                return Err(Error::BadRange("subtree 和 end_para 只能写一种".into()));
            }
            (false, None) => a + 1,
            (false, Some(n)) => paras
                .get(n.wrapping_sub(1))
                .and_then(|p| indices.get(&p.id()))
                .filter(|&&j| j >= a)
                .map(|j| j + 1)
                .ok_or_else(|| Error::BadRange("end_para 要在起点之后且为顶层段落".into()))?,
        };
        let (num, after) = match (m.before, m.after) {
            (Some(n), None) => (n, false),
            (None, Some(n)) => (n, true),
            _ => return Err(Error::BadRange("before 和 after 选一个".into())),
        };
        let target = locate(num, &m.target_starts_with)?;
        let dest = target + usize::from(after);
        if section[a] != section[b] || section[a] != section[dest] {
            return Err(Error::BadRange(
                "整节按标题层级算，不能移动或跨过页面分节符".into(),
            ));
        }
        if !cuts[a] || !cuts[b] || !cuts[dest] {
            return Err(Error::BadRange(
                "起点、终点或目标在目录这类跨段的域里，或在修订过的段落标记上".into(),
            ));
        }
        if sources[a..b].iter().any(Option::is_some) {
            return Err(Error::BadRange("移动的源范围重叠".into()));
        }
        sources[a..b].fill(Some(index));
        targets.push(target);
        insert[dest].extend(a..b);
        moves.push(Moved {
            para: m.para,
            end_para: offsets[b] - 1,
            new_para: 0,
        });
    }
    if targets.iter().any(|&i| sources[i].is_some()) {
        return Err(Error::BadRange("目标落在移动范围里".into()));
    }
    for pair in move_pairs.values() {
        if pair.iter().any(|&i| sources[i] != sources[pair[0]]) {
            return Err(Error::BadRange("移动修订的两端必须一起搬".into()));
        }
    }
    spans.retain(|s| s.end.is_some_and(|end| end != s.start));
    for s in &spans {
        if !s.automatic() && sources[s.start] != sources[s.end.unwrap()] {
            return Err(s.cut());
        }
    }
    let mut order = Vec::with_capacity(blocks.len());
    for (i, group) in insert.into_iter().enumerate() {
        order.extend(group);
        if i < blocks.len() && sources[i].is_none() {
            order.push(i)
        }
    }
    let mut place = vec![0; blocks.len()];
    for (slot, &from) in order.iter().enumerate() {
        place[from] = slot;
    }
    if let Some(s) = spans.iter().find(|s| {
        let end = s.end.unwrap();
        place[s.start] > place[end]
            || !s.automatic()
                && (place[end] - place[s.start] != end - s.start
                    || place[s.start..=end]
                        .iter()
                        .any(|&i| !(place[s.start]..=place[end]).contains(&i)))
    }) {
        return Err(s.cut());
    }
    let mut numbers = vec![0; paras.len() + 1];
    let mut new = 1;
    let mut xml = String::with_capacity(src.len());
    let mut pos = 0;
    for (slot, &from) in blocks.iter().zip(&order) {
        let range = slot.range();
        xml.push_str(&src[pos..range.start]);
        xml.push_str(&src[blocks[from].range()]);
        pos = range.end;
        for (old, number) in numbers
            .iter_mut()
            .enumerate()
            .take(offsets[from + 1])
            .skip(offsets[from])
        {
            if let Some(i) = sources[from]
                && old == moves[i].para
            {
                moves[i].new_para = new;
            }
            *number = new;
            new += 1;
        }
    }
    xml.push_str(&src[pos..]);
    for (kind, tag) in [
        (In::Footnote, "footnoteReference"),
        (In::Endnote, "endnoteReference"),
    ] {
        if !edits.iter().any(|e| e.place == kind && e.note.is_some()) {
            continue;
        }
        let mut seen = HashSet::new();
        let ids: Vec<_> = tree
            .descendants()
            .filter(|n| is(n, tag))
            .filter_map(|n| wattr(n, "id"))
            .filter(|id| seen.insert(*id))
            .collect();
        for e in edits.iter_mut().filter(|e| e.place == kind) {
            if let Some(k) = e.note.filter(|k| *k > 0 && *k <= ids.len()) {
                e.id = Some(
                    ids.get(k - 1)
                        .and_then(|id| id.parse().ok())
                        .ok_or_else(|| Error::BadRange(format!("原稿找不到第 {k} 条注释")))?,
                );
                e.note = None;
            }
        }
    }
    for e in edits.iter_mut().filter(|e| e.place == In::Body) {
        if moves
            .iter()
            .any(|m| (m.para..=m.end_para).contains(&e.para))
        {
            return Err(Error::BadRange("文字编辑和移动源重叠".into()));
        }
        if let Some(n) = numbers.get(e.para) {
            e.para = *n;
        }
    }
    let mut pkg = doc.package().clone();
    pkg.set(main, xml.into_bytes());
    let bytes = pkg.write()?;
    crate::verify::moves::check(&doc.package().write()?, &bytes, &order)?;
    Ok(Plan {
        doc: Document::open(&bytes)?,
        moves,
        numbers,
    })
}
