//! 复制一页：页的部件另写一份，图表、工作簿、SmartArt、嵌入对象、备注各复制一份，图片、媒体、版式共用。
use super::{one, quoted, tell};
use crate::edit::{
    P, Reason, Seed, kept,
    package::Rel,
    patch::{Patch, patch, set_attr},
    session::{Session, parse},
};
use std::collections::BTreeMap;

const A16: &str = "http://schemas.microsoft.com/office/drawing/2014/main";
const P188: &str = "http://schemas.microsoft.com/office/powerpoint/2018/8/main";

/// 页和它的部件指出去的一条关系怎么办。
enum Way {
    /// 照原样指着同一个部件。
    Share,
    /// 部件复制一份，指新的。
    Copy,
    /// 不带。
    Drop,
}

fn way(kind: &str, ty: &str) -> Option<Way> {
    Some(match kind {
        "slideLayout" | "notesMaster" | "slide" | "hyperlink" | "image" | "media" | "audio"
        | "video" | "hdphoto" | "model3d" => Way::Share,
        "chart"
        | "chartEx"
        | "chartStyle"
        | "chartColorStyle"
        | "chartUserShapes"
        | "themeOverride"
        | "package"
        | "oleObject"
        | "vmlDrawing"
        | "control"
        | "activeXControlBinary"
        | "diagramData"
        | "diagramLayout"
        | "diagramQuickStyle"
        | "diagramColors"
        | "diagramDrawing"
        | "notesSlide"
        | "tags" => Way::Copy,
        // 墨迹也用这种关系；别的自定义数据有自己的编号，复制出来会重。
        "customXml" if ty == "application/inkml+xml" => Way::Copy,
        "comments" => Way::Drop,
        _ => return None,
    })
}

/// `number` 是新页改完以后的页码；交回它的部件。
pub(super) fn copy(
    s: &mut Session,
    edit: usize,
    page: usize,
    number: usize,
) -> Result<String, Vec<Reason>> {
    let source = s.source.clone();
    let old = &source.deck().pages[page];
    let from = s.package.actual(&old.part);
    let mut copier = Copier {
        seed: s.seed(edit),
        from: from.clone(),
        renamed: BTreeMap::new(),
    };
    let part = copier.part(s, &from).map_err(|why| {
        one(Reason::new(
            why.kind,
            format!("第 {} 页复制不了：{}", page + 1, why.detail),
        ))
    })?;

    let was = page + 1;
    let says = format!(
        "复制第 {was} 页{}，新的是第 {number} 页（照改之前的样子）",
        quoted(old)
    );
    let after = format!("第 {number} 页");
    tell(s, edit, was, &format!("第 {was} 页"), &after, says);
    if !old.comments.is_empty() {
        s.warnings.push(format!(
            "第 {was} 页的 {} 条批注没有带到复制出来的第 {number} 页。",
            old.comments.len()
        ));
    }
    let renamed = copier.renamed;
    s.check(Box::new(move |new, place| {
        let old = &source.deck().pages[page];
        kept::copied(old, &new.pages[number - 1], &renamed, place)
    }));
    Ok(part)
}

/// 复制一张图表和它自己的工作簿、样式、颜色：两张图共用一份工作簿，PowerPoint 会要求修复。
pub(in crate::edit) fn chart(s: &mut Session, part: &str) -> Result<String, Reason> {
    let mut copier = Copier {
        seed: s.seed(0),
        from: String::new(),
        renamed: BTreeMap::new(),
    };
    copier.part(s, part)
}

struct Copier {
    seed: Seed,
    /// 原来那一页的部件。
    from: String,
    /// 复制过的部件：旧名 → 新名。
    renamed: BTreeMap<String, String>,
}
impl Copier {
    /// 复制一个部件和它自己的那些部件；新部件和旧的在同一个文件夹，照原样留的关系写法不用变。
    fn part(&mut self, s: &mut Session, old: &str) -> Result<String, Reason> {
        s.cancel.check().map_err(crate::Error::from)?;
        if let Some(new) = self.renamed.get(old) {
            return Ok(new.clone());
        }
        let rels = s.package.rels(old)?;
        let notes = rels.iter().any(|r| r.kind() == "notesMaster");
        let bytes = if old == self.from || notes {
            let text = s.text(old)?;
            Some(renew(&text, &self.seed)?.into_bytes())
        } else {
            None
        };
        let new = s.package.duplicate(old, bytes)?;
        self.renamed.insert(old.into(), new.clone());
        let mut own = Vec::new();
        for r in rels {
            let Some(target) = r.part.clone().filter(|_| !r.external) else {
                own.push(r);
                continue;
            };
            if target == self.from {
                own.push(Rel::to(&new, r.id, r.ty, &self.renamed[&self.from]));
                continue;
            }
            let ty = s.package.content_type(&target)?;
            match way(r.kind(), &ty) {
                Some(Way::Share) => own.push(r),
                Some(Way::Copy) => {
                    let target = self.part(s, &target)?;
                    own.push(Rel::to(&new, r.id, r.ty, &target));
                }
                Some(Way::Drop) => {}
                None => {
                    let why = format!(
                        "里面有引擎认不得的内容（{}），请用户在 PowerPoint 里复制。",
                        r.kind()
                    );
                    return Err(Reason::new("refused", why));
                }
            }
        }
        if !own.is_empty() {
            s.package.set_rels(&new, own);
        }
        Ok(new)
    }
}

/// 换新的身份号：页的、每个元素的；去掉指着批注部件的那一条。别的字节照旧。
fn renew(text: &str, seed: &Seed) -> Result<String, Reason> {
    let doc = parse(text)?;
    let mut patches: Vec<Patch> = Vec::new();
    for n in doc.descendants() {
        if n.has_tag_name((super::P14, "creationId")) {
            let old = n.attribute("val").unwrap_or_default();
            let new = seed.with("页").with(old).number().to_string();
            patches.extend(set_attr(text, n, "val", Some(&new)));
        } else if n.has_tag_name((A16, "creationId")) {
            // 同一个元素的两种写法里是同一个号，新的也要一样；全 0 的等于没有。
            let old = n.attribute("id").unwrap_or_default();
            if old.chars().any(|c| c.is_ascii_hexdigit() && c != '0') {
                let new = seed.with(&old.to_ascii_uppercase()).guid();
                patches.extend(set_attr(text, n, "id", Some(&new)));
            }
        } else if n.has_tag_name((P188, "commentRel"))
            && let Some(ext) = n.parent().filter(|e| e.has_tag_name((P, "ext")))
        {
            // 扩展只剩这一条的，外面那层也去掉。
            let list = ext.parent().filter(|list| {
                list.has_tag_name((P, "extLst"))
                    && list.children().filter(|n| n.is_element()).count() == 1
            });
            patches.push((list.unwrap_or(ext).range(), String::new()));
        }
    }
    Ok(patch(text, patches))
}
