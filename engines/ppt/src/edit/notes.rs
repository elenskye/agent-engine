//! 备注页、备注母版怎么写：新建整份、给已有的页加备注共用。
use super::{
    A, CT, P, R, Refused,
    package::{DECL, Package, Rel},
    text::{Line, Look, paragraphs, parse},
};
use crate::model::Deck;
use std::fmt::Write;

/// 一页的外壳：`sld`、`notes`、`notesMaster` 都是这个样子。
pub(super) fn page_xml(tag: &str, shapes: &str, extra: &str, tail: &str) -> Vec<u8> {
    format!(
        r#"{DECL}<p:{tag} xmlns:a="{A}" xmlns:r="{R}" xmlns:p="{P}"><p:cSld>{}<p:spTree><p:nvGrpSpPr><p:cNvPr id="1" name=""/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="0" cy="0"/><a:chOff x="0" y="0"/><a:chExt cx="0" cy="0"/></a:xfrm></p:grpSpPr>{shapes}</p:spTree>{extra}</p:cSld>{tail}</p:{tag}>"#,
        if tag == "notesMaster" {
            r#"<p:bg><p:bgRef idx="1001"><a:schemeClr val="bg1"/></p:bgRef></p:bg>"#
        } else {
            ""
        }
    )
    .into_bytes()
}

pub(super) fn notes_xml(text: &str) -> Vec<u8> {
    let shapes = format!(
        r#"<p:sp><p:nvSpPr><p:cNvPr id="2" name="幻灯片"/><p:cNvSpPr><a:spLocks noGrp="1" noRot="1" noChangeAspect="1"/></p:cNvSpPr><p:nvPr><p:ph type="sldImg"/></p:nvPr></p:nvSpPr><p:spPr/></p:sp><p:sp><p:nvSpPr><p:cNvPr id="3" name="备注"/><p:cNvSpPr><a:spLocks noGrp="1"/></p:cNvSpPr><p:nvPr><p:ph type="body" idx="1"/></p:nvPr></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/><a:lstStyle/>{}</p:txBody></p:sp>"#,
        paragraphs(&note_lines(text), &Look::default())
    );
    page_xml(
        "notes",
        &shapes,
        "",
        "<p:clrMapOvr><a:masterClrMapping/></p:clrMapOvr>",
    )
}

/// 备注页的关系：备注母版和它所属的页。
pub(super) fn notes_rels(note: &str, master: &str, slide: &str) -> Vec<Rel> {
    vec![
        Rel::to(note, "rId1".into(), format!("{R}/notesMaster"), master),
        Rel::to(note, "rId2".into(), format!("{R}/slide"), slide),
    ]
}

pub(super) fn note_lines(text: &str) -> Vec<Line> {
    parse(text, true)
}

/// 模板没有备注母版：新建一个，主题另存一份（和幻灯片母版共用，PowerPoint 会要修复）。
pub(super) fn add_master(package: &mut Package, deck: &Deck) -> Result<String, Refused> {
    let master = deck
        .masters
        .first()
        .ok_or_else(|| Refused::one("damaged", "没有可读取的幻灯片母版，备注写不进去。"))?;
    let source = package.actual(&master.theme.part);
    let theme = package.free("ppt/theme/theme", "xml");
    let bytes = package
        .bytes(&source)
        .map_err(|_| Refused::one("damaged", "模板的主题读不出来，备注写不进去。"))?;
    let rels = package.rels(&source)?;
    let rels = rels
        .into_iter()
        .map(|r| match &r.part {
            Some(part) => Rel::to(&theme, r.id, r.ty, part),
            None => r,
        })
        .collect();
    package.put(&theme, &format!("{CT}.theme+xml"), bytes);
    package.set_rels(&theme, rels);
    let part = package.free("ppt/notesMasters/notesMaster", "xml");
    let frame = |x, y, w, h| {
        format!(
            r#"<a:xfrm><a:off x="{x}" y="{y}"/><a:ext cx="{w}" cy="{h}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom>"#
        )
    };
    let shapes = format!(
        r#"<p:sp><p:nvSpPr><p:cNvPr id="2" name="幻灯片"/><p:cNvSpPr><a:spLocks noGrp="1" noRot="1" noChangeAspect="1"/></p:cNvSpPr><p:nvPr><p:ph type="sldImg" idx="2"/></p:nvPr></p:nvSpPr><p:spPr>{}<a:noFill/><a:ln w="12700"><a:solidFill><a:schemeClr val="tx1"/></a:solidFill></a:ln></p:spPr></p:sp><p:sp><p:nvSpPr><p:cNvPr id="3" name="备注"/><p:cNvSpPr><a:spLocks noGrp="1"/></p:cNvSpPr><p:nvPr><p:ph type="body" sz="quarter" idx="3"/></p:nvPr></p:nvSpPr><p:spPr>{}</p:spPr><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:rPr lang="zh-CN" altLang="en-US"/><a:t>备注</a:t></a:r></a:p></p:txBody></p:sp>"#,
        frame(685_800, 1_143_000, 5_486_400, 3_086_100),
        frame(685_800, 4_400_550, 5_486_400, 3_600_450)
    );
    let mut tail = String::from(
        r#"<p:clrMap bg1="lt1" tx1="dk1" bg2="lt2" tx2="dk2" accent1="accent1" accent2="accent2" accent3="accent3" accent4="accent4" accent5="accent5" accent6="accent6" hlink="hlink" folHlink="folHlink"/><p:notesStyle>"#,
    );
    for level in 1..=9 {
        let _ = write!(
            tail,
            r#"<a:lvl{level}pPr marL="{}" algn="l" defTabSz="914400" rtl="0" eaLnBrk="1" latinLnBrk="0" hangingPunct="1"><a:defRPr sz="1200" kern="1200"><a:solidFill><a:schemeClr val="tx1"/></a:solidFill><a:latin typeface="+mn-lt"/><a:ea typeface="+mn-ea"/><a:cs typeface="+mn-cs"/></a:defRPr></a:lvl{level}pPr>"#,
            (level - 1) * 457_200
        );
    }
    tail.push_str("</p:notesStyle>");
    package.put(
        &part,
        &format!("{CT}.presentationml.notesMaster+xml"),
        page_xml("notesMaster", &shapes, "", &tail),
    );
    package.set_rels(
        &part,
        vec![Rel::to(&part, "rId1".into(), format!("{R}/theme"), &theme)],
    );
    Ok(part)
}
