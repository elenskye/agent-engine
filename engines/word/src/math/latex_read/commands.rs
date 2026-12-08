//! 命令（`\frac`、`\left`、`\text`、函数名、大型运算符……）读成东西。

use super::*;

impl Parser {
    pub(super) fn command(&mut self, name: &str, at: usize) -> Res<Prim> {
        let full = format!("\\{name}");
        if IGNORED.contains(&name) {
            return Ok(Prim::Nothing);
        }
        if let Some(c) = symbols::space_char(&full) {
            return Ok(Prim::one(self.run(c)));
        }
        if let Some(op) = symbols::nary_char(&full) {
            return Ok(Prim::Nary(op));
        }
        if symbols::operator_name(name).is_some() {
            return Ok(Prim::Name {
                name: name.to_string(),
                limits: LIMITS.contains(&name),
            });
        }
        if let Some(style) = font_style(name) {
            let saved = self.style.replace(style);
            let row = self.required(at, &full);
            self.style = saved;
            return Ok(Prim::Nodes {
                nodes: row?,
                kind: Kind::Styled,
            });
        }
        if BIGS.contains(&name) {
            let (tok, _, next) = self.lex()?;
            let Some(d) = delim_of(&tok) else {
                return err(at, format!("{full} 后面不是认得的括号"));
            };
            self.pos = next;
            return Ok(match d {
                Some(c) => Prim::one(self.run(c)),
                None => Prim::Nothing,
            });
        }
        let node = match name {
            " " | "\n" | "\t" => self.run(' '),
            ">" | "medspace" => self.run('\u{205F}'),
            "thinspace" => self.run('\u{2009}'),
            "thickspace" => self.run('\u{2004}'),
            "qquad" => {
                return Ok(Prim::Nodes {
                    nodes: vec![self.run('\u{2003}'), self.run('\u{2003}')],
                    kind: Kind::Qquad,
                });
            }
            "colon" => self.run(':'),
            "lt" => self.run('<'),
            "gt" => self.run('>'),
            "lbrack" => self.run('['),
            "rbrack" => self.run(']'),
            "lparen" => self.run('('),
            "rparen" => self.run(')'),
            "not" => self.not(at)?,
            "bmod" | "mod" => {
                // 两边各一个 `\;`：Word 不给正体字加间距，不加就挤成「amodb」
                return Ok(Prim::Nodes {
                    nodes: vec![
                        self.run('\u{2004}'),
                        Node::Run {
                            text: "mod".into(),
                            style: PLAIN,
                        },
                        self.run('\u{2004}'),
                    ],
                    kind: Kind::Plain,
                });
            }
            "pmod" => {
                // ` (mod n)`：`\;`、括号、正体的 mod、细空、n
                let n = self.required(at, &full)?;
                let mut nodes = vec![
                    self.run('\u{2004}'),
                    self.run('('),
                    Node::Run {
                        text: "mod".into(),
                        style: PLAIN,
                    },
                    self.run('\u{2009}'),
                ];
                nodes.extend(n);
                nodes.push(self.run(')'));
                return Ok(Prim::Nodes {
                    nodes,
                    kind: Kind::Plain,
                });
            }
            "substack" => {
                let rows = self.substack(at)?;
                Node::Lines { rows }
            }
            "label" => {
                self.text_arg(at, "\\label")?;
                return Ok(Prim::Nothing);
            }
            "operatorname" => {
                let limits = self.eat(&Tok::Ch('*'))?;
                let text = self.text_arg(at, "\\operatorname")?;
                let name: String = text.chars().filter(|c| !c.is_whitespace()).collect();
                if name.is_empty() {
                    return err(at, "\\operatorname 的参数是空的");
                }
                if !name.chars().all(|c| c.is_ascii_alphabetic()) {
                    return err(at, "\\operatorname 里只能写字母");
                }
                return Ok(Prim::Name { name, limits });
            }
            "frac" | "dfrac" | "tfrac" | "cfrac" | "sfrac" => {
                let num = self.required(at, &full)?;
                let den = self.required(at, &full)?;
                let kind = if name == "sfrac" {
                    FracKind::Skewed
                } else {
                    FracKind::Bar
                };
                Node::Frac { kind, num, den }
            }
            "binom" | "dbinom" | "tbinom" => {
                let num = self.required(at, &full)?;
                let den = self.required(at, &full)?;
                Node::Delim {
                    open: Some('('),
                    close: Some(')'),
                    sep: '|',
                    items: vec![vec![Node::Frac {
                        kind: FracKind::NoBar,
                        num,
                        den,
                    }]],
                }
            }
            "genfrac" => self.genfrac(at)?,
            "sqrt" => {
                let mut degree = None;
                if self.eat(&Tok::Ch('['))? {
                    let (items, term, _) = self.deeper(at, |p| {
                        p.row(Stops {
                            bracket: true,
                            ..Stops::default()
                        })
                    })?;
                    if term != Term::Bracket {
                        return err(at, "\\sqrt[ 缺 ]");
                    }
                    let d = finish(items);
                    degree = (!d.is_empty()).then_some(d);
                }
                Node::Root {
                    degree,
                    body: self.required(at, &full)?,
                }
            }
            "overline" | "underline" => Node::Bar {
                top: name == "overline",
                body: self.required(at, &full)?,
            },
            "overbrace" | "underbrace" => {
                let top = name == "overbrace";
                let body = self.required(at, &full)?;
                let chr = if top { '\u{23DE}' } else { '\u{23DF}' };
                return Ok(Prim::Brace {
                    node: Node::Group { chr, top, body },
                    top,
                });
            }
            "overrightarrow" | "overleftarrow" | "overleftrightarrow" | "underrightarrow"
            | "underleftarrow" => {
                let chr = if name.ends_with("leftrightarrow") {
                    '↔'
                } else if name.ends_with("rightarrow") {
                    '→'
                } else {
                    '←'
                };
                Node::Group {
                    chr,
                    top: name.starts_with("over"),
                    body: self.required(at, &full)?,
                }
            }
            "overset" | "stackrel" | "underset" => {
                let lim = self.required(at, &full)?;
                let body = self.required(at, &full)?;
                if name == "underset" {
                    Node::Under { body, lim }
                } else {
                    Node::Over { body, lim }
                }
            }
            "boxed" => Node::Boxed(self.required(at, &full)?),
            "phantom" => Node::Phantom(self.required(at, &full)?),
            "hphantom" | "vphantom" => {
                return err(
                    at,
                    format!(
                        "不认的命令 {full}：Word 公式只有占整块的 \\phantom，没有只占宽或只占高的"
                    ),
                );
            }
            "text" | "mbox" | "textrm" | "textnormal" | "textbf" | "textit" => {
                let (text, prose) = self.prose(at, name)?;
                if text.is_empty() {
                    return Ok(Prim::Nothing);
                }
                Node::Text(text, prose)
            }
            "xrightarrow" | "xleftarrow" => {
                if self.lex()?.0 == Tok::Ch('[') {
                    return err(
                        at,
                        format!("{full}[…] 不认：Word 的箭头上写字只有上面一处，下面的字去掉"),
                    );
                }
                Node::Arrow {
                    chr: if name == "xrightarrow" { '→' } else { '←' },
                    body: self.required(at, &full)?,
                }
            }
            "begin" => return self.deeper(at, |p| p.env(at)),
            "left" => self.deeper(at, |p| p.left(at))?,
            "end" => return err(at, "多了 \\end（前面没有配对的 \\begin）"),
            "right" => return err(at, "\\right 没有配对的 \\left"),
            "middle" => return err(at, "\\middle 不在 \\left … \\right 里"),
            "\\" | "tag" => return err(at, format!("这里不能用 {full}")),
            _ => {
                if let Some(c) = symbols::char_of(&full) {
                    if matches!(c, '&' | '#') {
                        self.escapes.push(at);
                    }
                    self.run(c)
                } else if let Some(chr) = symbols::accent_char(&full) {
                    Node::Accent {
                        chr,
                        body: self.required(at, &full)?,
                    }
                } else {
                    return err(at, format!("不认的命令 {full}"));
                }
            }
        };
        Ok(Prim::one(node))
    }

