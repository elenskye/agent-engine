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
                Prim::one(wrap(o, Some(c), Node::Matrix { rows }))
            }
            "array" => {
                let spec = self.text_arg(at, "\\begin{array}")?;
                let cols = spec
                    .chars()
                    .filter(|c| matches!(c, 'l' | 'c' | 'r'))
                    .count();
                if cols == 0 {
                    return err(at, "array 的列格式里没有 l、c、r");
                }
                Prim::one(Node::Matrix {
                    rows: self.cells(&name, at, Some(cols))?,
                })
            }
            "cases" | "dcases" => {
                let rows = self.lines(&name, at)?;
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
                    kind: Kind::Group,
                }
            }
            _ => return err(at, format!("不认的环境 {name}")),
        };
        self.end_env(&name)?;
        Ok(prim)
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
            let (items, term, tat) = self.row(Stops {
                rows: true,
                amp_char: true,
                ..Stops::default()
            })?;
            let mut items = items;
            let tag = match self.tag.take() {
                Some((tag, _)) => Some(tag),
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
