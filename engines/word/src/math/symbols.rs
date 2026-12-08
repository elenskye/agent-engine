//! 公式符号表（`docs/design.md` §12.2）：Unicode ↔ LaTeX 命令，读（OMML → LaTeX）和写（LaTeX → OMML）共用。
//!
//! - [`SYMBOLS`] 是普通符号，一个 Unicode 字只出现一次、给首选写法；同一条命令可以落在几个字上
//!   （`\cdot` 同时是 U+22C5 和 U+00B7，`\sim` 同时是 ∼ 和 ASCII `~`），[`char_of`] 交表里靠前的那个。
//! - [`ALIASES`] 是同一符号的另一种命令写法，只给 [`char_of`] 用。
//! - 大型运算符、重音、括号、空白、数学字母数字各有一张表：OMML 里它们的位置和属性不同，读写要分开认。
//! - `latex_of` 和 `math_alnum` 都认 ℑ、ℜ（前者交 `\Im`/`\Re`，后者交花体 I/R）；调用方先查 `latex_of`，
//!   它们是符号而不是数学字母。
//! - 几个取舍：`°` 交 `"{}^{\circ}"`（LaTeX 没有 `\degree`；前面空的 `{}` 免得接在上标后面成了双重上标）；`^` 交
//!   `\text{\^{}}`（公式里能用的写法，Word 的线性格式会把 `^` 原样存下来）、ASCII `~` 交 `\sim`；
//!   U+2212 `−` 交 ASCII `"-"`。[`space_char`] 没有 `\qquad`：它宽 2em，没有对应的单个 Unicode 空白，
//!   U+2001 EM QUAD 只有 1em，所以 `\qquad` 交 `None`、U+2001 也不进表，读写时由调用方用两个 `\quad`。

/// 字体（OMML `m:scr`；Roman 是默认）
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum Font {
    #[default]
    Roman,
    Script,
    Fraktur,
    DoubleStruck,
    SansSerif,
    Monospace,
}