    /// `\not` 后面接关系符号
    pub(super) fn not(&mut self, at: usize) -> Res<Node> {
        let (tok, _, next) = self.lex()?;
        let base = match &tok {
            Tok::Ch(c) => Some(*c),
            Tok::Cmd(n) => symbols::char_of(&format!("\\{n}")),
            _ => None,
        };
        let Some(c) = base.and_then(negated) else {
            return err(
                at,
                format!("不认的写法 \\not{}：这个符号没有划掉的写法", tok_text(&tok)),
            );
        };
        self.pos = next;
        Ok(self.run(c))
    }

    /// `\genfrac{左}{右}{线粗}{样式}{分子}{分母}`
    pub(super) fn genfrac(&mut self, at: usize) -> Res<Node> {
        let side = |p: &mut Parser| -> Res<Option<char>> {
            let s = p.text_arg(at, "\\genfrac")?;
            let s = s.trim();
            if s.is_empty() {
                return Ok(None);
            }
            match symbols::delim_char(s) {
                Some(c) => Ok(Some(c)),
                None => err(at, format!("\\genfrac 不认的括号 {s}")),
            }
        };
        let open = side(self)?;
        let close = side(self)?;
        let thick = self.text_arg(at, "\\genfrac")?;
        self.text_arg(at, "\\genfrac")?;
        let num = self.required(at, "\\genfrac")?;
        let den = self.required(at, "\\genfrac")?;
        let digits: String = thick
            .chars()
            .take_while(|c| c.is_ascii_digit() || *c == '.')
            .collect();
        let no_bar = !digits.is_empty() && digits.parse::<f64>().is_ok_and(|x| x == 0.0);
        let frac = Node::Frac {
            kind: if no_bar {
                FracKind::NoBar
            } else {
                FracKind::Bar
            },
            num,
            den,
        };
        Ok(if open.is_none() && close.is_none() {
            frac
        } else {
            Node::Delim {
                open,
                close,
                sep: '|',
                items: vec![vec![frac]],
            }
        })
    }

