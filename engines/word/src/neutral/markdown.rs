//! Markdown → 中性文档（设计稿 §3）。用 pulldown-cmark 解析（和 engine-txt 同一个），
//! 不搬 Pomelo 手写的解析；和 Pomelo `markdown_to_docx` 的差别见 `tests/fixtures/baseline/v0.3/DIFF.md`。
//!
//! - 认：标题 1–6、段落、列表（多层，有序无序，任务框）、表格（第一行作表头）、引用、代码块、分隔线、
//!   行内的粗、斜、删除线、代码、链接、脚注（`[^1]`）。
//! - 段内的换行（软换行、硬换行）都写成段内换行：聊天里的回复一行就是一行（和 Pomelo 一样）。
//! - 引用、列表项里的几段合成一段，中间换行；引用里的列表、代码也一样。
//! - 链接只收 http、https、mailto，别的（相对路径、`#锚点`）只留字；图片写成「[图：说明]」（中性文档的图要
//!   App 交字节和尺寸，用 `doc` 写）；HTML 原样当字，`<br>` 当换行。
//! - `sources` 不空时文末加一节「出处」（标题 1），一条一段（和 Pomelo 一样）。
//! - 公式（`docs/decisions.md`「公式」）：`$…$` 是行内公式；`$$…$$` 单独成段（一段里只有它们）是独立公式，夹在字中间的照行内；
//!   `$$…$$` 里的 `\tag{3.1}` 当编号「(3.1)」（`\tag*{X}` 是 X），编号的写法排版认不出的留在公式里。
//!   哪是公式先照 pulldown-cmark（GitHub 的规则：`$` 后面紧跟空白、前面紧跟数字的不算），里面没有字母、
//!   反斜杠、`^ _ = + - < >` 的也不算（「$5 到 $10」）。`math::compile` 写不成的原样留成字（连美元号），
//!   记一条提醒。列表项、引用、脚注里的独立公式降成行内（编号跟在后面写成字）。
//! - 正文里的 `$$` 没被认成公式（花括号不配对时 pulldown-cmark 不当公式，还会把它和后面公式的 `$$` 配成一对）：
//!   按整段（一段字连着里面认出的公式）算，有落单的 `$$`、或成对的 `$$` 中间像公式，字照留，记一条提醒；
//!   代码里的、反斜杠转义的 `\$` 不算。
//! - 粗体里的行内公式写成粗的（整个套 `\boldsymbol`，里面的正文字改成 `\textbf`，Word 里选中加粗也是这样）；
//!   标题里的不加（标题样式已经粗了）。

use std::collections::HashMap;
use std::ops::Range;

use pulldown_cmark::{CodeBlockKind, Event, Options, Parser, Tag, TagEnd};

use super::{Block, Doc, Inline, ListItem, Row};
use crate::lang::Lang;

/// Markdown（模型的回复）→ 中性文档；`sources` 是文末「出处」里的几条（空的就不加这一节）。
/// 写不成 Word 公式的几处留成字；要知道是哪几处用 [`from_markdown_noted`]。
pub fn from_markdown(md: &str, sources: &[String]) -> Doc {
    from_markdown_noted(md, sources).0
}

/// 同 [`from_markdown`]，另交提醒：哪几处公式没写成 Word 公式、为什么（一条一句）
pub fn from_markdown_noted(md: &str, sources: &[String]) -> (Doc, Vec<String>) {
    from_markdown_in(md, sources, Lang::Zh)
}

/// 同 [`from_markdown_noted`]，自己添的字（「出处」、图片留成的「[图：说明]」）用 `lang`；提醒照旧中文
pub fn from_markdown_in(md: &str, sources: &[String], lang: Lang) -> (Doc, Vec<String>) {
    let opts = Options::ENABLE_TABLES
        | Options::ENABLE_STRIKETHROUGH
        | Options::ENABLE_TASKLISTS
        | Options::ENABLE_FOOTNOTES
        | Options::ENABLE_MATH;
    let (events, spans): (Vec<Event>, Vec<Range<usize>>) =
        Parser::new_ext(md, opts).into_offset_iter().unzip();
    let mut p = P {
        ev: events,
        spans,
        md,
        lang,
        i: 0,
        defs: HashMap::new(),
        in_note: false,
        warnings: Vec::new(),
        loose: String::new(),
        in_heading: false,
    };
    // 先收脚注的注文（定义可以写在引用后面）
    let mut i = 0;
    while i < p.ev.len() {
        if let Event::Start(Tag::FootnoteDefinition(label)) = &p.ev[i] {
            let label = label.to_string();
            p.i = i + 1;
            p.in_note = true;
            let mut tmp = Vec::new();
            p.blocks(&mut tmp);
            p.in_note = false;
            p.defs.entry(label).or_insert_with(|| flatten(tmp));
            i = p.i;
        } else {
            i += 1;
        }
    }
    p.i = 0;
    let mut blocks = Vec::new();
    p.blocks(&mut blocks);
    if !sources.is_empty() {
        blocks.push(Block::Heading {
            level: 1,
            inlines: vec![Inline::text(lang.sources())],
            bookmark: None,
        });
        for s in sources {
            blocks.push(para(vec![Inline::text(s.replace(['\r', '\n'], " "))]));
        }
    }
    (
        Doc {
            blocks,
            ..Doc::default()
        },
        p.warnings,
    )
}

