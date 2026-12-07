//! LaTeX 写成 Word 公式（1.2.0 第 8 期，设计稿 §12.2）：`math::compile` 把 LaTeX 读成树、写成 OMML、照读的路读回来，
//! 读回的记号和期望一样（比的是 `math::tokens`：空白不算）；写出的 OMML 换前缀、自己声明命名空间都解析得过；
//! 坏输入报 `LatexError`，位置和命令名对；合成样本的每个公式反着写回去一样；随机拼的树写成 LaTeX 再读回来一样。
#![cfg(feature = "samples")]

use engine_word::math::ast::{FracKind, Node, Row, Style, Weight};
use engine_word::math::omml_write::{self, Ns};
use engine_word::math::symbols::Font;
use engine_word::math::{self, latex_read, latex_write, omml_read};
use engine_word::{Error, NS_M, NS_W, samples};

mod math_cases;
use math_cases::CASES;

/// 坏输入：(输入, 期望的 at, what 里要有的字)
const BAD: &[(&str, usize, &str)] = &[
    (r"\foo", 0, r"\foo"),
    (r"a+\color{red}x", 2, r"\color"),
    (r"\def\x{1}", 0, r"\def"),
    (r"\newcommand{\R}{\mathbb{R}}", 0, r"\newcommand"),
    (r"\href{u}{t}", 0, r"\href"),
    (r"x\includegraphics{a}", 1, r"\includegraphics"),
    (r"\begin{foo}x\end{foo}", 0, "foo"),
    (r"\begin{matrix}a\end{pmatrix}", 15, r"\end{pmatrix}"),
    (r"\frac{a}{b", 8, "右花括号"),
    ("a}", 1, "右花括号"),
    (r"\left( x", 0, r"\left"),
    (r"x\right)", 1, r"\right"),
    (r"\frac{a}", 0, r"\frac"),
    ("", 0, "空"),
    ("  ", 2, "空"),
    ("x^", 1, "^"),
    ("x^2^3", 3, "^"),
    ("x_{}", 1, "_"),
    (r"\sqrt{}", 0, r"\sqrt"),
    (r"\hat{}", 0, r"\hat"),
    ("a & b", 2, "&"),
    (r"\begin{matrix} a", 0, r"\end{matrix}"),
    (r"\left< x \right>", 0, r"\left"),
    (r"\text{$x$}", 6, "$"),
    (r"\tag{1}\tag{2}", 7, r"\tag"),
    ("$x", 0, "$"),
    ("x # y", 2, "#"),
    (r"\middle| x", 0, r"\middle"),
    (r"\end{matrix}", 0, r"\end"),
    (r"\operatorname{}", 0, r"\operatorname"),
    (r"\not\foo", 0, r"\not"),
    (r"\sqrt[3{x}", 0, "]"),
    (r"x\textbf{y}", 1, r"\textbf"),
    (r"\begin{array}{c} 1 & 2 \end{array}", 0, "array"),
];

fn canon(input: &'static str, want: &'static str) -> &'static str {
    if want.is_empty() { input } else { want }
}

