//! 润色写回（v0.3 Phase 4，设计稿 §5）：样本里每一段原样写回，文件逐字节一样；随机改几处字，只有点名的段变了，
//! 别的部件逐字节不变；几种不能改、对不上的情况说得出原因。Pomelo 的用例逐字节一样见 `tests/edit_baseline.rs`。
//!
//! 真实副本（本机、默认不跑）也跑同样的两样：
//!
//!   ENGINE_WORD_REAL=local cargo test --release --features samples --test edit -- --ignored --nocapture

#![cfg(feature = "samples")]

use std::io::Write;
use std::path::{Path, PathBuf};

use engine_word::Document;
use engine_word::create::{self, Options};
use engine_word::edit::{self, Edit, Edited};
use engine_word::package::Package;
use engine_word::read::{Container, ListKind, Parts, ReadOptions, View};
use engine_word::samples;

mod fields;
use fields::fields_and_controls;

fn all(bytes: &[u8]) -> engine_word::Reading {
    Document::open(bytes)
        .unwrap()
        .read(&ReadOptions {
            parts: Parts::ALL,
            view: View::Marked,
            ..ReadOptions::ALL
        })
        .unwrap()
}

fn apply(bytes: &[u8], edits: &[Edit]) -> Edited {
    edit::apply(&Document::open(bytes).unwrap(), edits).unwrap()
}

/// 样本：搬来的三份、润色样本、生成的几份、旧代码生成的回复和报告
fn sample_files() -> Vec<(String, Vec<u8>)> {
    let mut out: Vec<(String, Vec<u8>)> = samples::all()
        .into_iter()
        .map(|(n, p)| (n.to_string(), p.write().unwrap()))
        .collect();
    out.push(("polish".into(), samples::build_polish().write().unwrap()));
    let doc = samples::neutral_doc();
    let media = samples::neutral_media();
    for (name, template) in [
        ("created-plain", None),
        ("created-template", Some(samples::build().write().unwrap())),
    ] {
        let bytes = create::docx(
            &doc,
            &Options {
                media: media.clone(),
                template,
            },
        )
        .unwrap()
        .bytes;
        out.push((name.into(), bytes));
    }
    let gen_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/baseline/v0.3/gen");
    let mut olds: Vec<PathBuf> = std::fs::read_dir(&gen_dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "docx"))
        .collect();
    olds.sort();
    for p in olds {
        out.push((
            p.file_stem().unwrap().to_string_lossy().to_string(),
            std::fs::read(&p).unwrap(),
        ));
    }
    out
}

/// 每一段（能改的）照读出来的原样写回：一处都不改，文件的每个部件逐字节一样
fn round_trip(name: &str, bytes: &[u8]) -> Result<usize, String> {
    let r = all(bytes);
    // 正文、脚注尾注、页眉页脚（批注在 v0.5）
    let edits: Vec<Edit> = r
        .paras
        .iter()
        .chain(&r.notes)
        .chain(&r.headers)
        .filter(|p| !p.copy && p.fixed.is_none_or(|f| f == "空段"))
        .map(|p| Edit::for_para(p, p.text.clone()))
        .collect();
    let out = edit::apply(&Document::open(bytes).unwrap(), &edits).map_err(|e| e.to_string())?;
    if !out.changed.is_empty() || !out.rejected.is_empty() {
        return Err(format!(
            "{name}：原样写回改了 {:?}，拒绝了 {:?}",
            out.changed, out.rejected
        ));
    }
    let (a, b) = (
        Package::read(bytes).unwrap(),
        Package::read(&out.bytes).unwrap(),
    );
    for e in &a.entries {
        if b.get(&e.name) != Some(e.data.as_slice()) {
            return Err(format!("{name}：{} 变了", e.name));
        }
    }
    Ok(edits.len())
}

/// 一个简单的伪随机数（同一个种子同一串数）
struct Lcg(u64);

impl Lcg {
    fn next(&mut self, n: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.0 >> 33) as usize) % n.max(1)
    }
}

/// 改成了的段按种类数：带引文的段、表格格子、脚注尾注、页眉页脚、别的正文
#[derive(Default, Clone, Copy)]
struct Kinds([usize; 5]);

