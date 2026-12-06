//! Markdown：生成样本 `notes.md` 的每个单元、目录、front matter（v0.2 Phase 3）。

use engine_txt::samples;
use engine_txt::{Format, Loc, Options, UnitKind};

fn notes() -> engine_txt::Document {
    let all = samples::generate();
    let s = all.iter().find(|s| s.name == "notes.md").unwrap();
    engine_txt::from_bytes(&s.bytes, Some(s.name), &Options::default()).unwrap()
}

#[test]
fn units_paths_and_lines() {
    let d = notes();
    assert_eq!(d.format, Format::Markdown);
    let got: Vec<(String, UnitKind)> = d.units.iter().map(|u| (u.loc.label(), u.kind)).collect();
    let h = |level| UnitKind::Heading { level };
    let want = vec![
        ("第一章 读书（标题，第 8 行）", h(1)),
        ("第一章 读书，第 1 段（第 10 行）", UnitKind::Paragraph),
        ("第一章 读书 › 一、背景（标题，第 12 行）", h(2)),
        (
            "第一章 读书 › 一、背景，第 1 段（第 14–15 行）",
            UnitKind::Paragraph,
        ),
        (
            "第一章 读书 › 一、背景，第 2 段（第 17 行）",
            UnitKind::Paragraph,
        ),
        (
            "第一章 读书 › 一、背景，第 3 段（第 19–22 行）",
            UnitKind::Code,
        ),
        (
            "第一章 读书 › 一、背景，第 4 段（第 24–27 行）",
            UnitKind::Table,
        ),
        (
            "第一章 读书 › 一、背景，第 5 段（第 29 行）",
            UnitKind::ListItem,
        ),
        (
            "第一章 读书 › 一、背景，第 6 段（第 30–31 行）",
            UnitKind::ListItem,
        ),
        (
            "第一章 读书 › 一、背景，第 7 段（第 33 行）",
            UnitKind::Quote,
        ),
        ("Setext 一级标题（标题，第 35–36 行）", h(1)),
        ("Setext 一级标题，第 1 段（第 38 行）", UnitKind::Paragraph),
        (
            "Setext 一级标题 › Setext 二级标题（标题，第 40–41 行）",
            h(2),
        ),
        (
            "Setext 一级标题 › Setext 二级标题，第 1 段（第 43 行）",
            UnitKind::Paragraph,
        ),
    ];
    let want: Vec<(String, UnitKind)> = want.into_iter().map(|(l, k)| (l.to_string(), k)).collect();
    assert_eq!(got, want);
    // 单元的文字是原文（Markdown 原样）
    assert_eq!(d.units[4].text, "背景的第二段，有**粗体**和`代码`。");
    assert_eq!(d.units[5].text, "```rust\n# 这不是标题\nfn main() {}\n```");
    assert_eq!(d.units[8].text, "- 第二项\n  - 嵌套的一项");
}

#[test]
fn outline_and_front_matter() {
    let d = notes();
    let tree: Vec<(String, Vec<String>)> = d
        .outline
        .iter()
        .map(|o| {
            (
                o.title.clone(),
                o.children.iter().map(|c| c.title.clone()).collect(),
            )
        })
        .collect();
    assert_eq!(
        tree,
        vec![
            ("第一章 读书".to_string(), vec!["一、背景".to_string()]),
            (
                "Setext 一级标题".to_string(),
                vec!["Setext 二级标题".to_string()]
            ),
        ]
    );
    assert!(matches!(d.outline[0].loc, Loc::Section { first: 8, .. }));
    let fm = d.meta.front_matter.as_ref().unwrap();
    assert_eq!((fm.first, fm.last), (1, 6));
    let fields: Vec<(&str, &str)> = fm
        .fields
        .iter()
        .map(|f| (f.key.as_str(), f.value.as_str()))
        .collect();
    assert_eq!(
        fields,
        vec![
            ("title", "读书笔记"),
            ("date", "2026-11-27"),
            ("tags", "[阅读, 笔记]"),
            ("author", "某人")
        ]
    );
    assert_eq!(d.meta.title.as_deref(), Some("读书笔记"));
    assert_eq!(d.meta.creators, vec!["某人".to_string()]);
    assert_eq!(d.meta.date.as_deref(), Some("2026-11-27"));
}

#[test]
fn markdown_without_headings() {
    let all = samples::generate();
    let s = all.iter().find(|s| s.name == "plain.md").unwrap();
    let d = engine_txt::from_bytes(&s.bytes, Some(s.name), &Options::default()).unwrap();
    assert!(d.outline.is_empty());
    assert_eq!(d.meta.title, None);
    let labels: Vec<String> = d.units.iter().map(|u| u.loc.label()).collect();
    assert_eq!(
        labels,
        vec![
            "（第一个标题之前），第 1 段（第 1 行）",
            "（第一个标题之前），第 2 段（第 3 行）"
        ]
    );
}

#[test]
fn locate_inside_a_block() {
    let d = notes();
    let u = &d.units[3]; // 背景的第一段。\n这一段有两行。
    let at = u.text.find("两行").unwrap();
    let Loc::Section {
        first,
        last,
        paragraph,
        ..
    } = u.locate(at..at + "两行".len())
    else {
        panic!()
    };
    assert_eq!((first, last, paragraph), (15, 15, 1));
}

