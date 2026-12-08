//! 1.2.0 第 9 期：有字又有行内公式的段也能改字。公式是段里不能动的一处（不占字）：前后、中间的字能改，公式原样、
//! 跟着两边的字走；删、改、挪公式的那一处不改（用 word_math_edit），别的照改；独立公式段照旧不能改；写成修订也一样。

use engine_word::Document;
use engine_word::create::{self, Options};
use engine_word::edit::{self, Edit, Edited, Track};
use engine_word::math;
use engine_word::neutral;
use engine_word::read::{Para, Parts, ReadOptions, Reading, View};

const MD: &str = "设 $x^{2}$ 为平方项，$y$ 为另一项，其和为 $x^{2}+y$。\n\n第二段没有公式。\n\n$$E=mc^{2}$$\n\n$a$ 开头的公式。\n\n最后一段。";

fn doc() -> Vec<u8> {
    let (d, warnings) = neutral::from_markdown_noted(MD, &[]);
    assert!(warnings.is_empty(), "{warnings:?}");
    create::docx(&d, &Options::default()).unwrap().bytes
}

fn read(bytes: &[u8]) -> Reading {
    Document::open(bytes)
        .unwrap()
        .read(&ReadOptions {
            parts: Parts::ALL,
            view: View::Marked,
            ..ReadOptions::ALL
        })
        .unwrap()
}

fn para<'r>(r: &'r Reading, starts: &str) -> &'r Para {
    r.paras
        .iter()
        .find(|p| p.plain.starts_with(starts))
        .unwrap()
}

fn apply(bytes: &[u8], edits: &[Edit]) -> Edited {
    edit::apply(&Document::open(bytes).unwrap(), edits).unwrap()
}

fn apply_track(bytes: &[u8], edits: &[Edit]) -> Edited {
    edit::apply_with(
        &Document::open(bytes).unwrap(),
        edits,
        &edit::Options {
            track: Some(Track {
                author: "Agent".into(),
                date: "2026-12-08T03:04:05Z".into(),
            }),
        },
    )
    .unwrap()
}

/// 全文的公式（LaTeX 的记号）
fn all_math(bytes: &[u8]) -> Vec<Vec<String>> {
    math::list(&Document::open(bytes).unwrap())
        .unwrap()
        .iter()
        .map(|f| math::tokens(&f.latex))
        .collect()
}

/// 一段的公式：（前面有几个字，LaTeX）
fn spots(p: &Para) -> Vec<(usize, String)> {
    p.locked
        .iter()
        .filter(|l| l.kind == "公式")
        .map(|l| (l.at.unwrap(), l.text.clone()))
        .collect()
}

/// 第 1 段改成 `text`：直接改和写成修订都改得成；公式一个没变，读回来第 1 段是 `want`（给模型看的写法）
fn first(text: &str, want: &str) -> Edited {
    let b = doc();
    let r = read(&b);
    let p = para(&r, "设");
    let e = Edit::for_para(p, text);
    let out = apply(&b, std::slice::from_ref(&e));
    assert_eq!(out.changed.len(), 1, "{:?}", out.rejected);
    let after = read(&out.bytes);
    assert_eq!(para(&after, "").text.as_str(), want);
    assert_eq!(all_math(&out.bytes), all_math(&b));
    // 写成修订：全部接受和直接改一样（「读」读的是接受以后的字）
    let t = apply_track(&b, &[e]);
    assert_eq!(t.changed.len(), 1);
    let ta = read(&t.bytes);
    assert_eq!(ta.paras[0].plain, after.paras[0].plain);
    assert_eq!(all_math(&t.bytes), all_math(&b));
    out
}

#[test]
fn reading_shows_formulas_in_place() {
    let b = doc();
    let r = read(&b);
    let p = para(&r, "设");
    assert_eq!(p.fixed, None);
    assert_eq!(
        p.text,
        "设 $x^{2}$ 为平方项，$y$ 为另一项，其和为 $x^{2}+y$。"
    );
    assert!(!p.plain.contains('$'));
    assert_eq!(
        spots(p),
        [
            (2, "$x^{2}$".to_string()),
            (8, "$y$".to_string()),
            (18, "$x^{2}+y$".to_string())
        ]
    );
    // 独立公式段照旧不能改；段首的行内公式能改
    let display = r
        .paras
        .iter()
        .find(|p| p.plain.is_empty() && !p.math.is_empty())
        .unwrap();
    assert_eq!(display.fixed, Some("公式"));
    assert_eq!(para(&r, " 开头").text, "$a$ 开头的公式。");
}