    /// `\text`、`\textbf`、`\textit` 的参数：字和粗斜；认套一层的 `\textbf{\textit{…}}`（`latex_write` 的粗斜体写法）
    pub(super) fn prose(&mut self, at: usize, name: &str) -> Res<(String, Prose)> {
        let mut prose = Prose {
            bold: name == "textbf",
            italic: name == "textit",
        };
        let full = format!("\\{name}");
        let (tok, _, next) = self.lex()?;
        if tok == Tok::Open {
            let saved = self.pos;
            self.pos = next;
            if let (Tok::Cmd(inner), _, after) = self.lex()?
                && matches!(inner.as_str(), "textbf" | "textit")
                && inner != name
            {
                self.pos = after;
                let text = self.text_arg(at, &format!("\\{inner}"))?;
                if self.eat(&Tok::Close)? {
                    prose.bold |= inner == "textbf";
                    prose.italic |= inner == "textit";
                    return Ok((text, prose));
                }
            }
            self.pos = saved;
        }
        Ok((self.text_arg(at, &full)?, prose))
    }

    /// 正文字的参数 `{…}`：照字读（转义的 `\{`、`\_`、`\textbackslash{}`、`\^{}`……还原），不认公式
    pub(super) fn text_arg(&mut self, at: usize, cmd: &str) -> Res<String> {
        let (tok, open_at, next) = self.lex()?;
        if tok != Tok::Open {
            return err(at, format!("{cmd} 后面要跟 {{…}}"));
        }
        let mut i = next;
        let mut depth = 1;
        let mut out = String::new();
        // `\^{}`、`\textbackslash{}` 后面空的 `{}` 读掉
        let skip_braces = |cs: &[char], i: usize, end: usize| -> usize {
            if i + 1 < end && cs[i] == '{' && cs[i + 1] == '}' {
                i + 2
            } else {
                i
            }
        };
        while i < self.end {
            let c = self.cs[i];
            match c {
                '{' => {
                    depth += 1;
                    i += 1;
                }
                '}' => {
                    depth -= 1;
                    i += 1;
                    if depth == 0 {
                        self.pos = i;
                        return Ok(out);
                    }
                }
                '$' => return err(i, format!("{cmd} 里不能写 $（公式写在外面）")),
                '~' => {
                    out.push('\u{00A0}');
                    i += 1;
                }
                '\\' => {
                    let Some(&n) = self.cs.get(i + 1).filter(|_| i + 1 < self.end) else {
                        return err(i, "末尾多了一个反斜杠");
                    };
                    if n.is_ascii_alphabetic() {
                        let mut j = i + 1;
                        while j < self.end && self.cs[j].is_ascii_alphabetic() {
                            j += 1;
                        }
                        let word: String = self.cs[i + 1..j].iter().collect();
                        match word.as_str() {
                            "textbackslash" => out.push('\\'),
                            "textasciitilde" => out.push('~'),
                            "textasciicircum" => out.push('^'),
                            "quad" | "qquad" => out.push(' '),
                            _ => return err(i, format!("{cmd} 里不认的命令 \\{word}")),
                        }
                        i = skip_braces(&self.cs, j, self.end);
                        // 命令后面的空格是分隔，不算字
                        while i < self.end && self.cs[i] == ' ' {
                            i += 1;
                        }
                    } else {
                        match n {
                            '#' | '&' => {
                                self.escapes.push(i);
                                out.push(n);
                            }
                            '{' | '}' | '$' | '%' | '_' => out.push(n),
                            '^' | '~' => out.push(n),
                            ' ' | ',' | ';' | ':' | '!' => {
                                if n != '!' {
                                    out.push(' ');
                                }
                            }
                            '\\' => return err(i, format!("{cmd} 里不能换行")),
                            _ => return err(i, format!("{cmd} 里不认的写法 \\{n}")),
                        }
                        i = if matches!(n, '^' | '~') {
                            skip_braces(&self.cs, i + 2, self.end)
                        } else {
                            i + 2
                        };
                    }
                }
                c if xml_forbidden(c) => {
                    return err(i, format!("{cmd} 里有不能用的控制字符 U+{:04X}", c as u32));
                }
                c => {
                    out.push(if matches!(c, '\n' | '\t' | '\r') {
                        ' '
                    } else {
                        c
                    });
                    i += 1;
                }
            }
        }
        err(open_at, "缺右花括号（这个左花括号没配上）")
    }