/// 像公式：有字母（拉丁、希腊）、反斜杠或常见的数学记号。「$5 到 $10」这类不算
fn looks_like_math(s: &str) -> bool {
    s.chars().any(|c| {
        c.is_ascii_alphabetic()
            || ('\u{0391}'..='\u{03C9}').contains(&c)
            || matches!(c, '\\' | '^' | '_' | '=' | '+' | '-' | '<' | '>')
    })
}

/// `$$…$$` 里唯一的 `\tag{X}` / `\tag*{X}` 拿出来当编号：交回去掉它的 LaTeX 和编号「(X)」（`\tag*` 是 X）。
/// 编号的写法排版认不出（`equations::number_re`）或有几个 `\tag` 的，原样留在公式里
fn split_tag(latex: &str) -> (String, Option<String>) {
    let keep = || (latex.to_string(), None);
    if latex.matches(r"\tag").count() != 1 {
        return keep();
    }
    let at = latex.find(r"\tag").unwrap_or(0);
    let rest = &latex[at + r"\tag".len()..];
    let (star, rest) = match rest.strip_prefix('*') {
        Some(r) => (true, r),
        None => (false, rest),
    };
    let Some(inner) = rest.trim_start().strip_prefix('{') else {
        return keep();
    };
    let mut depth = 1;
    let mut end = None;
    for (i, c) in inner.char_indices() {
        match c {
            '{' => depth += 1,
            '}' => {
                depth -= 1;
                if depth == 0 {
                    end = Some(i);
                    break;
                }
            }
            _ => {}
        }
    }
    let Some(end) = end else { return keep() };
    let arg = inner[..end].trim();
    let number = if star {
        arg.to_string()
    } else {
        format!("({arg})")
    };
    if !crate::equation_numbers::number_re().is_match(&number) {
        return keep();
    }
    let tail = &inner[end + 1..];
    let out = format!("{}{}", latex[..at].trim_end(), tail);
    (out.trim().to_string(), Some(number))
}

/// 粗体里的公式：`\boldsymbol` 管不到正文字（`\text{…}`），把它们改成粗的；没有正文字的原样交回
fn bold_prose(latex: &str) -> String {
    use crate::math::ast::Node;
    fn walk(row: &mut [Node]) -> bool {
        let mut any = false;
        for n in row {
            any |= match n {
                Node::Text(_, p) => {
                    let was = p.bold;
                    p.bold = true;
                    !was
                }
                Node::Run { .. } | Node::Break | Node::Unknown(_) => false,
                Node::Frac { num, den, .. } => walk(num) | walk(den),
                Node::Scripts { base, sub, sup } => {
                    walk(base)
                        | sub.as_mut().is_some_and(|r| walk(r))
                        | sup.as_mut().is_some_and(|r| walk(r))
                }
                Node::Pre { sub, sup, base } => walk(sub) | walk(sup) | walk(base),
                Node::Root { degree, body } => {
                    degree.as_mut().is_some_and(|r| walk(r)) | walk(body)
                }
                Node::Nary { sub, sup, body, .. } => {
                    sub.as_mut().is_some_and(|r| walk(r))
                        | sup.as_mut().is_some_and(|r| walk(r))
                        | walk(body)
                }
                Node::Delim { items, .. } | Node::Lines { rows: items } => {
                    items.iter_mut().fold(false, |a, r| walk(r) | a)
                }
                Node::Matrix { rows, .. } => {
                    rows.iter_mut().flatten().fold(false, |a, r| walk(r) | a)
                }
                Node::Func { name, body } => walk(name) | walk(body),
                Node::Under { body, lim } | Node::Over { body, lim } => walk(body) | walk(lim),
                Node::Accent { body, .. }
                | Node::Bar { body, .. }
                | Node::Group { body, .. }
                | Node::Arrow { body, .. }
                | Node::Boxed(body)
                | Node::Bundle(body)
                | Node::Phantom(body) => walk(body),
            };
        }
        any
    }
    let Ok(mut row) = crate::math::latex_read::parse(latex) else {
        return latex.to_string();
    };
    if !walk(&mut row) {
        return latex.to_string();
    }
    crate::math::latex_write::latex(&row).0
}

