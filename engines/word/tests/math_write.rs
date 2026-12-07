//! LaTeX 写成 Word 公式（1.2.0 第 8 期，设计稿 §12.2）：`math::compile` 把 LaTeX 读成树、写成 OMML、照读的路读回来，
//! 读回的记号和期望一样（比的是 `math::tokens`：空白不算）；写出的 OMML 换前缀、自己声明命名空间都解析得过；
//! 坏输入报 `LatexError`，位置和命令名对；合成样本的每个公式反着写回去一样；随机拼的树写成 LaTeX 再读回来一样。
#![cfg(feature = "samples")]

use engine_word::math::ast::{FracKind, Node, Row, Style, Weight};
use engine_word::math::omml_write::{self, Ns};
use engine_word::math::symbols::Font;
use engine_word::math::{self, latex_read, latex_write, omml_read};
use engine_word::{Error, NS_M, NS_W, samples};

/// (名字, 输入, 期望读回的规范写法；空的是和输入一样)
const CASES: &[(&str, &str, &str)] = &[
    // 分数
    ("frac", r"\frac{a}{b}", ""),
    ("dfrac", r"\dfrac{1}{2}", r"\frac{1}{2}"),
    ("tfrac", r"\tfrac{x}{y}", r"\frac{x}{y}"),
    ("frac_short", r"\frac12", r"\frac{1}{2}"),
    ("sfrac", r"\sfrac{a}{b}", ""),
    ("linear", "a/b", ""),
    ("linear_group", "{x+1}/{y-1}", ""),
    ("genfrac", r"\genfrac{}{}{0pt}{}{a}{b}", ""),
    ("binom", r"\binom{n}{k}", ""),
    ("dbinom", r"\dbinom{n}{2}", r"\binom{n}{2}"),
    // 根号
    ("sqrt", r"\sqrt{x}", ""),
    ("nth_root", r"\sqrt[3]{x+1}", ""),
    ("root_in_degree", r"\sqrt[{\sqrt[3]{y}}]{x}", ""),
    // 上下标
    ("sup", "x^{2}", ""),
    ("sup_short", "x^2", "x^{2}"),
    ("subsup", "x_i^2", "x_{i}^{2}"),
    ("supsub", "x^2_i", "x_{i}^{2}"),
    ("group_base", "{x+y}^{2}", ""),
    ("prime", "f'(x)", ""),
    ("double_prime", "y''+y=0", ""),
    ("prime_sup", "x'^{2}", ""),
    ("prescripts", r"{}_{a}^{b}x", ""),
    ("degree", r"30^{\circ}", ""),
    ("degree_after_sup", r"x^{2}{}^{\circ}", ""),
    ("sub_word", "a_{i,j}", ""),
    // 大型运算符
    ("sum_atom", r"\sum_{i=1}^{n} x", ""),
    (
        "sum_term",
        r"\sum_{i=1}^{n} x_i^2",
        r"\sum_{i=1}^{n}{x_{i}^{2}}",
    ),
    ("sum_braced", r"\sum_{i=1}^{n}{a_{i}b_{i}}", ""),
    ("int_dx", r"\int_{0}^{1} f(x)\,dx", ""),
    (
        "int_term",
        r"\int_{0}^{1} x^2\,dx",
        r"\int_{0}^{1}{x^{2}\,dx}",
    ),
    ("int_limits", r"\int\limits_a^b x", r"\int_{a}^{b} x"),
    ("iint", r"\iint_D f\,dA", r"\iint_{D} f\,dA"),
    (
        "oint",
        r"\oint_C \vec{F}\cdot d\vec{r}",
        r"\oint_{C} \vec{F}\cdot d\vec{r}",
    ),
    ("prod", r"\prod_{k=1}^{n} k", ""),
    ("bigcup", r"\bigcup_{i} A_i", r"\bigcup_{i}{A_{i}}"),
    ("sum_nolimits", r"\sum\nolimits_{i} x", r"\sum_{i} x"),
    ("sum_bare", r"\sum x", ""),
    // 括号
    ("paren", r"\left(x\right)", ""),
    ("middle", r"\left(x\middle|y\right)", ""),
    ("one_sided", r"\left. x\right|_{0}^{1}", ""),
    ("angle", r"\left\langle u,v\right\rangle", ""),
    ("brace", r"\left\{x\right\}", ""),
    ("norm", r"\left\| x \right\|", ""),
    ("floor", r"\left\lfloor x\right\rfloor", ""),
    ("lvert", r"\left\lvert x\right\rvert", r"\left|x\right|"),
    ("big", r"\bigl( x \bigr)", "(x)"),
    (
        "big_angle",
        r"\Big\langle x \Big\rangle",
        r"\langle x\rangle",
    ),
    // 矩阵、方程组
    ("matrix", r"\begin{matrix} a & b \\ c & d \end{matrix}", ""),
    (
        "pmatrix",
        r"\begin{pmatrix} a & b \\ c & d \end{pmatrix}",
        "",
    ),
    (
        "bmatrix",
        r"\begin{bmatrix} 1 & 0 \\ 0 & 1 \end{bmatrix}",
        "",
    ),
    ("Bmatrix", r"\begin{Bmatrix} x \\ y \end{Bmatrix}", ""),
    (
        "vmatrix",
        r"\begin{vmatrix} a & b \\ c & d \end{vmatrix}",
        "",
    ),
    ("Vmatrix", r"\begin{Vmatrix} a \end{Vmatrix}", ""),
    (
        "array",
        r"\left(\begin{array}{cc} 1 & 0 \\ 0 & 1 \end{array}\right)",
        r"\begin{pmatrix} 1 & 0 \\ 0 & 1 \end{pmatrix}",
    ),
    (
        "ragged_matrix",
        r"\begin{bmatrix} 1 & 2 & 3 \\ 4 \\ \end{bmatrix}",
        r"\begin{bmatrix} 1 & 2 & 3 \\ 4 & & \end{bmatrix}",
    ),
    (
        "cases",
        r"f(x)=\begin{cases} 1 & x>0 \\ 0 & x\leq 0 \end{cases}",
        "",
    ),
    ("aligned", r"\begin{aligned} x&=1 \\ y&=2 \end{aligned}", ""),
    (
        "align_star",
        r"\begin{align*} a&=b+c \\ &=d \end{align*}",
        r"\begin{aligned} a&=b+c \\ &=d \end{aligned}",
    ),
    (
        "gathered",
        r"\begin{gathered} a=1 \\ b=2 \end{gathered}",
        "",
    ),
    (
        "split_in_equation",
        r"\begin{equation}\begin{split} a&=b\\&=c\end{split}\end{equation}",
        r"\begin{aligned} a&=b \\ &=c \end{aligned}",
    ),
    (
        "equation_label",
        r"\begin{equation} E=mc^2 \label{eq:1} \end{equation}",
        "E=mc^{2}",
    ),
    // 函数、极限
    ("sin_braced", r"\sin{x}", ""),
    ("sin_bare", r"\sin x", ""),
    ("sin_squared", r"\sin^2 x", r"\sin^{2}{x}"),
    ("sin_squared_paren", r"\sin^2(x)", r"\sin^{2}{(x)}"),
    ("log_base", r"\log_2 n", r"\log_{2}{n}"),
    (
        "limit",
        r"\lim_{x\to 0} \frac{\sin x}{x} = 1",
        r"\lim_{x \to 0}\frac{\sin x}{x}=1",
    ),
    (
        "limit_func",
        r"\lim_{n\to\infty}{a_n}",
        r"\lim_{n \to \infty}{a_{n}}",
    ),
    ("max_up", r"\max^{n}", ""),
    ("max_under", r"\max_{x\in X} f(x)", ""),
    ("operatorname", r"\operatorname{arcsec}{x}", ""),
    (
        "operatorname_star",
        r"\operatorname*{arg\,max}_{x} f(x)",
        r"\underset{x}{\mathrm{argmax}} f(x)",
    ),
    ("names_side_by_side", r"\log\log n", ""),
    // 重音、上下划线、上下括号
    ("hat", r"\hat{a}", ""),
    ("widehat", r"\widehat{xy}", r"\hat{xy}"),
    ("bar_accent", r"\bar{x}", ""),
    ("tilde", r"\tilde x", r"\tilde{x}"),
    ("vec", r"\vec{v}", ""),
    ("dots", r"\dot{x}+\ddot{y}", ""),
    ("check_breve", r"\check{c}\breve{b}", ""),
    ("overline", r"\overline{AB}", ""),
    ("underline", r"\underline{x}", ""),
    ("overrightarrow", r"\overrightarrow{AB}", ""),
    ("overleftarrow", r"\overleftarrow{AB}", ""),
    ("overbrace", r"\overbrace{a+\cdots+a}^{n}", ""),
    ("underbrace", r"\underbrace{x+y}_{n}", ""),
    ("overset", r"\overset{\text{def}}{=}", ""),
    ("stackrel", r"\stackrel{?}{=}", r"\overset{?}{=}"),
    ("underset", r"\underset{n}{x}", ""),
    ("boxed", r"\boxed{E=mc^2}", r"\boxed{E=mc^{2}}"),
    ("phantom", r"\phantom{x}", ""),
    // 字体
    ("mathrm_d", r"\mathrm{d}x", ""),
    ("mathbf", r"\mathbf{v}", ""),
    ("boldsymbol", r"\boldsymbol{\alpha}", ""),
    ("bm", r"\bm{x}", r"\boldsymbol{x}"),
    ("mathbb", r"x\in\mathbb{R}", ""),
    ("mathcal", r"\mathcal{L}", ""),
    ("mathscr", r"\mathscr{F}", r"\mathcal{F}"),
    ("mathfrak", r"\mathfrak{g}", ""),
    ("mathsf", r"\mathsf{T}", ""),
    ("mathtt", r"\mathtt{x}", ""),
    ("mathit", r"\mathit{x}", "x"),
    ("mathrm_max", r"\mathrm{max}", r"\max"),
    // 正文字
    ("text_cjk", r"x \text{为实数}", ""),
    ("text_escape", r"\text{a\_b \{c\}}", ""),
    ("mbox", r"\mbox{if } x", r"\text{if } x"),
    ("textrm", r"\textrm{当}x>0", r"\text{当}x>0"),
    ("cjk_bare", "x为实数", r"x\text{为实数}"),
    // 空白
    (
        "spaces",
        r"a\,b\:c\;d\quad e\qquad f",
        r"a\,b\:c\;d\quad e\quad\quad f",
    ),
    ("negative_space", r"a\!b", "ab"),
    ("tilde_space", "a~b", ""),
    ("control_space", r"a\ b", "a b"),
    // 编号
    ("tag", r"E=mc^2 \tag{1.1}", r"E=mc^{2} \tag{1.1}"),
    ("tag_star", r"x \tag*{(A)}", ""),
    ("tag_star_cjk", r"E=mc^{2} \tag*{（3.1）}", ""),
    ("tag_star_math", r"x \tag*{\text{（}3.1\text{）}}", ""),
    ("tag_star_script", r"x \tag*{a_{1}}", ""),
    (
        "tag_aligned",
        r"\begin{aligned} x&=1 \end{aligned} \tag{2}",
        "",
    ),
    // 符号
    (
        "greek",
        r"\alpha\beta\gamma\delta\epsilon\varepsilon\theta\vartheta\lambda\mu\pi\rho\sigma\tau\phi\varphi\chi\psi\omega",
        "",
    ),
    (
        "greek_upper",
        r"\Gamma\Delta\Theta\Lambda\Xi\Pi\Sigma\Upsilon\Phi\Psi\Omega",
        "",
    ),
    (
        "relations",
        r"a\leq b\geq c\neq d\approx e\equiv f\sim g\propto h\ll i",
        "",
    ),
    (
        "relation_aliases",
        r"a\le b\ge c\ne d",
        r"a\leq b\geq c\neq d",
    ),
    (
        "arrows",
        r"A\to B\Rightarrow C\Leftrightarrow D\mapsto E\iff F",
        r"A\to B\Rightarrow C\Leftrightarrow D\mapsto E\Longleftrightarrow F",
    ),
    (
        "sets",
        r"A\cup B\cap C\subseteq D\setminus E\in F\notin\emptyset",
        "",
    ),
    ("not_in", r"x\not\in A", r"x\notin A"),
    ("logic", r"\forall x\exists y\neg p\wedge q\vee r", ""),
    (
        "misc_symbols",
        r"\infty\partial\nabla\hbar\ell\angle\cdots\ldots\vdots\ddots\pm\mp\times\div\cdot",
        "",
    ),
    ("escaped", r"50\%\ \#1\ \$\{x\}", r"50\% \#1 \$\{x\}"),
    ("unicode_input", "α+β≤∞", r"\alpha+\beta\leq\infty"),
    // 嵌套
    (
        "nested",
        r"\frac{\sqrt{x^2+1}}{x_1^{n+1}}",
        r"\frac{\sqrt{x^{2}+1}}{x_{1}^{n+1}}",
    ),
    ("nested_deep", r"\sqrt{\frac{a}{\frac{b}{c^{2}}}}", ""),
    // 外壳、忽略的命令
    ("dollars", "$$x+1$$", "x+1"),
    ("dollar", "$x$", "x"),
    ("paren_shell", r"\(x\)", "x"),
    ("bracket_shell", r"\[x\]", "x"),
    (
        "displaystyle",
        r"\displaystyle\sum_{i} x \nonumber",
        r"\sum_{i} x",
    ),
    // 论文里常见的整条公式
    (
        "binomial_theorem",
        r"(a+b)^n=\sum_{k=0}^{n}\binom{n}{k}a^{n-k}b^{k}",
        r"(a+b)^{n}=\sum_{k=0}^{n} \binom{n}{k}a^{n-k}b^{k}",
    ),
    (
        "fourier",
        r"f(x)=\frac{a_0}{2}+\sum_{n=1}^{\infty}\left(a_n\cos\frac{n\pi x}{L}+b_n\sin\frac{n\pi x}{L}\right)",
        r"f(x)=\frac{a_{0}}{2}+\sum_{n=1}^{\infty} \left(a_{n}\cos\frac{n\pi x}{L}+b_{n}\sin\frac{n\pi x}{L}\right)",
    ),
    (
        "normal_pdf",
        r"f(x)=\frac{1}{\sigma\sqrt{2\pi}}e^{-\frac{(x-\mu)^2}{2\sigma^2}}",
        r"f(x)=\frac{1}{\sigma\sqrt{2\pi}}e^{-\frac{(x-\mu)^{2}}{2\sigma^{2}}}",
    ),
    (
        "schrodinger",
        r"i\hbar\frac{\partial}{\partial t}\Psi(\mathbf{r},t)=\hat{H}\Psi(\mathbf{r},t)",
        "",
    ),
    (
        "maxwell_gauss",
        r"\nabla\cdot\mathbf{E}=\frac{\rho}{\varepsilon_0}",
        r"\nabla\cdot\mathbf{E}=\frac{\rho}{\varepsilon_{0}}",
    ),
    (
        "maxwell_ampere",
        r"\nabla\times\mathbf{B}=\mu_0\mathbf{J}+\mu_0\varepsilon_0\frac{\partial\mathbf{E}}{\partial t}",
        r"\nabla\times\mathbf{B}=\mu_{0}\mathbf{J}+\mu_{0}\varepsilon_{0}\frac{\partial\mathbf{E}}{\partial t}",
    ),
    ("bayes", r"P(A\mid B)=\frac{P(B\mid A)P(A)}{P(B)}", ""),
    (
        "matrix_product",
        r"C_{ij}=\sum_{k=1}^{n}A_{ik}B_{kj}",
        r"C_{ij}=\sum_{k=1}^{n}{A_{ik}B_{kj}}",
    ),
    (
        "matrix_times_vector",
        r"\begin{pmatrix}a&b\\c&d\end{pmatrix}\begin{pmatrix}x\\y\end{pmatrix}=\begin{pmatrix}ax+by\\cx+dy\end{pmatrix}",
        r"\begin{pmatrix} a & b \\ c & d \end{pmatrix}\begin{pmatrix} x \\ y \end{pmatrix}=\begin{pmatrix} ax+by \\ cx+dy \end{pmatrix}",
    ),
    (
        "piecewise",
        r"|x|=\begin{cases} x, & x\geq 0 \\ -x, & x<0 \end{cases}",
        "",
    ),
    ("euler", r"e^{i\pi}+1=0", ""),
    (
        "gaussian_integral",
        r"\int_{-\infty}^{\infty}e^{-x^2}\,dx=\sqrt{\pi}",
        r"\int_{-\infty}^{\infty}{e^{-x^{2}}\,dx}=\sqrt{\pi}",
    ),
    (
        "taylor",
        r"f(x)=\sum_{n=0}^{\infty}\frac{f^{(n)}(a)}{n!}(x-a)^n",
        r"f(x)=\sum_{n=0}^{\infty} \frac{f^{(n)}(a)}{n!}(x-a)^{n}",
    ),
    (
        "variance",
        r"\operatorname{Var}(X)=E\left[(X-\mu)^2\right]",
        r"\mathrm{Var}(X)=E\left[(X-\mu)^{2}\right]",
    ),
    (
        "derivative",
        r"f'(x)=\lim_{h\to0}\frac{f(x+h)-f(x)}{h}",
        r"f'(x)=\lim_{h \to 0}\frac{f(x+h)-f(x)}{h}",
    ),
    (
        "quadratic",
        r"x=\frac{-b\pm\sqrt{b^2-4ac}}{2a}",
        r"x=\frac{-b\pm\sqrt{b^{2}-4ac}}{2a}",
    ),
    (
        "trig_identity",
        r"\sin^2\theta+\cos^2\theta=1",
        r"\sin^{2}{\theta}+\cos^{2}{\theta}=1",
    ),
    (
        "softmax",
        r"\sigma(\mathbf{z})_i=\frac{e^{z_i}}{\sum_{j=1}^{K}e^{z_j}}",
        r"\sigma(\mathbf{z})_{i}=\frac{e^{z_{i}}}{\sum_{j=1}^{K}{e^{z_{j}}}}",
    ),
    (
        "cross_entropy",
        r"\mathcal{L}(\theta)=-\frac{1}{N}\sum_{i=1}^{N}\left[y_i\log\hat{y}_i+(1-y_i)\log(1-\hat{y}_i)\right]",
        r"\mathcal{L}(\theta)=-\frac{1}{N}\sum_{i=1}^{N} \left[y_{i}\log\hat{y}_{i}+(1-y_{i})\log(1-\hat{y}_{i})\right]",
    ),
    (
        "cauchy_schwarz",
        r"\left|\langle u,v\rangle\right|\leq\|u\|\|v\|",
        "",
    ),
    ("set_builder", r"A=\{x\in\mathbb{R}\mid x>0\}", ""),
    ("interval", r"x\in[0,1)", ""),
    (
        "array_hline",
        r"\begin{array}{c|c} a & b \\ \hline c & d \end{array}",
        r"\begin{matrix} a & b \\ c & d \end{matrix}",
    ),
    (
        "cases_by_array",
        r"\left\{\begin{array}{ll} 1 & x>0\\ 0 & \text{否则}\end{array}\right.",
        r"\begin{cases} 1 & x>0 \\ 0 & \text{否则} \end{cases}",
    ),
    ("comment", "a % 注释\n + b", "a+b"),
    ("dots_alias", r"\{1,2,\dots,n\}", r"\{1,2,\ldots,n\}"),
    (
        "partial_frac",
        r"\frac{\partial^2 u}{\partial x^2}",
        r"\frac{\partial^{2}u}{\partial x^{2}}",
    ),
    (
        "ftc",
        r"\frac{d}{dx}\left[\int_a^x f(t)\,dt\right]=f(x)",
        r"\frac{d}{dx}\left[\int_{a}^{x} f(t)\,dt\right]=f(x)",
    ),
    (
        "norm_sub",
        r"\left\lVert x \right\rVert_2",
        r"\left\|x\right\|_{2}",
    ),
    ("text_sub", r"x_{\text{max}}", ""),
    (
        "chinese_note",
        r"S=\pi r^2 \quad \text{（圆面积）}",
        r"S=\pi r^{2}\quad\text{（圆面积）}",
    ),
    (
        "system_numbered",
        r"\begin{align} x+y&=1 \tag{3.1}\\ x-y&=0 \tag{3.2}\end{align}",
        r"\begin{aligned} x+y&=1 \qquad \left(3.1\right) \\ x-y&=0 \qquad \left(3.2\right) \end{aligned}",
    ),
];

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
    assert!(matches!(e, Error::BadLatex { at: 2, .. }));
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
