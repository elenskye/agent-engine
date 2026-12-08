//! LaTeX 写成 Word 公式（1.2.0 第 8 期，设计稿 §12.2）：`math::compile` 把 LaTeX 读成树、写成 OMML、照读的路读回来，
//! 读回的记号和期望一样（比的是 `math::tokens`：空白不算）；写出的 OMML 换前缀、自己声明命名空间都解析得过；
//! 坏输入报 `LatexError`，位置和命令名对；合成样本的每个公式反着写回去一样；随机拼的树写成 LaTeX 再读回来一样。
#![cfg(feature = "samples")]

use engine_word::math::ast::{ColJc, FracKind, Node, Prose, Row, Style, Weight};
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
    (r"\left@ x \right)", 0, r"\left"),
    // 方程组的行里写不了 & / #
    (r"\begin{aligned} a\&b \end{aligned}", 17, "&"),
    (r"\begin{cases} \#1 & x \end{cases}", 14, "#"),
    (r"a\#b \tag{1}", 1, "#"),
    (r"\begin{aligned} x&=\text{Q\&A} \end{aligned}", 26, "&"),
    // 几个 \middle 不一样
    (r"\left(a\middle|b\middle\|c\right)", 16, r"\middle"),
    // 只占宽、只占高的占位
    (r"\vphantom{x}", 0, r"\vphantom"),
    (r"a\hphantom{x}", 1, r"\hphantom"),
    // array 的列格式
    (r"\begin{array}{q} a \end{array}", 14, "q"),
    (r"\begin{array}{*{x}{c}} a \end{array}", 14, "*"),
    (r"\begin{array}{p{3cm}c} a & b & c \end{array}", 0, "array"),
    // 嵌套参数里换行
    (r"\frac{a\\b}{c}", 7, "换行"),
    (r"\sqrt{a \\ b}", 8, "换行"),
    (r"\left( a \\ b \right)", 9, "换行"),
    // 正文字里的控制字符
    ("\\text{a\u{1}b}", 7, "U+0001"),
    ("\\tag*{a\u{B}b} x", 7, "U+000B"),
    // \not 后面没有划掉写法的
    (r"\not\alpha", 0, r"\not"),
    // 中文、希腊字母原字：位置按字数
    (r"α+\foo", 2, r"\foo"),
    (r"\text{中文}+\frac{a}", 10, r"\frac"),
    ("中文 x \\bad", 5, r"\bad"),
    (r"\text{$x$}", 6, "$"),
    (r"\tag{1}\tag{2}", 7, r"\tag"),
    ("$x", 0, "$"),
    ("x # y", 2, "#"),
    (r"\middle| x", 0, r"\middle"),
    (r"\end{matrix}", 0, r"\end"),
    (r"\operatorname{}", 0, r"\operatorname"),
    (r"\not\foo", 0, r"\not"),
    (r"\sqrt[3{x}", 0, "]"),
    (r"x\textbf{$y$}", 9, "$"),
    (r"\xrightarrow[a]{f}", 0, r"\xrightarrow"),
    (r"\xleftarrow{}", 0, r"\xleftarrow"),
    (r"\begin{array}{c} 1 & 2 \end{array}", 0, "array"),
    // 第 9 期审核 D：列格式里的竖线、编号里的 & / #
    (r"\begin{array}{l|r} a & b \end{array}", 15, "竖线"),
    (r"\begin{array}{|c|} a \end{array}", 14, "竖线"),
    (r"x \tag*{A\#B}", 9, "#"),
    (r"x \tag{a\&b}", 8, "&"),
    (r"a \tag*{A\&B}", 9, "&"),
    (r"\begin{aligned} x&=1 \tag{1\#2} \end{aligned}", 27, "#"),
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
            (Some(Node::Text(a, p)), Node::Text(b, q)) if *p == q => a.push_str(&b),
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
            cols: match r.pick(3) {
                0 => vec![ColJc::Left, ColJc::Right],
                1 => vec![ColJc::Center, ColJc::Left],
                _ => Vec::new(),
            },
        },
        10 => Node::Text(
            "说明".into(),
            Prose {
                bold: r.pick(2) == 0,
                italic: r.pick(2) == 0,
            },
        ),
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

