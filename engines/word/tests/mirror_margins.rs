//! 双面对称页边距（规范 `page.mirror_margins`）：开、关、不写三种，独立核对查得出改坏的，没动的部件逐字节不变。
#![cfg(feature = "samples")]

use engine_word::package::Package;
use engine_word::plan::Plan;
use engine_word::spec::Spec;
use engine_word::{format, report, samples, verify};

const SETTINGS: &str = "word/settings.xml";

fn spec(mirror: &str) -> Spec {
    Spec::from_json(&format!(
        r#"{{ "name": "双面", "page": {{ "margins_cm": {{ "left": 3.0, "right": 2.0 }}, "gutter_cm": 0.5{mirror} }} }}"#
    ))
    .unwrap()
}

fn on() -> Spec {
    spec(r#", "mirror_margins": true"#)
}

fn off() -> Spec {
    spec(r#", "mirror_margins": false"#)
}

/// `tag` 插在 zoom 的位置上（`w:settings` 的第一个子元素前）
fn sample(tag: &str) -> Package {
    let mut pkg = samples::build();
    let x = pkg.get_str(SETTINGS).unwrap();
    let at = x.find("<w:defaultTabStop").unwrap();
    pkg.set(
        SETTINGS,
        format!("{}{tag}{}", &x[..at], &x[at..]).into_bytes(),
    );
    Package::read(&pkg.write().unwrap()).unwrap()
}

fn run(before: &Package, spec: &Spec) -> (Package, format::Report) {
    let mut pkg = before.clone();
    let rep = format::apply_with_plan(&mut pkg, spec, &Plan::default()).unwrap();
    (Package::read(&pkg.write().unwrap()).unwrap(), rep)
}

fn failed(before: &Package, after: &Package, spec: &Spec) -> (Vec<String>, Vec<String>) {
    let (p, c) = verify::verify_all(before, after, spec, &Plan::default()).unwrap();
    (
        p.into_iter().map(|p| p.kind).collect(),
        c.into_iter().filter(|c| !c.ok).map(|c| c.item).collect(),
    )
}

#[test]
fn turned_on_goes_in_schema_order() {
    let before = sample(r#"<w:zoom w:percent="100"/>"#);
    let (after, rep) = run(&before, &on());
    let x = after.get_str(SETTINGS).unwrap();
    assert!(
        x.contains(r#"<w:zoom w:percent="100"/><w:mirrorMargins/><w:defaultTabStop"#),
        "{x}"
    );
    let doc = after.get_str("word/document.xml").unwrap();
    // left 是内侧、right 是外侧，照写进 pgMar；装订线另写
    assert!(doc.contains(r#"w:right="1134""#) && doc.contains(r#"w:left="1701""#));
    assert!(doc.contains(r#"w:gutter="283""#));
    assert_eq!(failed(&before, &after, &on()), (vec![], vec![]));
    assert_eq!(rep.mirror_margins, Some(true));
    let md = report::markdown(Some(&rep), &[], &[]);
    assert!(md.contains("双面对称页边距：开"), "{md}");
    // 再排一遍不变
    assert_eq!(
        run(&after, &on()).0.get_str(SETTINGS).unwrap(),
        x,
        "已经开着的不动"
    );
}

#[test]
fn false_takes_it_away_and_absent_leaves_it() {
    let before = sample("<w:mirrorMargins/>");
    let (after, rep) = run(&before, &off());
    assert!(!after.get_str(SETTINGS).unwrap().contains("mirrorMargins"));
    assert_eq!(failed(&before, &after, &off()), (vec![], vec![]));
    assert!(report::markdown(Some(&rep), &[], &[]).contains("双面对称页边距：关"));

    // 没写：开着的、没有的都逐字节不动，报告不提
    for tag in ["<w:mirrorMargins/>", ""] {
        let before = sample(tag);
        let (after, rep) = run(&before, &spec(""));
        assert_eq!(after.get(SETTINGS), before.get(SETTINGS));
        assert_eq!(failed(&before, &after, &spec("")), (vec![], vec![]));
        assert_eq!(rep.mirror_margins, None);
        assert!(!report::markdown(Some(&rep), &[], &[]).contains("对称"));
        assert!(!serde_json::to_string(&rep).unwrap().contains("mirror"));
    }
    // 写着但关着的：要关就不动，要开就打开
    let before = sample(r#"<w:mirrorMargins w:val="0"/>"#);
    assert_eq!(run(&before, &off()).0.get(SETTINGS), before.get(SETTINGS));
    let (after, _) = run(&before, &on());
    assert!(
        after
            .get_str(SETTINGS)
            .unwrap()
            .contains("<w:mirrorMargins/>")
    );
    assert_eq!(failed(&before, &after, &on()), (vec![], vec![]));
}

#[test]
fn verifier_catches_what_did_not_happen() {
    let plain = sample("");
    let mirrored = sample("<w:mirrorMargins/>");
    let (on_plain, _) = run(&plain, &spec(""));
    let (on_mirrored, _) = run(&mirrored, &spec(""));
    assert_eq!(failed(&plain, &on_plain, &on()).1, ["双面对称页边距"]);
    assert_eq!(
        failed(&mirrored, &on_mirrored, &off()).1,
        ["双面对称页边距"]
    );
    // 规范没写却变了：保真问题，不交文件
    assert_eq!(
        failed(&plain, &on_mirrored, &spec("")).0,
        ["双面对称页边距变化"]
    );
    // 写错位置（放在 defaultTabStop 后面）
    let (mut wrong, _) = run(&plain, &on());
    let x = wrong
        .get_str(SETTINGS)
        .unwrap()
        .replace("<w:mirrorMargins/>", "")
        .replace("</w:settings>", "<w:mirrorMargins/></w:settings>");
    wrong.set(SETTINGS, x.into_bytes());
    assert_eq!(failed(&plain, &wrong, &on()).0, ["元素顺序不对"]);
}

#[test]
fn book_fold_is_pointed_out() {
    let before = sample("<w:bookFoldPrinting/>");
    let (_, rep) = run(&before, &on());
    assert!(
        rep.notes.iter().any(|n| n.contains("书籍折页")),
        "{:?}",
        rep.notes
    );
    assert!(
        run(&before, &off())
            .1
            .notes
            .iter()
            .all(|n| !n.contains("书籍折页"))
    );
}