#[test]
fn words_before_after_and_between_formulas() {
    first(
        "令 $x^{2}$ 为平方项，$y$ 为另一项，其和为 $x^{2}+y$。",
        "令 $x^{2}$ 为平方项，$y$ 为另一项，其和为 $x^{2}+y$。",
    );
    first(
        "设 $x^{2}$ 是二次项，$y$ 为另一项，其和为 $x^{2}+y$。",
        "设 $x^{2}$ 是二次项，$y$ 为另一项，其和为 $x^{2}+y$。",
    );
    first(
        "设 $x^{2}$ 为平方项，$y$ 是一次项，两者之和为 $x^{2}+y$。",
        "设 $x^{2}$ 为平方项，$y$ 是一次项，两者之和为 $x^{2}+y$。",
    );
    // 紧贴着公式加字：前面的接在前一个字后面，后面的放在后一个字前面
    first(
        "设A$x^{2}$B为平方项，$y$ 为另一项，其和为 $x^{2}+y$。",
        "设A$x^{2}$B为平方项，$y$ 为另一项，其和为 $x^{2}+y$。",
    );
    // 句末公式后面加字
    first(
        "设 $x^{2}$ 为平方项，$y$ 为另一项，其和为 $x^{2}+y$（见上）。",
        "设 $x^{2}$ 为平方项，$y$ 为另一项，其和为 $x^{2}+y$（见上）。",
    );
}

#[test]
fn new_text_without_formulas_keeps_them_in_place() {
    // 照纯文字抄的（没写 $…$）：按公式两边的字对位
    first(
        "令  为二次项，  为另一项，其和为 。",
        "令 $x^{2}$ 为二次项，$y$ 为另一项，其和为 $x^{2}+y$。",
    );
    // 两边的字都改了：那一处（连着的一串改动，这里是「设  」→「令，」）不改，别的照改
    let b = doc();
    let r = read(&b);
    let out = apply(
        &b,
        &[Edit::for_para(
            para(&r, "设"),
            "令，为二次项，  为另一项，其和为 。",
        )],
    );
    assert!(out.changed[0].partial);
    assert!(
        out.rejected[0].why.contains("word_math_edit"),
        "{}",
        out.rejected[0].why
    );
    let p = read(&out.bytes);
    assert_eq!(
        p.paras[0].text,
        "设 $x^{2}$ 为二次项，$y$ 为另一项，其和为 $x^{2}+y$。"
    );
    assert_eq!(all_math(&out.bytes), all_math(&b));
}

#[test]
fn deleting_changing_or_moving_a_formula_is_refused_there() {
    let b = doc();
    let r = read(&b);
    let p = para(&r, "设");
    for (text, want) in [
        // 删了 $y$，前面「设」改成「令」照做
        (
            "令 $x^{2}$ 为平方项， 为另一项，其和为 $x^{2}+y$。",
            "令 $x^{2}$ 为平方项，$y$ 为另一项，其和为 $x^{2}+y$。",
        ),
        // 改了 $y$
        (
            "令 $x^{2}$ 为平方项，$z$ 为另一项，其和为 $x^{2}+y$。",
            "令 $x^{2}$ 为平方项，$y$ 为另一项，其和为 $x^{2}+y$。",
        ),
        // 挪了 $y$（到另一个词中间）
        (
            "令 $x^{2}$ 为平方项，为另$y$一项，其和为 $x^{2}+y$。",
            "令 $x^{2}$ 为平方项，$y$ 为另一项，其和为 $x^{2}+y$。",
        ),
        // 新写一个公式
        (
            "令 $x^{2}$ 为平方项，$y$ 为另一项 $w$，其和为 $x^{2}+y$。",
            "令 $x^{2}$ 为平方项，$y$ 为另一项，其和为 $x^{2}+y$。",
        ),
    ] {
        for out in [
            apply(&b, &[Edit::for_para(p, text)]),
            apply_track(&b, &[Edit::for_para(p, text)]),
        ] {
            assert_eq!(out.changed.len(), 1, "{text}");
            assert!(out.changed[0].partial, "{text}");
            assert!(
                out.rejected
                    .iter()
                    .all(|r| r.why.contains("word_math_edit")),
                "{text}: {:?}",
                out.rejected
            );
            assert_eq!(
                read(&out.bytes).paras[0].plain.replace(' ', ""),
                want_plain(want)
            );
            assert_eq!(all_math(&out.bytes), all_math(&b), "{text}");
        }
        assert_eq!(
            read(&apply(&b, &[Edit::for_para(p, text)]).bytes).paras[0].text,
            want
        );
    }
}