#[test]
fn every_markdown_file_in_this_repo_reads() {
    // 本仓库自己的文档是真实的中文 Markdown（表格、代码、嵌套列表）
    for p in [
        "README.md",
        "../../ROADMAP.md",
        "../../HANDOFF.md",
        "../../CHANGELOG.md",
        "docs/design.md",
        "docs/toolkit.md",
    ] {
        let d = engine_txt::open(p, &Options::default()).unwrap();
        assert!(!d.outline.is_empty(), "{p} 没有目录");
        let mut prev = 0;
        for u in &d.units {
            let Loc::Section { first, last, .. } = u.loc else {
                panic!()
            };
            assert!(
                first > prev && first <= last,
                "{p} 的行号乱了：{}",
                u.loc.label()
            );
            prev = last;
        }
    }
}

fn pomelo_note() -> engine_txt::Document {
    let all = samples::generate();
    let s = all.iter().find(|s| s.name == "pomelo-note.md").unwrap();
    engine_txt::from_bytes(&s.bytes, Some(s.name), &Options::default()).unwrap()
}

#[test]
fn pomelo_tags_links_and_callouts() {
    use engine_txt::{CalloutKind, LinkKind};
    let all = samples::generate();
    let s = all.iter().find(|s| s.name == "pomelo-note.md").unwrap();
    let d = pomelo_note();
    assert_eq!(d.meta.title.as_deref(), Some("夜航西飞读后"));
    assert_eq!(d.meta.tags, *s.expect.tags.as_ref().unwrap());
    // 链接：种类、指向、显示的字照样本写的；位置是单元文字里记号的开头
    let mut got = vec![];
    for u in &d.units {
        for l in &u.links {
            let mark = match l.kind {
                LinkKind::Wiki => "[[",
                LinkKind::Embed => "![[",
                LinkKind::Image => "![",
                _ => "[",
            };
            assert!(u.text[l.at..].starts_with(mark), "{l:?}");
            got.push((l.kind, l.target.as_str(), l.text.as_str()));
        }
    }
    assert_eq!(got, *s.expect.links.as_ref().unwrap());
    // 标题去掉 Bear 的记号和折叠记号
    let titles: Vec<_> = d.outline[0]
        .children
        .iter()
        .map(|o| o.title.as_str())
        .collect();
    assert_eq!(titles, ["一、重点和颜色"]);
    assert_eq!(d.outline[0].children[0].children[0].title, "公式");
    // 五种提示框，原文照留
    let callouts: Vec<CalloutKind> = d
        .units
        .iter()
        .filter_map(|u| match u.kind {
            UnitKind::Callout { callout } => Some(callout),
            _ => None,
        })
        .collect();
    assert_eq!(
        callouts,
        [
            CalloutKind::Note,
            CalloutKind::Tip,
            CalloutKind::Important,
            CalloutKind::Warning,
            CalloutKind::Caution
        ]
    );
    let note = d
        .units
        .iter()
        .find(|u| matches!(u.kind, UnitKind::Callout { .. }))
        .unwrap();
    assert_eq!(note.text, "> [!NOTE]\n> 这是注意，提到 #旅行 这个标签。");
    assert_eq!(CalloutKind::Note.label(), "备注");
    assert_eq!(
        serde_json::to_value(note.kind).unwrap(),
        serde_json::json!({ "kind": "callout", "callout": "note" })
    );
}

#[test]
fn pomelo_find_reads_through_the_marks() {
    use engine_txt::{Cancel, Query};
    let d = pomelo_note();
    let find =
        |q: &str| engine_txt::testing::find(&d, &Query::new(q), None, &Cancel::new()).unwrap();
    // 跨高亮、色块、下划线、删除线、柚子链接的整句
    for (q, label) in [
        (
            "她写非洲的天空，最亮的一句在第三章",
            "夜航西飞读后 › 一、重点和颜色，第 1 段（第 9 行）",
        ),
        (
            "没有颜色的高亮、下划线和删掉的话也照留",
            "夜航西飞读后 › 一、重点和颜色，第 1 段（第 9 行）",
        ),
        (
            "读完夜航西飞，想起那天晚上记下的话，也想起上一篇飞行与孤独",
            "夜航西飞读后，第 2 段（第 5 行）",
        ),
        (
            "这是注意，提到",
            "夜航西飞读后 › 一、重点和颜色，第 3 段（第 14 行）",
        ),
        (
            "E=mc^2",
            "夜航西飞读后 › 一、重点和颜色 › 公式，第 1 段（第 30 行）",
        ),
        (
            "x^2",
            "夜航西飞读后 › 一、重点和颜色 › 公式，第 2 段（第 33 行）",
        ),
        (
            "也照留。这一段有图标",
            "夜航西飞读后 › 一、重点和颜色，第 1 段（第 9 行）",
        ),
    ] {
        let f = find(q);
        assert_eq!(f.total, 1, "{q}");
        assert_eq!(f.hits[0].location.label(), label, "{q}");
    }
    // 记号本身找不到
    for q in ["[!NOTE]", "pm-star", "==", "fold"] {
        assert_eq!(find(q).total, 0, "{q}");
    }
    // 命中在柚子链接显示的字上，位置照原文
    let f = find("那天晚上记下的话");
    assert_eq!(f.hits[0].matched, "那天晚上记下的话");
    assert!(
        f.hits[0].before.ends_with("想起 "),
        "{:?}",
        f.hits[0].before
    );
    assert!(
        f.hits[0].after.starts_with("，也想起"),
        "{:?}",
        f.hits[0].after
    );
}