/// 写出的 OMML 的骨架：元素名（`w:` 的带前缀）、`m:val`、子元素；`m:ctrlPr` 写成 ctrl、`w:rPr` 写成 wrPr、`m:t` 带字
fn shape(n: roxmltree::Node) -> String {
    let name = n.tag_name().name();
    let w = n.tag_name().namespace() == Some(NS_W);
    if w && name == "rPr" {
        return "wrPr".into();
    }
    if name == "ctrlPr" {
        return "ctrl".into();
    }
    if name == "t" {
        return format!("t'{}'", n.text().unwrap_or(""));
    }
    let mut s = format!("{}{name}", if w { "w:" } else { "" });
    if let Some(v) = n.attribute((NS_M, "val")) {
        s += &format!("={v}");
    }
    let kids: Vec<String> = n.children().filter(|c| c.is_element()).map(shape).collect();
    if !kids.is_empty() {
        s += &format!("({})", kids.join(" "));
    }
    s
}

fn omml_shape(latex: &str) -> String {
    let row = latex_read::parse(latex).unwrap_or_else(|e| panic!("{latex}: {e}"));
    let ns = Ns {
        m: "m",
        w: "w",
        declare_m: false,
    };
    let full = format!(
        r#"<x xmlns:m="{NS_M}" xmlns:w="{NS_W}">{}</x>"#,
        omml_write::omath(&row, &ns)
    );
    let doc = roxmltree::Document::parse(&full).unwrap();
    let o = doc.root_element().first_element_child().unwrap();
    o.children()
        .filter(|c| c.is_element())
        .map(shape)
        .collect::<Vec<_>>()
        .join(" ")
}

