//! 目录（`docs/decisions.md`「排版」）：几个正文目录都更新、简单域换成复杂域、夹分节符的照更新、
//! 条目写上标题的自动编号；核对改坏查得出；借 Word 更新一遍，条目的字和引擎写的一样。
#![cfg(feature = "samples")]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use engine_word::format;
use engine_word::package::Package;
use engine_word::plan::Plan;
use engine_word::samples;
use engine_word::spec::Spec;
use engine_word::verify;
use regex::Regex;
use roxmltree::{Document as Xml, Node};

const W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const SPEC: &str = r#"{ "name": "目录", "structure": { "toc": {} } }"#;

fn read(pkg: Package) -> Package {
    Package::read(&pkg.write().unwrap()).unwrap()
}

fn run(before: &Package) -> (Package, format::Report) {
    let mut pkg = before.clone();
    let rep = format::apply_with_plan(&mut pkg, &Spec::from_json(SPEC).unwrap(), &Plan::default())
        .unwrap();
    (read(pkg), rep)
}

fn failed(before: &Package, after: &Package) -> (Vec<String>, Vec<String>) {
    let (problems, checks) = verify::verify_all(
        before,
        after,
        &Spec::from_json(SPEC).unwrap(),
        &Plan::default(),
    )
    .unwrap();
    (
        problems.iter().map(|p| p.kind.clone()).collect(),
        checks
            .iter()
            .filter(|c| !c.ok)
            .map(|c| c.item.clone())
            .collect(),
    )
}

fn is(n: &Node, name: &str) -> bool {
    n.is_element() && n.tag_name().name() == name && n.tag_name().namespace() == Some(W)
}

fn wattr<'a>(n: Node<'a, '_>, k: &str) -> Option<&'a str> {
    n.attribute((W, k))
}

/// 文档里每个正文目录的条目：(目录样式的级别, 链接里页码前面的字)。图表目录（`\c`、`\a`）不算
fn toc_entries(pkg: &Package) -> Vec<Vec<(u8, String)>> {
    let styles = pkg.get_str("word/styles.xml").unwrap();
    let sx = Xml::parse(&styles).unwrap();
    let level: BTreeMap<String, u8> = sx
        .descendants()
        .filter(|n| is(n, "style"))
        .filter_map(|s| {
            let id = wattr(s, "styleId")?;
            let name = s
                .children()
                .find(|c| is(c, "name"))
                .and_then(|n| wattr(n, "val"))?;
            let l = name.to_lowercase().strip_prefix("toc ")?.parse().ok()?;
            Some((id.to_string(), l))
        })
        .collect();
    let doc = pkg.get_str("word/document.xml").unwrap();
    let x = Xml::parse(&doc).unwrap();
    let main = |code: &str| {
        let mut w = code.split_whitespace();
        w.next() == Some("TOC") && !w.any(|s| s == "\\c" || s == "\\a")
    };
    // 每段属于哪个正文目录（域开始那一刻在不在目录里）
    let mut out: Vec<Vec<(u8, String)>> = Vec::new();
    let mut stack: Vec<String> = Vec::new();
    let mut open: Vec<usize> = Vec::new();
    for p in x.descendants().filter(|n| is(n, "p")) {
        let inside = open.last().copied();
        let mut text = String::new();
        let mut in_link = false;
        let mut done = false;
        for n in p.descendants() {
            if is(&n, "fldChar") {
                match wattr(n, "fldCharType") {
                    Some("begin") => {
                        stack.push(String::new());
                        if in_link {
                            done = true;
                        }
                    }
                    Some("separate") => {
                        if stack.last().is_some_and(|c| main(c)) && open.len() < stack.len() {
                            out.push(Vec::new());
                            open.push(out.len() - 1);
                        }
                    }
                    Some("end") => {
                        if let Some(c) = stack.pop()
                            && main(&c)
                        {
                            open.pop();
                        }
                    }
                    _ => {}
                }
            } else if is(&n, "instrText") {
                if let Some(c) = stack.last_mut() {
                    c.push_str(n.text().unwrap_or(""));
                }
            } else if is(&n, "hyperlink") && wattr(n, "anchor").is_some() {
                in_link = true;
            } else if in_link && !done {
                if is(&n, "t") && n.ancestors().any(|a| is(&a, "hyperlink")) {
                    text.push_str(n.text().unwrap_or(""));
                } else if is(&n, "tab") && n.parent().is_some_and(|r| is(&r, "r")) {
                    text.push('\t');
                }
            }
        }
        let k = inside.or(open.last().copied());
        if in_link && let Some(k) = k {
            let style = p
                .children()
                .find(|c| is(c, "pPr"))
                .and_then(|pp| pp.children().find(|c| is(c, "pStyle")))
                .and_then(|s| wattr(s, "val"))
                .unwrap_or("");
            // 页码前的制表符和标题末尾的空白不比（Word 留着标题末尾的空格，引擎去掉）
            out[k].push((
                level.get(style).copied().unwrap_or(0),
                text.trim_end().to_string(),
            ));
        }
    }
    out
}