/// 普通符号：(字, LaTeX 命令带反斜杠)。同一个字只出现一次（首选写法），别名放 [`ALIASES`]。
///
/// ASCII 字母数字和普通标点不在表里；要转义的 ASCII 字符（`{ } # $ % & _ \ ^ ~`）在表尾。
/// U+2061–U+2064 是不可见字符，交空串。
pub const SYMBOLS: &[(char, &str)] = &[
    // 希腊字母（小写；ο 和拉丁同形，不进表）
    ('α', r"\alpha"),
    ('β', r"\beta"),
    ('γ', r"\gamma"),
    ('δ', r"\delta"),
    ('ε', r"\varepsilon"),
    ('ζ', r"\zeta"),
    ('η', r"\eta"),
    ('θ', r"\theta"),
    ('ι', r"\iota"),
    ('κ', r"\kappa"),
    ('λ', r"\lambda"),
    ('μ', r"\mu"),
    ('ν', r"\nu"),
    ('ξ', r"\xi"),
    ('π', r"\pi"),
    ('ρ', r"\rho"),
    ('ς', r"\varsigma"),
    ('σ', r"\sigma"),
    ('τ', r"\tau"),
    ('υ', r"\upsilon"),
    ('φ', r"\varphi"),
    ('χ', r"\chi"),
    ('ψ', r"\psi"),
    ('ω', r"\omega"),
    // 希腊字母变体（照 unicode-math：φ 是 \varphi，ϕ 是 \phi）
    ('ϕ', r"\phi"),
    ('ϵ', r"\epsilon"),
    ('ϑ', r"\vartheta"),
    ('ϱ', r"\varrho"),
    ('ϖ', r"\varpi"),
    ('ϰ', r"\varkappa"),
    // 希腊大写（和拉丁同形的 Α Β Ε Ζ Η Ι Κ Μ Ν Ο Ρ Τ Χ 不进表）
    ('Γ', r"\Gamma"),
    ('Δ', r"\Delta"),
    ('Θ', r"\Theta"),
    ('Λ', r"\Lambda"),
    ('Ξ', r"\Xi"),
    ('Π', r"\Pi"),
    ('Σ', r"\Sigma"),
    ('Υ', r"\Upsilon"),
    ('Φ', r"\Phi"),
    ('Ψ', r"\Psi"),
    ('Ω', r"\Omega"),
    // 运算
    ('±', r"\pm"),
    ('∓', r"\mp"),
    ('×', r"\times"),
    ('÷', r"\div"),
    ('⋅', r"\cdot"),
    ('·', r"\cdot"),
    ('∘', r"\circ"),
    ('∙', r"\bullet"),
    ('⊕', r"\oplus"),
    ('⊗', r"\otimes"),
    ('⊙', r"\odot"),
    ('⊖', r"\ominus"),
    ('∗', r"\ast"),
    ('⋆', r"\star"),
    ('†', r"\dagger"),
    ('‡', r"\ddagger"),
    ('∖', r"\setminus"),
    ('∪', r"\cup"),
    ('∩', r"\cap"),
    ('⊔', r"\sqcup"),
    ('⊓', r"\sqcap"),
    ('∨', r"\vee"),
    ('∧', r"\wedge"),
    ('⊎', r"\uplus"),
    ('≀', r"\wr"),
    ('−', "-"),
    ('′', "'"),
    ('″', "''"),
    ('‴', "'''"),
    ('⁗', "''''"),
    // 关系
    ('≤', r"\leq"),
    ('≥', r"\geq"),
    ('≠', r"\neq"),
    ('≈', r"\approx"),
    ('≡', r"\equiv"),
    ('∼', r"\sim"),
    ('≃', r"\simeq"),
    ('≅', r"\cong"),
    ('∝', r"\propto"),
    ('≪', r"\ll"),
    ('≫', r"\gg"),
    ('≺', r"\prec"),
    ('≻', r"\succ"),
    ('⪯', r"\preceq"),
    ('⪰', r"\succeq"),
    ('⊂', r"\subset"),
    ('⊃', r"\supset"),
    ('⊆', r"\subseteq"),
    ('⊇', r"\supseteq"),
    ('⊊', r"\subsetneq"),
    ('⊋', r"\supsetneq"),
    ('∈', r"\in"),
    ('∉', r"\notin"),
    ('∋', r"\ni"),
    ('⊥', r"\perp"),
    ('∥', r"\parallel"),
    ('|', "|"),
    ('‖', r"\|"),
    ('∣', r"\mid"),
    ('⊢', r"\vdash"),
    ('⊣', r"\dashv"),
    ('⊨', r"\models"),
    ('≐', r"\doteq"),
    ('≜', r"\triangleq"),
    ('≔', r"\coloneqq"),
    ('≮', r"\nless"),
    ('≯', r"\ngtr"),
    ('≰', r"\nleq"),
    ('≱', r"\ngeq"),
    ('⩽', r"\leqslant"),
    ('⩾', r"\geqslant"),
    ('≲', r"\lesssim"),
    ('≳', r"\gtrsim"),
    ('≍', r"\asymp"),
    ('⋈', r"\bowtie"),
    // 箭头
    ('→', r"\to"),
    ('←', r"\leftarrow"),
    ('↔', r"\leftrightarrow"),
    ('⇒', r"\Rightarrow"),
    ('⇐', r"\Leftarrow"),
    ('⇔', r"\Leftrightarrow"),
    ('↦', r"\mapsto"),
    ('⟶', r"\longrightarrow"),
    ('⟵', r"\longleftarrow"),
    ('⟷', r"\longleftrightarrow"),
    ('⟹', r"\Longrightarrow"),
    ('⟸', r"\Longleftarrow"),
    ('⟺', r"\Longleftrightarrow"),
    ('↑', r"\uparrow"),
    ('↓', r"\downarrow"),
    ('↕', r"\updownarrow"),
    ('⇑', r"\Uparrow"),
    ('⇓', r"\Downarrow"),
    ('↗', r"\nearrow"),
    ('↘', r"\searrow"),
    ('↙', r"\swarrow"),
    ('↖', r"\nwarrow"),
    ('↪', r"\hookrightarrow"),
    ('↩', r"\hookleftarrow"),
    ('⇀', r"\rightharpoonup"),
    ('⇌', r"\rightleftharpoons"),
    ('⟼', r"\longmapsto"),
    // 集合、逻辑
    ('∅', r"\emptyset"),
    ('∀', r"\forall"),
    ('∃', r"\exists"),
    ('∄', r"\nexists"),
    ('¬', r"\neg"),
    ('∴', r"\therefore"),
    ('∵', r"\because"),
    ('∞', r"\infty"),
    ('∂', r"\partial"),
    ('∇', r"\nabla"),
    ('ℵ', r"\aleph"),
    ('ℏ', r"\hbar"),
    ('ℓ', r"\ell"),
    ('℘', r"\wp"),
    ('ℑ', r"\Im"),
    ('ℜ', r"\Re"),
    ('∠', r"\angle"),
    ('△', r"\triangle"),
    ('□', r"\square"),
    ('◇', r"\diamond"),
    ('⊤', r"\top"),
    ('°', r"{}^{\circ}"),
    ('∡', r"\measuredangle"),
    // 不伸缩的括号（`\bigl\langle` 这类写成普通字时用；伸缩的走 `m:d`，见 [`DELIMS`]）
    ('⟨', r"\langle"),
    ('⟩', r"\rangle"),
    ('⌊', r"\lfloor"),
    ('⌋', r"\rfloor"),
    ('⌈', r"\lceil"),
    ('⌉', r"\rceil"),
    // 划掉的关系（`\not` 后面跟关系符号读成这些；LaTeX 没有单独命令的写成 `\not\…`）
    ('∌', r"\not\ni"),
    ('⊄', r"\not\subset"),
    ('⊅', r"\not\supset"),
    ('⊈', r"\nsubseteq"),
    ('⊉', r"\nsupseteq"),
    ('≢', r"\not\equiv"),
    ('≁', r"\nsim"),
    ('≄', r"\not\simeq"),
    ('≇', r"\ncong"),
    ('≉', r"\not\approx"),
    ('∤', r"\nmid"),
    ('∦', r"\nparallel"),
    ('⊀', r"\nprec"),
    ('⊁', r"\nsucc"),
    ('⊬', r"\nvdash"),
    ('⊭', r"\nvDash"),
    ('↚', r"\nleftarrow"),
    ('↛', r"\nrightarrow"),
    ('↮', r"\nleftrightarrow"),
    ('⇍', r"\nLeftarrow"),
    ('⇏', r"\nRightarrow"),
    ('⇎', r"\nLeftrightarrow"),
    ('⊺', r"\intercal"),
    ('∁', r"\complement"),
    // 点
    ('…', r"\ldots"),
    ('⋯', r"\cdots"),
    ('⋮', r"\vdots"),
    ('⋱', r"\ddots"),
    // 杂项；大型运算符单用时也走这里（\sum 等和 nary_latex 一致）
    ('∑', r"\sum"),
    ('∏', r"\prod"),
    ('∐', r"\coprod"),
    ('∫', r"\int"),
    ('∬', r"\iint"),
    ('∭', r"\iiint"),
    ('⨌', r"\iiiint"),
    ('∮', r"\oint"),
    ('∯', r"\oiint"),
    ('∰', r"\oiiint"),
    ('⋃', r"\bigcup"),
    ('⋂', r"\bigcap"),
    ('⋁', r"\bigvee"),
    ('⋀', r"\bigwedge"),
    ('⨁', r"\bigoplus"),
    ('⨂', r"\bigotimes"),
    ('⨀', r"\bigodot"),
    ('⨄', r"\biguplus"),
    ('⨆', r"\bigsqcup"),
    ('√', r"\surd"),
    ('★', r"\bigstar"),
    ('♠', r"\spadesuit"),
    ('♣', r"\clubsuit"),
    ('♥', r"\heartsuit"),
    ('♦', r"\diamondsuit"),
    ('\u{2061}', ""),
    ('\u{2062}', ""),
    ('\u{2063}', ""),
    ('\u{2064}', ""),
    // ASCII 里要转义的（'^' 用 \text{\^{}}，'~' 用 \sim）
    ('{', r"\{"),
    ('}', r"\}"),
    ('#', r"\#"),
    ('$', r"\$"),
    ('%', r"\%"),
    ('&', r"\&"),
    ('_', r"\_"),
    ('\\', r"\backslash"),
    ('^', r"\text{\^{}}"),
    ('~', r"\sim"),
];

