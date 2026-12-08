//! 环境（`\begin{…}` … `\end{…}`）：矩阵、方程组、外壳。

use super::*;

impl Parser {
    /// `\begin{…}` 后面的 `{名字}`
    pub(super) fn env_name(&mut self, at: usize, cmd: &str) -> Res<String> {
        let (tok, _, next) = self.lex()?;
        if tok != Tok::Open {
            return err(at, format!("{cmd} 后面缺环境名"));
        }
        let mut j = next;
        while j < self.end && (self.cs[j].is_ascii_alphabetic() || self.cs[j] == '*') {
            j += 1;
        }
        if j >= self.end || self.cs[j] != '}' || j == next {
            return err(at, format!("{cmd} 后面的环境名不对"));
        }
        self.pos = j + 1;
        Ok(self.cs[next..j].iter().collect())
    }

    /// `\begin` 读过了
    pub(super) fn env(&mut self, at: usize) -> Res<Prim> {
        let name = self.env_name(at, "\\begin")?;
        let wrap = |open: char, close: Option<char>, node: Node| Node::Delim {
            open: Some(open),
            close,
            sep: '|',
            items: vec![vec![node]],
        };
        let prim = match name.as_str() {
            "matrix" | "smallmatrix" => Prim::one(Node::Matrix {
                rows: self.cells(&name, at, None)?,
                cols: Vec::new(),
            }),
            "pmatrix" | "bmatrix" | "Bmatrix" | "vmatrix" | "Vmatrix" => {
                let (o, c) = match name.as_str() {
                    "pmatrix" => ('(', ')'),
                    "bmatrix" => ('[', ']'),
                    "Bmatrix" => ('{', '}'),
                    "vmatrix" => ('|', '|'),
                    _ => ('‖', '‖'),
                };
                let rows = self.cells(&name, at, None)?;
                Prim::one(wrap(
                    o,
                    Some(c),
                    Node::Matrix {
                        rows,
                        cols: Vec::new(),
                    },
                ))
            }
            "array" => {
                let (spec, spec_at) = self.raw_group(at, "\\begin{array}")?;
                let mut cols = array_cols(&spec, spec_at)?;
                if cols.is_empty() {
                    return err(at, "array 的列格式里没有列");
                }
                let rows = self.cells(&name, at, Some(cols.len()))?;
                // 列对齐照列格式（多出来的列格式不算）；全居中的和 matrix 一样
                cols.truncate(rows.first().map_or(0, Vec::len));
                if cols.iter().all(|c| *c == ColJc::Center) {
                    cols.clear();
                }
                Prim::one(Node::Matrix { rows, cols })
            }
            "cases" | "dcases" => {
                let mut rows = self.lines(&name, at)?;
                for r in &mut rows {
                    spaced_amp(r);
                }
                Prim::one(wrap('{', None, Node::Lines { rows }))
            }
            "aligned" | "split" | "align" | "align*" | "alignat" | "alignat*" | "alignedat"
            | "flalign" | "flalign*" => {
                if name.starts_with("alignat") || name == "alignedat" {
                    // 列数参数不用
                    self.text_arg(at, "\\begin{alignat}")?;
                }
                Prim::one(Node::Lines {
                    rows: self.lines(&name, at)?,
                })
            }
            "gathered" | "gather" | "gather*" => Prim::Nodes {
                nodes: vec![Node::Lines {
                    rows: self.lines(&name, at)?,
                }],
                kind: Kind::Gathered,
            },
            "equation" | "equation*" | "displaymath" | "math" => {
                let (items, term, tat) = self.row(Stops::default())?;
                if term != Term::End {
                    return self.bad_end(term, tat, at, &name);
                }
                Prim::Nodes {
                    nodes: finish(items),
                    kind: Kind::Plain,
                }
            }
            _ => return err(at, format!("不认的环境 {name}")),
        };
        self.end_env(&name)?;
        Ok(prim)
    }