/// `loose` 里一处认出的公式
const FORMULA: char = '\u{1}';

/// 原文里没被反斜杠转义的 `$$` 的位置（`\$\$` 不算）
fn unescaped_marks(t: &str) -> Vec<usize> {
    let b = t.as_bytes();
    let (mut i, mut out) = (0, Vec::new());
    while i < b.len() {
        match b[i] {
            b'\\' => i += 2,
            b'$' if b.get(i + 1) == Some(&b'$') => {
                out.push(i);
                i += 2;
            }
            _ => i += 1,
        }
    }
    out
}

/// LaTeX 开头一截（提醒里用）
fn head(latex: &str) -> String {
    let t = latex.trim();
    if t.chars().count() > 30 {
        format!("{}…", t.chars().take(30).collect::<String>())
    } else {
        t.to_string()
    }
}

#[derive(Clone, Copy, Default, PartialEq)]
struct Marks {
    bold: bool,
    italic: bool,
    strike: bool,
    code: bool,
}

struct P<'a> {
    ev: Vec<Event<'a>>,
    /// 每个事件在原文里的位置
    spans: Vec<Range<usize>>,
    md: &'a str,
    lang: Lang,
    i: usize,
    /// 脚注的注文（按标签）
    defs: HashMap<String, Vec<Inline>>,
    /// 正在读注文：注文里的脚注写成字（Word 的脚注里不能再有脚注）
    in_note: bool,
    /// 没写成公式的几处
    warnings: Vec<String>,
    /// 连着的几段普通字（看里面有没有没认出来的 `$$…$$`）
    loose: String,
    /// 正在读标题
    in_heading: bool,
}

fn para(inlines: Vec<Inline>) -> Block {
    Block::Para {
        inlines,
        align: None,
        bookmark: None,
    }
}

/// 加一段字；和前一段字的格式一样就接上
fn push_text(out: &mut Vec<Inline>, s: &str, m: Marks) {
    if s.is_empty() {
        return;
    }
    if let Some(Inline::Text {
        text,
        bold,
        italic,
        strike,
        code,
        underline: false,
        sup: false,
        sub: false,
        highlight: None,
        color: None,
    }) = out.last_mut()
        && (*bold, *italic, *strike, *code) == (m.bold, m.italic, m.strike, m.code)
    {
        text.push_str(s);
        return;
    }
    let mut t = Inline::text(s);
    if let Inline::Text {
        bold,
        italic,
        strike,
        code,
        ..
    } = &mut t
    {
        (*bold, *italic, *strike, *code) = (m.bold, m.italic, m.strike, m.code);
    }
    out.push(t);
}

/// 一串行内接到另一串后面，中间换行
fn push_line(out: &mut Vec<Inline>, line: Vec<Inline>) {
    if line.is_empty() {
        return;
    }
    if !out.is_empty() {
        push_text(out, "\n", Marks::default());
    }
    out.extend(line);
}

/// 几个块压成一串行内（引用、列表项、脚注里的几段）：一块一行
fn flatten(blocks: Vec<Block>) -> Vec<Inline> {
    let mut out = Vec::new();
    for b in blocks {
        match b {
            Block::Para { inlines, .. }
            | Block::Heading { inlines, .. }
            | Block::Quote { inlines, .. }
            | Block::Note { inlines } => push_line(&mut out, inlines),
            Block::Code { lines, .. } => push_line(&mut out, vec![Inline::text(lines.join("\n"))]),
            Block::List { items, .. } => {
                for it in items {
                    push_line(&mut out, it.inlines);
                }
            }
            Block::Table { head, rows } => {
                for cells in head.into_iter().chain(rows.into_iter().map(|r| r.cells)) {
                    let mut line = Vec::new();
                    for (k, c) in cells.into_iter().enumerate() {
                        if k > 0 {
                            push_text(&mut line, " | ", Marks::default());
                        }
                        line.extend(c);
                    }
                    push_line(&mut out, line);
                }
            }
            // 放不下块的地方：降成行内公式，编号跟在后面写成字
            Block::Math { latex, number } => {
                let mut line = vec![Inline::Math { latex }];
                if let Some(n) = number {
                    push_text(&mut line, &format!(" {n}"), Marks::default());
                }
                push_line(&mut out, line);
            }
            Block::Picture { .. } | Block::Rule | Block::Toc { .. } | Block::PageBreak => {}
        }
    }
    out
}