    /// 大型运算符：`\limits`、上下限、作用对象
    pub(super) fn nary(&mut self, op: char) -> Res<Item> {
        let mut under_over = !is_integral(op);
        loop {
            if self.eat(&Tok::Cmd("limits".into()))? {
                under_over = true;
            } else if self.eat(&Tok::Cmd("nolimits".into()))? {
                under_over = false;
            } else if !self.eat(&Tok::Cmd("displaystyle".into()))? {
                break;
            }
        }
        let (sub, sup) = self.scripts()?;
        let (tok, at, next) = self.lex()?;
        let body = match tok {
            Tok::Open => {
                self.pos = next;
                self.group(at)?
            }
            Tok::Ch('(' | '[') => finish(self.term(Vec::new())?),
            t if self.ends_paren(&t) || self.ends_term(&t) || matches!(t, Tok::Ch(')' | ']')) => {
                Vec::new()
            }
            // 一律贪心：一直取到截断的地方
            _ => finish(self.term(Vec::new())?),
        };
        Ok(Item::plain(vec![Node::Nary {
            op,
            sub,
            sup,
            under_over,
            body,
        }]))
    }

    /// 大型运算符的作用对象：接着 `items` 一直取到关系、加减号、逗号分号、大空白、正文字、箭头或这一层的末尾
    pub(super) fn term(&mut self, mut items: Vec<Item>) -> Res<Vec<Item>> {
        // 作用对象里自己开的圆括号、方括号：括号里的加减号不算结束
        let mut depth = 0usize;
        loop {
            let (tok, _, _) = self.lex()?;
            if self.ends_paren(&tok) {
                break;
            }
            match tok {
                Tok::Ch('(' | '[') => depth += 1,
                Tok::Ch(')' | ']') if depth == 0 => break,
                Tok::Ch(')' | ']') => depth -= 1,
                _ if depth == 0 && self.ends_term(&tok) => break,
                _ => {}
            }
            let it = self.item()?;
            items.push(it);
        }
        Ok(items)
    }

