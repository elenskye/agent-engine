//! PowerPoint 自己存盘补的、丢的东西不算改动；真改了同一处照样列出来。指纹升版。
#![cfg(feature = "samples")]
use engine_core::Cancel;
use engine_ppt::{Document, Open, readback};
use std::{
    collections::BTreeMap,
    io::{Cursor, Read, Write},
};

const CHART: &str = "ppt/charts/chart1.xml";
const PIE: &str = "ppt/charts/chart2.xml";
const MAIN: &str = "ppt/presentation.xml";
const STYLES: &str = "ppt/tableStyles.xml";
const EMPTY: &str = "<p:defaultTextStyle/>";
const FAINT: &str = r#"<c:spPr><a:ln w="9525" cap="flat"><a:solidFill><a:schemeClr val="tx1"><a:lumMod val="50000"/><a:lumOff val="50000"/><a:alpha val="60000"/></a:schemeClr></a:solidFill><a:round/></a:ln></c:spPr>"#;
const CLEAR: &str = "<c:spPr><a:noFill/><a:ln><a:noFill/></a:ln></c:spPr>";
const NO_LEADERS: &str = r#"<c:showLeaderLines val="0"/>"#;
const LABEL_EXT: &str = r#"<c:extLst><c:ext uri="{CE6537A1-D6FC-4f65-9D91-7224C49458BB}" xmlns:c15="http://schemas.microsoft.com/office/drawing/2012/chart"><c15:showLeaderLines val="0"/></c:ext></c:extLst>"#;

fn doc(bytes: &[u8]) -> Document {
    Document::open(bytes.to_vec(), &Open::default()).unwrap()
}
/// 一份改几处：部件、原来的字、换成什么。原来的字必须在，只换第一处。
fn rewrite(bytes: &[u8], edits: &[(&str, &str, &str)]) -> Vec<u8> {
    let mut input = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut output = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let mut done = 0;
    for i in 0..input.len() {
        let mut entry = input.by_index(i).unwrap();
        let name = entry.name().unwrap().into_owned();
        let mut data = Vec::new();
        entry.read_to_end(&mut data).unwrap();
        for (_, from, to) in edits.iter().filter(|e| e.0 == name) {
            let xml = String::from_utf8(data).unwrap();
            assert!(xml.contains(from), "{name} 里没有 {from}");
            data = xml.replacen(from, to, 1).into_bytes();
            done += 1;
        }
        output
            .start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        output.write_all(&data).unwrap();
    }
    assert_eq!(done, edits.len());
    output.finish().unwrap().into_inner()
}
fn report() -> Vec<u8> {
    std::fs::read("samples/fixed/report.pptx").unwrap()
}
fn counts(a: &[u8], b: &[u8]) -> BTreeMap<String, usize> {
    let (a, b, cancel) = (doc(a), doc(b), Cancel::new());
    let r = readback::run(&a, &b, &cancel).unwrap();
    assert!(r.incomplete.is_empty(), "{:?}", r.incomplete);
    assert!(r.fingerprints.original.starts_with("ppt2:"));
    let counts: BTreeMap<_, _> = r.counts.into_iter().filter(|(_, n)| *n > 0).collect();

    assert_eq!(r.same_content, counts.is_empty(), "{counts:?}");
    assert_eq!(
        readback::same_content(&a, &b, &cancel).unwrap(),
        counts.is_empty()
    );
    counts
}
#[track_caller]
fn same(a: &[u8], b: &[u8]) {
    assert_eq!(counts(a, b), BTreeMap::new());
    assert_eq!(counts(b, a), BTreeMap::new());
}
#[track_caller]
fn listed(a: &[u8], b: &[u8]) {
    assert!(!counts(a, b).is_empty());
    assert!(!counts(b, a).is_empty());
}

/// 柱形图开了数据标签：`before` 在 `show*` 前面，`after` 在后面。
fn labels(before: &str, after: &str) -> Vec<u8> {
    labels_in(CHART, before, after)
}
fn labels_in(part: &str, before: &str, after: &str) -> Vec<u8> {
    let all = |v: &str| {
        format!(
            r#"<c:showLegendKey val="0"/><c:showVal val="{v}"/><c:showCatName val="0"/><c:showSerName val="0"/><c:showPercent val="0"/><c:showBubbleSize val="0"/>"#
        )
    };
    rewrite(
        &report(),
        &[(
            part,
            "<c:cat>",
            &format!("<c:dLbls>{before}{}{after}</c:dLbls><c:cat>", all("1")),
        )],
    )
}

