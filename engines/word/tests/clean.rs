//! 清稿（`word_clean`）：脏样本（`samples::build_dirty`）和修订样本，各项单开单关、拒绝、不动、
//! 只核对、本来就干净、全关；读回断言；改坏新文件，核对要查得出。

#![cfg(feature = "samples")]

use engine_core::Cancel;
use engine_core::call::LocalHost;
use engine_word::Document;
use engine_word::clean::{self, Cleaned, Options, Revisions};
use engine_word::package::Package;
use engine_word::read::{ReadOptions, Reading};
use engine_word::samples;
use serde_json::json;

fn dirty() -> Document {
    Document::open(&samples::build_dirty().write().unwrap()).unwrap()
}

fn read(bytes: &[u8]) -> Reading {
    Document::open(bytes)
        .unwrap()
        .read(&ReadOptions::ALL)
        .unwrap()
}

fn plains(r: &Reading) -> Vec<String> {
    r.paras.iter().map(|p| p.plain.clone()).collect()
}

fn part(bytes: &[u8], name: &str) -> Option<String> {
    Package::read(bytes).unwrap().get_str(name).ok()
}

fn only(f: impl Fn(&mut Options)) -> Options {
    let mut o = Options {
        revisions: Revisions::Keep,
        comments: false,
        hidden: false,
        properties: false,
        title: false,
        personal: false,
    };
    f(&mut o);
    o
}

fn run(doc: &Document, o: &Options) -> Cleaned {
    clean::run(doc, o).unwrap_or_else(|e| panic!("{e}：{e:?}"))
}