    pub(super) fn ends_term(&self, tok: &Tok) -> bool {
        match tok {
            Tok::Eof | Tok::Close | Tok::Amp => true,
            Tok::Sup | Tok::Sub | Tok::Open => false,
            Tok::Ch(c) => (*c == ']' && self.stops.bracket) || REL.contains(*c),
            Tok::Cmd(n) => {
                matches!(
                    n.as_str(),
                    "\\" | "end"
                        | "right"
                        | "middle"
                        | "tag"
                        | "quad"
                        | "qquad"
                        | "text"
                        | "mbox"
                        | "textrm"
                        | "textnormal"
                        | "textbf"
                        | "textit"
                        | "xrightarrow"
                        | "xleftarrow"
                        | "not"
                ) || symbols::char_of(&format!("\\{n}")).is_some_and(|c| REL.contains(c))
            }
        }
    }

    /// 函数名：上下标，再看自变量
    pub(super) fn name(&mut self, name: String, limits: bool) -> Res<Item> {
        while self.eat(&Tok::Cmd("limits".into()))? || self.eat(&Tok::Cmd("nolimits".into()))? {}
        let (sub, sup) = self.scripts()?;
        let run = Node::Run {
            text: name,
            style: PLAIN,
        };
        let scripted = sub.is_some() || sup.is_some();
        let head = match (sub, sup) {
            (None, None) => run,
            (Some(lim), None) if limits => Node::Under {
                body: vec![run],
                lim,
            },
            (None, Some(lim)) if limits => Node::Over {
                body: vec![run],
                lim,
            },
            (sub, sup) => Node::Scripts {
                base: vec![run],
                sub,
                sup,
            },
        };
        let (tok, at, next) = self.lex()?;
        if tok == Tok::Open {
            self.pos = next;
            let body = self.group(at)?;
            return Ok(Item::plain(vec![Node::Func {
                name: vec![head],
                body,
            }]));
        }
        if matches!(head, Node::Under { .. } | Node::Over { .. }) {
            return Ok(Item::plain(vec![head]));
        }
        let body = self.func_body()?;
        if !scripted && body.is_empty() {
            return Ok(Item {
                nodes: vec![head],
                kind: Kind::Sealed,
            });
        }
        Ok(Item::plain(vec![Node::Func {
            name: vec![head],
            body,
        }]))
    }