fn want_plain(marked: &str) -> String {
    let mut out = String::new();
    let mut inside = false;
    for c in marked.chars() {
        if c == '$' {
            inside = !inside;
        } else if !inside && c != ' ' {
            out.push(c);
        }
    }
    out
}

#[test]
fn display_formulas_and_deleting_stay_refused() {
    let b = doc();
    let r = read(&b);
    let display = r
        .paras
        .iter()
        .find(|p| p.plain.is_empty() && !p.math.is_empty())
        .unwrap();
    let out = apply(&b, &[Edit::body(display.para, "", "x")]);
    assert!(out.changed.is_empty());
    assert!(out.rejected[0].why.contains("公式"));
    // 有公式的段不整段删
    let out = apply(&b, &[Edit::for_para(para(&r, "设"), "")]);
    assert!(out.changed.is_empty());
    assert!(out.rejected[0].why.contains("word_math_edit"));
    // 公式不能挪到新加的段里
    let out = apply(
        &b,
        &[Edit::for_para(
            para(&r, "设"),
            "设 $x^{2}$ 为平方项，$y$ 为另一项。\n\n其和为 $x^{2}+y$。",
        )],
    );
    assert!(out.changed.is_empty());
    assert!(out.rejected[0].why.contains("新加的段"));
}

#[test]
fn formula_at_the_start_and_tracked_views() {
    let b = doc();
    let r = read(&b);
    let p = para(&r, " 开头");
    for text in [
        "前面$a$ 开头的公式。",
        "$a$ 开头的式子。",
        "$a$后面 开头的公式。",
    ] {
        let d = apply(&b, &[Edit::for_para(p, text)]);
        assert_eq!(read(&d.bytes).paras[p.para - 1].text, text);
        let t = apply_track(&b, &[Edit::for_para(p, text)]);
        assert_eq!(t.changed.len(), 1, "{text}");
        assert_eq!(all_math(&t.bytes), all_math(&b));
        // 写成修订的段读出来不能改，纯文字是接受以后的
        let tp = &read(&t.bytes).paras[p.para - 1];
        assert_eq!(tp.fixed, Some("修订"));
        assert_eq!(tp.plain, read(&d.bytes).paras[p.para - 1].plain);
    }
}

// ---------- 审核 C ----------

/// 一段 Markdown 生成的文件
fn md_doc(md: &str) -> Vec<u8> {
    let (d, warnings) = neutral::from_markdown_noted(md, &[]);
    assert!(warnings.is_empty(), "{warnings:?}");
    create::docx(&d, &Options::default()).unwrap().bytes
}

/// 第 1 段改成 `text`：直接改和写成修订一样；读回来是 `want`（`None`：这一处拒绝，原因说要写 `$…$`，段落原样）
fn spot(src: &str, text: &str, want: Option<&str>) {
    let b = md_doc(src);
    let r = read(&b);
    let p = &r.paras[0];
    assert_eq!(p.text, src);
    for (out, tracked) in [
        (apply(&b, &[Edit::for_para(p, text)]), false),
        (apply_track(&b, &[Edit::for_para(p, text)]), true),
    ] {
        let after = &read(&out.bytes).paras[0];
        assert_eq!(all_math(&out.bytes), all_math(&b), "{text}");
        match want {
            Some(w) => {
                assert!(out.rejected.is_empty(), "{text}: {:?}", out.rejected);
                if !tracked {
                    assert_eq!(after.text, w, "{text}");
                }
                assert_eq!(
                    after.plain,
                    want_plain_spaced(w),
                    "{text} tracked={tracked}"
                );
            }
            None => {
                assert!(out.changed.is_empty(), "{text}");
                assert_eq!(out.rejected.len(), 1, "{text}");
                assert!(
                    out.rejected[0].why.contains("改动挨着公式")
                        && out.rejected[0].why.contains("`$…$`"),
                    "{}",
                    out.rejected[0].why
                );
                assert_eq!(after.text, src);
            }
        }
    }
}