/// 写成 OMML（给定前缀）再读回 LaTeX
fn back_through(row: &Row, ns: &Ns, wrap: bool) -> String {
    let xml = omml_write::omath(row, ns);
    let full = if wrap {
        format!(
            r#"<x xmlns:{}="{NS_M}" xmlns:{}="{NS_W}">{xml}</x>"#,
            ns.m, ns.w
        )
    } else {
        // 自己声明了 m，只补 w
        format!(r#"<x xmlns:{}="{NS_W}">{xml}</x>"#, ns.w)
    };
    let doc = roxmltree::Document::parse(&full).unwrap_or_else(|e| panic!("{e}\n{full}"));
    let omath = doc.root_element().first_element_child().unwrap();
    let (back, unsure) = omml_read::read(omath);
    assert!(unsure.is_empty(), "{unsure:?}\n{full}");
    latex_write::latex(&back).0
}

#[test]
fn enough_cases() {
    assert!(CASES.len() >= 80, "{}", CASES.len());
    assert!(BAD.len() >= 20, "{}", BAD.len());
    let mut names: Vec<&str> = CASES.iter().map(|c| c.0).collect();
    names.sort();
    names.dedup();
    assert_eq!(names.len(), CASES.len(), "用例名重了");
}

#[test]
fn cases_compile_and_read_back() {
    let mut bad = Vec::new();
    for (name, input, want) in CASES {
        let want = canon(input, want);
        match math::compile(input) {
            Ok(w) => {
                if math::tokens(&w.latex) != math::tokens(want) {
                    bad.push(format!("{name}: 要 {want}，读回 {}", w.latex));
                }
                // 规范写法再写一遍不变
                match math::compile(&w.latex) {
                    Ok(again) if math::tokens(&again.latex) == math::tokens(&w.latex) => {}
                    Ok(again) => bad.push(format!(
                        "{name}: 读回的 {} 再写读回 {}",
                        w.latex, again.latex
                    )),
                    Err(e) => bad.push(format!("{name}: 读回的 {} 再写出错：{e}", w.latex)),
                }
            }
            Err(e) => bad.push(format!("{name}: {input} 出错：{e}")),
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

#[test]
fn omml_is_well_formed_with_any_prefix() {
    for (name, input, _) in CASES {
        let row = latex_read::parse(input).unwrap_or_else(|e| panic!("{name}: {e}"));
        let want = math::tokens(&latex_write::latex(&row).0);
        for ns in [
            Ns {
                m: "m",
                w: "w",
                declare_m: false,
            },
            Ns {
                m: "mm",
                w: "ww",
                declare_m: false,
            },
        ] {
            assert_eq!(
                math::tokens(&back_through(&row, &ns, true)),
                want,
                "{name} {ns:?}"
            );
        }
        for ns in [
            Ns {
                m: "m",
                w: "w",
                declare_m: true,
            },
            Ns {
                m: "mm",
                w: "ww",
                declare_m: true,
            },
        ] {
            assert_eq!(
                math::tokens(&back_through(&row, &ns, false)),
                want,
                "{name} {ns:?}"
            );
            // 独立公式：外层是 oMathPara，里面一个 oMath
            let para = omml_write::omath_para(&row, &ns);
            let full = format!(r#"<x xmlns:{}="{NS_W}">{para}</x>"#, ns.w);
            let doc = roxmltree::Document::parse(&full).unwrap_or_else(|e| panic!("{name}: {e}"));
            let p = doc.root_element().first_element_child().unwrap();
            assert_eq!(p.tag_name().name(), "oMathPara");
            assert_eq!(p.tag_name().namespace(), Some(NS_M));
            let inner: Vec<_> = p
                .children()
                .filter(|c| c.tag_name().name() == "oMath")
                .collect();
            assert_eq!(inner.len(), 1, "{name}");
        }
    }
}

#[test]
fn bad_inputs_say_where_and_what() {
    let mut bad = Vec::new();
    for (input, at, what) in BAD {
        match latex_read::parse(input) {
            Ok(row) => bad.push(format!("{input}: 该报错，读成了 {row:?}")),
            Err(e) => {
                if e.at != *at || !e.what.contains(what) {
                    bad.push(format!(
                        "{input}: 要第 {at} 个字「{what}」，报的是第 {} 个字「{}」",
                        e.at, e.what
                    ));
                }
            }
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

#[test]
fn compile_errors_are_bad_latex() {
    let e = math::compile(r"x+\foo").unwrap_err();
    assert_eq!(e.kind(), "bad_latex");
    assert!(e.retry());
    assert!(e.to_string().contains("第 3 个字"), "{e}");
    assert!(e.to_string().contains(r"\foo"), "{e}");
    assert!(!e.hint().is_empty());
    assert!(matches!(e, Error::BadLatex { at: Some(2), .. }));
}

/// 合成样本反着写：每个期望的 LaTeX 写成公式再读回一样。往返不了的列在这里，写原因
const SAMPLE_EXCEPTIONS: &[(&str, &str)] = &[];

#[test]
fn samples_round_trip() {
    let mut bad = Vec::new();
    for (name, _, want) in samples::math_cases() {
        if SAMPLE_EXCEPTIONS.iter().any(|(n, _)| *n == name) {
            continue;
        }
        match math::compile(want) {
            Ok(w) if math::tokens(&w.latex) == math::tokens(want) => {}
            Ok(w) => bad.push(format!("{name}: 要 {want}，读回 {}", w.latex)),
            Err(e) => bad.push(format!("{name}: {want} 出错：{e}")),
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}

/// 固定种子的小生成器
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }
    fn pick(&mut self, n: usize) -> usize {
        (self.next() % n as u64) as usize
    }
}

fn leaf(r: &mut Rng) -> Node {
    const LETTERS: &[&str] = &["x", "y", "a", "1", "2", "α", "∞", "+", "=", "n"];
    let text = LETTERS[r.pick(LETTERS.len())].to_string();
    let style = match r.pick(6) {
        0 => Style {
            font: Font::Roman,
            weight: Weight::Bold,
        },
        1 => Style {
            font: Font::DoubleStruck,
            weight: Weight::Plain,
        },
        _ => Style::default(),
    };
    Node::Run { text, style }
}

/// 拼一行：同样式的字、正文字和前面的接上（`omml_read` 读出来就是这样，`latex_write` 照这个写）
fn tree(r: &mut Rng, depth: usize) -> Row {
    let n = 1 + r.pick(3);
    let mut out: Row = Vec::new();
    for _ in 0..n {
        match (out.last_mut(), node(r, depth)) {
            (Some(Node::Run { text, style }), Node::Run { text: t, style: s }) if *style == s => {
                text.push_str(&t)
            }
            (Some(Node::Text(a)), Node::Text(b)) => a.push_str(&b),
            (_, n) => out.push(n),
        }
    }
    out
}

fn node(r: &mut Rng, depth: usize) -> Node {
    if depth == 0 {
        return leaf(r);
    }
    let d = depth - 1;
    match r.pick(12) {
        0 => Node::Frac {
            kind: FracKind::Bar,
            num: tree(r, d),
            den: tree(r, d),
        },
        1 => Node::Scripts {
            base: vec![leaf(r)],
            sub: Some(tree(r, d)),
            sup: None,
        },
        2 => Node::Scripts {
            base: vec![leaf(r)],
            sub: Some(tree(r, d)),
            sup: Some(tree(r, d)),
        },
        3 => Node::Root {
            degree: None,
            body: tree(r, d),
        },
        4 => Node::Root {
            degree: Some(vec![leaf(r)]),
            body: tree(r, d),
        },
        5 => Node::Nary {
            op: '∑',
            sub: Some(tree(r, d)),
            sup: Some(tree(r, d)),
            under_over: true,
            body: vec![Node::Frac {
                kind: FracKind::Bar,
                num: tree(r, d),
                den: tree(r, d),
            }],
        },
        6 => Node::Delim {
            open: Some('('),
            close: Some(')'),
            sep: '|',
            items: vec![tree(r, d)],
        },
        7 => Node::Accent {
            chr: '\u{0302}',
            body: tree(r, d),
        },
        8 => Node::Bar {
            top: true,
            body: tree(r, d),
        },
        9 => Node::Matrix {
            rows: vec![vec![tree(r, d), tree(r, d)], vec![tree(r, d), tree(r, d)]],
        },
        10 => Node::Text("说明".into()),
        _ => leaf(r),
    }
}

#[test]
fn random_trees_round_trip() {
    let mut r = Rng(0x5eed_1234_abcd_0001);
    let mut bad = Vec::new();
    for i in 0..400 {
        let row = tree(&mut r, 3);
        let (latex, unsure) = latex_write::latex(&row);
        assert!(unsure.is_empty());
        match math::compile(&latex) {
            Ok(w) if math::tokens(&w.latex) == math::tokens(&latex) => {}
            Ok(w) => bad.push(format!("#{i}: {latex} 读回 {}", w.latex)),
            Err(e) => bad.push(format!("#{i}: {latex} 出错：{e}")),
        }
        if bad.len() > 10 {
            break;
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
}