#[test]
fn labels_preserve_design() {
    same(&labels("", ""), &labels(CLEAR, ""));
    let a = labels("", "");
    let b = labels(CLEAR, &format!("{NO_LEADERS}{LABEL_EXT}"));
    same(&a, &b);
    // 真 PowerPoint 存出来的写法：框里还有一个空的效果表，饼图补「有引导线」和空扩展
    let clear = CLEAR.replace("</c:spPr>", "<a:effectLst/></c:spPr>");
    same(&a, &labels(&clear, ""));
    let empty = &format!("{}/></c:extLst>", LABEL_EXT.split_once("><c15:").unwrap().0);
    let leaders = NO_LEADERS.replace('0', "1");
    same(
        &labels_in(PIE, "", ""),
        &labels_in(PIE, &clear, &format!("{leaders}{empty}")),
    );
    let glow = r#"<a:effectLst><a:glow rad="1"/></a:effectLst>"#;
    listed(&a, &labels(&clear.replace("<a:effectLst/>", glow), ""));
    listed(&a, &labels(&CLEAR.replace("noFill", "solidFill"), ""));
    listed(&a, &labels("", &NO_LEADERS.replace('0', "1")));
    listed(&a, &labels("", &LABEL_EXT.replace("val=\"0", "val=\"1")));
    listed(&labels_in(PIE, "", ""), &labels_in(PIE, "", NO_LEADERS));
}

#[test]
fn hidden_axis() {
    let mark = r#"<c:crossAx val="104"/>"#;
    let a = report();
    same(
        &a,
        &rewrite(&a, &[(CHART, mark, &format!("{FAINT}{mark}"))]),
    );
    listed(
        &a,
        &rewrite(
            &a,
            &[(
                CHART,
                mark,
                &format!("{}{mark}", FAINT.replace("60000", "61000")),
            )],
        ),
    );
}
#[test]
fn default_table() {
    let a = report();
    let attr = r#" def="{5C22544A-7EE6-4342-B048-85BDC9FD1C3A}""#;
    same(&a, &rewrite(&a, &[(STYLES, attr, "")]));
    listed(
        &a,
        &rewrite(&a, &[(STYLES, attr, &attr.replace("5C22", "6C22"))]),
    );
}

#[test]
fn office_text_defaults() {
    let r = report();
    let mut levels =
        String::from(r#"<p:defaultTextStyle><a:defPPr><a:defRPr lang="en-US"/></a:defPPr>"#);
    for i in 1..=9 {
        levels.push_str(&format!(r#"<a:lvl{i}pPr marL="{}" algn="l" defTabSz="914400" rtl="0" eaLnBrk="1" latinLnBrk="0" hangingPunct="1"><a:defRPr sz="1800" kern="1200"><a:solidFill><a:schemeClr val="tx1"/></a:solidFill><a:latin typeface="+mn-lt"/><a:ea typeface="+mn-ea"/><a:cs typeface="+mn-cs"/></a:defRPr></a:lvl{i}pPr>"#,(i-1)*457200));
    }
    levels.push_str("</p:defaultTextStyle>");
    let b = rewrite(&r, &[(MAIN, EMPTY, &levels)]);
    same(&r, &b);
    listed(
        &b,
        &rewrite(&r, &[(MAIN, EMPTY, &levels.replace("1800", "1900"))]),
    );
}
#[test]
fn master_footer() {
    let part = "ppt/slideMasters/slideMaster1.xml";
    let a = report();
    let m = r#"<a:lvl1pPr marL="0" indent="0">"#;
    let b = rewrite(&a, &[(part, r#"type="ftr""#, r#"type="ftr""#)]);
    let xml = {
        let mut z = zip::ZipArchive::new(Cursor::new(&b)).unwrap();
        let mut text = String::new();
        z.by_name(part).unwrap().read_to_string(&mut text).unwrap();
        text
    };
    let pos = xml.find(r#"type="ftr""#).unwrap();
    let list = &xml[pos..pos + xml[pos..].find("<a:lstStyle/>").unwrap() + "<a:lstStyle/>".len()];
    let with = list.replace(
        "<a:lstStyle/>",
        &format!("<a:lstStyle>{m}</a:lvl1pPr></a:lstStyle>"),
    );
    same(&a, &rewrite(&a, &[(part, list, &with)]));
    listed(
        &a,
        &rewrite(
            &a,
            &[(part, list, &with.replace("indent=\"0", "indent=\"12700"))],
        ),
    );
}

/// 只输出生成样本，交主会话另存。可用 local/ppt/checks/pp.py resave 逐个存进另一空目录。
#[test]
#[ignore]
fn office_inputs() {
    let root = std::path::Path::new("../../local/tmp/k-resave");
    std::fs::create_dir_all(root.join("saved")).unwrap();
    let report = report();
    for (name, bytes) in [
        ("labels", labels("", "")),
        ("pie", labels_in(PIE, "", "")),
        (
            "axis",
            rewrite(
                &report,
                &[(
                    CHART,
                    r#"<c:crossAx val="104"/>"#,
                    &format!(r#"{FAINT}<c:crossAx val="104"/>"#),
                )],
            ),
        ),
        ("defaults", report.clone()),
    ] {
        std::fs::write(root.join(format!("{name}.pptx")), bytes).unwrap();
    }
}

/// 在 PowerPoint 中另存四份样本，输出到 saved/，再比较。
#[test]
#[ignore]
fn office_outputs() {
    let dir = std::path::Path::new("../../local/tmp/k-resave");
    for stem in ["labels", "pie", "axis", "defaults"] {
        let name = format!("{stem}.pptx");
        same(
            &std::fs::read(dir.join(&name)).unwrap(),
            &std::fs::read(dir.join("saved").join(name)).unwrap(),
        );
    }
}