impl Kinds {
    const NAMES: [&str; 5] = ["带引文的段", "表格格子", "脚注尾注", "页眉页脚", "别的正文"];

    fn of(group: usize, p: &engine_word::read::Para) -> usize {
        match group {
            1 => 2,
            2 => 3,
            _ if !p.locked.is_empty() => 0,
            _ if matches!(p.container, Container::Table { .. }) => 1,
            _ => 4,
        }
    }

    fn total(&self) -> usize {
        self.0.iter().sum()
    }

    fn add(&mut self, other: Kinds) {
        for (a, b) in self.0.iter_mut().zip(other.0) {
            *a += b;
        }
    }

    fn show(&self) -> String {
        Self::NAMES
            .iter()
            .zip(self.0)
            .map(|(n, k)| format!("{n} {k}"))
            .collect::<Vec<_>>()
            .join("、")
    }
}

/// 随机挑几段（每种段——带引文的、表格格子、脚注尾注、页眉页脚——有的话至少挑一段），把带格式标记的文字里的一个字
/// （字母、数字、汉字）换成「改动」两个字；读回来只有这几段变了，变成要的样子；没点名的部件逐字节不变，改了的部件里
/// 每个域和内容控件的原文逐字节不变
fn random_edits(name: &str, bytes: &[u8], seed: u64, how_many: usize) -> Result<Kinds, String> {
    let r = all(bytes);
    // 正文、脚注尾注、页眉页脚里一起挑：(哪一组, 组里第几段)
    let groups = [&r.paras, &r.notes, &r.headers];
    let pick: Vec<(usize, usize)> = groups
        .iter()
        .enumerate()
        .flat_map(|(g, list)| {
            list.iter()
                .enumerate()
                .filter(|(_, p)| {
                    !p.copy && p.fixed.is_none() && p.plain.chars().any(char::is_alphanumeric)
                })
                .map(move |(k, _)| (g, k))
        })
        .collect();
    if pick.is_empty() {
        return Ok(Kinds::default());
    }
    let mut rng = Lcg(seed);
    let mut chosen: Vec<usize> = Vec::new();
    for kind in 0..4 {
        let of_kind: Vec<usize> = (0..pick.len())
            .filter(|&i| Kinds::of(pick[i].0, &groups[pick[i].0][pick[i].1]) == kind)
            .collect();
        if !of_kind.is_empty() {
            chosen.push(of_kind[rng.next(of_kind.len())]);
        }
    }
    for _ in 0..how_many.min(pick.len()) {
        let i = rng.next(pick.len());
        if !chosen.contains(&i) {
            chosen.push(i);
        }
    }
    let mut edits = Vec::new();
    let mut want: Vec<((usize, usize), String)> = Vec::new();
    for &i in &chosen {
        let (g, idx) = pick[i];
        let p = &groups[g][idx];
        let cs: Vec<char> = p.text.chars().collect();
        // 不能动的几处（引文、域）在给模型的字里的位置，避开
        let mut locked = vec![false; cs.len()];
        for l in &p.locked {
            let lc: Vec<char> = l.text.chars().collect();
            if lc.is_empty() {
                continue;
            }
            for s in 0..cs.len().saturating_sub(lc.len() - 1) {
                if cs[s..s + lc.len()] == lc[..] {
                    locked[s..s + lc.len()].iter_mut().for_each(|x| *x = true);
                }
            }
        }
        // 能换的字：字母数字汉字，前面不是转义的反斜杠；不碰「1. 」的 1
        let spots: Vec<usize> = (0..cs.len())
            .filter(|&k| !locked[k])
            .filter(|&k| cs[k].is_alphanumeric() && (k == 0 || cs[k - 1] != '\\'))
            .filter(|&k| !(k == 0 && (p.list == Some(ListKind::Number))))
            .collect();
        let Some(&k) = spots.get(rng.next(spots.len())) else {
            continue;
        };
        let old = cs[k];
        let mut new: String = cs[..k].iter().collect();
        new.push_str("改动");
        new.extend(&cs[k + 1..]);
        // 纯文字里同一个字（这一段里第几次出现）换掉
        let nth = cs[..k].iter().filter(|c| **c == old).count();
        let plain: Vec<char> = p.plain.chars().collect();
        let at = plain
            .iter()
            .enumerate()
            .filter(|(_, c)| **c == old)
            .nth(nth)
            .map(|(i, _)| i);
        let Some(at) = at else { continue };
        let mut expect: String = plain[..at].iter().collect();
        expect.push_str("改动");
        expect.extend(&plain[at + 1..]);
        edits.push(Edit::for_para(p, new));
        want.push(((g, idx), expect));
    }
    let out = edit::apply(&Document::open(bytes).unwrap(), &edits)
        .map_err(|e| format!("{name}：{e}（{:?}）", e.detail()))?;
    for x in &out.rejected {
        // 一段里的 run 不只有字、又要拆 run 时整段不改；挑的字刚好在引文这类里面（标记把它拆开了）时那一处不改；
        // 别的不该拒绝
        if !x.why.contains("格式改不了") && !x.why.contains("改到了") {
            return Err(format!("{name}：不该拒绝 {x:?}"));
        }
    }
    let rejected: Vec<(usize, usize)> = out.rejected.iter().map(|x| want[x.edit].0).collect();
    let after = all(&out.bytes);
    let after_groups = [&after.paras, &after.notes, &after.headers];
    for g in 0..3 {
        if groups[g].len() != after_groups[g].len() {
            return Err(format!("{name}：段数变了"));
        }
        for (k, (old, new)) in groups[g].iter().zip(after_groups[g]).enumerate() {
            let wanted = want
                .iter()
                .find(|w| w.0 == (g, k) && !rejected.contains(&w.0))
                .map(|w| w.1.as_str());
            let expect = wanted.unwrap_or(&old.plain);
            if new.plain != expect {
                return Err(format!(
                    "{name} {}：应该「{expect}」，读回来「{}」；拒绝 {:?}",
                    old.label, new.plain, out.rejected
                ));
            }
        }
    }
    let (a, b) = (
        Package::read(bytes).unwrap(),
        Package::read(&out.bytes).unwrap(),
    );
    for e in &a.entries {
        if !out.parts.contains(&e.name) && b.get(&e.name) != Some(e.data.as_slice()) {
            return Err(format!("{name}：{} 不该变", e.name));
        }
    }
    for part in &out.parts {
        let before = String::from_utf8_lossy(a.get(part).unwrap_or_default()).to_string();
        let after = String::from_utf8_lossy(b.get(part).unwrap_or_default()).to_string();
        if fields_and_controls(&before) != fields_and_controls(&after) {
            return Err(format!("{name}：{part} 里的域或内容控件变了"));
        }
    }
    let mut done = Kinds::default();
    for (k, w) in want.iter().enumerate() {
        if !out.rejected.iter().any(|x| x.edit == k) {
            done.0[Kinds::of(w.0.0, &groups[w.0.0][w.0.1])] += 1;
        }
    }
    Ok(done)
}