/// 别名命令 → 字：同一符号的另一种写法（`\le` 和 `\leq`、`\rightarrow` 和 `\to`……），只给 [`char_of`] 用。
pub const ALIASES: &[(&str, char)] = &[
    (r"\le", '≤'),
    (r"\ge", '≥'),
    (r"\ne", '≠'),
    (r"\not=", '≠'),
    (r"\rightarrow", '→'),
    (r"\gets", '←'),
    (r"\lnot", '¬'),
    (r"\land", '∧'),
    (r"\lor", '∨'),
    (r"\owns", '∋'),
    (r"\dots", '…'),
    (r"\vert", '|'),
    (r"\Vert", '‖'),
    (r"\lVert", '‖'),
    (r"\rVert", '‖'),
    (r"\lbrace", '{'),
    (r"\rbrace", '}'),
    (r"\varnothing", '∅'),
    (r"\iff", '⟺'),
    (r"\implies", '⟹'),
    (r"\impliedby", '⟸'),
    (r"\prime", '′'),
    (r"\coloneq", '≔'),
    (r"\lvert", '|'),
    (r"\rvert", '|'),
    (r"\bot", '⊥'),
    (r"\Box", '□'),
    (r"\smallsetminus", '∖'),
    (r"\dotsc", '…'),
    (r"\dotsb", '⋯'),
    (r"\dotsm", '⋯'),
    (r"\dotsi", '⋯'),
];

/// 字 → 首选 LaTeX 命令；ASCII 字母数字和普通标点不在表里，交 `None`。
pub fn latex_of(c: char) -> Option<&'static str> {
    SYMBOLS.iter().find(|(ch, _)| *ch == c).map(|(_, cmd)| *cmd)
}

/// LaTeX 命令 → 字：先查 [`SYMBOLS`] 再查 [`ALIASES`]；空命令交 `None`。
pub fn char_of(cmd: &str) -> Option<char> {
    if cmd.is_empty() {
        return None;
    }
    if let Some((c, _)) = SYMBOLS.iter().find(|(_, s)| *s == cmd) {
        return Some(*c);
    }
    ALIASES.iter().find(|(s, _)| *s == cmd).map(|(_, c)| *c)
}

/// 大型运算符（OMML `m:nary` 的 `m:chr`）：字 → LaTeX 命令。它们也都在 [`SYMBOLS`] 里。
const NARY: &[(char, &str)] = &[
    ('∑', r"\sum"),
    ('∏', r"\prod"),
    ('∐', r"\coprod"),
    ('∫', r"\int"),
    ('∬', r"\iint"),
    ('∭', r"\iiint"),
    ('⨌', r"\iiiint"),
    ('∮', r"\oint"),
    ('∯', r"\oiint"),
    ('∰', r"\oiiint"),
    ('⋃', r"\bigcup"),
    ('⋂', r"\bigcap"),
    ('⋁', r"\bigvee"),
    ('⋀', r"\bigwedge"),
    ('⨁', r"\bigoplus"),
    ('⨂', r"\bigotimes"),
    ('⨀', r"\bigodot"),
    ('⨄', r"\biguplus"),
    ('⨆', r"\bigsqcup"),
];

/// 大型运算符：字 → LaTeX 命令。
pub fn nary_latex(c: char) -> Option<&'static str> {
    NARY.iter().find(|(ch, _)| *ch == c).map(|(_, cmd)| *cmd)
}

/// 大型运算符：LaTeX 命令 → 字。
pub fn nary_char(cmd: &str) -> Option<char> {
    NARY.iter().find(|(_, s)| *s == cmd).map(|(c, _)| *c)
}

/// 重音（OMML `m:acc` 的 `m:chr`）：输入的字 → LaTeX 命令。
///
/// 每组第一个是 Word 写的组合附加符号，后面跟对应的不组合写法（`^`、`ˆ`……），都交同一个命令。
const ACCENTS: &[(char, &str)] = &[
    ('\u{0302}', r"\hat"),
    ('^', r"\hat"),
    ('\u{02C6}', r"\hat"),
    ('\u{0303}', r"\tilde"),
    ('~', r"\tilde"),
    ('\u{02DC}', r"\tilde"),
    ('\u{0307}', r"\dot"),
    ('\u{0308}', r"\ddot"),
    ('\u{20DB}', r"\dddot"),
    ('\u{0304}', r"\bar"),
    ('\u{00AF}', r"\bar"),
    ('\u{0305}', r"\overline"),
    ('\u{0306}', r"\breve"),
    ('\u{02D8}', r"\breve"),
    ('\u{030C}', r"\check"),
    ('\u{02C7}', r"\check"),
    ('\u{0301}', r"\acute"),
    ('\u{00B4}', r"\acute"),
    ('\u{0300}', r"\grave"),
    ('`', r"\grave"),
    ('\u{20D7}', r"\vec"),
    ('\u{2192}', r"\vec"),
    ('\u{20D6}', r"\overleftarrow"),
    ('\u{20E1}', r"\overleftrightarrow"),
    ('\u{030A}', r"\mathring"),
];

/// 重音：Word 写的是组合附加符号（也认对应的不组合写法）→ LaTeX 命令。
pub fn accent_latex(c: char) -> Option<&'static str> {
    ACCENTS.iter().find(|(ch, _)| *ch == c).map(|(_, cmd)| *cmd)
}

/// 重音：LaTeX 命令 → Word 用的组合附加符号；`\widehat`、`\widetilde` 也认。
pub fn accent_char(cmd: &str) -> Option<char> {
    match cmd {
        r"\widehat" => Some('\u{0302}'),
        r"\widetilde" => Some('\u{0303}'),
        _ => ACCENTS.iter().find(|(_, s)| *s == cmd).map(|(c, _)| *c),
    }
}

