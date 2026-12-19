//! 读回来和原来比：说过要动的地方之外，求值后的样子一处不变；换了字的地方正是要的字。
use super::{
    retext::Want,
    session::{Origin, Touch},
};
use crate::{
    model::{Anchor, Comment, Deck, ElementId, Page, SpanKind, TextBody},
    read::render::cell_address,
};
use serde_json::{Value, json};

/// 不一样的交回一句在哪。
pub(super) fn compare(
    old: &Deck,
    new: &Deck,
    pages: &[Origin],
    touched: &[Vec<Touch>],
) -> Result<(), String> {
    if new.pages.len() != pages.len() {
        return Err(format!(
            "应该有 {} 页，读回来 {} 页",
            pages.len(),
            new.pages.len()
        ));
    }
    let whole = |deck: &Deck| json!([deck.size, deck.masters]);
    if whole(old) != whole(new) {
        return Err("母版或页面大小变了".into());
    }
    // 页没动的，节、放映、读的时候的提醒也不该变；动了页的由那条改动自己核对。
    let still = pages
        .iter()
        .copied()
        .eq((0..old.pages.len()).map(Origin::Kept));
    if still {
        if json!([old.sections, old.shows]) != json!([new.sections, new.shows]) {
            return Err("节或自定义放映变了".into());
        }
        if let Some(w) = new.warnings.iter().find(|w| !old.warnings.contains(w)) {
            return Err(format!("读回来多了一条提醒：{w}"));
        }
    }
    let place = |page: usize| pages.iter().position(|o| *o == Origin::Kept(page));
    for (origin, now) in pages.iter().zip(&new.pages) {
        let Origin::Kept(i) = *origin else { continue };
        let was = &old.pages[i];
        let touched = &touched[i];
        let at = format!("原来的第 {} 页", was.number);
        let (mut a, mut b) = (view(was), view(now));
        relink(&mut a, &|n| place(n - 1).map(|i| i + 1));
        relink(&mut b, &Some);
        for touch in touched {
            mask(&mut a, touch);
            mask(&mut b, touch);
        }
        if a != b {
            return Err(format!("{at}没点到的地方变了（{}）", first_change(&a, &b)));
        }
        let same = was.comments.len() == now.comments.len()
            && was
                .comments
                .iter()
                .zip(&now.comments)
                .all(|(a, b)| same_comment(a, b, touched));
        if !same {
            return Err(format!("{at}的批注变了"));
        }
    }
    Ok(())
}

/// 一页里要比的：不看页码和部件名，批注另比。
fn view(page: &Page) -> Value {
    json!({
        "slide_id": page.slide_id,
        "creation_id": page.creation_id,
        "layout": page.layout,
        "hidden": page.hidden,
        "background": page.background,
        "elements": page.elements,
        "notes": page.notes.as_ref().map(|n| &n.text),
        "animated": page.animated,
        "transition": page.transition,
    })
}

/// 链接里的页码换成改完以后的；指的页删掉了的不比，由删页那条改动自己管。
fn relink(value: &mut Value, place: &dyn Fn(usize) -> Option<usize>) {
    match value {
        Value::Object(map) => {
            for (key, value) in map {
                let page = value.get("page").and_then(Value::as_u64);
                match page.filter(|_| key == "link") {
                    Some(n) => *value = json!({ "page": place(n as usize) }),
                    None => relink(value, place),
                }
            }
        }
        Value::Array(list) => list.iter_mut().for_each(|v| relink(v, place)),
        _ => {}
    }
}

/// 说过要动的地方抹平。
fn mask(page: &mut Value, touch: &Touch) {
    match touch {
        Touch::Notes => page["notes"] = Value::Null,
        Touch::Hidden => page["hidden"] = Value::Null,
        Touch::Page => {
            for key in ["layout", "background", "elements", "animated", "transition"] {
                page[key] = Value::Null;
            }
        }
        Touch::Element(id) => {
            if let Some((list, i)) = locate(&mut page["elements"], &id.to_string()) {
                list.remove(i);
            }
        }
        Touch::Text { id, cell } => {
            let Some((list, i)) = locate(&mut page["elements"], &id.to_string()) else {
                return;
            };
            let text = match cell {
                None => list[i].get_mut("text"),
                Some((row, col)) => {
                    list[i].pointer_mut(&format!("/kind/table/rows/{row}/cells/{col}/text"))
                }
            };
            // 缩字的比例跟着字过期；是哪种缩法另在 [`text`] 里比。
            if let Some(text) = text.filter(|t| t.is_object()) {
                text["paras"] = Value::Null;
                text["autofit"] = Value::Null;
            }
        }
    }
}