#[test]
fn dirty_sample_cleans_everything_by_default() {
    let doc = dirty();
    let before = doc.read(&ReadOptions::ALL).unwrap();
    assert_eq!(before.total, 14);
    assert_eq!(before.counts.revisions, 2);
    assert_eq!(before.comments.len(), 4);
    let out = run(&doc, &Options::default());
    assert!(!out.clean);
    let rv = out.removed.revisions.as_ref().unwrap();
    assert_eq!((rv.action, rv.done, rv.left), (Revisions::Accept, 2, 0));
    let c = out.removed.comments.as_ref().unwrap();
    assert_eq!((c.count, c.replies), (4, 1));
    let hidden: Vec<(Option<usize>, &str, &str)> = out
        .removed
        .hidden
        .iter()
        .map(|h| (h.para, h.what, h.text.as_str()))
        .collect();
    assert_eq!(
        hidden,
        vec![
            (Some(4), "字", "藏起来的字"),
            (Some(5), "整段", "整段都是隐藏的。"),
            (Some(6), "字", "样式隐藏"),
            (Some(7), "字", "基于隐藏样式"),
            (Some(9), "段落标记", ""),
            (Some(11), "字", "格子里隐藏"),
            (None, "字", "脚注里藏的"),
        ]
    );
    let keys: Vec<&str> = out
        .removed
        .properties
        .iter()
        .map(|p| p.key.as_str())
        .collect();
    assert_eq!(
        keys,
        [
            "dc:creator",
            "cp:lastModifiedBy",
            "cp:revision",
            "cp:lastPrinted",
            "Template",
            "Manager",
            "Company",
            "HyperlinkBase",
            "custom.xml",
            "w:attachedTemplate"
        ]
    );
    assert_eq!(out.removed.properties[0].was, "林青");
    assert!(out.removed.personal);
    assert_eq!(out.shifts.len(), 1);
    assert_eq!((out.shifts[0].after, out.shifts[0].by), (4, -1));
    // 域结果里的隐藏字留着、提醒
    assert_eq!(out.warnings.len(), 1, "{:?}", out.warnings);
    assert!(out.warnings[0].contains("1 处隐藏文字没去掉"));

    // 读回
    let after = read(&out.bytes);
    assert_eq!(after.total, 13);
    assert_eq!(after.counts.revisions, 0);
    assert!(after.comments.is_empty());
    let p = plains(&after);
    assert_eq!(p[1], "正文第一句新加的。");
    assert_eq!(p[2], "请看这几个字。");
    assert_eq!(p[3], "可见的字后面。");
    assert_eq!(p[4], "字符样式结束。");
    assert_eq!(p[5], "显示出来的末尾。");
    assert_eq!(p[7], "段落标记隐藏的段");
    assert_eq!(p[9], "");
    assert_eq!(p[10], "格子");
    let notes: Vec<&str> = after.notes.iter().map(|n| n.plain.as_str()).collect();
    assert!(
        notes.iter().any(|n| n.contains("脚注，脚注批注")),
        "{notes:?}"
    );
    // 部件
    let pkg = Package::read(&out.bytes).unwrap();
    for gone in [
        "word/comments.xml",
        "word/commentsExtended.xml",
        "word/commentsIds.xml",
        "word/commentsExtensible.xml",
        "word/people.xml",
        "docProps/custom.xml",
    ] {
        assert!(pkg.get(gone).is_none(), "{gone}");
    }
    let ct = pkg.get_str("[Content_Types].xml").unwrap();
    assert!(
        !ct.contains("comments") && !ct.contains("custom-properties") && !ct.contains("people")
    );
    let doc_rels = pkg.get_str("word/_rels/document.xml.rels").unwrap();
    assert!(!doc_rels.contains("comments") && !doc_rels.contains("people"));
    assert!(!pkg.get_str("_rels/.rels").unwrap().contains("custom"));
    let core = pkg.get_str("docProps/core.xml").unwrap();
    assert!(core.contains("<dc:creator></dc:creator>"));
    assert!(core.contains("<cp:lastModifiedBy></cp:lastModifiedBy>"));
    assert!(core.contains("<cp:revision>1</cp:revision>"));
    assert!(!core.contains("lastPrinted"));
    assert!(core.contains("<dc:title>清稿样本（合成）</dc:title>"));
    let app = pkg.get_str("docProps/app.xml").unwrap();
    assert!(app.contains("<Template>论文模板.dotm</Template>"));
    assert!(!app.contains("Company") && !app.contains("Manager") && !app.contains("Hyperlink"));
    let settings = pkg.get_str("word/settings.xml").unwrap();
    assert!(!settings.contains("attachedTemplate"));
    assert!(settings.contains(
        "<w:zoom w:percent=\"100\"/><w:removePersonalInformation/><w:removeDateAndTime/>"
    ));
    assert!(
        !pkg.get_str("word/_rels/settings.xml.rels")
            .unwrap()
            .contains("attachedTemplate")
    );
    let body = pkg.get_str("word/document.xml").unwrap();
    for gone in [
        "commentRange",
        "commentReference",
        "藏起来的字",
        "整段都是隐藏",
    ] {
        assert!(!body.contains(gone), "{gone}");
    }
    // specVanish 和域结果里的不动
    assert!(body.contains("<w:vanish/><w:specVanish/>"));
    assert!(
        body.contains(r#"<w:r><w:rPr><w:vanish/></w:rPr><w:t xml:space="preserve">1</w:t></w:r>"#)
    );
    // 没碰的部件逐字节一样
    let old = doc.package();
    assert_eq!(pkg.get("word/styles.xml"), old.get("word/styles.xml"));
}

#[test]
fn each_item_alone() {
    let doc = dirty();
    let before = doc.read(&ReadOptions::ALL).unwrap();

    // 只接受修订：批注、隐藏字、作者都还在
    let out = run(&doc, &only(|o| o.revisions = Revisions::Accept));
    assert!(out.removed.comments.is_none() && out.removed.hidden.is_empty());
    assert!(out.removed.properties.is_empty() && !out.removed.personal);
    let r = read(&out.bytes);
    assert_eq!((r.counts.revisions, r.comments.len()), (0, 4));
    assert!(
        part(&out.bytes, "word/document.xml")
            .unwrap()
            .contains("藏起来的字")
    );
    assert!(
        part(&out.bytes, "docProps/core.xml")
            .unwrap()
            .contains("林青")
    );

    // 只删批注：修订还在，people.xml 还有人用（修订的作者），留着
    let out = run(&doc, &only(|o| o.comments = true));
    assert_eq!(out.removed.comments.as_ref().unwrap().count, 4);
    let r = read(&out.bytes);
    assert_eq!((r.counts.revisions, r.comments.len()), (2, 0));
    assert_eq!(plains(&r), plains(&before));
    assert!(part(&out.bytes, "word/people.xml").is_some());
    assert!(part(&out.bytes, "word/comments.xml").is_none());

    // 只去隐藏文字
    let out = run(&doc, &only(|o| o.hidden = true));
    assert_eq!(out.removed.hidden.len(), 7);
    let r = read(&out.bytes);
    assert_eq!((r.counts.revisions, r.comments.len(), r.total), (2, 4, 13));
    assert_eq!(r.paras[3].plain, "可见的字后面。");

    // 只清属性（personal 关着）
    let out = run(&doc, &only(|o| o.properties = true));
    assert_eq!(out.removed.properties.len(), 10);
    assert!(!out.removed.personal);
    assert!(
        !part(&out.bytes, "word/settings.xml")
            .unwrap()
            .contains("removePersonalInformation")
    );
    assert_eq!(
        part(&out.bytes, "word/document.xml"),
        part(
            &samples::build_dirty().write().unwrap(),
            "word/document.xml"
        )
    );

    // 只清标题这几项
    let out = run(&doc, &only(|o| o.title = true));
    let names: Vec<&str> = out.removed.properties.iter().map(|p| p.name).collect();
    assert_eq!(names, ["标题", "主题", "关键词", "备注"]);
    let core = part(&out.bytes, "docProps/core.xml").unwrap();
    assert!(core.contains("<dc:title></dc:title>") && core.contains("林青"));
}

#[test]
fn reject_and_keep() {
    let doc = dirty();
    let out = run(
        &doc,
        &Options {
            revisions: Revisions::Reject,
            ..Options::default()
        },
    );
    let rv = out.removed.revisions.as_ref().unwrap();
    assert_eq!((rv.action, rv.done, rv.left), (Revisions::Reject, 2, 0));
    let r = read(&out.bytes);
    assert_eq!(r.paras[1].plain, "正文第一句多余的。");

    // 不动修订：修订还在，作者还在，people.xml 留着
    let out = run(
        &doc,
        &Options {
            revisions: Revisions::Keep,
            ..Options::default()
        },
    );
    let rv = out.removed.revisions.as_ref().unwrap();
    assert_eq!((rv.action, rv.done, rv.left), (Revisions::Keep, 0, 2));
    let r = read(&out.bytes);
    assert_eq!((r.counts.revisions, r.comments.len()), (2, 0));
    assert!(part(&out.bytes, "word/people.xml").is_some());
}

#[test]
fn revisions_sample() {
    let doc = Document::open(&samples::build_revisions().write().unwrap()).unwrap();
    let out = run(&doc, &Options::default());
    assert_eq!(out.removed.revisions.as_ref().unwrap().done, 17);
    assert_eq!(out.removed.comments.as_ref().unwrap().count, 1);
    // 批注要删：revise 关于夹着批注的提醒不说
    assert!(out.warnings.is_empty(), "{:?}", out.warnings);
    let r = read(&out.bytes);
    assert_eq!((r.counts.revisions, r.comments.len()), (0, 0));
    let want = engine_word::revise::body_view(&doc, true).unwrap();
    assert_eq!(plains(&r), want);
}

#[test]
fn revisions_the_engine_cannot_do_stay_and_are_listed() {
    // 格子的插入：引擎做不了，留在文件里
    let mut pkg = samples::build_dirty();
    let xml = pkg.get_str("word/document.xml").unwrap().replacen(
        r#"<w:tcW w:w="3000" w:type="dxa"/>"#,
        r#"<w:tcW w:w="3000" w:type="dxa"/><w:cellIns w:id="900" w:author="林青" w:date="2026-12-01T09:00:00Z"/>"#,
        1,
    );
    pkg.set("word/document.xml", xml.into_bytes());
    let doc = Document::open(&pkg.write().unwrap()).unwrap();
    let out = run(&doc, &Options::default());
    assert_eq!(out.rejected.len(), 1, "{:?}", out.rejected);
    assert_eq!(out.removed.revisions.as_ref().unwrap().left, 1);
    assert!(out.warnings.iter().any(|w| w.contains("引擎做不了")));
    // 还有修订的作者：people.xml 留着
    assert!(part(&out.bytes, "word/people.xml").is_some());
    assert!(
        part(&out.bytes, "word/document.xml")
            .unwrap()
            .contains("cellIns")
    );
}

#[test]
fn already_clean_gives_no_file() {
    let doc = dirty();
    let first = run(&doc, &Options::default());
    let again = run(&Document::open(&first.bytes).unwrap(), &Options::default());
    assert!(again.clean, "{again:?}");
    assert!(again.bytes.is_empty());
    // 什么都没有的样本
    let plain = Document::open(&samples::build_tables().write().unwrap()).unwrap();
    let out = run(
        &plain,
        &Options {
            properties: false,
            ..Options::default()
        },
    );
    assert!(out.clean && out.bytes.is_empty(), "{:?}", out.removed);
}

#[test]
fn all_off_is_bad_args() {
    let e = clean::run(&dirty(), &only(|_| {})).unwrap_err();
    assert_eq!(e.kind(), "bad_args");
    let e = clean::run(&dirty(), &only(|o| o.personal = true)).unwrap_err();
    assert_eq!(e.kind(), "bad_args");
}

/// 改坏写出的新包，核对要查得出（报 verify_failed）
#[test]
fn tampered_output_fails_the_check() {
    let doc = dirty();
    let o = Options::default();
    let edit = |part: &'static str, from: &'static str, to: &'static str| {
        move |pkg: &mut Package| {
            let x = pkg.get_str(part).unwrap();
            assert!(x.contains(from), "{part} 里没有 {from}");
            pkg.set(part, x.replacen(from, to, 1).into_bytes());
        }
    };
    type Tamper = Box<dyn Fn(&mut Package)>;
    let cases: Vec<(&str, Tamper)> = vec![
        (
            "漏删的批注引用",
            Box::new(edit(
                "word/document.xml",
                "<w:t xml:space=\"preserve\">请看</w:t></w:r>",
                "<w:t xml:space=\"preserve\">请看</w:t></w:r><w:r><w:commentReference w:id=\"0\"/></w:r>",
            )),
        ),
        (
            "留下的隐藏字",
            Box::new(edit(
                "word/document.xml",
                "<w:t xml:space=\"preserve\">可见的字</w:t></w:r>",
                "<w:t xml:space=\"preserve\">可见的字</w:t></w:r><w:r><w:rPr><w:vanish/></w:rPr><w:t>藏起来的字</w:t></w:r>",
            )),
        ),
        (
            "看得见的字少了",
            Box::new(edit(
                "word/document.xml",
                "<w:t xml:space=\"preserve\">后面。</w:t>",
                "<w:t xml:space=\"preserve\">后面</w:t>",
            )),
        ),
        (
            "删了不该删的段",
            Box::new(edit(
                "word/document.xml",
                "<w:p><w:r><w:t xml:space=\"preserve\">结束。</w:t></w:r></w:p>",
                "",
            )),
        ),
        (
            "作者没清",
            Box::new(edit(
                "docProps/core.xml",
                "<dc:creator></dc:creator>",
                "<dc:creator>林青</dc:creator>",
            )),
        ),
        (
            "没碰的部件变了",
            Box::new(edit("word/styles.xml", "Hidden Text 2", "Hidden Text 3")),
        ),
        (
            "批注部件没删",
            Box::new(|pkg: &mut Package| {
                pkg.set("word/comments.xml", b"<x/>".to_vec());
            }),
        ),
    ];
    for (what, tamper) in cases {
        let e = clean::run_tampered(&doc, &o, tamper.as_ref()).unwrap_err();
        assert_eq!(e.kind(), "verify_failed", "{what}：{e}");
    }
    // 不改坏的照样过
    assert!(clean::run_tampered(&doc, &o, &|_| {}).is_ok());
}