#[test]
fn every_sample_paragraph_round_trips() {
    let mut total = 0;
    for (name, bytes) in sample_files() {
        total += round_trip(&name, &bytes).unwrap();
    }
    assert!(total > 300, "{total}");
}

#[test]
fn random_edits_touch_only_the_named_paragraphs() {
    let mut done = Kinds::default();
    for (k, (name, bytes)) in sample_files().into_iter().enumerate() {
        for seed in 0..4u64 {
            done.add(random_edits(&name, &bytes, seed * 31 + k as u64, 5).unwrap());
        }
    }
    assert!(done.total() > 100, "{}", done.show());
    assert!(done.0.iter().all(|&k| k > 0), "{}", done.show());
}

// ---------- 几种情况 ----------

const W: &str = r#"xmlns:w="http://schemas.openxmlformats.org/wordprocessingml/2006/main""#;

/// 一份小文档：给正文，样式有标题 1、2 和 List Paragraph，编号 5 是项目符号、6 是编号
fn tiny(body: &str) -> Vec<u8> {
    let styles = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:styles {W}><w:style w:type="paragraph" w:styleId="a"><w:name w:val="Normal"/></w:style><w:style w:type="paragraph" w:styleId="1"><w:name w:val="heading 1"/></w:style><w:style w:type="paragraph" w:styleId="2"><w:name w:val="heading 2"/></w:style><w:style w:type="paragraph" w:styleId="a3"><w:name w:val="List Paragraph"/></w:style></w:styles>"#
    );
    let numbering = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:numbering {W}><w:abstractNum w:abstractNumId="0"><w:lvl w:ilvl="0"><w:numFmt w:val="bullet"/></w:lvl></w:abstractNum><w:abstractNum w:abstractNumId="1"><w:lvl w:ilvl="0"><w:numFmt w:val="decimal"/></w:lvl></w:abstractNum><w:num w:numId="5"><w:abstractNumId w:val="0"/></w:num><w:num w:numId="6"><w:abstractNumId w:val="1"/></w:num></w:numbering>"#
    );
    let document = format!(
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><w:document {W}><w:body>{body}<w:sectPr/></w:body></w:document>"#
    );
    let ct = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#;
    let rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;
    let doc_rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/numbering" Target="numbering.xml"/></Relationships>"#;
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    for (name, text) in [
        ("[Content_Types].xml", ct),
        ("_rels/.rels", rels),
        ("word/_rels/document.xml.rels", doc_rels),
        ("word/document.xml", document.as_str()),
        ("word/styles.xml", styles.as_str()),
        ("word/numbering.xml", numbering.as_str()),
    ] {
        w.start_file(name, zip::write::SimpleFileOptions::default())
            .unwrap();
        w.write_all(text.as_bytes()).unwrap();
    }
    w.finish().unwrap().into_inner()
}

