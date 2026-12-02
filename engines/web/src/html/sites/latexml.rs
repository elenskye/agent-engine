//! arXiv 的网页版论文（`arxiv.org/html/…`、ar5iv）：LaTeXML 排的。正文照通用做法抽（公式由 `html::math` 换成 TeX），
//! 作者那一行读 `.ltx_personname`（通用的读到的是脚注和邮箱：「Affiliation: Google Brain Email: …」）。

use super::{BLANK, Site, SiteMeta};
use dom_query::{Document, Selection};

pub(super) const SITE: Site = Site {
    key: "latexml",
    matches: |u| {
        matches!(
            u.host_str(),
            Some("arxiv.org" | "www.arxiv.org" | "ar5iv.labs.arxiv.org" | "ar5iv.org")
        ) && u.path().starts_with("/html/")
    },
    meta: Some(|doc, _| meta(doc)),
    ..BLANK
};

fn meta(doc: &Document) -> SiteMeta {
    let names: Vec<String> = doc
        .select(".ltx_authors .ltx_personname")
        .nodes()
        .iter()
        .filter_map(|p| {
            let p = Selection::from(*p);
            p.select(".ltx_note, .ltx_contact, .ltx_role_affiliation, .ltx_role_email, sup")
                .remove();
            for br in p.select("br").nodes() {
                br.replace_with_html("\n");
            }
            // 名字在第一行；后面换行写的是机构
            let text = p.text().to_string();
            let name = text.lines().map(str::trim).find(|l| !l.is_empty())?;
            let name = name.split_whitespace().collect::<Vec<_>>().join(" ");
            (!name.is_empty()).then_some(name)
        })
        .collect();
    SiteMeta {
        byline: (!names.is_empty()).then(|| names.join("; ")),
        site: Some("arXiv".into()),
        ..SiteMeta::default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn authors_come_from_the_person_names() {
        let doc = Document::from(
            r#"<div class="ltx_authors"><span class="ltx_creator ltx_role_author"><span class="ltx_personname">Ashish Vaswani
</span><span class="ltx_note ltx_role_thanks">thanks: Equal contribution.</span><span class="ltx_author_notes">Google Brain avaswani@google.com</span></span>
<span class="ltx_creator ltx_role_author"><span class="ltx_personname">Łukasz Kaiser<br class="ltx_break">Google Brain</span></span></div>"#,
        );
        assert_eq!(
            meta(&doc).byline.as_deref(),
            Some("Ashish Vaswani; Łukasz Kaiser")
        );
        assert!(meta(&Document::from("<p>x</p>")).byline.is_none());
    }
}