fn locate<'v>(elements: &'v mut Value, id: &str) -> Option<(&'v mut Vec<Value>, usize)> {
    let list = elements.as_array_mut()?;
    if let Some(i) = list.iter().position(|e| e["id"] == id) {
        return Some((list, i));
    }
    list.iter_mut()
        .filter_map(|e| e.pointer_mut("/kind/group"))
        .find_map(|group| locate(group, id))
}

/// 哪一块不一样，给出错时看。
fn first_change(a: &Value, b: &Value) -> String {
    let (Some(a), Some(b)) = (a.as_object(), b.as_object()) else {
        return String::new();
    };
    let key = a.keys().find(|k| a.get(*k) != b.get(*k));
    let Some(key) = key else {
        return String::new();
    };
    let empty = vec![];
    let list = |v: &Value| v.as_array().cloned().unwrap_or_else(|| empty.clone());
    let (a, b) = (list(&a[key]), list(&b[key]));
    let element = a.iter().zip(&b).find(|(a, b)| a != b);
    match element.and_then(|(a, _)| a["id"].as_str()) {
        Some(id) => format!("[{id}]"),
        None => key.clone(),
    }
}

fn same_comment(old: &Comment, new: &Comment, touched: &[Touch]) -> bool {
    let words = |c: &Comment| json!([c.id, c.author, c.time, c.text, c.resolved, c.replies]);
    if words(old) != words(new) {
        return false;
    }
    let (id, cell) = match &old.anchor {
        Anchor::Text { id, cell, .. } => (id, cell.as_deref()),
        Anchor::Element(id) | Anchor::Lost(id) => (id, None),
        _ => return old.anchor == new.anchor,
    };
    let loose = touched.iter().any(|t| match t {
        Touch::Page => true,
        Touch::Element(e) => id.0.starts_with(&e.0),
        _ => false,
    });
    if loose || old.anchor == new.anchor {
        return true;
    }
    let retexted = touched.iter().any(|t| match t {
        Touch::Text { id: e, cell: c } => {
            let address = c.map(|(row, col)| cell_address(row + 1, col));
            e == id && address.as_deref() == cell
        }
        _ => false,
    });
    // 改了字的框：选中的还是那几个字，或者挂到了整个框上。
    retexted
        && match (&old.anchor, &new.anchor) {
            (
                Anchor::Text { quote, cell, .. },
                Anchor::Text {
                    id: e,
                    quote: q,
                    cell: c,
                    ..
                },
            ) => e == id && q == quote && c == cell,
            (Anchor::Text { .. }, Anchor::Element(e)) => e == id,
            _ => false,
        }
}

/// 换了字的地方读回来正是要的：每段的字、级别、写了 `**` 的粗体；说没动的段整段一样。
pub(super) fn text(old: &Page, new: &Page, spot: &Touch, want: &[Want]) -> Result<(), String> {
    let bad = |what: &str| {
        let at = match spot {
            Touch::Text { id, .. } => format!(" [{id}]"),
            _ => "备注".into(),
        };
        format!("{at}的{what}和要的不一样")
    };
    let was = body(old, spot);
    let now = body(new, spot).ok_or_else(|| bad("字"))?;
    let fit = |b: &TextBody| std::mem::discriminant(&b.autofit.value);
    if was.is_some_and(|was| fit(was) != fit(now)) {
        return Err(bad("自动缩字"));
    }
    if now.paras.len() != want.len() {
        return Err(bad("段数"));
    }
    for (para, want) in now.paras.iter().zip(want) {
        if para.level != want.level || para.plain() != want.text {
            return Err(bad("字"));
        }
        let bold: Vec<bool> = para
            .spans
            .iter()
            .flat_map(|s| {
                let chars = if s.what == SpanKind::Break {
                    1
                } else {
                    s.text.chars().count()
                };
                std::iter::repeat_n(s.props.bold.value, chars)
            })
            .collect();
        if want.bold.iter().any(|i| bold.get(*i) != Some(&true)) {
            return Err(bad("粗体"));
        }
        if let Some(i) = want.same {
            // 链接里的页码可能因为挪页变了，别处比过。
            let view = |p| {
                let mut v = json!(p);
                relink(&mut v, &|_| None);
                v
            };
            if was.map(|was| view(&was.paras[i])) != Some(view(para)) {
                return Err(bad("没动的段"));
            }
        }
    }
    Ok(())
}

/// 这一处的字；没有的是 `None`。
pub(super) fn body<'p>(page: &'p Page, spot: &Touch) -> Option<&'p TextBody> {
    let element = |id: &ElementId| page.find(id);
    match spot {
        Touch::Notes => page.notes.as_ref().map(|n| &n.text),
        Touch::Text { id, cell: None } => element(id)?.text.as_ref(),
        Touch::Text {
            id,
            cell: Some((row, col)),
        } => match &element(id)?.kind {
            crate::model::Kind::Table(t) => Some(&t.rows.get(*row)?.cells.get(*col)?.text),
            _ => None,
        },
        _ => None,
    }
}