    /// `{…}` 照原样拿出来（不转义）：交回里面的字和第一个字的位置
    pub(super) fn raw_group(&mut self, at: usize, cmd: &str) -> Res<(String, usize)> {
        let (tok, open_at, next) = self.lex()?;
        if tok != Tok::Open {
            return err(at, format!("{cmd} 后面要跟 {{…}}"));
        }
        let (mut j, mut depth) = (next, 1);
        while j < self.end {
            match self.cs[j] {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        self.pos = j + 1;
                        return Ok((self.cs[next..j].iter().collect(), next));
                    }
                }
                '\\' => j += 1,
                _ => {}
            }
            j += 1;
        }
        err(open_at, "缺右花括号（这个左花括号没配上）")
    }

    /// 环境没读到 `\end` 就停了
    pub(super) fn bad_end<T>(&self, term: Term, tat: usize, at: usize, env: &str) -> Res<T> {
        match term {
            Term::Close => err(tat, "多了右花括号"),
            Term::Right => err(tat, "\\right 没有配对的 \\left"),
            Term::Middle => err(tat, "\\middle 不在 \\left … \\right 里"),
            _ => err(at, format!("\\begin{{{env}}} 缺 \\end{{{env}}}")),
        }
    }

    /// 读 `\end{名字}`，和 `\begin` 的对上
    pub(super) fn end_env(&mut self, env: &str) -> Res<()> {
        let (tok, at, next) = self.lex()?;
        if tok != Tok::Cmd("end".into()) {
            return err(at, format!("\\begin{{{env}}} 缺 \\end{{{env}}}"));
        }
        self.pos = next;
        let name = self.env_name(at, "\\end")?;
        if name != env {
            return err(at, format!("\\begin{{{env}}} 和 \\end{{{name}}} 不配对"));
        }
        Ok(())
    }

    /// 矩阵的格子：`&` 分格、`\\` 分行；各行格数不齐的补空格；`cols`：array 的列数，多了报错
    pub(super) fn cells(
        &mut self,
        env: &str,
        at: usize,
        cols: Option<usize>,
    ) -> Res<Vec<Vec<Row>>> {
        let mut rows: Vec<Vec<Row>> = Vec::new();
        let mut row: Vec<Row> = Vec::new();
        loop {
            let (items, term, tat) = self.row(Stops {
                rows: true,
                cells: true,
                ..Stops::default()
            })?;
            row.push(finish(items));
            match term {
                Term::Amp => {}
                Term::Newline => rows.push(std::mem::take(&mut row)),
                Term::End => {
                    rows.push(row);
                    break;
                }
                t => return self.bad_end(t, tat, at, env),
            }
        }
        // 末尾的 `\\` 后面留下一行空的
        if rows.len() > 1 && rows.last().is_some_and(|r| r.len() == 1 && r[0].is_empty()) {
            rows.pop();
        }
        if rows.iter().all(|r| r.iter().all(|c| c.is_empty())) {
            return err(at, format!("{env} 是空的"));
        }
        let width = rows.iter().map(Vec::len).max().unwrap_or(0);
        if let Some(cols) = cols
            && width > cols
        {
            return err(
                at,
                format!("array 有一行 {width} 格，比列格式的 {cols} 列多"),
            );
        }
        for r in &mut rows {
            r.resize(width, Vec::new());
        }
        Ok(rows)
    }

    /// 对齐的几行：`&` 照字留着、`\\` 分行；行里的 `\tag` 接在那一行末尾
    pub(super) fn lines(&mut self, env: &str, at: usize) -> Res<Vec<Row>> {
        let outer = self.tag.take();
        let mut rows = Vec::new();
        loop {
            let mark = self.escapes.len();
            let (items, term, tat) = self.row(Stops {
                rows: true,
                amp_char: true,
                ..Stops::default()
            })?;
            let mut items = items;
            for it in items.iter().filter(|i| i.kind != Kind::Align) {
                self.no_marks(&it.nodes, mark)?;
            }
            let tag = match self.tag.take() {
                Some((tag, tag_at)) => {
                    self.tag_marks(&tag, tag_at)?;
                    Some(tag)
                }
                None => qquad_tag(&mut items),
            };
            let mut row = finish(items);
            if let Some(tag) = tag {
                push_tag(&mut row, tag);
            }
            match term {
                Term::Newline => rows.push(row),
                Term::End => {
                    rows.push(row);
                    break;
                }
                t => return self.bad_end(t, tat, at, env),
            }
        }
        if rows.len() > 1 && rows.last().is_some_and(Vec::is_empty) {
            rows.pop();
        }
        if rows.iter().all(Vec::is_empty) {
            return err(at, format!("{env} 是空的"));
        }
        self.tag = outer;
        Ok(rows)
    }
}