#[test]
fn tool_reports_and_check_only() {
    let host = LocalHost { yes: false };
    let cancel = Cancel::new();
    let dir = std::env::temp_dir().join(format!("engine-word-clean-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let file = dir.join("论文.docx");
    std::fs::write(&file, samples::build_dirty().write().unwrap()).unwrap();
    let path = file.to_string_lossy().to_string();
    let call =
        |args: serde_json::Value| engine_word::tools::call("word_clean", &args, &host.ctx(&cancel));

    let out = call(json!({ "file": path })).unwrap();
    assert!(
        out.text.starts_with("清好了「论文.docx」：接受了 2 条修订、删了 4 条批注（含 1 条回复）、去掉 6 处隐藏文字（第 4 段「藏起来的字」、第 5 段「整段都是隐藏的。」整段删了"),
        "{}",
        out.text
    );
    assert!(out.text.contains("清了作者等 10 项属性"), "{}", out.text);
    assert!(out.text.contains("第 4 段以后的编号 -1"), "{}", out.text);
    assert_eq!(out.attachments.len(), 1);
    assert!(out.text.contains("逐段对照"), "{}", out.text);
    assert_eq!(out.data["removed"]["hidden"][0]["para"], 4);
    assert_eq!(out.data["removed"]["properties"][0]["was"], "林青");

    let out = call(json!({ "file": path, "check_only": true })).unwrap();
    assert!(
        out.text
            .starts_with("只预览「论文.docx」，没交文件：接受了 2 条修订"),
        "{}",
        out.text
    );
    assert!(out.text.contains("逐段对照"), "{}", out.text);
    assert!(out.attachments.is_empty());
    assert!(out.data.get("bytes").is_none());
    assert_eq!(out.data["check_only"], true);
    assert!(!out.data["items"].as_array().unwrap().is_empty());

    // 本来就干净
    let cleaned = dir.join("干净.docx");
    let first = clean::run(&dirty(), &Options::default()).unwrap();
    std::fs::write(&cleaned, &first.bytes).unwrap();
    let out = call(json!({ "file": cleaned.to_string_lossy() })).unwrap();
    assert!(out.text.contains("本来就干净"), "{}", out.text);
    assert!(out.attachments.is_empty());
    assert_eq!(out.data["clean"], true);

    for bad in [
        json!({ "file": path, "revisions": "keep", "comments": false, "hidden": false, "properties": false }),
        json!({ "file": path, "revisions": "maybe" }),
        json!({ "file": path, "hidden": "yes" }),
    ] {
        assert_eq!(call(bad).unwrap_err().kind, "bad_args");
    }
    let _ = std::fs::remove_dir_all(&dir);
}

/// 脏样本加三段：段落样式带隐藏的、样式链上带隐藏的，各整段删掉；第三段同样式、另有一个显式不隐藏的 run，留下那个 run
fn with_hidden_para_style() -> Document {
    let mut pkg = samples::build_dirty();
    let styles = pkg.get_str("word/styles.xml").unwrap().replace(
        "</w:styles>",
        &format!(
            r#"<w:style w:type="paragraph" w:styleId="HiddenPara"><w:name w:val="Hidden Para"/><w:basedOn w:val="{}"/><w:rPr><w:vanish/></w:rPr></w:style><w:style w:type="paragraph" w:styleId="HiddenPara2"><w:name w:val="Hidden Para 2"/><w:basedOn w:val="HiddenPara"/><w:rPr><w:i/></w:rPr></w:style></w:styles>"#,
            samples::sid::NORMAL
        ),
    );
    pkg.set("word/styles.xml", styles.into_bytes());
    let end = "<w:p><w:r><w:t xml:space=\"preserve\">结束。</w:t></w:r></w:p>";
    let doc = pkg.get_str("word/document.xml").unwrap();
    assert!(doc.contains(end));
    let added = concat!(
        r#"<w:p><w:pPr><w:pStyle w:val="HiddenPara"/></w:pPr><w:r><w:t>样式藏的第一段</w:t></w:r></w:p>"#,
        r#"<w:p><w:pPr><w:pStyle w:val="HiddenPara2"/></w:pPr><w:r><w:t>样式链藏的第二段</w:t></w:r></w:p>"#,
        r#"<w:p><w:pPr><w:pStyle w:val="HiddenPara"/></w:pPr><w:r><w:t>藏着的</w:t></w:r><w:r><w:rPr><w:vanish w:val="0"/></w:rPr><w:t>显出来的</w:t></w:r></w:p>"#,
    );
    pkg.set(
        "word/document.xml",
        doc.replacen(end, &format!("{added}{end}"), 1).into_bytes(),
    );
    Document::open(&pkg.write().unwrap()).unwrap()
}

#[test]
fn hidden_paragraph_style_counts_as_hidden() {
    let o = only(|o| o.hidden = true);
    let base = plains(&read(&run(&dirty(), &o).bytes));
    let doc = with_hidden_para_style();
    let out = run(&doc, &o);
    let after = plains(&read(&out.bytes));
    assert_eq!(after.len(), base.len() + 1, "{after:?}");
    assert!(!after.iter().any(|p| p.contains("样式藏的第一段")));
    assert!(!after.iter().any(|p| p.contains("样式链藏的第二段")));
    assert!(after.iter().any(|p| p == "显出来的"), "{after:?}");
    assert!(
        out.removed
            .hidden
            .iter()
            .any(|h| h.text == "样式藏的第一段"),
        "{:?}",
        out.removed.hidden
    );
    assert!(
        out.warnings
            .iter()
            .any(|w| w.contains("1 段的段落样式带隐藏")),
        "{:?}",
        out.warnings
    );
    // 改坏：同样式的段里留下一个隐藏的 run，核对查得出
    let e = clean::run_tampered(&doc, &o, &|pkg: &mut Package| {
        let x = pkg.get_str("word/document.xml").unwrap();
        let from = "<w:t>显出来的</w:t></w:r>";
        assert!(x.contains(from));
        pkg.set(
            "word/document.xml",
            x.replacen(from, &format!("{from}<w:r><w:t>藏着的</w:t></w:r>"), 1)
                .into_bytes(),
        );
    })
    .unwrap_err();
    assert_eq!(e.kind(), "verify_failed", "{e}");
}

/// 字符样式和段落样式都写隐藏：Word 的开关属性按异或算，两个都开 = 显示，只开一个 = 隐藏；样式里写「关」不改变上一层
#[test]
fn hidden_char_and_para_style_cancel_out() {
    let o = only(|o| o.hidden = true);
    let mut pkg = samples::build_dirty();
    let styles = pkg.get_str("word/styles.xml").unwrap().replace(
        "</w:styles>",
        &format!(
            r#"<w:style w:type="paragraph" w:styleId="HiddenPara"><w:name w:val="Hidden Para"/><w:basedOn w:val="{}"/><w:rPr><w:vanish/></w:rPr></w:style><w:style w:type="character" w:styleId="HiddenChar"><w:name w:val="Hidden Char"/><w:rPr><w:vanish/></w:rPr></w:style><w:style w:type="character" w:styleId="ShownChar"><w:name w:val="Shown Char"/><w:rPr><w:vanish w:val="0"/></w:rPr></w:style></w:styles>"#,
            samples::sid::NORMAL
        ),
    );
    pkg.set("word/styles.xml", styles.into_bytes());
    let end = "<w:p><w:r><w:t xml:space=\"preserve\">结束。</w:t></w:r></w:p>";
    let doc = pkg.get_str("word/document.xml").unwrap();
    assert!(doc.contains(end));
    let added = concat!(
        r#"<w:p><w:pPr><w:pStyle w:val="HiddenPara"/></w:pPr><w:r><w:rPr><w:rStyle w:val="HiddenChar"/></w:rPr><w:t>两个都藏就显示</w:t></w:r><w:r><w:rPr><w:rStyle w:val="ShownChar"/></w:rPr><w:t>关掉不算数</w:t></w:r></w:p>"#,
        r#"<w:p><w:r><w:t xml:space="preserve">看得见的</w:t></w:r><w:r><w:rPr><w:rStyle w:val="HiddenChar"/></w:rPr><w:t>字符样式藏的</w:t></w:r></w:p>"#,
    );
    pkg.set(
        "word/document.xml",
        doc.replacen(end, &format!("{added}{end}"), 1).into_bytes(),
    );
    let doc = Document::open(&pkg.write().unwrap()).unwrap();
    let out = run(&doc, &o);
    let after = plains(&read(&out.bytes));
    assert!(after.iter().any(|p| p == "两个都藏就显示"), "{after:?}");
    assert!(!after.iter().any(|p| p.contains("关掉不算数")), "{after:?}");
    assert!(after.iter().any(|p| p == "看得见的"), "{after:?}");
    assert!(
        !after.iter().any(|p| p.contains("字符样式藏的")),
        "{after:?}"
    );
}

/// 开关写成别的样子：默认样式 `w:default="on"` 上的隐藏照样算；关着的 `specVanish`、「存盘时去掉个人信息」当没写
#[test]
fn switches_in_other_spellings_are_understood() {
    let mut pkg = samples::build_dirty();
    let styles = pkg.get_str("word/styles.xml").unwrap();
    let id = samples::sid::NORMAL;
    let from = format!(r#"w:default="1" w:styleId="{id}"><w:name w:val="Normal"/>"#);
    assert!(styles.contains(&from));
    let shut = format!(
        r#"w:default="on" w:styleId="{id}"><w:name w:val="Normal"/><w:rPr><w:vanish/></w:rPr>"#
    );
    pkg.set("word/styles.xml", styles.replace(&from, &shut).into_bytes());
    let end = "<w:p><w:r><w:t xml:space=\"preserve\">结束。</w:t></w:r></w:p>";
    let shown = "<w:p><w:r><w:rPr><w:vanish w:val=\"off\"/></w:rPr><w:t>留下的</w:t></w:r></w:p>";
    let hidden = "<w:p><w:r><w:rPr><w:vanish/><w:specVanish w:val=\"0\"/></w:rPr><w:t>直接藏的</w:t></w:r></w:p>";
    let doc = pkg.get_str("word/document.xml").unwrap();
    pkg.set(
        "word/document.xml",
        doc.replacen(end, &format!("{hidden}{shown}{end}"), 1)
            .into_bytes(),
    );
    let settings = pkg.get_str("word/settings.xml").unwrap();
    pkg.set(
        "word/settings.xml",
        settings
            .replacen(
                "<w:defaultTabStop",
                r#"<w:removePersonalInformation w:val="0"/><w:defaultTabStop"#,
                1,
            )
            .into_bytes(),
    );
    let doc = Document::open(&pkg.write().unwrap()).unwrap();
    let out = run(&doc, &Options::default());
    let left = plains(&read(&out.bytes));
    assert!(left.iter().any(|p| p == "留下的"), "{left:?}");
    // 正文样式隐藏：没写 vanish 的「结束。」也是藏着的
    assert!(
        !left.iter().any(|p| p == "直接藏的" || p == "结束。"),
        "{left:?}"
    );
    let settings = part(&out.bytes, "word/settings.xml").unwrap();
    assert!(
        settings.contains("<w:removePersonalInformation/>"),
        "{settings}"
    );
    assert!(settings.contains("<w:removeDateAndTime/>"), "{settings}");
}