/// `$…$` 去掉以后的纯文字（空格留着）
fn want_plain_spaced(marked: &str) -> String {
    let mut out = String::new();
    let mut inside = false;
    for c in marked.chars() {
        if c == '$' {
            inside = !inside;
        } else if !inside {
            out.push(c);
        }
    }
    out
}

#[test]
fn plain_text_next_to_formulas_keeps_them_in_place_or_refuses() {
    // 公式两边各一个空格、新文字里合成一个：公式留在原处，两边的空格照原样
    spot(
        "value $x$ is big",
        "the value is big",
        Some("the value $x$ is big"),
    );
    spot(
        "value $x$ is big",
        "value is huge",
        Some("value $x$ is huge"),
    );
    spot("x $a$ and $a$ y", "X and y", Some("X $a$ and $a$ y"));
    spot("x $a$ and $a$ y", "x and y.", Some("x $a$ and $a$ y."));
    spot(
        "frac $\\frac{a}{b}$ end",
        "Frac end.",
        Some("Frac $\\frac{a}{b}$ end."),
    );
    // 紧挨着公式的字换了、段尾公式旁边换成了标点、两个公式之间的字变了：拒绝这一处
    spot("a $x$$y$ b", "A b", None);
    spot("末尾是 $e$", "末尾是。", None);
    spot("x $a$ and $a$ y", "x or y", None);
    spot("设A$x$B为", "设C为", None);
    // 照纯文字抄、什么都没改：不改也不报错
    let b = md_doc("x $a$ and $a$ y");
    let r = read(&b);
    let out = apply(&b, &[Edit::for_para(&r.paras[0], "x and y")]);
    assert!(out.changed.is_empty() && out.rejected.is_empty());
}

#[test]
fn formulas_are_copied_verbatim_not_as_markdown() {
    let b = md_doc("设 $a^{*}b^{*}$ 为积。");
    let r = read(&b);
    let p = &r.paras[0];
    assert_eq!(p.text, "设 $a^{\\*}b^{\\*}$ 为积。");
    // 照「读」写的 \* 抄、写不转义的 *，都对得上；公式外面的 *斜* 照常
    for text in [
        "令 $a^{\\*}b^{\\*}$ 为积。",
        "令 $a^{*}b^{*}$ 为积。",
        "令 $a^{*}b^{*}$ 为*积*。",
    ] {
        for out in [
            apply(&b, &[Edit::for_para(p, text)]),
            apply_track(&b, &[Edit::for_para(p, text)]),
        ] {
            assert_eq!(out.changed.len(), 1, "{text}");
            assert!(out.rejected.is_empty(), "{text}: {:?}", out.rejected);
            assert_eq!(all_math(&out.bytes), all_math(&b));
            assert!(read(&out.bytes).paras[0].plain.starts_with("令 "));
        }
    }
    let out = apply(&b, &[Edit::for_para(p, "令 $a^{*}c$ 为积。")]);
    assert!(out.changed[0].partial);
    assert!(
        out.rejected[0].why.contains("原样抄"),
        "{}",
        out.rejected[0].why
    );
}

#[test]
fn a_lone_dollar_in_a_formula_paragraph_is_refused() {
    let b = md_doc("value $x$ is big");
    let r = read(&b);
    let p = &r.paras[0];
    for out in [
        apply(&b, &[Edit::for_para(p, "value $x$ costs $5 big")]),
        apply_track(&b, &[Edit::for_para(p, "value $x$ costs $5 big")]),
    ] {
        assert!(out.changed.is_empty());
        assert!(
            out.rejected[0].why.contains("落单"),
            "{}",
            out.rejected[0].why
        );
        assert_eq!(read(&out.bytes).paras[0].fixed, None);
    }
    // 成对却对不上公式的（$5 … $6）：那一处不改，这一段以后照样能改
    let out = apply(&b, &[Edit::for_para(p, "value $x$ is $5 or $6 big")]);
    assert!(out.changed.is_empty() || out.changed[0].partial);
    assert!(
        out.rejected[0].why.contains("原样抄"),
        "{}",
        out.rejected[0].why
    );
    let after = &read(&out.bytes).paras[0];
    assert_eq!(after.fixed, None);
    assert!(!after.plain.contains('$'));
}