/// 括号（OMML `m:d` 的 begChr/endChr/sepChr）：LaTeX 里 `\left` 后面跟的写法。
///
/// 尖括号两种码位都认，写的时候首选 U+27E8/U+27E9。
const DELIMS: &[(char, &str)] = &[
    ('(', "("),
    (')', ")"),
    ('[', "["),
    (']', "]"),
    ('{', r"\{"),
    ('}', r"\}"),
    ('|', "|"),
    ('‖', r"\|"),
    ('⟨', r"\langle"),
    ('⟩', r"\rangle"),
    ('〈', r"\langle"),
    ('〉', r"\rangle"),
    ('⌊', r"\lfloor"),
    ('⌋', r"\rfloor"),
    ('⌈', r"\lceil"),
    ('⌉', r"\rceil"),
    ('/', "/"),
    ('\\', r"\backslash"),
    ('⟦', r"\llbracket"),
    ('⟧', r"\rrbracket"),
    ('↑', r"\uparrow"),
    ('↓', r"\downarrow"),
];

/// 括号：字 → LaTeX 里 `\left` 后面的写法。
pub fn delim_latex(c: char) -> Option<&'static str> {
    DELIMS.iter().find(|(ch, _)| *ch == c).map(|(_, cmd)| *cmd)
}

/// 括号：LaTeX 写法 → 字。`\lbrace` 这类等价命令也认；`\langle` 交 U+27E8（不交 U+2329）。
pub fn delim_char(s: &str) -> Option<char> {
    if let Some((c, _)) = DELIMS.iter().find(|(_, cmd)| *cmd == s) {
        return Some(*c);
    }
    match s {
        "{" => Some('{'),
        "}" => Some('}'),
        r"\lbrace" => Some('{'),
        r"\rbrace" => Some('}'),
        r"\lbrack" => Some('['),
        r"\rbrack" => Some(']'),
        r"\lparen" => Some('('),
        r"\rparen" => Some(')'),
        r"\vert" => Some('|'),
        r"\Vert" | r"\lVert" | r"\rVert" => Some('‖'),
        _ => None,
    }
}

/// LaTeX 自带的函数名（`\sin` 这类）：名字 → 命令；不是自带的交 `None`，调用方写 `\operatorname{…}`。
const OPERATORS: &[(&str, &str)] = &[
    ("arccos", r"\arccos"),
    ("arcsin", r"\arcsin"),
    ("arctan", r"\arctan"),
    ("arg", r"\arg"),
    ("cos", r"\cos"),
    ("cosh", r"\cosh"),
    ("cot", r"\cot"),
    ("coth", r"\coth"),
    ("csc", r"\csc"),
    ("deg", r"\deg"),
    ("det", r"\det"),
    ("dim", r"\dim"),
    ("exp", r"\exp"),
    ("gcd", r"\gcd"),
    ("hom", r"\hom"),
    ("inf", r"\inf"),
    ("ker", r"\ker"),
    ("lg", r"\lg"),
    ("lim", r"\lim"),
    ("liminf", r"\liminf"),
    ("limsup", r"\limsup"),
    ("ln", r"\ln"),
    ("log", r"\log"),
    ("max", r"\max"),
    ("min", r"\min"),
    ("Pr", r"\Pr"),
    ("sec", r"\sec"),
    ("sin", r"\sin"),
    ("sinh", r"\sinh"),
    ("sup", r"\sup"),
    ("tan", r"\tan"),
    ("tanh", r"\tanh"),
];

/// LaTeX 自带的函数名：名字 → 命令（`"sin"` → `\sin`）；`"lim inf"` 这种带空格的不认。
pub fn operator_name(name: &str) -> Option<&'static str> {
    OPERATORS
        .iter()
        .find(|(n, _)| *n == name)
        .map(|(_, cmd)| *cmd)
}

/// 数学字母数字区的一个连续区间：`start` 起按码位顺序对应 `base` 里的字，洞位写 `'\0'`。
struct AlnumRange {
    start: u32,
    base: &'static str,
    font: Font,
    bold: bool,
    italic: bool,
}

/// 希腊数学字母的基准字，按 U+1D6A8 起的码位顺序：
/// 25 个大写（含 Θ 和 ϴ）、∇、25 个小写（含 ς）、∂、6 个变体（ϵ ϑ ϰ ϕ ϱ ϖ）。
const GREEK_BASE: &str = "ΑΒΓΔΕΖΗΘΙΚΛΜΝΞΟΠΡϴΣΤΥΦΧΨΩ∇αβγδεζηθικλμνξοπρςστυφχψω∂ϵϑϰϕϱϖ";