fn shown(list: &[(u8, String)]) -> Vec<String> {
    list.iter()
        .map(|(l, t)| format!("{l}|{t}"))
        .collect::<Vec<_>>()
}

#[test]
fn every_main_toc_is_updated() {
    let before = read(samples::build_tocs());
    let (after, rep) = run(&before);
    let (p, c) = failed(&before, &after);
    assert!(p.is_empty() && c.is_empty(), "{p:?} {c:?}");
    let st = rep.structure.unwrap();
    let all: Vec<_> = st.toc.iter().chain(&st.more_tocs).collect();
    assert_eq!(all.len(), 3, "{:?}", st.notes);
    assert!(all.iter().all(|t| t.action == "updated"));
    assert_eq!(
        all.iter()
            .map(|t| (
                t.entries,
                t.numbered_headings,
                t.section_breaks,
                t.converted
            ))
            .collect::<Vec<_>>(),
        [(8, 6, 0, false), (7, 5, 1, false), (4, 2, 0, true)]
    );
    assert!(st.notes.is_empty(), "{:?}", st.notes);
    // 报告的 JSON：第一个在 toc，别的在 moreTocs；换了复杂域、夹分节符的才写
    let json = serde_json::to_value(&st).unwrap();
    assert_eq!(json["moreTocs"].as_array().unwrap().len(), 2);
    assert_eq!(json["moreTocs"][0]["sectionBreaks"], 1);
    assert_eq!(json["moreTocs"][1]["converted"], true);
    assert!(json["toc"].get("converted").is_none() && json["toc"].get("sectionBreaks").is_none());
    // 条目照 Word 的写法：编号、空格或制表符、标题的字；「参考文献」不编号
    let got = toc_entries(&after);
    assert_eq!(got.len(), 3);
    assert_eq!(
        shown(&got[0]),
        [
            "1|合成论文：目录测试",
            "1|第一章 绪论",
            "2|1.1\t背景",
            "3|1.1.1 数据",
            "2|1.2\t方法",
            "1|第二章 结果",
            "2|2.1\t讨论",
            "1|参考文献"
        ]
    );
    assert_eq!(
        shown(&got[2]),
        [
            "1|合成论文：目录测试",
            "1|第一章 绪论",
            "1|第二章 结果",
            "1|参考文献"
        ]
    );
    let doc = after.get_str("word/document.xml").unwrap();
    // 简单域换成了复杂域；图表目录原样
    assert!(!doc.contains("fldSimple w:instr=\" TOC"));
    assert!(doc.contains(r#" TOC \o "1-1" \h \z \u "#));
    assert!(doc.contains("图 1 旧的图题"));
    // 中间的分节符留在链到「结果」的那一条
    let sect = doc.find(r#"w:fmt="upperRoman""#).unwrap();
    let p1 = sect + doc[sect..].find("</w:p>").unwrap();
    assert!(
        doc[sect..p1].contains(">第二章 结果<"),
        "{}",
        &doc[sect..p1]
    );
    // 编号后面跟制表符的条目加了靠左的制表位
    let tab = doc.find(">1.1</w:t>").unwrap();
    let p0 = doc[..tab].rfind("<w:p>").unwrap();
    assert!(doc[p0..tab].contains(r#"<w:tab w:val="left" w:pos="#));
    // 报告里写了
    let md = engine_word::report::markdown(
        Some(&{
            let mut pkg = before.clone();
            format::apply_with_plan(&mut pkg, &Spec::from_json(SPEC).unwrap(), &Plan::default())
                .unwrap()
        }),
        &[],
        &[],
    );
    assert!(md.contains("换成了 Word 平常写的复杂域"), "{md}");
    assert!(md.contains("分节符 1 个"), "{md}");
    // 再排一遍：目录不变
    let (twice, _) = run(&after);
    assert_eq!(toc_entries(&twice), got);
}

#[test]
fn verifier_catches_broken_tocs() {
    let before = read(samples::build_tocs());
    let (after, _) = run(&before);
    let doc = after.get_str("word/document.xml").unwrap();
    let broken = |from: &str, to: &str, nth: usize| {
        let at = doc.match_indices(from).nth(nth).expect(from).0;
        let mut d = doc.clone();
        d.replace_range(at..at + from.len(), to);
        let mut pkg = after.clone();
        pkg.set("word/document.xml", d.into_bytes());
        failed(&before, &read(pkg))
    };
    // 编号写错了：第一个目录、第三个目录各查得出
    assert_eq!(
        broken(">第一章 绪论<", ">第三章 绪论<", 0).1,
        ["目录：条目和标题对得上"]
    );
    assert_eq!(
        broken(">第一章 绪论<", ">绪论<", 2).1,
        ["目录 3：条目和标题对得上"]
    );
    // 编号后面的制表符换成了空格
    let (_, c) = broken(
        "<w:t xml:space=\"preserve\">1.2</w:t></w:r><w:r><w:tab/></w:r>",
        "<w:t xml:space=\"preserve\">1.2 </w:t></w:r>",
        0,
    );
    assert!(c.is_empty(), "空白不算字：{c:?}");
    // 中间的分节符挪到了目录最后一段
    let sect_at = doc.find(r#"<w:sectPr><w:pgSz"#).unwrap();
    let sect_end = sect_at + doc[sect_at..].find("</w:sectPr>").unwrap() + "</w:sectPr>".len();
    let sect = &doc[sect_at..sect_end];
    let mut d = doc.clone();
    d.replace_range(sect_at..sect_end, "");
    // 第二个目录最后一条是「参考文献」
    let last = d.match_indices(">参考文献</w:t>").nth(1).unwrap().0;
    let p0 = d[..last].rfind("<w:pPr>").unwrap() + "<w:pPr>".len();
    let ppr_end = p0 + d[p0..].find("</w:pPr>").unwrap();
    d.insert_str(ppr_end, sect);
    let mut pkg = after.clone();
    pkg.set("word/document.xml", d.into_bytes());
    let (p, _) = failed(&before, &read(pkg));
    assert_eq!(p, ["目录里的分节符变化"]);
    // 中间的分节符丢了
    let (p, _) = broken(sect, "", 0);
    assert!(p.contains(&"目录里的分节符变化".to_string()), "{p:?}");
    // 第二个目录整个没了：个数变了
    let (p, _) = broken(r#" TOC \o "1-2" \h \z \u "#, r#" PAGE "#, 0);
    assert!(p.contains(&"目录个数变化".to_string()), "{p:?}");
}

#[test]
fn toc_with_a_table_inside_is_left_alone() {
    let mut pkg = samples::build_tocs();
    let doc = pkg.get_str("word/document.xml").unwrap();
    // 第一个目录的两条中间夹一张表格
    let at = doc.find("旧的第二条").unwrap();
    let at = doc[..at].rfind("<w:p>").unwrap();
    let table = r#"<w:tbl><w:tblPr><w:tblW w:w="0" w:type="auto"/></w:tblPr><w:tblGrid><w:gridCol w:w="4000"/></w:tblGrid><w:tr><w:tc><w:tcPr><w:tcW w:w="4000" w:type="dxa"/></w:tcPr><w:p><w:r><w:t>表格里</w:t></w:r></w:p></w:tc></w:tr></w:tbl>"#;
    let mut d = doc.clone();
    d.insert_str(at, table);
    pkg.set("word/document.xml", d.into_bytes());
    let before = read(pkg);
    let (after, rep) = run(&before);
    let st = rep.structure.unwrap();
    assert!(
        st.notes
            .iter()
            .any(|n| n.starts_with("第 1 个目录（第 3 段起）") && n.contains("夹着表格")),
        "{:?}",
        st.notes
    );
    assert_eq!(1 + st.more_tocs.len(), 2);
    let got = toc_entries(&after);
    assert_eq!(shown(&got[0]), ["1|旧的第一条", "2|旧的第二条"]);
    let (p, c) = failed(&before, &after);
    assert!(p.is_empty(), "{p:?}");
    assert_eq!(c, ["目录：条目和标题对得上", "目录：链接和页码域"]);
}

/// 改样本的字：每处 `from` 必须找得到
/// 标题编号是天干、大写中文数字的：条目照样写上编号，不再提示「写不准」
#[test]
fn stem_and_legal_numbers_are_written() {
    for (fmt, first, second) in [
        ("ideographTraditional", "第甲章", "第乙章"),
        ("chineseLegalSimplified", "第壹章", "第贰章"),
    ] {
        let mut pkg = samples::build_tocs();
        edit(
            &mut pkg,
            "word/numbering.xml",
            &[(
                r#"<w:numFmt w:val="chineseCounting"/>"#,
                &format!(r#"<w:numFmt w:val="{fmt}"/>"#),
            )],
        );
        let before = read(pkg);
        let (after, rep) = run(&before);
        let (p, c) = failed(&before, &after);
        assert!(p.is_empty() && c.is_empty(), "{fmt}：{p:?} {c:?}");
        let st = rep.structure.unwrap();
        assert!(
            !st.notes.iter().any(|n| n.contains("写不准")),
            "{fmt}：{:?}",
            st.notes
        );
        let got = shown(&toc_entries(&after)[0]);
        assert!(got.contains(&format!("1|{first} 绪论")), "{fmt}：{got:?}");
        assert!(got.contains(&format!("1|{second} 结果")), "{fmt}：{got:?}");
    }
}

fn edit(pkg: &mut Package, part: &str, edits: &[(&str, &str)]) {
    let mut x = pkg.get_str(part).unwrap();
    for (from, to) in edits {
        assert!(x.contains(from), "{from}");
        x = x.replacen(from, to, 1);
    }
    pkg.set(part, x.into_bytes());
}

/// Word 挑条目的几条细则（借 Word 看公开样本时补的，`docs/decisions.md`「排版」）：
/// - `\o` 照样式（顺着「基于」）的大纲级别收，不只收内置标题；
/// - 有 `\u` 时段落上直接写的级别优先，写成「正文」的不收；
/// - 只放了一个分节符的空段带着标题编号，Word 不给它编号、后面的也不算它；
/// - 收 TC 域（`\f`）的目录不动，交回提示。
#[test]
fn heading_rules_follow_word() {
    let mut pkg = samples::build_tocs();
    edit(
        &mut pkg,
        "word/styles.xml",
        &[(
            "</w:styles>",
            r#"<w:style w:type="paragraph" w:customStyle="1" w:styleId="Sub2"><w:name w:val="小节"/><w:basedOn w:val="2"/></w:style><w:style w:type="paragraph" w:customStyle="1" w:styleId="Own1"><w:name w:val="自定标题"/><w:pPr><w:outlineLvl w:val="0"/></w:pPr></w:style></w:styles>"#,
        )],
    );
    let own = |extra: &str, text: &str| {
        format!(
            r#"<w:p><w:pPr><w:pStyle w:val="Own1"/>{extra}</w:pPr><w:r><w:t>{text}</w:t></w:r></w:p>"#
        )
    };
    let blank = r#"<w:p><w:pPr><w:pStyle w:val="1"/><w:numPr><w:ilvl w:val="0"/><w:numId w:val="1"/></w:numPr><w:sectPr><w:pgSz w:w="11906" w:h="16838"/><w:pgMar w:top="1440" w:right="1800" w:bottom="1440" w:left="1800" w:header="851" w:footer="992" w:gutter="0"/></w:sectPr></w:pPr></w:p>"#;
    let before_result = format!(
        "{}{}{blank}",
        own("", "自定的大纲标题"),
        own(r#"<w:outlineLvl w:val="9"/>"#, "改成正文的大纲标题")
    );
    edit(
        &mut pkg,
        "word/document.xml",
        &[
            // 目录一不收大纲级别（没有 \u）
            (r#" TOC \o "1-3" \h \z \u "#, r#" TOC \o "1-3" \h \z "#),
            // 目录三收 TC 域
            (
                r#" TOC \o &quot;1-1&quot; \h \z \u "#,
                r#" TOC \o &quot;1-1&quot; \f \h \z \u "#,
            ),
        ],
    );
    let doc = pkg.get_str("word/document.xml").unwrap();
    let at = doc.find(">结果<").unwrap();
    let at = doc[..at].rfind("<w:p>").unwrap();
    let mut d = doc.clone();
    d.insert_str(at, &before_result);
    // 「方法」换成基于标题 2 的样式
    let m = d.find(">方法<").unwrap();
    let st = d[..m].rfind(r#"<w:pStyle w:val="2"/>"#).unwrap();
    d.replace_range(
        st..st + r#"<w:pStyle w:val="2"/>"#.len(),
        r#"<w:pStyle w:val="Sub2"/>"#,
    );
    pkg.set("word/document.xml", d.into_bytes());

    let before = read(pkg);
    let (after, rep) = run(&before);
    let (p, c) = failed(&before, &after);
    assert!(p.is_empty() && c.is_empty(), "{p:?} {c:?}");
    let st = rep.structure.unwrap();
    assert!(
        st.notes
            .iter()
            .any(|n| n.starts_with("第 3 个目录") && n.contains("TC 域")),
        "{:?}",
        st.notes
    );
    let got = toc_entries(&after);
    assert_eq!(
        shown(&got[0]),
        [
            // 没有 \u：照样式的大纲级别收（论文题名的也是一级），段落上另写的「正文」不管
            "1|合成论文：目录测试",
            "1|第一章 绪论",
            "2|1.1\t背景",
            "3|1.1.1 数据",
            "2|1.2\t方法",
            "1|自定的大纲标题",
            "1|改成正文的大纲标题",
            "1|第二章 结果",
            "2|2.1\t讨论",
            "1|参考文献"
        ]
    );
    assert_eq!(
        shown(&got[1]),
        [
            "1|合成论文：目录测试",
            "1|第一章 绪论",
            "2|1.1\t背景",
            "2|1.2\t方法",
            "1|自定的大纲标题",
            "1|第二章 结果",
            "2|2.1\t讨论",
            "1|参考文献"
        ]
    );
    // 收 TC 域的目录原样
    assert!(
        after
            .get_str("word/document.xml")
            .unwrap()
            .contains("fldSimple")
    );
}

// ---------- 「标题 N」：只有中文界面的 Word 认 ----------

/// 第一个正文目录的域代码（空白并成一个）
fn first_code(pkg: &Package) -> String {
    let doc = pkg.get_str("word/document.xml").unwrap();
    let x = Xml::parse(&doc).unwrap();
    let code = x
        .descendants()
        .filter(|n| is(n, "instrText"))
        .filter_map(|n| n.text())
        .find(|t| t.trim_start().starts_with("TOC"))
        .unwrap();
    code.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 三个目录的样本，第一个目录的域代码换成 `code`
fn with_code(code: &str) -> Package {
    let mut pkg = samples::build_tocs();
    let x = pkg.get_str("word/document.xml").unwrap();
    let old = Regex::new(r#"TOC \\o (&quot;|")1-3(&quot;|") \\h \\z \\u"#).unwrap();
    assert!(old.is_match(&x));
    let new = code.replace('"', "&quot;");
    pkg.set(
        "word/document.xml",
        old.replace(&x, regex::NoExpand(&new))
            .into_owned()
            .into_bytes(),
    );
    read(pkg)
}

/// 论文题名的样式去掉大纲级别：`\o` 就不收它
fn plain_title(mut pkg: Package) -> Package {
    let x = pkg.get_str("word/styles.xml").unwrap();
    let raw = Xml::parse(&x)
        .unwrap()
        .descendants()
        .filter(|n| is(n, "style"))
        .find(|n| {
            n.children()
                .any(|c| is(&c, "name") && wattr(c, "val") == Some("Title"))
        })
        .and_then(|n| n.descendants().find(|c| is(c, "outlineLvl")))
        .unwrap()
        .range();
    let new = format!("{}{}", &x[..raw.start], &x[raw.end..]);
    pkg.set("word/styles.xml", new.into_bytes());
    read(pkg)
}

/// 并进 `\o` 会多收论文题名（样式带一级大纲）：不并，补英文内置名
#[test]
fn chinese_heading_names_stay_apart_when_more_would_be_listed() {
    let before = with_code(r#"TOC \h \z \t "标题 1,1""#);
    let (after, _) = run(&before);
    assert_eq!(first_code(&after), r#"TOC \h \z \t "标题 1,1,heading 1,1""#);
    assert_eq!(failed(&before, &after), (vec![], vec![]));
    let listed = shown(&toc_entries(&after)[0]).join(" ");
    assert!(!listed.contains("合成论文"), "{listed}");
}

#[test]
fn chinese_heading_names_become_neutral() {
    for (code, want) in [
        // 照自己级别的并进 \o，自定义样式留在 \t
        (
            r#"TOC \h \z \t "标题 1,1,标题 2,2,目录索引标题,1""#,
            r#"TOC \o "1-2" \h \z \t "目录索引标题,1""#,
        ),
        (
            r#"TOC \o "2-3" \h \z \t "标题 1,1""#,
            r#"TOC \o "1-3" \h \z"#,
        ),
        // 收成别的级的、不挨着的、会让 \u 多收的：后面补英文内置名，分隔符照原来的
        (
            r#"TOC \o "1-1" \h \z \t "标题 2;1""#,
            r#"TOC \o "1-1" \h \z \t "标题 2;1;heading 2;1""#,
        ),
        (
            r#"TOC \h \z \t "标题 1,1,标题 3,3""#,
            r#"TOC \h \z \t "标题 1,1,heading 1,1,标题 3,3,heading 3,3""#,
        ),
        (
            r#"TOC \o "1-1" \h \u \t "标题 2,2""#,
            r#"TOC \o "1-1" \h \u \t "标题 2,2,heading 2,2""#,
        ),
    ] {
        let before = plain_title(with_code(code));
        let (after, rep) = run(&before);
        assert_eq!(first_code(&after), want);
        assert_eq!(failed(&before, &after), (vec![], vec![]), "{code}");
        assert!(
            rep.structure
                .as_ref()
                .unwrap()
                .toc
                .as_ref()
                .unwrap()
                .headings_neutral
        );
        let md = engine_word::report::markdown(Some(&rep), &[], &[]);
        assert!(md.contains("英文界面的 Word 不认"), "{md}");
        assert!(!toc_entries(&after)[0].is_empty());
        // 再排一遍不再变
        let (twice, _) = run(&after);
        assert_eq!(toc_entries(&twice), toc_entries(&after));
        assert_eq!(first_code(&twice), want);
        // 核对：中文名原样留着、级别写错、丢了自定义样式都查得出
        let wrong = |to: &str| {
            let mut pkg = after.clone();
            let x = pkg.get_str("word/document.xml").unwrap();
            let raw = Xml::parse(&x)
                .unwrap()
                .descendants()
                .find(|n| {
                    is(n, "instrText") && n.text().unwrap_or("").trim_start().starts_with("TOC")
                })
                .unwrap()
                .range();
            let el = format!(
                "<w:instrText xml:space=\"preserve\"> {} </w:instrText>",
                to.replace('"', "&quot;")
            );
            let new = format!("{}{el}{}", &x[..raw.start], &x[raw.end..]);
            pkg.set("word/document.xml", new.into_bytes());
            failed(&before, &read(pkg)).1
        };
        for bad in [code, r#"TOC \o "1-9" \h \z"#] {
            assert!(
                wrong(bad).contains(&"目录：域代码".to_string()),
                "{code} → {bad}"
            );
        }
    }
}

/// 目录域接在标题那一段后面、前面还有索引项的域：只改目录的域代码
#[test]
fn other_fields_before_the_toc_are_kept() {
    let mut pkg = plain_title(with_code(r#"TOC \h \z \t "标题 1,1""#));
    let x = pkg.get_str("word/document.xml").unwrap();
    // 「目录」标题段和目录第一段合成：标题的字、索引项、目录域开始
    let toc = x.find(r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve">TOC \h"#);
    let at = toc.or_else(|| x.find(r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> TOC \h"#)).unwrap();
    let sep = r#"<w:r><w:fldChar w:fldCharType="separate"/></w:r>"#;
    let end = at + x[at..].find(sep).unwrap() + sep.len();
    let begin = x[at..end].to_string();
    let mut d = format!("{}{}", &x[..at], &x[end..]);
    let title = d.find(">目录</w:t></w:r>").unwrap() + ">目录</w:t></w:r>".len();
    let xe = r#"<w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> XE "目录" </w:instrText></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r>"#;
    d.insert_str(title, &format!("{xe}{begin}"));
    pkg.set("word/document.xml", d.into_bytes());
    let before = read(pkg);
    let (after, rep) = run(&before);
    let doc = after.get_str("word/document.xml").unwrap();
    assert!(
        doc.contains(r#"XE "目录""#) || doc.contains("XE &quot;目录&quot;"),
        "{:?}",
        rep.structure
    );
    assert_eq!(first_code(&after), r#"TOC \o "1-1" \h \z"#);
    assert_eq!(failed(&before, &after), (vec![], vec![]));
}

#[test]
fn neutral_codes_follow_the_asked_depth_and_leave_real_styles_alone() {
    let before = with_code(r#"TOC \h \z \t "标题 1,1,标题 2,2,标题 3,3""#);
    let spec =
        Spec::from_json(r#"{ "name": "目录", "structure": { "toc": { "depth": 2 } } }"#).unwrap();
    let mut pkg = before.clone();
    format::apply_with_plan(&mut pkg, &spec, &Plan::default()).unwrap();
    let after = read(pkg);
    assert_eq!(first_code(&after), r#"TOC \h \z \o "1-2""#);
    let (p, c) = verify::verify_all(&before, &after, &spec, &Plan::default()).unwrap();
    assert!(p.is_empty() && c.iter().all(|c| c.ok), "{p:?} {c:?}");

    // 文档里真有个样式叫「标题 1」：不是中文版的内置名，不动
    let mut own = with_code(r#"TOC \h \z \t "标题 1,1""#);
    edit(
        &mut own,
        "word/styles.xml",
        &[(
            "</w:styles>",
            r#"<w:style w:type="paragraph" w:customStyle="1" w:styleId="own1"><w:name w:val="标题 1"/></w:style></w:styles>"#,
        )],
    );
    let own = read(own);
    let (after, rep) = run(&own);
    assert_eq!(first_code(&after), r#"TOC \h \z \t "标题 1,1""#);
    assert!(!rep.structure.unwrap().toc.unwrap().headings_neutral);
    assert_eq!(failed(&own, &after), (vec![], vec![]));

    // 没有中文名的代码一个字不变
    let plain = with_code(r#"TOC \o "1-2" \h \z \t "目录索引标题,1""#);
    assert_eq!(first_code(&run(&plain).0), first_code(&plain));
}

// ---------- 借 Word ----------

/// 借 Word 更新目录要交的副本：去掉「打开时更新域」（`word_update` 也这样做）
fn quiet(bytes: &[u8]) -> Vec<u8> {
    let mut pkg = Package::read(bytes).unwrap();
    if let Ok(s) = pkg.get_str("word/settings.xml") {
        let re = regex::Regex::new(r"<w:updateFields[^>]*/>").unwrap();
        pkg.set(
            "word/settings.xml",
            re.replace_all(&s, "").into_owned().into_bytes(),
        );
    }
    pkg.write().unwrap()
}

/// 引擎排好的目录交给 Word（`word_update` 的那一步：core 的槽位、`update::LocalWord`）更新一遍，
/// 每个正文目录的条目（编号、制表符、标题的字；页码不比）和引擎写的一样。
/// 合成样本加上公开样本、真实论文里有目录的几份（`ENGINE_WORD_REAL`）。
///
///   ENGINE_WORD_REAL=… cargo test --features samples --test toc word_agrees_with_toc_entries -- --ignored --nocapture
#[test]
#[ignore = "要本机装的 Word"]
fn word_agrees_with_toc_entries() {
    use engine_core::Cancel;
    use engine_word::update::{self, LocalWord, Word};

    let keep = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../local/tmp/word/toc");
    std::fs::create_dir_all(&keep).unwrap();
    let mut files: Vec<(String, Vec<u8>)> =
        vec![("v14-tocs".into(), samples::build_tocs().write().unwrap())];
    if let Some(root) = std::env::var_os("ENGINE_WORD_REAL").map(PathBuf::from) {
        for rel in [
            "real-thesis/src/毕业论文_终稿.docx",
            "public/cqjtu_bachelor.docx",
            "public/cumt_2023.docx",
            "public/hust_bachelor.docx",
            "public/hust_master_thesis.docx",
            "public/jufe_master.docx",
            "public/nankai_mba.docx",
            "public/nuaa_cs.docx",
            "public/scu_software.docx",
            "public/suda_energy.docx",
            "public/ucas_thesis_template.docx",
            "public/ustb_thesis_guide_2023.docx",
            "public/weibofilter_thesis_final.docx",
        ] {
            if let Ok(b) = std::fs::read(root.join(rel)) {
                files.push((rel.to_string(), b));
            }
        }
    }
    let cancel = Cancel::new();
    let job = update::Job {
        toc: true,
        fields: false,
        save: true,
        base: false,
    };
    let (mut same, mut total, mut bad) = (0, 0, Vec::new());
    let blank = regex::Regex::new(r"^[0-9.\s第章节]*$").unwrap();
    for (name, bytes) in &files {
        let doc = engine_word::Document::open(bytes).unwrap();
        let out = format::run(&doc, &Spec::from_json(SPEC).unwrap(), &Plan::default()).unwrap();
        let Some(ours) = out.bytes else {
            bad.push(format!("{name}：排版保真不过 {:?}", out.problems));
            continue;
        };
        let short = name.rsplit('/').next().unwrap().trim_end_matches(".docx");
        std::fs::write(keep.join(format!("{short}-engine.docx")), &ours).unwrap();
        let saved = match LocalWord.update(&quiet(&ours), "docx", &job, &cancel) {
            Ok(s) => s,
            Err(e) => {
                bad.push(format!("{name}：{e}（{}）", e.kind()));
                if e.kind() == "word_stuck" {
                    break;
                }
                continue;
            }
        };
        let word = saved.updated.unwrap();
        std::fs::write(keep.join(format!("{short}-word.docx")), &word).unwrap();
        let (a, mut b) = (
            toc_entries(&Package::read(&ours).unwrap()),
            toc_entries(&Package::read(&word).unwrap()),
        );
        // 不怪引擎的一处，先拿掉、照实打出来：标题里没有字（只放了文本框、占位的域）：Word 照样列一条空的，引擎不列
        let empty: usize = b
            .iter_mut()
            .map(|l| {
                let n = l.len();
                l.retain(|(_, t)| !blank.is_match(t));
                n - l.len()
            })
            .sum();
        if empty > 0 {
            println!("  {name}：Word 多列的空标题 {empty} 条");
        }
        let st = out.report.structure.as_ref().unwrap();
        let numbered: usize = st
            .toc
            .iter()
            .chain(&st.more_tocs)
            .map(|t| t.numbered_headings)
            .sum();
        let n: usize = a.iter().map(Vec::len).sum();
        total += n;
        if a.len() != b.len() {
            bad.push(format!(
                "{name}：引擎 {} 个目录，Word {} 个",
                a.len(),
                b.len()
            ));
            continue;
        }
        let mut diffs = Vec::new();
        for (k, (x, y)) in a.iter().zip(&b).enumerate() {
            if x.len() != y.len() {
                diffs.push(format!(
                    "第 {} 个目录：引擎 {} 条，Word {} 条",
                    k + 1,
                    x.len(),
                    y.len()
                ));
            }
            for (i, (p, q)) in x.iter().zip(y).enumerate() {
                if p != q {
                    diffs.push(format!(
                        "第 {} 个目录第 {} 条：引擎「{}|{:?}」，Word「{}|{:?}」",
                        k + 1,
                        i + 1,
                        p.0,
                        p.1,
                        q.0,
                        q.1
                    ));
                }
            }
        }
        let ok = n - diffs.len().min(n);
        same += ok;
        if diffs.is_empty() {
            println!(
                "✓ {name}：{} 个目录 {n} 条一样（带编号 {numbered}），提示 {:?}",
                a.len(),
                st.notes
            );
        } else {
            println!("✗ {name}：{} 处不一样，提示 {:?}", diffs.len(), st.notes);
            for d in diffs.iter().take(12) {
                println!("    {d}");
            }
            bad.push(format!("{name}：{} 处不一样", diffs.len()));
        }
    }
    println!("一共 {total} 条，一样的 {same} 条");
    for b in &bad {
        println!("✗ {b}");
    }
    assert!(bad.is_empty(), "{bad:?}");
}