    /// 函数名后面没跟花括号时的自变量：一对圆括号、一样东西（字母数字、分数、根号、`\left…\right`、重音、字体、
    /// 另一个函数……，连上下标）；后面是关系、运算符、标点、右括号、空白命令、正文字或什么都没有时是空的
    pub(super) fn func_body(&mut self) -> Res<Row> {
        let (tok, _, next) = self.lex()?;
        match &tok {
            Tok::Ch('(') if !self.paren_closes(next)? => Ok(Vec::new()),
            Tok::Ch('(') => {
                let saved = self.pos;
                self.pos = next;
                let mut items = vec![Item::plain(vec![self.run('(')])];
                let mut depth = 1;
                loop {
                    let (t, _, n) = self.lex()?;
                    match &t {
                        Tok::Ch('(') => depth += 1,
                        Tok::Ch(')') => {
                            depth -= 1;
                            if depth == 0 {
                                self.pos = n;
                                // `\sin(x)^2`：上下标挂在 `)` 上（和不带函数名的 `(x)^2` 一样），不留空底
                                let close = self.run(')');
                                let (sub, sup) = self.scripts()?;
                                items.push(Item::plain(vec![if sub.is_none() && sup.is_none() {
                                    close
                                } else {
                                    Node::Scripts {
                                        base: vec![close],
                                        sub,
                                        sup,
                                    }
                                }]));
                                return Ok(finish(items));
                            }
                        }
                        t if self.ends_paren(t) => {
                            // 圆括号没配上：不当自变量
                            self.pos = saved;
                            return Ok(Vec::new());
                        }
                        _ => {}
                    }
                    let it = self.item()?;
                    items.push(it);
                }
            }
            Tok::Ch(c) if c.is_alphanumeric() => Ok(finish(vec![self.item()?])),
            Tok::Cmd(n) if takes_arg(n) => Ok(finish(vec![self.item()?])),
            _ => Ok(Vec::new()),
        }
    }

    /// 从 `from`（`(` 后面）往后只看记号不读：这一层里有配对的 `)`（自变量能取成一对圆括号）
    fn paren_closes(&mut self, from: usize) -> Res<bool> {
        let saved = self.pos;
        self.pos = from;
        let (mut paren, mut brace) = (1usize, 0usize);
        let found = loop {
            let (t, _, n) = self.lex()?;
            self.pos = n;
            match &t {
                Tok::Eof => break false,
                Tok::Open => brace += 1,
                Tok::Close if brace == 0 => break false,
                Tok::Close => brace -= 1,
                _ if brace > 0 => {}
                Tok::Amp => break false,
                Tok::Ch('(') => paren += 1,
                Tok::Ch(')') => {
                    paren -= 1;
                    if paren == 0 {
                        break true;
                    }
                }
                Tok::Ch(']') if self.stops.bracket => break false,
                Tok::Cmd(c) if matches!(c.as_str(), "\\" | "end" | "tag") => break false,
                // `\left(`、`\right)`、`\big(` 后面的括号不算
                Tok::Cmd(c)
                    if matches!(c.as_str(), "left" | "right" | "middle")
                        || BIGS.contains(&c.as_str()) =>
                {
                    let (_, _, n) = self.lex()?;
                    self.pos = n;
                }
                _ => {}
            }
        };
        self.pos = saved;
        Ok(found)
    }

    /// `\substack{a \\ b}`：几行，写成方程组
    fn substack(&mut self, at: usize) -> Res<Vec<Row>> {
        let (tok, open_at, next) = self.lex()?;
        if tok != Tok::Open {
            return err(at, "\\substack 后面要跟 {…}");
        }
        self.pos = next;
        self.enter(open_at)?;
        let mut rows = Vec::new();
        loop {
            let (items, term, tat) = self.row(Stops {
                rows: true,
                ..Stops::default()
            })?;
            rows.push(finish(items));
            match term {
                Term::Newline => {}
                Term::Close => {
                    self.pos = tat + 1;
                    break;
                }
                _ => return err(open_at, "缺右花括号（这个左花括号没配上）"),
            }
        }
        self.depth -= 1;
        if rows.len() > 1 && rows.last().is_some_and(Vec::is_empty) {
            rows.pop();
        }
        if rows.iter().any(Vec::is_empty) {
            return err(at, "\\substack 里有空行");
        }
        Ok(rows)
    }