/// U+1D400–U+1D7FF 里成片的区间；洞位（Unicode 未分配）在 `base` 里写 `'\0'`。
const ALNUM_RANGES: &[AlnumRange] = &[
    AlnumRange {
        start: 0x1D400,
        base: "ABCDEFGHIJKLMNOPQRSTUVWXYZ",
        font: Font::Roman,
        bold: true,
        italic: false,
    },
    AlnumRange {
        start: 0x1D41A,
        base: "abcdefghijklmnopqrstuvwxyz",
        font: Font::Roman,
        bold: true,
        italic: false,
    },
    AlnumRange {
        start: 0x1D434,
        base: "ABCDEFGHIJKLMNOPQRSTUVWXYZ",
        font: Font::Roman,
        bold: false,
        italic: true,
    },
    AlnumRange {
        start: 0x1D44E,
        base: "abcdefg\0ijklmnopqrstuvwxyz",
        font: Font::Roman,
        bold: false,
        italic: true,
    },
    AlnumRange {
        start: 0x1D468,
        base: "ABCDEFGHIJKLMNOPQRSTUVWXYZ",
        font: Font::Roman,
        bold: true,
        italic: true,
    },
    AlnumRange {
        start: 0x1D482,
        base: "abcdefghijklmnopqrstuvwxyz",
        font: Font::Roman,
        bold: true,
        italic: true,
    },
    AlnumRange {
        start: 0x1D49C,
        base: "A\0CD\0\0G\0\0JK\0\0NOPQ\0STUVWXYZ",
        font: Font::Script,
        bold: false,
        italic: false,
    },
    AlnumRange {
        start: 0x1D4B6,
        base: "abcd\0f\0hijklmn\0pqrstuvwxyz",
        font: Font::Script,
        bold: false,
        italic: false,
    },
    AlnumRange {
        start: 0x1D4D0,
        base: "ABCDEFGHIJKLMNOPQRSTUVWXYZ",
        font: Font::Script,
        bold: true,
        italic: false,
    },
    AlnumRange {
        start: 0x1D4EA,
        base: "abcdefghijklmnopqrstuvwxyz",
        font: Font::Script,
        bold: true,
        italic: false,
    },
    AlnumRange {
        start: 0x1D504,
        base: "AB\0DEFG\0\0JKLMNOPQ\0STUVWXY\0",
        font: Font::Fraktur,
        bold: false,
        italic: false,
    },
    AlnumRange {
        start: 0x1D51E,
        base: "abcdefghijklmnopqrstuvwxyz",
        font: Font::Fraktur,
        bold: false,
        italic: false,
    },
    AlnumRange {
        start: 0x1D56C,
        base: "ABCDEFGHIJKLMNOPQRSTUVWXYZ",
        font: Font::Fraktur,
        bold: true,
        italic: false,
    },
    AlnumRange {
        start: 0x1D586,
        base: "abcdefghijklmnopqrstuvwxyz",
        font: Font::Fraktur,
        bold: true,
        italic: false,
    },
    AlnumRange {
        start: 0x1D538,
        base: "AB\0DEFG\0IJKLM\0O\0\0\0STUVWXY\0",
        font: Font::DoubleStruck,
        bold: false,
        italic: false,
    },
    AlnumRange {
        start: 0x1D552,
        base: "abcdefghijklmnopqrstuvwxyz",
        font: Font::DoubleStruck,
        bold: false,
        italic: false,
    },
    AlnumRange {
        start: 0x1D5A0,
        base: "ABCDEFGHIJKLMNOPQRSTUVWXYZ",
        font: Font::SansSerif,
        bold: false,
        italic: false,
    },
    AlnumRange {
        start: 0x1D5BA,
        base: "abcdefghijklmnopqrstuvwxyz",
        font: Font::SansSerif,
        bold: false,
        italic: false,
    },
    AlnumRange {
        start: 0x1D5D4,
        base: "ABCDEFGHIJKLMNOPQRSTUVWXYZ",
        font: Font::SansSerif,
        bold: true,
        italic: false,
    },
    AlnumRange {
        start: 0x1D5EE,
        base: "abcdefghijklmnopqrstuvwxyz",
        font: Font::SansSerif,
        bold: true,
        italic: false,
    },
    AlnumRange {
        start: 0x1D608,
        base: "ABCDEFGHIJKLMNOPQRSTUVWXYZ",
        font: Font::SansSerif,
        bold: false,
        italic: true,
    },
    AlnumRange {
        start: 0x1D622,
        base: "abcdefghijklmnopqrstuvwxyz",
        font: Font::SansSerif,
        bold: false,
        italic: true,
    },
    AlnumRange {
        start: 0x1D63C,
        base: "ABCDEFGHIJKLMNOPQRSTUVWXYZ",
        font: Font::SansSerif,
        bold: true,
        italic: true,
    },
    AlnumRange {
        start: 0x1D656,
        base: "abcdefghijklmnopqrstuvwxyz",
        font: Font::SansSerif,
        bold: true,
        italic: true,
    },
    AlnumRange {
        start: 0x1D670,
        base: "ABCDEFGHIJKLMNOPQRSTUVWXYZ",
        font: Font::Monospace,
        bold: false,
        italic: false,
    },
    AlnumRange {
        start: 0x1D68A,
        base: "abcdefghijklmnopqrstuvwxyz",
        font: Font::Monospace,
        bold: false,
        italic: false,
    },
    AlnumRange {
        start: 0x1D6A8,
        base: GREEK_BASE,
        font: Font::Roman,
        bold: true,
        italic: false,
    },
    AlnumRange {
        start: 0x1D6E2,
        base: GREEK_BASE,
        font: Font::Roman,
        bold: false,
        italic: true,
    },
    AlnumRange {
        start: 0x1D71C,
        base: GREEK_BASE,
        font: Font::Roman,
        bold: true,
        italic: true,
    },
    AlnumRange {
        start: 0x1D756,
        base: GREEK_BASE,
        font: Font::SansSerif,
        bold: true,
        italic: false,
    },
    AlnumRange {
        start: 0x1D790,
        base: GREEK_BASE,
        font: Font::SansSerif,
        bold: true,
        italic: true,
    },
    AlnumRange {
        start: 0x1D7CA,
        base: "Ϝϝ",
        font: Font::Roman,
        bold: true,
        italic: false,
    },
    AlnumRange {
        start: 0x1D7CE,
        base: "0123456789",
        font: Font::Roman,
        bold: true,
        italic: false,
    },
    AlnumRange {
        start: 0x1D7D8,
        base: "0123456789",
        font: Font::DoubleStruck,
        bold: false,
        italic: false,
    },
    AlnumRange {
        start: 0x1D7E2,
        base: "0123456789",
        font: Font::SansSerif,
        bold: false,
        italic: false,
    },
    AlnumRange {
        start: 0x1D7EC,
        base: "0123456789",
        font: Font::SansSerif,
        bold: true,
        italic: false,
    },
    AlnumRange {
        start: 0x1D7F6,
        base: "0123456789",
        font: Font::Monospace,
        bold: false,
        italic: false,
    },
];

/// 单个字：数学字母数字区的字（BMP 里的洞位，或斜体 ı/ȷ）→ 原来的字和样式。
struct AlnumSingle {
    ch: char,
    base: char,
    font: Font,
    bold: bool,
    italic: bool,
}

