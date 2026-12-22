//! 照模板填：`word_fill` 的两种填法（`docs/decisions.md`「照模板填」）。
//! 样本是 `samples::build_fill_resume`、`build_fill_contract`、`build_fill_sample`（`v12-fill-*.docx`）；
//! 几种写错的模板在这里拿样本的包换掉正文现做。核对拦不拦得住改坏的包，在 `src/fill/check.rs` 的单元测试里。

#![cfg(feature = "samples")]

use engine_word::fill::{self, FillArgs, Filled};
use engine_word::package::Package;
use engine_word::read::Container;
use engine_word::{Cancel, Document, Error, ReadOptions, samples};
use serde_json::{Value, json};

fn open(pkg: Package) -> Document {
    Document::open(&pkg.write().unwrap()).unwrap()
}

fn fill(doc: &Document, args: Value) -> Result<Filled, Error> {
    let args: FillArgs = serde_json::from_value(args).unwrap();
    fill::apply(doc, &args, &Cancel::new())
}

fn xml(out: &Filled, part: &str) -> String {
    Document::open(&out.bytes)
        .unwrap()
        .package()
        .get_str(part)
        .unwrap()
}

/// 新文件每段的字：（标签, 字），正文、页眉页脚、脚注
fn texts(out: &Filled) -> Vec<String> {
    let doc = Document::open(&out.bytes).unwrap();
    let r = doc.read(&ReadOptions::ALL).unwrap();
    r.paras
        .iter()
        .chain(&r.headers)
        .chain(&r.notes)
        .map(|p| p.text.clone())
        .collect()
}

fn body_texts(out: &Filled) -> Vec<String> {
    let doc = Document::open(&out.bytes).unwrap();
    let r = doc.read(&ReadOptions::ALL).unwrap();
    r.paras
        .iter()
        .filter(|p| !p.copy)
        .map(|p| p.text.clone())
        .collect()
}

fn not_editable(r: Result<Filled, Error>) -> String {
    match r {
        Err(Error::NotEditable(why)) => why,
        Err(e) => panic!("预期 not_editable，实际 {e:?}"),
        Ok(o) => panic!("预期 not_editable，实际成功：{:?}", o.filled),
    }
}

/// 拿 `pkg` 的包，正文换成 `body`（sectPr 照旧）
fn with_body(mut pkg: Package, body: &str) -> Document {
    let src = String::from_utf8(pkg.get("word/document.xml").unwrap().to_vec()).unwrap();
    let a = src.find("<w:body>").unwrap() + "<w:body>".len();
    let sect = src.rfind("<w:sectPr").unwrap();
    let new = format!("{}{body}{}", &src[..a], &src[sect..]);
    pkg.set("word/document.xml", new.into_bytes());
    open(pkg)
}

