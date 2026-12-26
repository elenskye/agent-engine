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
    let mut seen = vec![false; blocks.len()];
    let mut expected = String::with_capacity(before.len());
    let mut last = 0;
    for ((slot, &i), got) in blocks.iter().zip(order).zip(actual) {
        if i >= seen.len() || seen[i] || before[blocks[i].range()] != after[got.range()] {
            return Err(fail());
        }
        seen[i] = true;
        expected.push_str(&before[last..slot.range().start]);
        expected.push_str(&before[blocks[i].range()]);
        last = slot.range().end;
    }
    expected.push_str(&before[last..]);
    if expected != after {
        return Err(fail());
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