/// BMP 里的「洞」：本来该在 U+1D400–U+1D7FF 里，因为编码早而有自己的码位；另收斜体 ı、ȷ。
const ALNUM_SINGLES: &[AlnumSingle] = &[
    AlnumSingle {
        ch: 'ℂ',
        base: 'C',
        font: Font::DoubleStruck,
        bold: false,
        italic: false,
    },
    AlnumSingle {
        ch: 'ℍ',
        base: 'H',
        font: Font::DoubleStruck,
        bold: false,
        italic: false,
    },
    AlnumSingle {
        ch: 'ℕ',
        base: 'N',
        font: Font::DoubleStruck,
        bold: false,
        italic: false,
    },
    AlnumSingle {
        ch: 'ℙ',
        base: 'P',
        font: Font::DoubleStruck,
        bold: false,
        italic: false,
    },
    AlnumSingle {
        ch: 'ℚ',
        base: 'Q',
        font: Font::DoubleStruck,
        bold: false,
        italic: false,
    },
    AlnumSingle {
        ch: 'ℝ',
        base: 'R',
        font: Font::DoubleStruck,
        bold: false,
        italic: false,
    },
    AlnumSingle {
        ch: 'ℤ',
        base: 'Z',
        font: Font::DoubleStruck,
        bold: false,
        italic: false,
    },
    AlnumSingle {
        ch: 'ℬ',
        base: 'B',
        font: Font::Script,
        bold: false,
        italic: false,
    },
    AlnumSingle {
        ch: 'ℰ',
        base: 'E',
        font: Font::Script,
        bold: false,
        italic: false,
    },
    AlnumSingle {
        ch: 'ℱ',
        base: 'F',
        font: Font::Script,
        bold: false,
        italic: false,
    },
    AlnumSingle {
        ch: 'ℋ',
        base: 'H',
        font: Font::Script,
        bold: false,
        italic: false,
    },
    AlnumSingle {
        ch: 'ℐ',
        base: 'I',
        font: Font::Script,
        bold: false,
        italic: false,
    },
    AlnumSingle {
        ch: 'ℒ',
        base: 'L',
        font: Font::Script,
        bold: false,
        italic: false,
    },
    AlnumSingle {
        ch: 'ℳ',
        base: 'M',
        font: Font::Script,
        bold: false,
        italic: false,
    },
    AlnumSingle {
        ch: 'ℛ',
        base: 'R',
        font: Font::Script,
        bold: false,
        italic: false,
    },
    AlnumSingle {
        ch: 'ℯ',
        base: 'e',
        font: Font::Script,
        bold: false,
        italic: false,
    },
    AlnumSingle {
        ch: 'ℊ',
        base: 'g',
        font: Font::Script,
        bold: false,
        italic: false,
    },
    AlnumSingle {
        ch: 'ℴ',
        base: 'o',
        font: Font::Script,
        bold: false,
        italic: false,
    },
    AlnumSingle {
        ch: 'ℭ',
        base: 'C',
        font: Font::Fraktur,
        bold: false,
        italic: false,
    },
    AlnumSingle {
        ch: 'ℌ',
        base: 'H',
        font: Font::Fraktur,
        bold: false,
        italic: false,
    },
    AlnumSingle {
        ch: 'ℑ',
        base: 'I',
        font: Font::Fraktur,
        bold: false,
        italic: false,
    },
    AlnumSingle {
        ch: 'ℜ',
        base: 'R',
        font: Font::Fraktur,
        bold: false,
        italic: false,
    },
    AlnumSingle {
        ch: 'ℨ',
        base: 'Z',
        font: Font::Fraktur,
        bold: false,
        italic: false,
    },
    AlnumSingle {
        ch: 'ℎ',
        base: 'h',
        font: Font::Roman,
        bold: false,
        italic: true,
    },
    AlnumSingle {
        ch: '\u{1D6A4}',
        base: 'ı',
        font: Font::Roman,
        bold: false,
        italic: true,
    },
    AlnumSingle {
        ch: '\u{1D6A5}',
        base: 'ȷ',
        font: Font::Roman,
        bold: false,
        italic: true,
    },
];

/// 数学字母数字区的字 → (原来的字, 字体, 粗, 斜)；保留区交 `None`。
///
/// 例：`'𝑥'` → `('x', Roman, false, true)`，`'ℝ'` → `('R', DoubleStruck, false, false)`，
/// `'ℎ'` → `('h', Roman, false, true)`，`'𝛼'` → `('α', Roman, false, true)`。
pub fn math_alnum(c: char) -> Option<(char, Font, bool, bool)> {
    if let Some(s) = ALNUM_SINGLES.iter().find(|s| s.ch == c) {
        return Some((s.base, s.font, s.bold, s.italic));
    }
    let cp = c as u32;
    for r in ALNUM_RANGES {
        if cp < r.start {
            continue;
        }
        if let Some(base) = r.base.chars().nth((cp - r.start) as usize) {
            return (base != '\0').then_some((base, r.font, r.bold, r.italic));
        }
    }
    None
}

/// 字和样式 → 数学字母数字区的那个字；Unicode 没有的样式组合交 `None`（如 Script 没有斜体）。
///
/// 例：`styled('x', Roman, true, false)` → `'𝐱'`，`styled('R', DoubleStruck, false, false)` → `'ℝ'`。
pub fn styled(c: char, font: Font, bold: bool, italic: bool) -> Option<char> {
    if c == '\0' {
        return None;
    }
    if let Some(s) = ALNUM_SINGLES
        .iter()
        .find(|s| s.base == c && s.font == font && s.bold == bold && s.italic == italic)
    {
        return Some(s.ch);
    }
    for r in ALNUM_RANGES {
        if r.font != font || r.bold != bold || r.italic != italic {
            continue;
        }
        if let Some(offset) = r.base.chars().position(|b| b == c) {
            return char::from_u32(r.start + offset as u32);
        }
    }
    None
}

/// 空白字符 → LaTeX 写法。
///
/// U+2005 和 U+205F 都交 `\:`，`space_char` 交回首选的 U+205F。`\qquad` 是 2em，没有对应的
/// 单个字符（U+2001 EM QUAD 只有 1em），所以它不回表。
const SPACES: &[(char, &str)] = &[
    ('\u{2009}', r"\,"),
    ('\u{205F}', r"\:"),
    ('\u{2005}', r"\:"),
    ('\u{2004}', r"\;"),
    ('\u{2002}', r"\enspace"),
    ('\u{2003}', r"\quad"),
    ('\u{00A0}', "~"),
    ('\u{200B}', ""),
];