    pub(super) fn ends_paren(&self, t: &Tok) -> bool {
        match t {
            Tok::Eof | Tok::Close | Tok::Amp => true,
            Tok::Ch(']') => self.stops.bracket,
            Tok::Cmd(n) => matches!(n.as_str(), "\\" | "end" | "right" | "middle" | "tag"),
            _ => false,
        }
    }

    /// `\left` 读过了：括号、几项（`\middle` 分开）、`\right`
    pub(super) fn left(&mut self, at: usize) -> Res<Node> {
        let open = self.delim(at, "\\left")?;
        let mut items = Vec::new();
        let mut sep = None;
        loop {
            let (its, term, tat) = self.row(Stops::default())?;
            items.push(finish(its));
            match term {
                Term::Middle => {
                    self.pos = tat + "\\middle".len();
                    match self.delim(tat, "\\middle")? {
                        Some(c) if sep.is_none_or(|s| s == c) => sep = Some(c),
                        Some(_) => {
                            return err(
                                tat,
                                "一对 \\left … \\right 里的几个 \\middle 要用同一个符号（Word 只有一种分隔符）",
                            );
                        }
                        None => return err(tat, "\\middle 后面要跟括号，不能是 ."),
                    }
                }
                Term::Right => {
                    self.pos = tat + "\\right".len();
                    let close = self.delim(tat, "\\right")?;
                    return Ok(Node::Delim {
                        open,
                        close,
                        sep: sep.unwrap_or('|'),
                        items,
                    });
                }
                _ => return err(at, "\\left 没有配对的 \\right"),
            }
        }
    }

    /// `\left`、`\middle`、`\right` 后面的括号
    pub(super) fn delim(&mut self, at: usize, cmd: &str) -> Res<Option<char>> {
        let (tok, _, next) = self.lex()?;
        match delim_of(&tok) {
            Some(d) => {
                self.pos = next;
                Ok(d)
            }
            None if tok == Tok::Eof => err(at, format!("{cmd} 后面缺括号")),
            None if tok == Tok::Open => err(at, format!("{cmd} 后面不认 {{，花括号写 \\{{")),
            None => err(at, format!("{cmd} 后面不认的括号 {}", tok_text(&tok))),
        }
    }
}

/// 函数名后面的这个命令能当自变量：括号、分数、根号、重音、字体、另一个函数、字母一样的符号（希腊字母）
fn takes_arg(n: &str) -> bool {
    let full = format!("\\{n}");
    matches!(
        n,
        "left"
            | "frac"
            | "dfrac"
            | "tfrac"
            | "cfrac"
            | "sfrac"
            | "binom"
            | "dbinom"
            | "tbinom"
            | "sqrt"
            | "overline"
            | "underline"
            | "operatorname"
            | "begin"
    ) || font_style(n).is_some()
        || symbols::accent_char(&full).is_some()
        || symbols::operator_name(n).is_some()
        || symbols::char_of(&full).is_some_and(|c| c.is_alphabetic())
}

/// 关系符号 → 划掉的那个（有预组合字的才有）
fn negated(c: char) -> Option<char> {
    Some(match c {
        '=' => '≠',
        '<' => '≮',
        '>' => '≯',
        '≤' => '≰',
        '≥' => '≱',
        '∈' => '∉',
        '∋' => '∌',
        '⊂' => '⊄',
        '⊃' => '⊅',
        '⊆' => '⊈',
        '⊇' => '⊉',
        '≡' => '≢',
        '∼' => '≁',
        '≃' => '≄',
        '≅' => '≇',
        '≈' => '≉',
        '∣' => '∤',
        '∥' => '∦',
        '≺' => '⊀',
        '≻' => '⊁',
        '⊢' => '⊬',
        '⊨' => '⊭',
        '∃' => '∄',
        '←' => '↚',
        '→' => '↛',
        '↔' => '↮',
        '⇐' => '⇍',
        '⇒' => '⇏',
        '⇔' => '⇎',
        _ => return None,
    })
}