fn p(text: &str) -> String {
    format!(r#"<w:p><w:r><w:t xml:space="preserve">{text}</w:t></w:r></w:p>"#)
}

fn resume_values() -> Value {
    json!({
        "name": "林小柚", "phone": "138-0000-0000", "email": "xiaoyou@example.com",
        "jobs": [
            {"company": "柚子科技", "period": "2023 – 至今", "points": ["写引擎", "写测试"]},
            {"company": "橙子工作室", "period": "2020 – 2023", "points": []}
        ],
        "skills": [{"name": "Rust", "level": "熟练"}, {"name": "SQL", "level": "会用"}],
        "langs": [{"lang": "英语", "score": "六级"}],
        "awards": [], "wechat": false, "school": "示例大学"
    })
}

// ---------- 占位和区块 ----------

#[test]
fn fills_resume_everywhere_with_nested_and_row_blocks() {
    let doc = open(samples::build_fill_resume());
    let out = fill(&doc, json!({"values": resume_values()})).unwrap();
    assert_eq!(out.mode, "values");
    let t = body_texts(&out);
    let want = [
        "林小柚",
        "电话：138-0000-0000　邮箱：xiaoyou@example.com",
        "柚子科技\t2023 – 至今",
        "• 写引擎",
        "• 写测试",
        "橙子工作室\t2020 – 2023",
        "技能",
        "熟练度",
        "Rust",
        "熟练",
        "SQL",
        "会用",
        "语言：",
        "英语",
        "六级",
        "获奖：暂无",
        "教育：示例大学",
        "林小柚",
        "结尾不动的一段。",
    ];
    assert_eq!(t, want, "{t:#?}");
    // 页眉页脚、脚注、文本框（连兼容副本）
    let all = texts(&out);
    assert!(all.contains(&"林小柚 · 简历".to_string()), "{all:#?}");
    assert!(all.contains(&"电话 138-0000-0000".to_string()));
    assert!(all.iter().any(|s| s.contains("毕业于 示例大学。")));
    let main = xml(&out, "word/document.xml");
    assert!(!main.contains("{{"), "正文还剩标记");
    assert_eq!(
        main.matches("<w:t xml:space=\"preserve\">林小柚</w:t>")
            .count()
            + main.matches("<w:t>林小柚</w:t>").count(),
        3,
        "姓名、文本框和它的兼容副本"
    );
    for part in ["word/header1.xml", "word/footer1.xml", "word/footnotes.xml"] {
        assert!(!xml(&out, part).contains("{{"), "{part}");
    }
    assert_eq!(out.parts.len(), 4);
    // 区块
    let block = |k: &str, inv: bool| {
        out.blocks
            .iter()
            .find(|b| b.key == k && b.inverted == inv)
            .map(|b| (b.times, b.copies))
            .unwrap_or_else(|| panic!("没有区块 {k}"))
    };
    assert_eq!(block("jobs", false), (1, 2));
    assert_eq!(block("jobs.points", false), (2, 2));
    assert_eq!(block("skills", false), (1, 2));
    assert_eq!(block("langs", false), (1, 1));
    assert_eq!(block("awards", true), (1, 1));
    assert_eq!(block("awards", false), (1, 0));
    assert_eq!(block("wechat", false), (1, 0));
    assert!(out.unfilled.is_empty(), "{:?}", out.unfilled);
    assert!(out.unused.is_empty(), "{:?}", out.unused);
    let hit = |k: &str| out.filled.iter().find(|h| h.key == k).map(|h| h.count);
    assert_eq!(hit("name"), Some(4), "{:?}", out.filled);
    assert_eq!(hit("jobs.company"), Some(2));
    assert_eq!(hit("jobs.points"), Some(2), "{{.}} 记成区块的名字");
}

#[test]
fn split_placeholder_keeps_first_run_format_and_bookmark() {
    let doc = open(samples::build_fill_resume());
    let out = fill(&doc, json!({"values": resume_values()})).unwrap();
    let main = xml(&out, "word/document.xml");
    let first = &main[main.find("<w:body>").unwrap()..main.find("</w:p>").unwrap()];
    // 填进去的字用 {{ 那个 run 的格式（粗、18 磅）
    assert!(
        first.contains(r#"<w:r><w:rPr><w:b/><w:sz w:val="36"/></w:rPr><w:t xml:space="preserve">林小柚</w:t></w:r>"#)
            || first.contains(r#"<w:r><w:rPr><w:b/><w:sz w:val="36"/></w:rPr><w:t>林小柚</w:t></w:r>"#),
        "{first}"
    );
    // 夹在中间的书签留着（开头结尾都在）
    assert!(first.contains(r#"w:name="姓名""#), "{first}");
    assert!(first.contains("<w:bookmarkEnd w:id=\"1\"/>"), "{first}");
    assert!(
        !first.contains("na</w:t>") && !first.contains("me}}"),
        "{first}"
    );
}

#[test]
fn empty_arrays_remove_rows_and_whole_table() {
    let doc = open(samples::build_fill_resume());
    let mut v = resume_values();
    v["skills"] = json!([]);
    v["langs"] = json!([]);
    v["jobs"] = json!([]);
    v["awards"] = json!(["一等奖", "优秀毕业生"]);
    let out = fill(&doc, json!({"values": v})).unwrap();
    let t = body_texts(&out);
    assert_eq!(
        t,
        [
            "林小柚",
            "电话：138-0000-0000　邮箱：xiaoyou@example.com",
            "技能",
            "熟练度",
            "语言：",
            "获奖：一等奖；优秀毕业生；",
            "教育：示例大学",
            "林小柚",
            "结尾不动的一段。"
        ],
        "{t:#?}"
    );
    assert!(
        out.warnings.iter().any(|w| w.contains("整张表格也去掉了")),
        "{:?}",
        out.warnings
    );
    let main = xml(&out, "word/document.xml");
    assert_eq!(main.matches("<w:tbl>").count(), 1, "语言表整张去掉");
}

#[test]
fn inverted_and_optional_blocks() {
    let doc = open(samples::build_fill_resume());
    let mut v = resume_values();
    v["wechat"] = json!("xiaoyou");
    let out = fill(&doc, json!({"values": v})).unwrap();
    let t = body_texts(&out);
    assert!(t.contains(&"微信：xiaoyou".to_string()), "{t:#?}");
    assert!(t.contains(&"获奖：暂无".to_string()));
    // true：出一次，里面的 {{wechat}} 是 true 本身
    v["wechat"] = json!(true);
    v["awards"] = json!(null);
    let out = fill(&doc, json!({"values": v})).unwrap();
    let t = body_texts(&out);
    assert!(t.contains(&"微信：true".to_string()), "{t:#?}");
    assert!(t.contains(&"获奖：暂无".to_string()));
}

#[test]
fn missing_keep_lists_unfilled_and_empty_blanks_them() {
    let doc = open(samples::build_fill_resume());
    let out = fill(&doc, json!({"values": {"name": "林小柚", "foo": 1}})).unwrap();
    let keys: Vec<(&str, &str)> = out
        .unfilled
        .iter()
        .map(|h| (h.key.as_str(), h.kind))
        .collect();
    for k in [
        ("phone", "placeholder"),
        ("email", "placeholder"),
        ("jobs", "block"),
        ("skills", "block"),
        ("langs", "block"),
        ("school", "placeholder"),
    ] {
        assert!(keys.contains(&k), "{k:?} 不在 {keys:?}");
    }
    assert_eq!(out.unused, ["foo"]);
    let t = body_texts(&out);
    assert_eq!(t[0], "林小柚");
    assert_eq!(t[1], "电话：{{phone}}　邮箱：{{email}}");
    assert!(t.contains(&"{{#jobs}}".to_string()), "{t:#?}");
    assert!(
        t.contains(&"{{#skills}}{{name}}".to_string()),
        "没给值的区块里的占位原样留着：{t:#?}"
    );
    // empty：占位填成空的，区块去掉
    let out = fill(
        &doc,
        json!({"values": {"name": "林小柚"}, "missing": "empty"}),
    )
    .unwrap();
    assert!(out.unfilled.is_empty(), "{:?}", out.unfilled);
    assert!(
        out.blanked.contains(&"phone".to_string()),
        "{:?}",
        out.blanked
    );
    assert!(out.blanked.contains(&"jobs".to_string()));
    let t = body_texts(&out);
    assert_eq!(t[1], "电话：　邮箱：");
    assert!(!t.iter().any(|s| s.contains("{{")), "{t:#?}");
    assert!(!t.iter().any(|s| s.contains("柚子科技")));
}

#[test]
fn newlines_and_tabs_in_values() {
    let doc = open(samples::build_fill_resume());
    let mut v = resume_values();
    v["school"] = json!("示例大学\n计算机\t本科");
    let out = fill(&doc, json!({"values": v})).unwrap();
    let main = xml(&out, "word/document.xml");
    assert!(main.contains("<w:br/>"), "换行写成 w:br");
    assert!(
        body_texts(&out).contains(&"教育：示例大学\n计算机\t本科".to_string()),
        "{:#?}",
        body_texts(&out)
    );
}

#[test]
fn copies_get_fresh_ids_and_no_duplicate_bookmarks() {
    let body = format!(
        "{}{}{}{}",
        p("{{#list}}"),
        r#"<w:p w14:paraId="1A2B3C4D" w14:textId="77777777"><w:bookmarkStart w:id="9" w:name="item"/><w:r><w:t>项：{{.}}</w:t></w:r><w:bookmarkEnd w:id="9"/></w:p>"#,
        p("{{/list}}"),
        p("结尾")
    );
    let doc = with_body(samples::build_fill_contract(), &body);
    let out = fill(&doc, json!({"values": {"list": ["甲", "乙", "丙"]}})).unwrap();
    assert_eq!(body_texts(&out), ["项：甲", "项：乙", "项：丙", "结尾"]);
    let main = xml(&out, "word/document.xml");
    assert_eq!(main.matches("bookmarkStart").count(), 1, "书签只留第一份");
    assert_eq!(main.matches("bookmarkEnd").count(), 1);
    let ids: Vec<&str> = main
        .match_indices("w14:paraId=\"")
        .map(|(i, m)| &main[i + m.len()..i + m.len() + 8])
        .collect();
    assert_eq!(ids.len(), 3, "{ids:?}");
    let set: std::collections::BTreeSet<&&str> = ids.iter().collect();
    assert_eq!(set.len(), 3, "paraId 不重：{ids:?}");
}

#[test]
fn repeated_seq_captions_are_renumbered() {
    // 区块里的图题带 SEQ 域：复制三份以后重算成 1、2、3
    let body = format!(
        "{}{}{}{}",
        p("{{#figs}}"),
        r#"<w:p><w:r><w:t xml:space="preserve">图 </w:t></w:r><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> SEQ 图 \* ARABIC </w:instrText></w:r><w:r><w:fldChar w:fldCharType="separate"/></w:r><w:r><w:t>1</w:t></w:r><w:r><w:fldChar w:fldCharType="end"/></w:r><w:r><w:t xml:space="preserve"> {{name}}</w:t></w:r></w:p>"#,
        p("{{/figs}}"),
        p("结尾")
    );
    let doc = with_body(samples::build_fill_contract(), &body);
    let out = fill(
        &doc,
        json!({"values": {"figs": [{"name": "甲"}, {"name": "乙"}, {"name": "丙"}]}}),
    )
    .unwrap();
    assert_eq!(body_texts(&out), ["图 1 甲", "图 2 乙", "图 3 丙", "结尾"]);
    assert_eq!(out.fields.len(), 2, "{:?}", out.fields);
    // 没有域的模板不重算
    let doc = with_body(samples::build_fill_contract(), &p("{{x}}"));
    let out = fill(&doc, json!({"values": {"x": "字"}})).unwrap();
    assert!(out.fields.is_empty());
}

#[test]
fn nested_lookup_goes_outward_and_dot_paths() {
    let body = format!(
        "{}{}{}{}",
        p("{{#people}}"),
        p("{{name}} @ {{company}} · {{addr.city}}"),
        p("{{/people}}"),
        p("合计 {{people.length}}")
    );
    let doc = with_body(samples::build_fill_contract(), &body);
    let out = fill(
        &doc,
        json!({"values": {"company": "柚子", "people": [
            {"name": "甲", "addr": {"city": "杭州"}},
            {"name": "乙", "company": "橙子", "addr": {"city": "上海"}}
        ]}}),
    )
    .unwrap();
    let t = body_texts(&out);
    assert_eq!(t[0], "甲 @ 柚子 · 杭州");
    assert_eq!(t[1], "乙 @ 橙子 · 上海");
    assert_eq!(t[2], "合计 {{people.length}}", "对象里找不到的留着");
    assert!(out.unfilled.iter().any(|h| h.key == "people.length"));
}

#[test]
fn template_mistakes_are_not_editable() {
    let pkg = samples::build_fill_contract;
    let why = not_editable(fill(
        &with_body(pkg(), &format!("{}{}", p("{{#a}}"), p("字"))),
        json!({"values": {"a": true}}),
    ));
    assert!(why.contains("{{#a}} 没有对应的结尾"), "{why}");
    let why = not_editable(fill(
        &with_body(pkg(), &p("{{#a}}{{#b}}字{{/a}}{{/b}}")),
        json!({"values": {"a": true, "b": true}}),
    ));
    assert!(why.contains("区块写法不对"), "{why}");
    let why = not_editable(fill(
        &with_body(pkg(), &format!("{}{}", p("前面{{#a}}后面"), p("{{/a}}"))),
        json!({"values": {"a": true}}),
    ));
    assert!(why.contains("在一段（一行）字的中间"), "{why}");
    let why = not_editable(fill(
        &with_body(pkg(), &p("{{/a}}")),
        json!({"values": {"a": true}}),
    ));
    assert!(why.contains("前面没有对应的开头"), "{why}");
    // 一处都没对上
    let why = not_editable(fill(
        &open(samples::build_fill_resume()),
        json!({"values": {"nobody": 1}}),
    ));
    assert!(why.contains("一处都没填进去"), "{why}");
}

/// `{{.}}` 碰到对象、嵌套的数组：写之前就报 `bad_args`，说出哪个键的第几项、该怎么写
#[test]
fn dot_needs_text_items() {
    let doc = with_body(
        samples::build_fill_resume(),
        &(p("{{#awards}}") + &p("奖：{{.}}") + &p("{{/awards}}") + &p("{{#who}}{{.}}{{/who}}")),
    );
    let bad = |values: Value| match fill(&doc, json!({ "values": values })) {
        Err(Error::BadArgs(why)) => why,
        other => panic!("预期 bad_args，实际 {:?}", other.map(|o| o.filled)),
    };
    let why = bad(json!({"awards": ["甲", {"name": "x", "year": 2020}]}));
    for part in ["awards", "第 2 项", "对象", "{{name}}", "{{year}}"] {
        assert!(why.contains(part), "{why}");
    }
    let why = bad(json!({"awards": [["x", "y"]]}));
    for part in ["awards", "第 1 项", "数组", "{{#.}}{{.}}{{/.}}"] {
        assert!(why.contains(part), "{why}");
    }
    // 区块的值本身是对象
    let why = bad(json!({"awards": ["甲"], "who": {"name": "x"}}));
    assert!(why.contains("who") && why.contains("{{name}}"), "{why}");
    // 照说的写就填得上：数组再套一层
    let doc = with_body(
        samples::build_fill_resume(),
        &p("{{#rows}}{{#.}}{{.}}；{{/.}}{{/rows}}"),
    );
    let out = fill(&doc, json!({"values": {"rows": [["甲", "乙"], ["丙"]]}})).unwrap();
    assert_eq!(body_texts(&out)[0], "甲；乙；丙；");
}

#[test]
fn repeated_block_with_footnote_is_refused() {
    let body = format!(
        "{}{}{}",
        p("{{#list}}"),
        r#"<w:p><w:r><w:t>{{.}}</w:t></w:r><w:r><w:rPr><w:vertAlign w:val="superscript"/></w:rPr><w:footnoteReference w:id="1"/></w:r></w:p>"#,
        p("{{/list}}")
    );
    let doc = with_body(samples::build_fill_resume(), &body);
    let why = not_editable(fill(&doc, json!({"values": {"list": ["甲", "乙"]}})));
    assert!(why.contains("脚注"), "{why}");
    // 只出一份的不用复制，照填
    let out = fill(&doc, json!({"values": {"list": ["甲"]}})).unwrap();
    assert_eq!(body_texts(&out)[0], "甲");
}

// ---------- 内容控件 ----------

#[test]
fn fills_every_kind_of_content_control() {
    let doc = open(samples::build_fill_contract());
    let out = fill(
        &doc,
        json!({"values": {
            "party_a": "柚子科技有限公司", "signed": "2026-12-08", "pay": "cash", "城市": "杭州",
            "urgent": true, "terms": "第一条 交货\n第二条 付款",
            "items": [{"item": "苹果", "qty": 3}, {"item": "梨", "qty": 5}], "note": "无"
        }}),
    )
    .unwrap();
    assert_eq!(
        body_texts(&out),
        [
            "示例采购合同",
            "甲方：柚子科技有限公司",
            "签订日期：2026年12月8日",
            "付款方式：现金",
            "城市：杭州",
            "☒ 加急",
            "第一条 交货",
            "第二条 付款",
            "品名",
            "数量",
            "苹果",
            "3",
            "梨",
            "5",
            "备注：无",
            "合同结尾。"
        ]
    );
    let main = xml(&out, "word/document.xml");
    assert!(!main.contains("showingPlcHdr"), "占位文字状态去掉");
    assert!(!main.contains("PlaceholderText"), "占位文字的灰色去掉");
    assert!(main.contains(r#"<w14:checked w14:val="1"/>"#));
    assert!(
        main.contains(r#"w:fullDate="2026-12-08T00:00:00Z""#),
        "{main}"
    );
    assert_eq!(main.matches("repeatingSectionItem").count(), 2);
    // 甲方的格式照控件的 rPr（粗）
    assert!(
        main.contains(r#"<w:rPr><w:b/></w:rPr><w:t xml:space="preserve">柚子科技有限公司</w:t>"#)
            || main.contains(r#"<w:rPr><w:b/></w:rPr><w:t>柚子科技有限公司</w:t>"#),
        "{main}"
    );
    let kinds: Vec<(&str, &str)> = out
        .filled
        .iter()
        .map(|h| (h.key.as_str(), h.kind))
        .collect();
    for k in [
        "party_a", "signed", "pay", "城市", "urgent", "terms", "items",
    ] {
        assert!(kinds.contains(&(k, "control")), "{k} 不在 {kinds:?}");
    }
    assert!(out.unused.is_empty(), "{:?}", out.unused);
    // 下拉写显示的字也行；复选框 false
    let out = fill(&doc, json!({"values": {"pay": "支票", "urgent": false}})).unwrap();
    let t = body_texts(&out);
    assert!(t.contains(&"付款方式：支票".to_string()));
    assert!(t.contains(&"☐ 加急".to_string()));
    let main = xml(&out, "word/document.xml");
    assert!(main.contains(r#"<w14:checked w14:val="0"/>"#));
    // 没给的控件原样留着
    assert!(
        out.unfilled
            .iter()
            .any(|h| h.key == "party_a" && h.kind == "control")
    );
    assert!(t.contains(&"甲方：单击输入甲方".to_string()));
}

#[test]
fn dropdown_value_must_be_in_the_list() {
    let doc = open(samples::build_fill_contract());
    let out = fill(&doc, json!({"values": {"pay": "信用卡", "party_a": "甲"}})).unwrap();
    assert_eq!(out.rejected.len(), 1);
    assert_eq!(out.rejected[0].key, "pay");
    assert!(
        out.rejected[0].why.contains("银行转账、现金、支票"),
        "{:?}",
        out.rejected
    );
    assert!(body_texts(&out).contains(&"付款方式：银行转账".to_string()));
    let why = not_editable(fill(&doc, json!({"values": {"pay": "信用卡"}})));
    assert!(why.contains("不在「pay」的下拉列表里"), "{why}");
    // 日期写错
    let out = fill(&doc, json!({"values": {"signed": "明天", "party_a": "甲"}})).unwrap();
    assert!(
        out.rejected.iter().any(|r| r.key == "signed"),
        "{:?}",
        out.rejected
    );
}

#[test]
fn empty_repeating_section_is_refused_not_emptied() {
    let doc = open(samples::build_fill_contract());
    let out = fill(&doc, json!({"values": {"items": [], "party_a": "甲"}})).unwrap();
    assert!(
        out.rejected.iter().any(|r| r.key == "items"),
        "{:?}",
        out.rejected
    );
    assert_eq!(
        xml(&out, "word/document.xml")
            .matches("repeatingSectionItem")
            .count(),
        1
    );
}

// ---------- 照第 N 段 ----------

#[test]
fn lines_follow_template_paragraphs() {
    let doc = open(samples::build_fill_sample());
    let out = fill(
        &doc,
        json!({"lines": [
            {"like": 1, "text": "王小橙"},
            {"like": 2, "text": "电话 139\t邮箱 o@example.com"},
            {"like": 3, "text": ""},
            {"like": 4, "text": "项目经历"},
            {"like": 5, "text": "**橙子项目**\t2024"},
            {"like": 6, "text": "做了**很多**事\n第二行"},
            {"like": 8, "text": "**大学** 专业\t2020"}
        ], "replace": {"from": 1, "to": 10}}),
    )
    .unwrap();
    assert_eq!(out.mode, "lines");
    assert_eq!(out.lines, Some(7));
    let t = body_texts(&out);
    assert_eq!(
        t,
        [
            "王小橙",
            "电话 139\t邮箱 o@example.com",
            "",
            "项目经历",
            "橙子项目\t2024",
            "• 做了很多事\n第二行",
            "大学 专业\t2020",
            "第二节"
        ],
        "{t:#?}"
    );
    let doc2 = Document::open(&out.bytes).unwrap();
    let r = doc2.read(&ReadOptions::ALL).unwrap();
    assert_eq!(
        r.paras[0].style,
        doc.read(&ReadOptions::ALL).unwrap().paras[0].style
    );
    assert_eq!(r.paras[3].heading, 1, "标题 1 照抄");
    let main = xml(&out, "word/document.xml");
    // 第一列粗、第二列不粗；项目符号照抄（红色的 run）
    assert!(
        main.contains(r#"<w:rPr><w:b/></w:rPr><w:t xml:space="preserve">橙子项目</w:t>"#)
            || main.contains(r#"<w:rPr><w:b/></w:rPr><w:t>橙子项目</w:t>"#),
        "{main}"
    );
    assert!(
        main.contains(r#"<w:color w:val="C00000"/></w:rPr><w:t xml:space="preserve">• </w:t>"#)
    );
    assert!(main.contains("<w:br/>"));
    // 分节符留在新写的最后一段
    assert_eq!(main.matches("<w:sectPr>").count(), 2);
    let last_new = main.find("大学").unwrap();
    let sect = main.find(r#"w:top="1000""#).unwrap();
    let para_start = main[..last_new].rfind("</w:p>").unwrap();
    assert!(
        sect > para_start && sect < last_new,
        "分节属性在新写的最后一段的 pPr 里"
    );
    assert_eq!(out.shifts.len(), 1);
}

#[test]
fn lines_refuse_tables_section_breaks_and_bad_like() {
    let doc = open(samples::build_fill_sample());
    // 默认整个正文：中间有分节符
    let why = not_editable(fill(&doc, json!({"lines": [{"like": 1, "text": "甲"}]})));
    assert!(why.contains("分节符"), "{why}");
    // like 超出
    match fill(
        &doc,
        json!({"lines": [{"like": 99, "text": "甲"}], "replace": {"from": 1, "to": 2}}),
    ) {
        Err(Error::BadRange(_)) => {}
        r => panic!("预期 bad_range：{:?}", r.map(|o| o.lines)),
    }
    match fill(
        &doc,
        json!({"lines": [{"like": 1, "text": "甲"}], "replace": {"from": 3, "to": 99}}),
    ) {
        Err(Error::BadRange(_)) => {}
        r => panic!("预期 bad_range：{:?}", r.map(|o| o.lines)),
    }
    // 范围里有表格
    let resume = open(samples::build_fill_resume());
    let r = resume.read(&ReadOptions::ALL).unwrap();
    let in_table = r
        .paras
        .iter()
        .find(|p| matches!(p.container, Container::Table { .. }))
        .unwrap()
        .para;
    let why = not_editable(fill(
        &resume,
        json!({"lines": [{"like": 1, "text": "甲"}], "replace": {"from": in_table - 1, "to": in_table + 1}}),
    ));
    assert!(why.contains("表格"), "{why}");
    // 两种一起给
    match fill(
        &doc,
        json!({"lines": [{"like": 1, "text": "甲"}], "values": {"a": 1}}),
    ) {
        Err(Error::BadArgs(_)) => {}
        r => panic!("预期 bad_args：{:?}", r.map(|o| o.lines)),
    }
}

#[test]
fn lines_outside_the_range_stay_byte_identical() {
    let doc = open(samples::build_fill_sample());
    let before = doc.package().get_str("word/document.xml").unwrap();
    let out = fill(
        &doc,
        json!({"lines": [{"like": 5, "text": "**新公司**\t2025"}], "replace": {"from": 5, "to": 6}}),
    )
    .unwrap();
    let after = xml(&out, "word/document.xml");
    let head = &before[..before.find("柚子科技").unwrap()];
    let head = &head[..head.rfind("<w:p>").unwrap()];
    assert!(after.starts_with(head));
    let tail = &before[before.find("教育经历").unwrap()..];
    assert!(after.ends_with(tail));
    for e in &doc.package().entries {
        if e.name != "word/document.xml" {
            assert_eq!(
                Document::open(&out.bytes)
                    .unwrap()
                    .package()
                    .get(&e.name)
                    .unwrap(),
                e.data.as_slice(),
                "{}",
                e.name
            );
        }
    }
}