/// 空白：字 → LaTeX 写法（U+2009 `\,`、U+205F `\:`、U+2004 `\;`、U+2002 `\enspace`、U+2003 `\quad`、
/// U+00A0 `~`、U+200B 空串）。
pub fn space_latex(c: char) -> Option<&'static str> {
    SPACES.iter().find(|(ch, _)| *ch == c).map(|(_, cmd)| *cmd)
}

/// 空白：LaTeX 写法 → 字；`\:` 交 U+205F，`\qquad` 交 `None`（见 [`SPACES`] 的说明）。
pub fn space_char(cmd: &str) -> Option<char> {
    if cmd.is_empty() {
        return Some('\u{200B}');
    }
    SPACES.iter().find(|(_, s)| *s == cmd).map(|(c, _)| *c)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::{HashMap, HashSet};

    #[test]
    fn symbols_unique() {
        let mut seen = HashSet::new();
        for (c, _) in SYMBOLS {
            assert!(seen.insert(*c), "字 {c} 在 SYMBOLS 里出现了两次");
        }
    }

    #[test]
    fn symbols_roundtrip() {
        let mut first: HashMap<&str, char> = HashMap::new();
        for (c, cmd) in SYMBOLS {
            assert_eq!(latex_of(*c), Some(*cmd), "latex_of({c})");
            if cmd.is_empty() {
                // 不可见字符：latex_of 交空串，char_of 不认空串
                assert_eq!(char_of(cmd), None);
                continue;
            }
            let head = *first.entry(*cmd).or_insert(*c);
            if head == *c {
                assert_eq!(char_of(cmd), Some(*c), "命令 {cmd} 往返失败");
            }
        }
        // 命令被两个字共用时，char_of 交表里靠前的那个
        assert_eq!(char_of(r"\cdot"), Some('⋅'));
        assert_eq!(char_of(r"\sim"), Some('∼'));
        // '−' → "-" 只往一个方向用，char_of("-") 认不认都行
        assert_eq!(latex_of('−'), Some("-"));
    }

    #[test]
    fn plain_chars_not_in_table() {
        for c in "aZ09.,;:!?+-*/=()[]<>@\"'".chars() {
            assert_eq!(latex_of(c), None, "{c}");
        }
        assert_eq!(latex_of('α'), Some(r"\alpha"));
        assert_eq!(char_of(r"\alpha"), Some('α'));
        assert_eq!(char_of(r"\nope"), None);
        assert_eq!(char_of(""), None);
    }

    #[test]
    fn aliases_point_to_symbols() {
        for (cmd, c) in ALIASES {
            assert!(
                SYMBOLS.iter().any(|(s, _)| s == c),
                "别名 {cmd} 的字 {c} 不在 SYMBOLS 里"
            );
            assert_eq!(char_of(cmd), Some(*c), "别名 {cmd}");
            assert!(
                !SYMBOLS.iter().any(|(_, s)| s == cmd),
                "别名 {cmd} 和 SYMBOLS 的命令重名"
            );
        }
    }

    #[test]
    fn nary_roundtrip() {
        for (c, cmd) in NARY {
            assert_eq!(nary_latex(*c), Some(*cmd));
            assert_eq!(nary_char(cmd), Some(*c));
            // 大型运算符也进 SYMBOLS，行内单独出现时用
            assert_eq!(latex_of(*c), Some(*cmd));
        }
        assert_eq!(nary_char(r"\int"), Some('∫'));
        assert_eq!(nary_latex('x'), None);
    }

    #[test]
    fn accents_roundtrip() {
        let combining = [
            '\u{0302}', '\u{0303}', '\u{0307}', '\u{0308}', '\u{20DB}', '\u{0304}', '\u{0305}',
            '\u{0306}', '\u{030C}', '\u{0301}', '\u{0300}', '\u{20D7}', '\u{20D6}', '\u{20E1}',
            '\u{030A}',
        ];
        for c in combining {
            let cmd = accent_latex(c).unwrap_or_else(|| panic!("{c:?} 没有命令"));
            assert_eq!(accent_char(cmd), Some(c), "{cmd}");
        }
        assert_eq!(accent_latex('^'), Some(r"\hat"));
        assert_eq!(accent_latex('\u{02C6}'), Some(r"\hat"));
        assert_eq!(accent_latex('~'), Some(r"\tilde"));
        assert_eq!(accent_latex('→'), Some(r"\vec"));
        assert_eq!(accent_char(r"\widehat"), Some('\u{0302}'));
        assert_eq!(accent_char(r"\widetilde"), Some('\u{0303}'));
        assert_eq!(accent_latex('x'), None);
        assert_eq!(accent_char(r"\nope"), None);
    }

    #[test]
    fn delimiters_roundtrip() {
        for (c, cmd) in DELIMS {
            let back = delim_char(cmd).unwrap_or_else(|| panic!("{cmd} 没有字"));
            match c {
                '〈' => assert_eq!(back, '⟨'),
                '〉' => assert_eq!(back, '⟩'),
                _ => assert_eq!(back, *c, "{cmd}"),
            }
        }
        assert_eq!(delim_char(r"\lbrace"), Some('{'));
        assert_eq!(delim_char(r"\rbrace"), Some('}'));
        assert_eq!(delim_char(r"\Vert"), Some('‖'));
        assert_eq!(delim_char(r"\vert"), Some('|'));
        assert_eq!(delim_char("|"), Some('|'));
        assert_eq!(delim_char("("), Some('('));
        assert_eq!(delim_char("{"), Some('{'));
        assert_eq!(delim_char(r"\langle"), Some('⟨'));
        assert_eq!(delim_latex('{'), Some(r"\{"));
        assert_eq!(delim_latex('‖'), Some(r"\|"));
        assert_eq!(delim_latex('x'), None);
    }

    #[test]
    fn spaces_roundtrip() {
        for (c, cmd) in SPACES {
            assert_eq!(space_latex(*c), Some(*cmd));
            if *c == '\u{2005}' {
                continue; // \: 的首选是 U+205F
            }
            assert_eq!(space_char(cmd), Some(*c), "{cmd}");
        }
        assert_eq!(space_char(r"\:"), Some('\u{205F}'));
        assert_eq!(space_char(r"\qquad"), None);
        assert_eq!(space_latex('\u{2001}'), None);
        assert_eq!(space_latex(' '), None);
        assert_eq!(space_char(""), Some('\u{200B}'));
    }

    #[test]
    fn operator_names() {
        assert_eq!(operator_name("sin"), Some(r"\sin"));
        assert_eq!(operator_name("liminf"), Some(r"\liminf"));
        assert_eq!(operator_name("limsup"), Some(r"\limsup"));
        assert_eq!(operator_name("Pr"), Some(r"\Pr"));
        assert_eq!(operator_name("foo"), None);
        assert_eq!(operator_name("lim inf"), None);
        assert_eq!(operator_name("Sin"), None);
        for (name, cmd) in OPERATORS {
            assert_eq!(operator_name(name), Some(*cmd));
        }
    }

    #[test]
    fn math_alnum_examples() {
        assert_eq!(
            math_alnum('\u{1D465}'),
            Some(('x', Font::Roman, false, true))
        );
        assert_eq!(
            math_alnum('\u{1D431}'),
            Some(('x', Font::Roman, true, false))
        );
        assert_eq!(
            math_alnum('\u{1D499}'),
            Some(('x', Font::Roman, true, true))
        );
        assert_eq!(
            math_alnum('ℝ'),
            Some(('R', Font::DoubleStruck, false, false))
        );
        assert_eq!(math_alnum('ℎ'), Some(('h', Font::Roman, false, true)));
        assert_eq!(
            math_alnum('\u{1D4D5}'),
            Some(('F', Font::Script, true, false))
        );
        assert_eq!(
            math_alnum('\u{1D509}'),
            Some(('F', Font::Fraktur, false, false))
        );
        assert_eq!(math_alnum('𝖠'), Some(('A', Font::SansSerif, false, false)));
        assert_eq!(
            math_alnum('\u{1D6A1}'),
            Some(('x', Font::Monospace, false, false))
        );
        assert_eq!(math_alnum('𝛼'), Some(('α', Font::Roman, false, true)));
        assert_eq!(math_alnum('𝛂'), Some(('α', Font::Roman, true, false)));
        assert_eq!(math_alnum('𝟏'), Some(('1', Font::Roman, true, false)));
        assert_eq!(
            math_alnum('𝟙'),
            Some(('1', Font::DoubleStruck, false, false))
        );
        // 变体交原来的变体字
        assert_eq!(
            math_alnum('\u{1D717}'),
            Some(('ϑ', Font::Roman, false, true))
        );
        assert_eq!(
            math_alnum('\u{1D6B9}'),
            Some(('ϴ', Font::Roman, true, false))
        );
        // 斜体 ı、ȷ
        assert_eq!(
            math_alnum('\u{1D6A4}'),
            Some(('ı', Font::Roman, false, true))
        );
        assert_eq!(
            math_alnum('\u{1D6A5}'),
            Some(('ȷ', Font::Roman, false, true))
        );
        // 保留区
        assert_eq!(math_alnum('\u{1D455}'), None);
        assert_eq!(math_alnum('\u{1D506}'), None);
        assert_eq!(math_alnum('x'), None);
    }

    #[test]
    fn styled_examples() {
        assert_eq!(styled('x', Font::Roman, false, true), Some('𝑥'));
        assert_eq!(styled('x', Font::Roman, true, false), Some('𝐱'));
        assert_eq!(styled('x', Font::Roman, true, true), Some('𝒙'));
        assert_eq!(styled('R', Font::DoubleStruck, false, false), Some('ℝ'));
        assert_eq!(styled('h', Font::Roman, false, true), Some('ℎ'));
        assert_eq!(styled('F', Font::Script, true, false), Some('𝓕'));
        assert_eq!(styled('F', Font::Fraktur, false, false), Some('𝔉'));
        assert_eq!(styled('A', Font::SansSerif, false, false), Some('𝖠'));
        assert_eq!(styled('x', Font::Monospace, false, false), Some('𝚡'));
        assert_eq!(styled('α', Font::Roman, false, true), Some('𝛼'));
        assert_eq!(styled('α', Font::Roman, true, false), Some('𝛂'));
        assert_eq!(styled('1', Font::Roman, true, false), Some('𝟏'));
        assert_eq!(styled('1', Font::DoubleStruck, false, false), Some('𝟙'));
        assert_eq!(styled('ı', Font::Roman, false, true), Some('𝚤'));
        assert_eq!(styled('x', Font::Script, false, true), None);
        assert_eq!(styled('\0', Font::Roman, false, true), None);
    }

    #[test]
    fn math_alnum_block_roundtrip() {
        const BMP: &[char] = &[
            'ℂ', 'ℍ', 'ℕ', 'ℙ', 'ℚ', 'ℝ', 'ℤ', 'ℬ', 'ℰ', 'ℱ', 'ℋ', 'ℐ', 'ℒ', 'ℳ', 'ℛ', 'ℯ', 'ℊ',
            'ℴ', 'ℭ', 'ℌ', 'ℑ', 'ℜ', 'ℨ', 'ℎ',
        ];
        let mut n = 0;
        for cp in 0x1D400..=0x1D7FFu32 {
            let c = char::from_u32(cp).expect("码位");
            if let Some((base, font, bold, italic)) = math_alnum(c) {
                n += 1;
                let back =
                    styled(base, font, bold, italic).unwrap_or_else(|| panic!("{cp:#x} 反不回去"));
                assert!(
                    back == c || BMP.contains(&back),
                    "{cp:#x} → {base} {font:?} {bold} {italic} → {:#x}",
                    back as u32
                );
            }
        }
        // U+1D400–U+1D7FF 里 Unicode 已分配 996 个，洞位都不认
        assert_eq!(n, 996);
    }
}
