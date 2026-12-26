//! 两个包都从 ZIP 读。逐个比较完整块，再看接受和拒绝修订两种视图。
use super::{pkg, revisions};
use crate::{Error, NS_W, Result};
pub(crate) fn check(input: &[u8], output: &[u8], order: &[usize]) -> Result<()> {
    let old = pkg::open(input)?;
    let new = pkg::open(output)?;
    let fail = || Error::VerifyFailed("移动前后正文块不一致".into());
    if old.main_part() != new.main_part() || old.package().names() != new.package().names() {
        return Err(fail());
    }
    for p in &old.package().entries {
        if p.name != old.main_part() && new.package().get(&p.name) != Some(p.data.as_slice()) {
            return Err(fail());
        }
    }
    let before = old.package().get_str(old.main_part())?;
    let after = new.package().get_str(new.main_part())?;
    let a = super::parse(&before)?;
    let b = super::parse(&after)?;
    let blocks: Vec<_> = a
        .root_element()
        .children()
        .find(|n| n.has_tag_name((NS_W, "body")))
        .ok_or_else(fail)?
        .children()
        .filter(|n| n.is_element() && !n.has_tag_name((NS_W, "sectPr")))
        .collect();
    let actual: Vec<_> = b
        .root_element()
        .children()
        .find(|n| n.has_tag_name((NS_W, "body")))
        .ok_or_else(fail)?
        .children()
        .filter(|n| n.is_element() && !n.has_tag_name((NS_W, "sectPr")))
        .collect();
    if blocks.len() != actual.len() || order.len() != actual.len() {
        return Err(fail());
    }
    let mut positions = vec![None; blocks.len()];
    let mut expected = String::with_capacity(before.len());
    let mut last = 0;
    for (index, ((slot, &i), got)) in blocks.iter().zip(order).zip(actual).enumerate() {
        if i >= positions.len()
            || positions[i].replace(index).is_some()
            || before[blocks[i].range()] != after[got.range()]
        {
            return Err(fail());
        }
        expected.push_str(&before[last..slot.range().start]);
        expected.push_str(&before[blocks[i].range()]);
        last = slot.range().end;
    }
    expected.push_str(&before[last..]);
    if expected != after {
        return Err(fail());
    }
    let mut starts = std::collections::HashMap::new();
    for (i, b) in blocks.iter().enumerate() {
        for n in b
            .descendants()
            .filter(|n| n.tag_name().namespace() == Some(NS_W))
        {
            let key = match n.tag_name().name() {
                "bookmarkStart" | "bookmarkEnd" => "bookmark",
                "permStart" | "permEnd" => "perm",
                "commentRangeStart" | "commentRangeEnd" => "commentRange",
                _ => continue,
            };
            let id = n.attribute((NS_W, "id"));
            if n.tag_name().name().ends_with("Start") {
                let name = n.attribute((NS_W, "name")).unwrap_or_default();
                if key != "bookmark" || !(name.starts_with("OLE_LINK") || name == "_GoBack") {
                    starts.insert((key, id), i);
                }
            } else if let Some(first) = starts.remove(&(key, id)) {
                let slot = positions[first].ok_or_else(fail)?;
                let Some(members) = order.get(slot..=slot + i - first) else {
                    return Err(fail());
                };
                if members.last() != Some(&i) || members.iter().any(|j| !(first..=i).contains(j)) {
                    return Err(fail());
                }
            }
        }
    }
    for accept in [true, false] {
        let mut x = revisions::view(&before, &|_| accept).map_err(Error::VerifyFailed)?;
        let mut y = revisions::view(&after, &|_| accept).map_err(Error::VerifyFailed)?;
        x.paras.sort_unstable();
        y.paras.sort_unstable();
        if x != y {
            return Err(fail());
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn catches_wrong_order_and_changed_attributes() {
        let mut p = crate::package::Package::new();
        p.set("[Content_Types].xml", b"<Types/>".to_vec());
        let xml = format!(
            r#"<w:document xmlns:w="{NS_W}"><w:body><w:p w:rsidR="00000001"/><w:p w:rsidR="00000002"/></w:body></w:document>"#
        );
        p.set("word/document.xml", xml.as_bytes().to_vec());
        let input = p.write().unwrap();
        assert!(check(&input, &input, &[1, 0]).is_err());
        p.set(
            "word/document.xml",
            xml.replace("00000002", "00000003").into_bytes(),
        );
        assert!(check(&input, &p.write().unwrap(), &[0, 1]).is_err());
    }
}

#[cfg(test)]
#[test]
fn catches_lost_member() {
    let mut p = crate::package::Package::new();
    p.set("[Content_Types].xml", b"<Types/>".to_vec());
    let a = r#"<w:p><w:bookmarkStart w:id="1" w:name="a"/></w:p>"#;
    let b = "<w:p/>";
    let c = r#"<w:p><w:bookmarkEnd w:id="1"/></w:p>"#;
    let mut bytes = Vec::new();
    for body in [format!("{a}{b}{c}"), format!("{a}{c}{b}")] {
        p.set(
            "word/document.xml",
            format!(r#"<w:document xmlns:w="{NS_W}"><w:body>{body}</w:body></w:document>"#)
                .into_bytes(),
        );
        bytes.push(p.write().unwrap());
    }
    assert!(check(&bytes[0], &bytes[0], &[0, 1, 2]).is_ok());
    assert!(check(&bytes[0], &bytes[1], &[0, 2, 1]).is_err());
}