/// 主要结构写成的 OMML：元素和属性的先后（ECMA-376）、关键属性值
const SHAPES: &[(&str, &str)] = &[
    (
        r"\frac{a}{b}",
        "f(fPr(ctrl) num(r(wrPr t'a')) den(r(wrPr t'b')))",
    ),
    (
        r"\sfrac{a}{b}",
        "f(fPr(type=skw ctrl) num(r(wrPr t'a')) den(r(wrPr t'b')))",
    ),
    (
        "{a}/{b}",
        "f(fPr(type=lin ctrl) num(r(wrPr t'a')) den(r(wrPr t'b')))",
    ),
    (
        r"\binom{n}{k}",
        "d(dPr(ctrl) e(f(fPr(type=noBar ctrl) num(r(wrPr t'n')) den(r(wrPr t'k')))))",
    ),
    (
        r"\sqrt{x}",
        "rad(radPr(degHide=1 ctrl) deg e(r(wrPr t'x')))",
    ),
    (
        r"\sqrt[3]{x}",
        "rad(radPr(ctrl) deg(r(wrPr t'3')) e(r(wrPr t'x')))",
    ),
    (
        r"\sum_{i}^{n} x",
        "nary(naryPr(chr=∑ limLoc=undOvr ctrl) sub(r(wrPr t'i')) sup(r(wrPr t'n')) e(r(wrPr t'x')))",
    ),
    (
        r"\int_0^1 x",
        "nary(naryPr(limLoc=subSup ctrl) sub(r(wrPr t'0')) sup(r(wrPr t'1')) e(r(wrPr t'x')))",
    ),
    (
        r"\sum x",
        "nary(naryPr(chr=∑ limLoc=undOvr subHide=1 supHide=1 ctrl) sub sup e(r(wrPr t'x')))",
    ),
    (
        r"\int^{1} x",
        "nary(naryPr(limLoc=subSup subHide=1 ctrl) sub sup(r(wrPr t'1')) e(r(wrPr t'x')))",
    ),
    (
        "x^2",
        "sSup(sSupPr(ctrl) e(r(wrPr t'x')) sup(r(wrPr t'2')))",
    ),
    (
        "x_i",
        "sSub(sSubPr(ctrl) e(r(wrPr t'x')) sub(r(wrPr t'i')))",
    ),
    (
        "x_i^2",
        "sSubSup(sSubSupPr(ctrl) e(r(wrPr t'x')) sub(r(wrPr t'i')) sup(r(wrPr t'2')))",
    ),
    (
        r"{}_{a}^{b}x",
        "sPre(sPrePr(ctrl) sub(r(wrPr t'a')) sup(r(wrPr t'b')) e(r(wrPr t'x')))",
    ),
    (r"\left(x\right)", "d(dPr(ctrl) e(r(wrPr t'x')))"),
    (
        r"\left[x\middle\|y\right.",
        "d(dPr(begChr=[ sepChr=‖ endChr= ctrl) e(r(wrPr t'x')) e(r(wrPr t'y')))",
    ),
    (
        r"\left\langle x,y\right\rangle",
        "d(dPr(begChr=⟨ endChr=⟩ ctrl) e(r(wrPr t'x,y')))",
    ),
    (
        r"\begin{matrix} a & b \\ c & d \end{matrix}",
        "m(mPr(mcs(mc(mcPr(count=2 mcJc=center))) ctrl) mr(e(r(wrPr t'a')) e(r(wrPr t'b'))) mr(e(r(wrPr t'c')) e(r(wrPr t'd'))))",
    ),
    (
        r"\begin{aligned} a&=b \\ c&=d \end{aligned}",
        "eqArr(eqArrPr(ctrl) e(r(wrPr t'a&=b')) e(r(wrPr t'c&=d')))",
    ),
    (
        r"\sin{x}",
        "func(funcPr(ctrl) fName(r(rPr(sty=p) wrPr t'sin')) e(r(wrPr t'x')))",
    ),
    (
        r"\lim_{x\to0}",
        "limLow(limLowPr(ctrl) e(r(rPr(sty=p) wrPr t'lim')) lim(r(wrPr t'x→0')))",
    ),
    (
        r"\max^{n}",
        "limUpp(limUppPr(ctrl) e(r(rPr(sty=p) wrPr t'max')) lim(r(wrPr t'n')))",
    ),
    (r"\hat{a}", "acc(accPr(chr=\u{302} ctrl) e(r(wrPr t'a')))"),
    (r"\overline{x}", "bar(barPr(pos=top ctrl) e(r(wrPr t'x')))"),
    (r"\underline{x}", "bar(barPr(ctrl) e(r(wrPr t'x')))"),
    (
        r"\overbrace{x}^{n}",
        "limUpp(limUppPr(ctrl) e(groupChr(groupChrPr(chr=⏞ pos=top vertJc=bot ctrl) e(r(wrPr t'x')))) lim(r(wrPr t'n')))",
    ),
    (
        r"\underbrace{x}",
        "groupChr(groupChrPr(chr=⏟ pos=bot vertJc=top ctrl) e(r(wrPr t'x')))",
    ),
    (r"\boxed{x}", "borderBox(borderBoxPr(ctrl) e(r(wrPr t'x')))"),
    (
        r"\phantom{x}",
        "phant(phantPr(show=0 ctrl) e(r(wrPr t'x')))",
    ),
    // m:rPr 在 w:rPr 前；m:scr 在 m:sty 前
    (r"\mathbf{x}", "r(rPr(sty=b) wrPr t'x')"),
    (r"\mathbb{R}", "r(rPr(scr=double-struck sty=p) wrPr t'R')"),
    (r"\text{说明}", "r(rPr(nor) wrPr t'说明')"),
    (r"a \\ b", "r(wrPr t'a') r(wrPr w:br) r(wrPr t'b')"),
    (
        r"x \tag{1}",
        "eqArr(eqArrPr(maxDist=1 ctrl) e(r(wrPr t'x#') d(dPr(ctrl) e(r(wrPr t'1')))))",
    ),
    // 1.2.0 第 9 期
    (
        r"\sin x",
        "func(funcPr(ctrl) fName(r(rPr(sty=p) wrPr t'sin')) e(r(wrPr t'x')))",
    ),
    (
        r"\begin{array}{lcr} a & b & c \end{array}",
        "m(mPr(mcs(mc(mcPr(count=1 mcJc=left)) mc(mcPr(count=1 mcJc=center)) mc(mcPr(count=1 mcJc=right))) ctrl) mr(e(r(wrPr t'a')) e(r(wrPr t'b')) e(r(wrPr t'c'))))",
    ),
    (
        r"\begin{array}{rr} a & b \end{array}",
        "m(mPr(mcs(mc(mcPr(count=2 mcJc=right))) ctrl) mr(e(r(wrPr t'a')) e(r(wrPr t'b'))))",
    ),
    (
        r"\xrightarrow{f}",
        "box(boxPr(opEmu=1 ctrl) e(groupChr(groupChrPr(chr=→ vertJc=bot ctrl) e(r(wrPr t'f')))))",
    ),
    (r"\textbf{a}", "r(rPr(nor) wrPr t'a')"),
    (
        r"\begin{cases} 1 & x \end{cases}",
        "d(dPr(begChr={ endChr= ctrl) e(eqArr(eqArrPr(ctrl) e(r(wrPr t'1\u{2003}&x')))))",
    ),
];