/// `cases` 一行的值和条件之间（第一个 `&` 前面）补一个 `\quad` 宽的空白：Word 的方程组里 `&` 只是对齐点，没有列间距，
/// 不补就挤成「1x>0」。`&` 前面已经是逗号、空白或什么都没有的不补
fn spaced_amp(row: &mut Row) {
    if let Some((i, k)) = amp_gap(row)
        && let Node::Run { text, .. } = &mut row[i]
    {
        text.insert(k, '\u{2003}');
    }
}

/// `cases` 的一行要补空白的地方：（第几样，字里的字节位置）；不用补的交 None（`latex_write` 照这个决定写不写成 cases）
pub(crate) fn amp_gap(row: &Row) -> Option<(usize, usize)> {
    for (i, n) in row.iter().enumerate() {
        let Node::Run { text, .. } = n else { continue };
        let Some(k) = text.find('&') else { continue };
        let open = match text[..k].chars().next_back() {
            Some(c) => {
                !(c == ',' || c == '，' || c.is_whitespace() || symbols::space_latex(c).is_some())
            }
            None => i > 0,
        };
        return open.then_some((i, k));
    }
    None
}

/// array 的列格式：每列的对齐（`l c r`；`p{…}` `m{…}` `b{…}` 当居中）；认 `@{…}` `!{…}`（不算列）、`*{n}{…}`（重复）；
/// `|` 报错（Word 的矩阵画不了列间竖线）；
/// `at` 是 `spec` 第一个字在输入里的位置
fn array_cols(spec: &str, at: usize) -> Res<Vec<ColJc>> {
    let cs: Vec<char> = spec.chars().collect();
    // 从 i 起读一个 `{…}`：交回里面的字和读完的位置
    let group = |i: usize| -> Res<(String, usize)> {
        let mut j = i;
        while j < cs.len() && cs[j].is_whitespace() {
            j += 1;
        }
        if cs.get(j) != Some(&'{') {
            return err(
                at + j.min(cs.len().saturating_sub(1)),
                "array 的列格式这里缺 {…}",
            );
        }
        let (start, mut depth) = (j + 1, 1);
        j += 1;
        while j < cs.len() {
            match cs[j] {
                '{' => depth += 1,
                '}' => {
                    depth -= 1;
                    if depth == 0 {
                        return Ok((cs[start..j].iter().collect(), j + 1));
                    }
                }
                _ => {}
            }
            j += 1;
        }
        err(at + i, "array 的列格式缺右花括号")
    };
    let (mut i, mut cols) = (0, Vec::new());
    while i < cs.len() {
        let c = cs[i];
        match c {
            c if c.is_whitespace() => i += 1,
            '|' => return err(at + i, "Word 的矩阵不画竖线，去掉列格式里的 |"),
            'l' | 'c' | 'r' => {
                cols.push(match c {
                    'l' => ColJc::Left,
                    'r' => ColJc::Right,
                    _ => ColJc::Center,
                });
                i += 1;
            }
            'p' | 'm' | 'b' => {
                cols.push(ColJc::Center);
                i = group(i + 1)?.1;
            }
            '@' | '!' => i = group(i + 1)?.1,
            '*' => {
                let (n, j) = group(i + 1)?;
                let Ok(n) = n.trim().parse::<usize>() else {
                    return err(at + i, "array 的列格式 *{n}{…} 里 n 要是数字");
                };
                let (inner, k) = group(j)?;
                let one = array_cols(&inner, at + j)?;
                if n.saturating_mul(one.len()).saturating_add(cols.len()) > 1000 {
                    return err(at + i, "array 的列太多");
                }
                for _ in 0..n {
                    cols.extend_from_slice(&one);
                }
                i = k;
            }
            c => return err(at + i, format!("array 的列格式里不认的 {c}")),
        }
    }
    Ok(cols)
}