fn body_xml(bytes: &[u8]) -> String {
    let xml = Package::read(bytes)
        .unwrap()
        .get_str("word/document.xml")
        .unwrap();
    let a = xml.find("<w:body>").unwrap() + "<w:body>".len();
    let b = xml.find("<w:sectPr/></w:body>").unwrap();
    xml[a..b].to_string()
}

#[test]
fn heading_change_keeps_the_section_break() {
    let b = tiny(
        r#"<w:p><w:pPr><w:sectPr><w:pgSz w:w="11906" w:h="16838"/></w:sectPr></w:pPr><w:r><w:t>第一节末</w:t></w:r></w:p><w:p><w:r><w:t>后面</w:t></w:r></w:p>"#,
    );
    let out = apply(&b, &[Edit::body(1, "第一节", "## 第一节末")]);
    assert_eq!(out.changed.len(), 1);
    assert_eq!(
        body_xml(&out.bytes),
        r#"<w:p><w:pPr><w:pStyle w:val="2"/><w:sectPr><w:pgSz w:w="11906" w:h="16838"/></w:sectPr></w:pPr><w:r><w:t>第一节末</w:t></w:r></w:p><w:p><w:r><w:t>后面</w:t></w:r></w:p>"#
    );
    // 后面加的段不带分节符
    let out = apply(&b, &[Edit::body(1, "", "第一节末\n\n新的一段")]);
    assert_eq!(
        body_xml(&out.bytes),
        r#"<w:p><w:pPr><w:sectPr><w:pgSz w:w="11906" w:h="16838"/></w:sectPr></w:pPr><w:r><w:t>第一节末</w:t></w:r></w:p><w:p><w:r><w:t xml:space="preserve">新的一段</w:t></w:r></w:p><w:p><w:r><w:t>后面</w:t></w:r></w:p>"#
    );
}

#[test]
fn empty_paragraphs_get_text() {
    let b = tiny(
        r#"<w:p/><w:p w:rsidR="00AB"><w:pPr><w:rPr><w:i/><w:sz w:val="28"/></w:rPr></w:pPr></w:p><w:p><w:r><w:t>正文</w:t></w:r></w:p>"#,
    );
    let out = apply(
        &b,
        &[
            Edit::body(1, "", "# 新标题"),
            Edit::body(2, "", "照段落标记的字号，斜体照写的"),
        ],
    );
    assert_eq!(out.changed.len(), 2, "{:?}", out.rejected);
    assert_eq!(
        body_xml(&out.bytes),
        r#"<w:p><w:pPr><w:pStyle w:val="1"/></w:pPr><w:r><w:t xml:space="preserve">新标题</w:t></w:r></w:p><w:p w:rsidR="00AB"><w:pPr><w:rPr><w:i/><w:sz w:val="28"/></w:rPr></w:pPr><w:r><w:rPr><w:sz w:val="28"/></w:rPr><w:t xml:space="preserve">照段落标记的字号，斜体照写的</w:t></w:r></w:p><w:p><w:r><w:t>正文</w:t></w:r></w:p>"#
    );
    let r = all(&out.bytes);
    assert_eq!(r.paras[0].heading, 1);
    assert_eq!(r.paras[1].text, "照段落标记的字号，斜体照写的");
}