#[test]
fn omml_structure_matches_word() {
    let mut bad = Vec::new();
    for (latex, want) in SHAPES {
        let got = omml_shape(latex);
        if got != *want {
            bad.push(format!("{latex}\n  要 {want}\n  是 {got}"));
        }
    }
    assert!(bad.is_empty(), "{}", bad.join("\n"));
    // Word 自己写的 run：m:rPr、w:rPr、m:t 的先后，w:rPr 里是 Cambria Math
    let row = latex_read::parse(r"\mathbf{x}").unwrap();
    let xml = omml_write::omath(
        &row,
        &Ns {
            m: "m",
            w: "w",
            declare_m: false,
        },
    );
    assert!(
        xml.contains(r#"<m:r><m:rPr><m:sty m:val="b"/></m:rPr><w:rPr><w:rFonts w:ascii="Cambria Math" w:hAnsi="Cambria Math"/></w:rPr><m:t>x</m:t></m:r>"#),
        "{xml}"
    );
    // 正文字的粗、斜在 w:rPr 里（字体后面）
    let row = latex_read::parse(r"\textbf{\textit{a}}").unwrap();
    let xml = omml_write::omath(
        &row,
        &Ns {
            m: "m",
            w: "w",
            declare_m: false,
        },
    );
    assert!(
        xml.contains(r#"<m:rPr><m:nor/></m:rPr><w:rPr><w:rFonts w:ascii="Cambria Math" w:hAnsi="Cambria Math"/><w:b/><w:i/></w:rPr>"#),
        "{xml}"
    );
}

/// 读 Word 写的公式（不是自己写的）：箭头上写字、列对齐、正文字的粗斜、没有空白的 cases、光秃秃的函数名
#[test]
fn reads_word_written_shapes() {
    let read = |xml: &str| {
        let full = format!(r#"<m:oMath xmlns:m="{NS_M}" xmlns:w="{NS_W}">{xml}</m:oMath>"#);
        let doc = roxmltree::Document::parse(&full).unwrap();
        let (row, unsure) = omml_read::read(doc.root_element());
        assert!(unsure.is_empty(), "{unsure:?}");
        latex_write::latex(&row).0
    };
    let r = |t: &str| format!("<m:r><m:t>{t}</m:t></m:r>");
    // 带 opEmu 的 box 里是箭头：\xrightarrow；不带的只是一组；箭头在上的照旧
    let arrow = |op: &str, pos: &str| {
        format!(
            r#"<m:box><m:boxPr>{op}</m:boxPr><m:e><m:groupChr><m:groupChrPr><m:chr m:val="←"/>{pos}</m:groupChrPr><m:e>{}</m:e></m:groupChr></m:e></m:box>"#,
            r("f")
        )
    };
    assert_eq!(
        read(&arrow(r#"<m:opEmu m:val="1"/>"#, "")),
        r"\xleftarrow{f}"
    );
    assert_eq!(read(&arrow("", "")), r"\underleftarrow{f}");
    assert_eq!(
        read(&arrow(r#"<m:opEmu m:val="1"/>"#, r#"<m:pos m:val="top"/>"#)),
        r"\overleftarrow{f}"
    );
    // 列对齐：count 几列一组；全居中的是 matrix
    let m = |mcs: &str| {
        format!(
            r#"<m:m><m:mPr><m:mcs>{mcs}</m:mcs></m:mPr><m:mr><m:e>{}</m:e><m:e>{}</m:e><m:e>{}</m:e></m:mr></m:m>"#,
            r("a"),
            r("b"),
            r("c")
        )
    };
    let mc = |n: u32, jc: &str| {
        format!(r#"<m:mc><m:mcPr><m:count m:val="{n}"/><m:mcJc m:val="{jc}"/></m:mcPr></m:mc>"#)
    };
    assert_eq!(
        read(&m(&format!("{}{}", mc(2, "left"), mc(1, "right")))),
        r"\begin{array}{llr} a & b & c \end{array}"
    );
    assert_eq!(
        read(&m(&mc(3, "center"))),
        r"\begin{matrix} a & b & c \end{matrix}"
    );
    // 正文字的粗斜：w:b、w:i
    assert_eq!(
        read(
            r#"<m:r><m:rPr><m:nor/></m:rPr><w:rPr><w:b/></w:rPr><m:t>粗</m:t></m:r><m:r><m:rPr><m:nor/></m:rPr><w:rPr><w:i w:val="1"/><w:b w:val="0"/></w:rPr><m:t>斜</m:t></m:r>"#
        ),
        r"\textbf{粗}\textit{斜}"
    );
    // 值和条件之间没有空白的 cases：写成 aligned 套左花括号，读回来不会多出 \quad
    let cases = format!(
        r#"<m:d><m:dPr><m:begChr m:val="{{"/><m:endChr m:val=""/></m:dPr><m:e><m:eqArr><m:e>{}</m:e><m:e>{}</m:e></m:eqArr></m:e></m:d>"#,
        r("1&amp;x&gt;0"),
        r("0&amp;x≤0")
    );
    let latex = read(&cases);
    assert_eq!(
        latex,
        r"\left\{\begin{aligned} 1&x>0 \\ 0&x\leq0 \end{aligned}\right."
    );
    let back = math::compile(&latex).unwrap();
    assert_eq!(math::tokens(&back.latex), math::tokens(&latex));
    // 不在 m:func 里的正体 sin 后面跟着 x：写成 \mathrm{sin}，读回来一样
    let plain = format!(
        r#"<m:r><m:rPr><m:sty m:val="p"/></m:rPr><m:t>sin</m:t></m:r>{}"#,
        r("x")
    );
    let latex = read(&plain);
    assert_eq!(latex, r"\mathrm{sin}x");
    assert_eq!(
        math::tokens(&math::compile(&latex).unwrap().latex),
        math::tokens(&latex)
    );
    // 作用对象只有 f、后面跟着 (x)dx：加花括号，读回来作用对象不会变大
    let nary = format!(
        r#"<m:nary><m:naryPr><m:subHide m:val="1"/><m:supHide m:val="1"/></m:naryPr><m:sub/><m:sup/><m:e>{}</m:e></m:nary>{}"#,
        r("f"),
        r("(x)dx")
    );
    let latex = read(&nary);
    assert_eq!(latex, r"\int{f}(x)dx");
    assert_eq!(
        math::tokens(&math::compile(&latex).unwrap().latex),
        math::tokens(&latex)
    );
    // 作用对象是一样东西、后面截断：不加花括号
    let nary = format!(
        r#"<m:nary><m:naryPr><m:subHide m:val="1"/><m:supHide m:val="1"/></m:naryPr><m:sub/><m:sup/><m:e>{}</m:e></m:nary>{}"#,
        r("f"),
        r("=1")
    );
    assert_eq!(read(&nary), r"\int f=1");
    // math::tokens 不去花括号：可省的花括号也算记号
    assert_ne!(math::tokens(r"\int f(x)dx"), math::tokens(r"\int{f(x)dx}"));
}

/// 第 9 期审核 D：函数名圆括号后的上下标、列格式没盖满、空的作用对象
#[test]
fn review_d_shapes_round_trip() {
    // M1：上下标挂在 `)` 上，不出底是空的上标
    fn empty_base(row: &Row) -> bool {
        row.iter().any(|n| match n {
            Node::Scripts { base, .. } if base.is_empty() => true,
            Node::Func { name, body } => empty_base(name) || empty_base(body),
            Node::Scripts { base, .. } => empty_base(base),
            _ => false,
        })
    }
    for input in [r"\sin(x)^2", r"\det(A)^{-1}", r"\exp(x)^2", r"\Pr(X)_i^2"] {
        let w = math::compile(input).unwrap();
        assert!(!empty_base(&w.row), "{input}: {:?}", w.row);
        assert!(!w.latex.contains("{}^"), "{input}: {}", w.latex);
    }
    let read = |xml: &str| {
        let full = format!(r#"<m:oMath xmlns:m="{NS_M}" xmlns:w="{NS_W}">{xml}</m:oMath>"#);
        let doc = roxmltree::Document::parse(&full).unwrap();
        math::latex_of(doc.root_element()).0
    };
    let r = |t: &str| format!("<m:r><m:t>{t}</m:t></m:r>");
    // M2：m:mcs 只盖一列，没盖到的居中补齐，读出的 array 再写得回去
    let m = format!(
        r#"<m:m><m:mPr><m:mcs><m:mc><m:mcPr><m:count m:val="1"/><m:mcJc m:val="left"/></m:mcPr></m:mc></m:mcs></m:mPr><m:mr><m:e>{}</m:e><m:e>{}</m:e><m:e>{}</m:e></m:mr></m:m>"#,
        r("a"),
        r("b"),
        r("c")
    );
    let latex = read(&m);
    assert_eq!(latex, r"\begin{array}{lcc} a & b & c \end{array}");
    assert_eq!(
        math::tokens(&math::compile(&latex).unwrap().latex),
        math::tokens(&latex)
    );
    // M3：作用对象空、后面还有东西：写 `{}`，读回还是空的作用对象
    let nary = format!(
        r#"<m:nary><m:sub>{}</m:sub><m:sup>{}</m:sup><m:e/></m:nary>{}"#,
        r("0"),
        r("1"),
        r("fdx")
    );
    let latex = read(&nary);
    assert_eq!(latex, r"\int_{0}^{1}{}fdx");
    let w = math::compile(&latex).unwrap();
    assert_eq!(math::tokens(&w.latex), math::tokens(&latex));
    assert!(
        matches!(&w.row[0], Node::Nary { body, .. } if body.is_empty()),
        "{:?}",
        w.row
    );
    let w = math::compile(r"\int_0^1{} f\,dx").unwrap();
    let again = math::compile(&w.latex).unwrap();
    assert_eq!(math::tokens(&again.latex), math::tokens(&w.latex));
    // 后面截断的照旧不写 `{}`
    assert_eq!(
        math::compile(r"\int_0^1{} = 0").unwrap().latex,
        r"\int_{0}^{1}=0"
    );
    // L3：编号里的 `-` 不写成减号（走正文字），读回的编号照旧
    let w = math::compile_numbered("x=1", "(2-1)").unwrap();
    assert!(w.latex.contains(r"\tag*{(2-1)}"), "{}", w.latex);
    assert!(!format!("{:?}", w.row).contains('−'), "{:?}", w.row);
    assert!(
        math::compile_numbered("x=1", "(3.1)")
            .unwrap()
            .latex
            .contains(r"\tag{3.1}")
    );
    // L5：Word 自己的「几行各带编号」（编号和 # 在同一个 m:t、全角括号的正文字）读出来再写两遍稳定、编号不丢
    for xml in [
        format!(
            "<m:eqArr><m:e>{}</m:e><m:e>{}</m:e></m:eqArr>",
            r("a#(1)"),
            r("b#(2-1)")
        ),
        format!(
            r#"<m:eqArr><m:e>{}<m:r><m:rPr><m:nor/></m:rPr><m:t>（2）</m:t></m:r></m:e><m:e>{}</m:e></m:eqArr>"#,
            r("a&amp;=1#"),
            r("b&amp;=2#(3)")
        ),
    ] {
        let latex = read(&xml);
        assert!(!latex.contains(r"\quad\quad"), "{latex}");
        let first = math::compile(&latex).unwrap_or_else(|e| panic!("{latex}：{e}"));
        assert_eq!(math::tokens(&first.latex), math::tokens(&latex), "{latex}");
        let again = math::compile(&first.latex).unwrap();
        assert_eq!(math::tokens(&again.latex), math::tokens(&first.latex));
        let tags = format!("{:?}", first.row).matches('#').count();
        assert_eq!(tags, 2, "{latex}");
    }
    for input in [
        r"\begin{aligned}a&=b \tag{1}\\c&=d \tag{x>0}\end{aligned}",
        r"\begin{aligned}a&=b \tag{1}\\c&=d \tag*{（2）}\end{aligned}",
        r"\begin{aligned}a&=b \tag{1}\\c&=d \tag{2-1}\end{aligned}",
    ] {
        let first = math::compile(input).unwrap();
        let again = math::compile(&first.latex).unwrap_or_else(|e| panic!("{input}：{e}"));
        assert_eq!(
            math::tokens(&again.latex),
            math::tokens(&first.latex),
            "{input}"
        );
    }
}

/// 在 2 MB 栈的线程里跑（App 在这样的线程里调）
fn small_stack<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    std::thread::Builder::new()
        .stack_size(2 << 20)
        .spawn(f)
        .unwrap()
        .join()
        .unwrap()
}

fn nested(open: &str, mid: &str, close: &str, n: usize) -> String {
    format!("{}{mid}{}", open.repeat(n), close.repeat(n))
}

#[test]
fn deep_nesting_is_refused_without_overflow() {
    small_stack(|| {
        for input in [
            nested("{", "x", "}", 5000),
            nested("x^{", "x", "}", 5000),
            nested(r"\frac{", "a", "}{b}", 5000),
            nested(r"\left(", "x", r"\right)", 5000),
            r"\hat".repeat(5000) + "x",
            nested("{^{", "x", "}}", 5000),
        ] {
            match math::compile(&input) {
                Err(Error::BadLatex { at: Some(_), what }) => {
                    // 三层字写一层的（`\frac{…}{b}`）先碰到字数上限
                    assert!(what.contains("嵌套") || what.contains("太长"), "{what}")
                }
                other => panic!("{}…：{other:?}", &input[..20]),
            }
        }
    });
}

#[test]
fn deepest_allowed_fits_in_small_stack() {
    // 每种写法从浅到深，一直写到上限报错：上限以内的都写得成、读得回，不溢出
    small_stack(|| {
        let gens: [fn(usize) -> String; 5] = [
            |n| nested("{", "x", "}", n),
            |n| nested("x^{", "x", "}", n),
            |n| nested(r"\frac{", "a", "}{b}", n),
            |n| nested(r"\sqrt{\left(", "x", r"\right)}", n),
            |n| nested(r"\sum_{i}{", "x_{i}", "}", n),
        ];
        for g in gens {
            let mut deepest = 0;
            for n in 1..=200 {
                match math::compile(&g(n)) {
                    Ok(_) => deepest = n,
                    Err(Error::BadLatex { what, .. }) if what.contains("嵌套") => break,
                    Err(e) => panic!("{}：{e}", g(n)),
                }
            }
            assert!(deepest >= 20, "{deepest}");
        }
    });
}

#[test]
fn nested_names_and_operators_are_refused_without_overflow() {
    // 函数名取下一样东西当自变量、大型运算符贪心取作用对象：一层套一层也算进嵌套层数
    small_stack(|| {
        for input in [
            r"\sin".repeat(400) + " x",
            r"\int".repeat(400) + " f",
            r"\sum_i".repeat(400) + " x",
            r"\log".repeat(400) + " x",
            r"\sin\int\sum_i\lim_{n}\max".repeat(100) + " x",
            r"\sin(".repeat(400) + "x" + &")".repeat(400),
            r"\int\sin x".repeat(400),
        ] {
            match math::compile(&input) {
                Err(Error::BadLatex { at: Some(_), what }) => {
                    assert!(what.contains("嵌套太深"), "{what}")
                }
                other => panic!("{}…：{other:?}", &input[..20]),
            }
        }
    });
}

#[test]
fn nested_names_within_the_limit_still_compile() {
    small_stack(|| {
        for input in [
            r"\sin".repeat(20) + " x",
            r"\int".repeat(20) + " f",
            r"\sum_i".repeat(20) + " x",
            r"\sin\int".repeat(10) + " x",
        ] {
            let w = math::compile(&input).unwrap_or_else(|e| panic!("{input}：{e}"));
            let again = math::compile(&w.latex).unwrap();
            assert_eq!(math::tokens(&again.latex), math::tokens(&w.latex));
        }
        // 一直写到上限报错，上限以内的都写得成、读得回
        let gens: [fn(usize) -> String; 3] = [
            |n| r"\sin".repeat(n) + " x",
            |n| r"\int".repeat(n) + " f",
            |n| r"\sum_i\sin".repeat(n) + " x",
        ];
        for g in gens {
            let mut deepest = 0;
            for n in 1..=200 {
                match math::compile(&g(n)) {
                    Ok(_) => deepest = n,
                    Err(Error::BadLatex { what, .. }) if what.contains("嵌套") => break,
                    Err(e) => panic!("{}：{e}", g(n)),
                }
            }
            assert!(deepest >= 20, "{deepest}");
        }
    });
}

#[test]
fn heavy_nesting_near_the_limit_fits_in_small_stack() {
    // 环境、`\left`、`\sqrt[…]` 每层用的栈多：套到上限附近（以前 80、100 层就爆栈）要么写得成，要么报「嵌套太深」
    small_stack(|| {
        let gens: [fn(usize) -> String; 7] = [
            |n| nested(r"\left(", "x", r"\right)", n),
            |n| nested(r"\begin{matrix}", "x", r"\end{matrix}", n),
            |n| nested(r"\begin{aligned}", "x", r"\end{aligned}", n),
            |n| nested(r"\begin{cases}", "x", r"\end{cases}", n),
            |n| nested(r"\sqrt[", "x", "]{x}", n),
            |n| nested(r"\sin\left(", "x", r"\right)", n),
            |n| nested(r"\sum_i\begin{pmatrix}", "x", r"\end{pmatrix}", n),
        ];
        for g in gens {
            for n in [20, 40, 60, 80, 99, 150] {
                match math::compile(&g(n)) {
                    Ok(_) => assert!(n < 99, "{}", g(n)),
                    Err(Error::BadLatex { what, .. }) if what.contains("嵌套太深") => {
                        assert!(n > 20, "{}", g(n))
                    }
                    Err(e) => panic!("{}：{e}", g(n)),
                }
            }
        }
    });
}

#[test]
fn deep_omml_is_read_without_overflow() {
    // 别人给的文件里套得很深的公式：读出来记「嵌套太深」，不爆栈
    let deep = |open: &str, close: &str, n: usize| {
        format!(
            r#"<m:oMath xmlns:m="{NS_M}" xmlns:w="{NS_W}">{}<m:r><m:t>x</m:t></m:r>{}</m:oMath>"#,
            open.repeat(n),
            close.repeat(n)
        )
    };
    small_stack(move || {
        for xml in [
            deep("<m:f><m:num>", "</m:num><m:den/></m:f>", 5000),
            deep("<m:func><m:fName/><m:e>", "</m:e></m:func>", 5000),
            deep("<m:nary><m:e>", "</m:e></m:nary>", 5000),
            deep("<m:d><m:e>", "</m:e></m:d>", 5000),
            deep("<w:ins>", "</w:ins>", 5000),
            deep("<m:oMath>", "</m:oMath>", 5000),
            deep("<m:m><m:mr><m:e>", "</m:e></m:mr></m:m>", 5000),
            deep("<m:eqArr><m:e>", "</m:e></m:eqArr>", 5000),
            deep("<m:sSup><m:e>", "</m:e><m:sup/></m:sSup>", 5000),
            deep(
                "<m:d><m:e><m:limLow><m:e>",
                "</m:e><m:lim/></m:limLow></m:e></m:d>",
                3000,
            ),
            deep("<m:rad><m:deg>", "</m:deg><m:e/></m:rad>", 5000),
            deep("<m:box><m:e>", "</m:e></m:box>", 5000),
            deep(
                r#"<m:d><m:dPr><m:begChr m:val="{"/><m:endChr m:val=""/></m:dPr><m:e><m:eqArr><m:e>"#,
                "</m:e></m:eqArr></m:e></m:d>",
                3000,
            ),
            deep("<w:sdt><w:sdtContent>", "</w:sdtContent></w:sdt>", 5000),
        ] {
            let doc = roxmltree::Document::parse(&xml).unwrap();
            let (latex, unsure) = math::latex_of(doc.root_element());
            assert!(
                unsure.iter().any(|u| u.contains("嵌套太深")),
                "{unsure:?} {}",
                &latex[..latex.len().min(80)]
            );
        }
        // 合理的深度照旧读得出
        let xml = deep("<m:f><m:num>", "</m:num><m:den/></m:f>", 20);
        let doc = roxmltree::Document::parse(&xml).unwrap();
        let (_, unsure) = math::latex_of(doc.root_element());
        assert!(unsure.is_empty(), "{unsure:?}");
    });
}

#[test]
fn too_long_is_refused() {
    let input = "x+".repeat(10_001);
    let e = math::compile(&input).unwrap_err();
    assert!(e.to_string().contains("太长"), "{e}");
}

#[test]
fn unclosed_function_parens_are_linear() {
    let input = r"\log_2(".repeat(40) + "x";
    let start = std::time::Instant::now();
    let _ = math::compile(&input);
    assert!(
        start.elapsed() < std::time::Duration::from_secs(5),
        "{:?}",
        start.elapsed()
    );
}

#[test]
fn a_formula_that_already_has_a_number_takes_no_second_one() {
    // 多行里某一行末尾的「\qquad (2-1)」读成那一行的编号；再给一个编号会叠在一起
    let e = math::compile_numbered(
        r"\begin{aligned} x&=1 \qquad \left(2-1\right) \\ y&=2 \end{aligned}",
        "(3.1)",
    )
    .unwrap_err();
    assert!(e.to_string().contains("已经有编号"), "{e}");
    assert!(math::compile_numbered(r"x=1 \tag{2}", "(3.1)").is_err());
    assert!(math::compile_numbered(r"x=1", "(3.1)").is_ok());
}

/// Word 在函数名后面放的不可见「函数应用」（U+2061）不截断：`Pr` 后面的 `(B)` 读的时候会被取成自变量，
/// 所以不在 `m:func` 里的正体 `Pr` 要写成 `\mathrm{Pr}`，写回去再读还是它（真实论文里碰到的）
#[test]
fn an_invisible_function_application_does_not_hide_the_argument() {
    const M: &str = "http://schemas.openxmlformats.org/officeDocument/2006/math";
    for body in [
        // 分两个 run
        "<m:r><m:rPr><m:sty m:val=\"p\"/></m:rPr><m:t>Pr</m:t></m:r><m:r><m:t>\u{2061}(B)</m:t></m:r>",
        // 同一个 run
        "<m:r><m:rPr><m:sty m:val=\"p\"/></m:rPr><m:t>Pr\u{2061}(B)</m:t></m:r>",
        // 后面是字母
        "<m:r><m:rPr><m:sty m:val=\"p\"/></m:rPr><m:t>sin</m:t></m:r><m:r><m:t>\u{2061}x</m:t></m:r>",
    ] {
        let xml = format!("<m:oMath xmlns:m=\"{M}\">{body}</m:oMath>");
        let doc = roxmltree::Document::parse(&xml).unwrap();
        let (latex, unsure) = math::latex_of(doc.root_element());
        assert!(unsure.is_empty(), "{latex}：{unsure:?}");
        assert!(latex.contains(r"\mathrm{"), "{latex}");
        let again = math::compile(&latex).unwrap();
        assert_eq!(math::tokens(&again.latex), math::tokens(&latex), "{latex}");
    }
}