/// 只收 http、https、mailto 的链接
fn link_ok(url: &str) -> bool {
    let lower = url.trim().to_ascii_lowercase();
    lower.starts_with("http://") || lower.starts_with("https://") || lower.starts_with("mailto:")
}

fn is_br(html: &str) -> bool {
    let t: String = html
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
        .to_ascii_lowercase();
    matches!(t.as_str(), "<br>" | "<br/>" | "</br>")
}

fn is_block_tag(t: &Tag) -> bool {
    !matches!(
        t,
        Tag::Emphasis
            | Tag::Strong
            | Tag::Strikethrough
            | Tag::Link { .. }
            | Tag::Image { .. }
            | Tag::Superscript
            | Tag::Subscript
    )
}

impl<'a> P<'a> {
    fn next(&mut self) -> Option<Event<'a>> {
        let e = self.ev.get(self.i).cloned();
        self.i += 1;
        // 一段里的字、换行、认出的公式、行内的粗斜和链接连着算（公式在 `loose` 里记一个 FORMULA）
        let inline = match &e {
            Some(
                Event::Text(_)
                | Event::SoftBreak
                | Event::HardBreak
                | Event::InlineMath(_)
                | Event::DisplayMath(_),
            ) => true,
            Some(Event::Start(t)) => matches!(
                t,
                Tag::Emphasis | Tag::Strong | Tag::Strikethrough | Tag::Link { .. }
            ),
            Some(Event::End(t)) => matches!(
                t,
                TagEnd::Emphasis | TagEnd::Strong | TagEnd::Strikethrough | TagEnd::Link
            ),
            _ => false,
        };
        if !inline {
            self.flush_loose();
        }
        e
    }

    /// 一段普通字（连着里面认出的公式）读完了：有落单的 `$$`，或成对的 `$$…$$` 中间像公式、夹着认出的公式
    /// （pulldown-cmark 把它和别处的 `$$` 配成了一对），记提醒
    fn flush_loose(&mut self) {
        let t = std::mem::take(&mut self.loose);
        let marks = unescaped_marks(&t);
        let shown = |s: &str| head(&s.replace(FORMULA, " "));
        if marks.len() % 2 == 1 {
            let a = marks[marks.len() - 1];
            if looks_like_math(&t) || t.contains(FORMULA) {
                self.warnings.push(format!(
                    "这一段有落单的 $$（花括号不配对？），字照留，旁边的字可能被当成了公式：「{}」",
                    shown(&t[a..])
                ));
            }
            return;
        }
        for [a, b] in marks.as_chunks::<2>().0 {
            let inner = &t[a + 2..*b];
            if looks_like_math(&inner.replace(FORMULA, "")) || inner.contains(FORMULA) {
                self.warnings.push(format!(
                    "这一处像公式但没认出来（花括号不配对？），留成了字：「$${}$$」",
                    shown(inner)
                ));
            }
        }
    }

    /// 一处 `$…$` / `$$…$$`：写得成公式交回 LaTeX；不然交回原文（连美元号），写不成的记一条提醒
    fn formula(&mut self, latex: &str, span: Range<usize>) -> Result<String, String> {
        let src = self.md.get(span).unwrap_or(latex).to_string();
        let latex = latex.trim();
        if !looks_like_math(latex) {
            return Err(src);
        }
        match crate::math::compile(latex) {
            Ok(_) => Ok(latex.to_string()),
            Err(e) => {
                self.warnings
                    .push(format!("公式「{}」留成了字：{e}", head(latex)));
                Err(src)
            }
        }
    }

    /// 刚读了段落的开头：这一段里只有 `$$…$$`（和换行、空白）
    fn display_only(&self) -> bool {
        let mut any = false;
        for e in &self.ev[self.i..] {
            match e {
                Event::End(_) => return any,
                Event::DisplayMath(_) => any = true,
                Event::SoftBreak | Event::HardBreak => {}
                Event::Text(t) if t.trim().is_empty() => {}
                _ => return false,
            }
        }
        false
    }

    /// 只有 `$$…$$` 的一段：一个一个写成独立公式（写不成的一段字）
    fn display_blocks(&mut self, out: &mut Vec<Block>) {
        while let Some(e) = self.next() {
            match e {
                Event::End(_) => return,
                Event::DisplayMath(t) => {
                    let span = self.spans[self.i - 1].clone();
                    let (latex, number) = split_tag(t.trim());
                    match self.formula(&latex, span) {
                        Ok(latex) => out.push(Block::Math { latex, number }),
                        Err(src) => out.push(para(vec![Inline::text(src)])),
                    }
                }
                _ => {}
            }
        }
    }

    /// 跳过一个已经读了开头的容器
    fn skip(&mut self) {
        let mut depth = 1;
        while let Some(e) = self.next() {
            match e {
                Event::Start(_) => depth += 1,
                Event::End(_) => {
                    depth -= 1;
                    if depth == 0 {
                        return;
                    }
                }
                _ => {}
            }
        }
    }

    /// 读块，到这一层的结尾（或者读完）为止
    fn blocks(&mut self, out: &mut Vec<Block>) {
        while let Some(e) = self.next() {
            match e {
                Event::Start(tag) if is_block_tag(&tag) => self.block(tag, out),
                Event::End(_) => return,
                Event::Rule => out.push(Block::Rule),
                // 块的位置上出现的行内（不该有，照样收成一段）
                e => {
                    let mut inl = Vec::new();
                    self.inline_event(e, &mut inl, Marks::default());
                    if !inl.is_empty() {
                        out.push(para(inl));
                    }
                }
            }
        }
    }

    fn block(&mut self, tag: Tag<'a>, out: &mut Vec<Block>) {
        match tag {
            Tag::Paragraph => {
                if self.display_only() {
                    self.display_blocks(out);
                    return;
                }
                let inl = self.inlines();
                if !inl.is_empty() {
                    out.push(para(inl));
                }
            }
            Tag::Heading { level, .. } => {
                self.in_heading = true;
                let inl = self.inlines();
                self.in_heading = false;
                out.push(Block::Heading {
                    level: level as u8,
                    inlines: inl,
                    bookmark: None,
                });
            }
            Tag::BlockQuote(_) => {
                let mut tmp = Vec::new();
                self.blocks(&mut tmp);
                let inl = flatten(tmp);
                if !inl.is_empty() {
                    out.push(Block::Quote {
                        inlines: inl,
                        label: None,
                        tint: None,
                    });
                }
            }
            Tag::CodeBlock(kind) => {
                let text = self.raw_text();
                let lang = match kind {
                    CodeBlockKind::Fenced(info) => info
                        .split_whitespace()
                        .next()
                        .map(str::to_string)
                        .filter(|s| !s.is_empty()),
                    CodeBlockKind::Indented => None,
                };
                let text = text.strip_suffix('\n').unwrap_or(&text);
                out.push(Block::Code {
                    lines: text.split('\n').map(str::to_string).collect(),
                    lang,
                });
            }
            Tag::HtmlBlock => {
                let text = self.raw_text();
                let text = text.trim_end_matches('\n');
                if !text.trim().is_empty() {
                    out.push(para(vec![Inline::text(text)]));
                }
            }
            Tag::List(start) => {
                let ordered = start.is_some();
                let mut items = Vec::new();
                self.list(ordered, 0, &mut items);
                if !items.is_empty() {
                    out.push(Block::List {
                        ordered,
                        start: start
                            .filter(|s| *s != 1)
                            .map(|s| s.clamp(1, u32::MAX as u64) as u32),
                        items,
                    });
                }
            }
            Tag::Table(_) => out.push(self.table()),
            Tag::FootnoteDefinition(_) => self.skip(),
            // 别的容器（定义列表、元数据……）：里面的块照收
            _ => {
                let mut tmp = Vec::new();
                self.blocks(&mut tmp);
                out.extend(tmp);
            }
        }
    }

    /// 代码块、HTML 块的原文
    fn raw_text(&mut self) -> String {
        let mut s = String::new();
        while let Some(e) = self.next() {
            match e {
                Event::End(_) => break,
                Event::Text(t) | Event::Html(t) | Event::InlineHtml(t) | Event::Code(t) => {
                    s.push_str(&t)
                }
                Event::Start(_) => self.skip(),
                _ => {}
            }
        }
        s
    }

    /// 读完一个已经读了开头的列表（`level` 是它的层数）；嵌套的列表接在后面
    fn list(&mut self, ordered: bool, level: u8, items: &mut Vec<ListItem>) {
        while let Some(e) = self.next() {
            match e {
                Event::Start(Tag::Item) => self.item(ordered, level, items),
                Event::End(_) => return,
                Event::Start(_) => self.skip(),
                _ => {}
            }
        }
    }

    fn item(&mut self, ordered: bool, level: u8, items: &mut Vec<ListItem>) {
        let at = items.len();
        items.push(ListItem {
            level: level.min(8),
            inlines: Vec::new(),
            ordered: (level > 0).then_some(ordered),
            done: None,
        });
        // 紧凑的列表项里直接是行内，松散的是一段段
        let mut tight: Vec<Inline> = Vec::new();
        let flush = |items: &mut Vec<ListItem>, tight: &mut Vec<Inline>| {
            if !tight.is_empty() {
                push_line(&mut items[at].inlines, std::mem::take(tight));
            }
        };
        while let Some(e) = self.next() {
            match e {
                Event::End(_) => break,
                Event::TaskListMarker(done) => items[at].done = Some(done),
                Event::Start(Tag::List(start)) => {
                    flush(items, &mut tight);
                    self.list(start.is_some(), level.saturating_add(1), items);
                }
                Event::Start(tag) if is_block_tag(&tag) => {
                    flush(items, &mut tight);
                    let mut tmp = Vec::new();
                    self.block(tag, &mut tmp);
                    push_line(&mut items[at].inlines, flatten(tmp));
                }
                e => self.inline_event(e, &mut tight, Marks::default()),
            }
        }
        flush(items, &mut tight);
    }

    fn table(&mut self) -> Block {
        let mut head = None;
        let mut rows = Vec::new();
        while let Some(e) = self.next() {
            match e {
                Event::Start(Tag::TableHead) => head = Some(self.cells()),
                Event::Start(Tag::TableRow) => rows.push(Row {
                    cells: self.cells(),
                    bookmark: None,
                }),
                Event::End(_) => break,
                Event::Start(_) => self.skip(),
                _ => {}
            }
        }
        Block::Table { head, rows }
    }

    fn cells(&mut self) -> Vec<Vec<Inline>> {
        let mut cells = Vec::new();
        while let Some(e) = self.next() {
            match e {
                Event::Start(Tag::TableCell) => cells.push(self.inlines()),
                Event::End(_) => break,
                Event::Start(_) => self.skip(),
                _ => {}
            }
        }
        cells
    }

    /// 读一个已经读了开头的容器里的行内，到它的结尾为止
    fn inlines(&mut self) -> Vec<Inline> {
        let mut out = Vec::new();
        self.inline_into(&mut out, Marks::default());
        out
    }

    fn inline_into(&mut self, out: &mut Vec<Inline>, m: Marks) {
        while let Some(e) = self.next() {
            if matches!(e, Event::End(_)) {
                return;
            }
            self.inline_event(e, out, m);
        }
    }

    fn inline_event(&mut self, e: Event<'a>, out: &mut Vec<Inline>, m: Marks) {
        match e {
            Event::Text(t) => {
                // 原文（看得出反斜杠转义）：`\$` 的反斜杠不在这个字的位置里时补上
                let span = self.spans[self.i - 1].clone();
                let src = self.md.get(span.clone()).unwrap_or(&t);
                if span.start > 0 && self.md.as_bytes().get(span.start - 1) == Some(&b'\\') {
                    self.loose.push('\\');
                }
                self.loose.push_str(src);
                push_text(out, &t, m)
            }
            Event::Code(t) => push_text(out, &t, Marks { code: true, ..m }),
            Event::SoftBreak | Event::HardBreak => {
                self.loose.push('\n');
                push_text(out, "\n", m)
            }
            Event::InlineHtml(h) | Event::Html(h) => {
                if is_br(&h) {
                    push_text(out, "\n", m)
                } else {
                    push_text(out, &h, m)
                }
            }
            Event::InlineMath(t) | Event::DisplayMath(t) => {
                self.loose.push(FORMULA);
                let span = self.spans[self.i - 1].clone();
                match self.formula(&t, span) {
                    // 粗体里的写成粗的（标题里的不加：标题样式已经粗了）
                    Ok(latex) if m.bold && !self.in_heading => {
                        let bold = format!(r"\boldsymbol{{{}}}", bold_prose(&latex));
                        let latex = if crate::math::compile(&bold).is_ok() {
                            bold
                        } else {
                            latex
                        };
                        out.push(Inline::Math { latex })
                    }
                    Ok(latex) => out.push(Inline::Math { latex }),
                    Err(src) => push_text(out, &src, m),
                }
            }
            Event::FootnoteReference(label) => match self.defs.get(label.as_ref()) {
                Some(note) if !self.in_note && !note.is_empty() => out.push(Inline::Footnote {
                    inlines: note.clone(),
                }),
                _ => push_text(out, &format!("[^{label}]"), m),
            },
            Event::Start(Tag::Emphasis) => self.inline_into(out, Marks { italic: true, ..m }),
            Event::Start(Tag::Strong) => self.inline_into(out, Marks { bold: true, ..m }),
            Event::Start(Tag::Strikethrough) => self.inline_into(out, Marks { strike: true, ..m }),
            Event::Start(Tag::Link { dest_url, .. }) => {
                let mut inner = Vec::new();
                self.inline_into(&mut inner, m);
                if link_ok(&dest_url) && !inner.is_empty() {
                    out.push(Inline::Link {
                        url: dest_url.trim().to_string(),
                        inlines: inner,
                    });
                } else {
                    for i in inner {
                        match i {
                            Inline::Text { text, .. } => push_text(out, &text, m),
                            other => out.push(other),
                        }
                    }
                }
            }
            Event::Start(Tag::Image { .. }) => {
                let mut inner = Vec::new();
                self.inline_into(&mut inner, Marks::default());
                let alt = super::plain(&inner);
                let alt = alt.trim();
                let shown = self.lang.image_note(alt);
                push_text(out, &shown, m);
            }
            Event::Start(Tag::Superscript | Tag::Subscript) => self.inline_into(out, m),
            // 行内的位置上出现的块（不该有）：读完、压成字
            Event::Start(tag) => {
                let mut tmp = Vec::new();
                self.block(tag, &mut tmp);
                out.extend(flatten(tmp));
            }
            Event::End(_) | Event::TaskListMarker(_) | Event::Rule => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::neutral::plain;

    fn texts(d: &Doc) -> Vec<String> {
        d.blocks
            .iter()
            .map(|b| match b {
                Block::Heading { level, inlines, .. } => format!("h{level} {}", plain(inlines)),
                Block::Para { inlines, .. } => format!("p {}", plain(inlines)),
                Block::List { ordered, items, .. } => format!(
                    "{} {}",
                    if *ordered { "ol" } else { "ul" },
                    items
                        .iter()
                        .map(|i| format!("{}:{}", i.level, plain(&i.inlines)))
                        .collect::<Vec<_>>()
                        .join(" / ")
                ),
                Block::Quote { inlines, .. } => format!("q {}", plain(inlines)),
                Block::Code { lines, .. } => format!("code {}", lines.join("⏎")),
                Block::Table { head, rows } => format!(
                    "table {} + {}",
                    head.as_ref().map_or(0, Vec::len),
                    rows.len()
                ),
                Block::Rule => "rule".into(),
                other => format!("{other:?}"),
            })
            .collect()
    }

    #[test]
    fn blocks_and_inlines() {
        let md = "# 标题\n\n第一行\n第二行\n\n- a\n  - b\n- [x] c\n\n3. 三\n4. 四\n\n> 引用一\n> 引用二\n\n```rust\nlet a = 1;\n\nlet b = 2;\n```\n\n| x | y |\n|---|---|\n| 1 | 2 |\n\n---\n\n**粗** *斜* ~~删~~ `码` [链](https://a.example) [相对](./b.md) ![图](c.png)<br>换行";
        let d = from_markdown(md, &["[1] 出处".into()]);
        assert_eq!(
            texts(&d),
            [
                "h1 标题",
                "p 第一行\n第二行",
                "ul 0:a / 1:b / 0:c",
                "ol 0:三 / 0:四",
                "q 引用一\n引用二",
                "code let a = 1;⏎⏎let b = 2;",
                "table 2 + 1",
                "rule",
                "p 粗 斜 删 码 链 相对 [图：图]\n换行",
                "h1 出处",
                "p [1] 出处",
            ]
        );
        let Block::List { items, .. } = &d.blocks[2] else {
            panic!()
        };
        assert_eq!(items[2].done, Some(true));
        assert_eq!(items[1].ordered, Some(false));
        let Block::List { start, .. } = &d.blocks[3] else {
            panic!()
        };
        assert_eq!(*start, Some(3));
        let Block::Code { lang, .. } = &d.blocks[5] else {
            panic!()
        };
        assert_eq!(lang.as_deref(), Some("rust"));
        let Block::Para { inlines, .. } = &d.blocks[8] else {
            panic!()
        };
        assert!(matches!(&inlines[0], Inline::Text { bold: true, .. }));
        assert!(
            inlines
                .iter()
                .any(|i| matches!(i, Inline::Link { url, .. } if url == "https://a.example"))
        );
        assert_eq!(
            inlines
                .iter()
                .filter(|i| matches!(i, Inline::Link { .. }))
                .count(),
            1
        );
    }

    #[test]
    fn footnotes_become_real_footnotes() {
        let d = from_markdown(
            "正文[^a]，再一处[^b][^none]。\n\n[^a]: 注一，见[^b]。\n[^b]: 注二",
            &[],
        );
        let Block::Para { inlines, .. } = &d.blocks[0] else {
            panic!()
        };
        let notes: Vec<String> = inlines
            .iter()
            .filter_map(|i| match i {
                Inline::Footnote { inlines } => Some(plain(inlines)),
                _ => None,
            })
            .collect();
        // 注文里的脚注写成字（Word 的脚注里不能再有脚注）；没有注文的照写
        assert_eq!(notes, ["注一，见[^b]。", "注二"]);
        assert!(plain(inlines).ends_with("[^none]。"));
        assert_eq!(d.blocks.len(), 1);
    }

    #[test]
    fn empty_and_odd_input() {
        assert!(from_markdown("", &[]).blocks.is_empty());
        let d = from_markdown("<div>\n原样\n</div>\n\n- \n", &[]);
        assert_eq!(texts(&d)[0], "p <div>\n原样\n</div>");
    }
}

#[cfg(test)]
mod math_tests {
    use super::*;

    fn maths(d: &Doc) -> Vec<String> {
        let mut out = Vec::new();
        for b in &d.blocks {
            let list = match b {
                Block::Para { inlines, .. } | Block::Heading { inlines, .. } => inlines,
                _ => continue,
            };
            for i in list {
                if let Inline::Math { latex } = i {
                    out.push(latex.clone());
                }
            }
        }
        out
    }

    #[test]
    fn unpaired_display_math_is_noted() {
        for md in [
            "前 $$\\frac{a}{b$$ 后",
            "$$\n\\frac{a}{b\n$$",
            "一 $$\\sqrt{x$$ 二",
        ] {
            let (d, w) = from_markdown_noted(md, &[]);
            assert!(!w.is_empty() && w[0].contains("像公式"), "{md}: {w:?}");
            assert!(maths(&d).is_empty(), "{md}");
            assert!(
                crate::neutral::plain(match &d.blocks[0] {
                    Block::Para { inlines, .. } => inlines,
                    b => panic!("{b:?}"),
                })
                .contains("$$")
            );
        }
        let (_, w) = from_markdown_noted("一 $$\\sqrt{x$$ 二\n\n三 $$\\frac{a}{b$$ 四", &[]);
        assert_eq!(w.len(), 2, "{w:?}");
        // 不误报：代码里的、不像公式的、认出来的、单个美元号
        for md in [
            "`$$x{$$`",
            "```\n$$x{$$\n```",
            "$$ 100 $$ 元",
            "价格 $5 到 $10",
            "$$x^2$$",
            "好的 $x+1$ 和 $$y$$",
        ] {
            let (_, w) = from_markdown_noted(md, &[]);
            assert!(w.is_empty(), "{md}: {w:?}");
        }
    }

    #[test]
    fn stray_display_marks_across_formulas_are_noted() {
        // 花括号不配对的 `$$` 被 pulldown-cmark 和后面公式的 `$$` 配成一对：按整段算
        for md in [
            r"a $$\frac{a}{b$$ and $$x$$ c",
            r"a $$\frac{a}{b$$ b $$c$$ d $$\frac{e$$",
            r"**a $$\frac{a}{b$$** and $$x$$ c",
        ] {
            let (_, w) = from_markdown_noted(md, &[]);
            assert!(!w.is_empty(), "{md}");
            assert!(w.iter().all(|x| x.contains("$$")), "{md}: {w:?}");
        }
        // 反斜杠转义的美元号是字面的，不报
        for md in [
            r"写 \$\$a+b\$\$ 字面",
            r"写 \$$a+b\$$ 字面",
            r"好的 $x+1$ 和 $$y$$ 再 $z$",
            r"**粗 $x$** 和 $$y$$",
        ] {
            let (_, w) = from_markdown_noted(md, &[]);
            assert!(w.is_empty(), "{md}: {w:?}");
        }
        assert_eq!(unescaped_marks(r"\$\$a$$b\\$$"), [5, 10]);
    }

    #[test]
    fn inline_math_in_bold_is_bold() {
        let (d, _) = from_markdown_noted("**粗 $x+1$** 和 $y$ 和 *斜 $z$*", &[]);
        assert_eq!(maths(&d), [r"\boldsymbol{x+1}", "y", "z"]);
        // 标题里的不加（样式已经粗了）
        let (d, _) = from_markdown_noted("# 题 **$E$**", &[]);
        assert_eq!(maths(&d), ["E"]);
        // 公式里的正文字也粗
        let (d, _) = from_markdown_noted(r"**粗 $\text{abc} x$ 粗**", &[]);
        let m = maths(&d);
        assert_eq!(m.len(), 1);
        let w = crate::math::compile(&m[0]).unwrap();
        assert!(w.latex.contains(r"\textbf{abc}"), "{}", w.latex);
    }
}