#[test]
fn lists_take_numbering_from_nearby() {
    let b = tiny(
        r#"<w:p><w:pPr><w:pStyle w:val="a3"/><w:numPr><w:ilvl w:val="0"/><w:numId w:val="6"/></w:numPr></w:pPr><w:r><w:t>第一步</w:t></w:r></w:p><w:p><w:r><w:t>第二步</w:t></w:r></w:p><w:p><w:r><w:t>不是列表</w:t></w:r></w:p>"#,
    );
    let out = apply(
        &b,
        &[
            Edit::body(2, "第二步", "1. 第二步"),
            Edit::body(1, "1. 第一步", "第一步"),
        ],
    );
    let r = all(&out.bytes);
    assert_eq!(
        r.paras.iter().map(|p| p.list).collect::<Vec<_>>(),
        [None, Some(ListKind::Number), None]
    );
    // 项目符号：文档里没有可以照着的
    let out = apply(&b, &[Edit::body(3, "不是", "- 不是列表")]);
    assert!(out.changed.is_empty());
    assert!(out.rejected[0].why.contains("没有项目符号列表可以照着"));
}

#[test]
fn mismatches_ranges_and_duplicates_are_reported() {
    let b =
        tiny(r#"<w:p><w:r><w:t>第一段</w:t></w:r></w:p><w:p><w:r><w:t>第二段</w:t></w:r></w:p>"#);
    let out = apply(
        &b,
        &[
            Edit::body(1, "第二段", "x"),
            Edit::body(9, "", "x"),
            Edit::body(2, "第二", "第二段改了"),
            Edit::body(2, "第二", "又改一次"),
        ],
    );
    let kinds: Vec<(&str, usize)> = out.rejected.iter().map(|r| (r.kind, r.para)).collect();
    assert_eq!(
        kinds,
        [("para_mismatch", 1), ("bad_range", 9), ("not_editable", 2)]
    );
    assert!(out.rejected[0].why.contains("现在是「第一段」"));
    assert!(out.rejected[1].why.contains("正文一共 2 段"));
    assert_eq!(out.changed.len(), 1);
    assert_eq!(all(&out.bytes).paras[1].plain, "第二段改了");
    // 带不带格式标记的开头都认
    let b = tiny(
        r#"<w:p><w:pPr><w:pStyle w:val="1"/></w:pPr><w:r><w:rPr><w:b/></w:rPr><w:t>标题</w:t></w:r></w:p>"#,
    );
    for s in ["# **标题", "标题", " 标"] {
        let out = apply(&b, &[Edit::body(1, s, "# **标题二**")]);
        assert_eq!(out.changed.len(), 1, "{s}");
    }
}

#[test]
fn cells_change_only_their_words() {
    let b = tiny(
        r#"<w:tbl><w:tr><w:tc><w:p><w:r><w:t>甲</w:t></w:r></w:p></w:tc><w:tc><w:p><w:r><w:t>乙</w:t></w:r><w:r><w:tab/></w:r><w:r><w:t>丙</w:t></w:r></w:p></w:tc></w:tr></w:tbl><w:p/>"#,
    );
    let out = apply(
        &b,
        &[Edit::body(1, "甲", "# 甲"), Edit::body(2, "乙", "乙\n\n丁")],
    );
    assert!(out.changed.is_empty());
    assert!(out.rejected[0].why.contains("只能改字和加粗"));
    assert!(out.rejected[1].why.contains("不能加段"));
    // 格子里的字改了、制表符留着；空文字把字删光，段留着
    let out = apply(
        &b,
        &[Edit::body(1, "甲", ""), Edit::body(2, "乙", "**乙**\t丙丙")],
    );
    assert_eq!(out.changed.len(), 2, "{:?}", out.rejected);
    let r = all(&out.bytes);
    assert_eq!(
        r.paras.iter().map(|p| p.text.as_str()).collect::<Vec<_>>(),
        ["", "**乙\t**丙丙", ""]
    );
    assert!(matches!(r.paras[0].container, Container::Table { .. }));
}

#[test]
fn one_bad_spot_leaves_the_rest_of_the_paragraph() {
    let b = tiny(
        r#"<w:p><w:r><w:t>电话号</w:t></w:r><w:r><w:tab/></w:r><w:r><w:t>123</w:t></w:r></w:p>"#,
    );
    // 「电话」→「手机」照改；把制表符换成空格那一处不改（两处中间隔着没改的「号」）
    let out = apply(&b, &[Edit::body(1, "电话", "手机号 123")]);
    assert_eq!(out.changed.len(), 1);
    assert!(out.changed[0].partial);
    assert_eq!(out.rejected.len(), 1);
    assert!(out.rejected[0].why.contains("制表符"), "{:?}", out.rejected);
    assert_eq!(all(&out.bytes).paras[0].plain, "手机号\t123");

    // 挨着时算一处，一起不改；说明里告诉模型制表符原样留着、旁边的字照常改，照着重写一次就成
    let b = tiny(
        r#"<w:p><w:r><w:t>电话</w:t></w:r><w:r><w:tab/></w:r><w:r><w:t>123</w:t></w:r></w:p>"#,
    );
    let out = apply(&b, &[Edit::body(1, "电话", "手机 123")]);
    assert!(out.changed.is_empty());
    assert!(
        out.rejected[0].why.contains("原样留着"),
        "{:?}",
        out.rejected
    );
    let out = apply(&b, &[Edit::body(1, "电话", "手机\t123")]);
    assert!(out.rejected.is_empty(), "{:?}", out.rejected);
    assert_eq!(all(&out.bytes).paras[0].plain, "手机\t123");
}

// ---------- 真实副本 ----------

#[test]
#[ignore = "真实副本只在本机：ENGINE_WORD_REAL=<目录>"]
fn real_files_round_trip_and_take_random_edits() {
    let Some(dir) = std::env::var_os("ENGINE_WORD_REAL") else {
        panic!("设 ENGINE_WORD_REAL")
    };
    let mut list = Vec::new();
    fn walk(d: &Path, out: &mut Vec<PathBuf>) {
        let mut entries: Vec<PathBuf> = std::fs::read_dir(d)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .collect();
        entries.sort();
        for p in entries {
            let name = p.file_name().unwrap().to_string_lossy().to_string();
            let generated =
                p.is_dir() && matches!(name.as_str(), "word-check" | "runs" | "tmp" | "baseline");
            if generated || name.starts_with('.') || name.starts_with("~$") {
                continue;
            }
            if p.is_dir() {
                walk(&p, out);
            } else if p.extension().is_some_and(|x| x == "docx") {
                out.push(p);
            }
        }
    }
    walk(Path::new(&dir), &mut list);
    let mut problems = Vec::new();
    let (mut paras, mut edited) = (0, Kinds::default());
    for (k, f) in list.iter().enumerate() {
        let name = f.file_name().unwrap().to_string_lossy().to_string();
        let bytes = std::fs::read(f).unwrap();
        if Document::open(&bytes).is_err() {
            continue;
        }
        match round_trip(&name, &bytes) {
            Ok(n) => paras += n,
            Err(e) => problems.push(e),
        }
        for seed in 0..3u64 {
            match random_edits(&name, &bytes, seed * 97 + k as u64, 8) {
                Ok(n) => edited.add(n),
                Err(e) => problems.push(e),
            }
        }
        println!("✓ {name}");
    }
    println!(
        "{} 份：原样写回 {paras} 段，随机改了 {} 段（{}），不过 {} 处",
        list.len(),
        edited.total(),
        edited.show(),
        problems.len()
    );
    for p in &problems {
        println!("✗ {p}");
    }
    assert!(problems.is_empty());
}
