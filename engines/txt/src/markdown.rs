//! Markdown：按块切单元，位置是标题路径 + 本节第几段 + 起止行（`docs/design.md` §3.2）。
//!
//! 用 pulldown-cmark 带原文偏移的迭代器，只看最外层的块：标题、段落、代码块、表格、引用、HTML 块、脚注各一个单元，
//! 列表拆成每个最外层的项。单元的文字是原文里那一段（Markdown 原样，只统一了换行）。
//! front matter（`---` YAML 或 `+++` TOML）不进单元，放 `meta.front_matter`。
//!
//! Pomelo 见字如面的写法（`src/pomelo.rs`）：`#标签` 进 `meta.tags`；柚子链接、嵌入、Markdown 链接、图片进
//! 单元的 `links`；`> [!NOTE]` 这类引用是提示框单元；标题和 find 比的字去掉 Bear 的记号，柚子链接换成显示的字。

use std::ops::Range;

use pulldown_cmark::{Event, Options as MdOptions, Parser, Tag, TagEnd};

use crate::text::line_count;
use crate::{
    Anchor, Document, Error, Field, Format, FrontMatter, Link, LinkKind, Loc, Meta, Options,
    OutlineItem, Unit, UnitKind, encoding, obsidian, pomelo,
};

/// pulldown-cmark 的选项（读单元、取 find 比的字都用它）。front matter 不交给它认：它把文档中间两条 `---` 之间的
/// 也当成 front matter，见 [`front_matter_range`]。
const MD: MdOptions = MdOptions::ENABLE_TABLES
    .union(MdOptions::ENABLE_STRIKETHROUGH)
    .union(MdOptions::ENABLE_TASKLISTS)
    .union(MdOptions::ENABLE_FOOTNOTES)
    .union(MdOptions::ENABLE_HEADING_ATTRIBUTES)
    .union(MdOptions::ENABLE_MATH);

pub(crate) fn read(bytes: &[u8], opts: &Options) -> Result<Document, Error> {
    opts.cancel.check()?;
    let d = encoding::decode(bytes, opts.encoding.as_deref())?;
    opts.cancel.check()?;
    let parsed = parse(&d.text, opts)?;
    let title = parsed
        .front_matter
        .as_ref()
        .and_then(|f| field(f, &["title"]))
        .or_else(|| {
            parsed
                .headings
                .iter()
                .find(|h| h.level == 1)
                .map(|h| h.title.clone())
        });
    let fm = parsed.front_matter.as_ref();
    let meta = Meta {
        title,
        creators: fm
            .and_then(|f| find_field(f, &["author", "authors", "creator"]))
            .map(|f| {
                // 一行一个列出来的作者分开算；`[a, b]` 写法的照原样算一个
                if f.items.is_empty() || f.value.starts_with('[') {
                    vec![f.value.clone()]
                } else {
                    f.items.clone()
                }
            })
            .unwrap_or_default(),
        language: fm.and_then(|f| field(f, &["lang", "language"])),
        date: fm.and_then(|f| field(f, &["date"])),
        encoding: Some(d.encoding),
        newline: d.newline,
        front_matter: parsed.front_matter,
        bytes: bytes.len() as u64,
        lines: line_count(&d.text),
        tags: parsed.tags,
        ..Meta::default()
    };
    Ok(Document {
        format: Format::Markdown,
        meta,
        outline: outline(&parsed.headings),
        units: parsed.units,
    })
}

struct Parsed {
    units: Vec<Unit>,
    /// 每个单元在原文里的区间（和 `units` 一一对应）。
    ranges: Vec<Range<usize>>,
    headings: Vec<Heading>,
    front_matter: Option<FrontMatter>,
    tags: Vec<String>,
}

struct Heading {
    title: String,
    level: u8,
    loc: Loc,
}

/// 每行开头的字节位置，换算行号用。
struct Lines(Vec<usize>);

impl Lines {
    fn new(text: &str) -> Self {
        let mut starts = vec![0];
        starts.extend(text.match_indices('\n').map(|(i, _)| i + 1));
        Self(starts)
    }

    /// 字节位置所在的行（从 1 起）。
    fn of(&self, byte: usize) -> u32 {
        self.0.partition_point(|s| *s <= byte) as u32
    }

    /// 一段原文的起止行：末尾的换行不算下一行。
    fn span(&self, text: &str, range: &Range<usize>) -> (u32, u32) {
        let slice = &text[range.clone()];
        let end = range.start + slice.trim_end_matches('\n').len();
        (
            self.of(range.start),
            self.of(end.saturating_sub(1).max(range.start)),
        )
    }
}

fn parse(text: &str, opts: &Options) -> Result<Parsed, Error> {
    let lines = Lines::new(text);
    let mut out = Parsed {
        units: vec![],
        ranges: vec![],
        headings: vec![],
        front_matter: None,
        tags: vec![],
    };
    // 当前的标题路径（层级、标题）和本节已经有几段
    let mut path: Vec<(u8, String)> = vec![];
    let mut paragraph = 0u32;
    // 正在走的块：标签的嵌套深度，0 是最外层
    let mut depth = 0usize;
    // 最外层是列表时，列表项在深度 1
    let mut in_list = false;
    // 正在收的标题：层级、原文区间、`{#id}` 写的锚点
    let mut heading: Option<(u8, Range<usize>, Option<String>)> = None;
    // front matter 只认文件开头的那一块；涂成空行再交给 pulldown-cmark，位置不变
    let front_range = front_matter_range(text);
    let masked_front;
    let source = match &front_range {
        Some(r) => {
            out.front_matter = Some(front_matter(text, &lines, r));
            masked_front = pomelo::mask(text, std::slice::from_ref(r));
            masked_front.as_str()
        }
        None => text,
    };
    // Obsidian 注释（代码、公式里的 `%%` 不算）
    let comments = if source.contains("%%") {
        obsidian::comments(&pomelo::mask(source, &literal_ranges(source)))
    } else {
        vec![]
    };
    let commented = |at: usize| comments.iter().any(|c| c.start < at && at < c.end);
    // 代码（行内代码、代码块）在原文里的区间：里面的 `#`、`[[` 不算
    let mut code: Vec<Range<usize>> = vec![];
    // 没关上的 Markdown 链接、图片（种类、区间、指向、显示的字）和收完的
    let mut open: Vec<(LinkKind, Range<usize>, String, String)> = vec![];
    let mut md_links: Vec<(LinkKind, Range<usize>, String, String)> = vec![];
    for (n, (event, range)) in Parser::new_ext(source, MD).into_offset_iter().enumerate() {
        if n % 4096 == 0 {
            opts.cancel.check()?;
        }
        match event {
            Event::Start(tag) => {
                match &tag {
                    Tag::CodeBlock(_) => code.push(range.clone()),
                    Tag::Link { dest_url, .. } => open.push((
                        LinkKind::Link,
                        range.clone(),
                        dest_url.to_string(),
                        String::new(),
                    )),
                    Tag::Image { dest_url, .. } => open.push((
                        LinkKind::Image,
                        range.clone(),
                        dest_url.to_string(),
                        String::new(),
                    )),
                    _ => {}
                }
                if depth == 0 {
                    match &tag {
                        // 注释里的标题不进目录、标题路径，当普通的一段
                        Tag::Heading { .. } if commented(range.start) => {
                            paragraph += 1;
                            let kind = UnitKind::Paragraph;
                            push(&mut out, text, &lines, &range, kind, &path, paragraph);
                        }
                        Tag::Heading { level, id, .. } => {
                            heading = Some((
                                *level as u8,
                                range.clone(),
                                id.as_ref().map(|i| i.to_string()),
                            ))
                        }
                        Tag::List(_) => in_list = true,
                        _ => {
                            if let Some(kind) = block_kind(&tag) {
                                paragraph += 1;
                                push(&mut out, text, &lines, &range, kind, &path, paragraph);
                            }
                        }
                    }
                } else if depth == 1 && in_list && matches!(tag, Tag::Item) {
                    paragraph += 1;
                    push(
                        &mut out,
                        text,
                        &lines,
                        &range,
                        UnitKind::ListItem,
                        &path,
                        paragraph,
                    );
                }
                depth += 1;
            }
            Event::End(end) => {
                depth -= 1;
                if matches!(end, TagEnd::Link | TagEnd::Image)
                    && let Some(link) = open.pop()
                {
                    md_links.push(link);
                }
                if depth == 0 {
                    match end {
                        TagEnd::Heading(_) => {
                            if let Some((level, r, id)) = heading.take() {
                                while path.last().is_some_and(|(l, _)| *l >= level) {
                                    path.pop();
                                }
                                path.push((level, heading_title(slice(text, &r))));
                                paragraph = 0;
                                let titles: Vec<String> =
                                    path.iter().map(|(_, t)| t.clone()).collect();
                                let (first, last) = lines.span(text, &r);
                                let loc = Loc::Section {
                                    path: titles,
                                    paragraph: 0,
                                    first,
                                    last,
                                };
                                let mut unit = Unit::new(
                                    loc.clone(),
                                    UnitKind::Heading { level },
                                    slice(text, &r),
                                );
                                // `# 简介 {#introduction}`（VitePress、Hugo、pandoc 的写法）：锚点进 ids，不进标题
                                if let Some(id) = id {
                                    unit.ids.push(crate::Anchor { id, at: 0 });
                                }
                                out.units.push(unit);
                                out.ranges.push(r);
                                out.headings.push(Heading {
                                    title: path.last().unwrap().1.clone(),
                                    level,
                                    loc,
                                });
                            }
                        }
                        TagEnd::List(_) => in_list = false,
                        _ => {}
                    }
                }
            }
            Event::Text(t) | Event::InlineMath(t) | Event::DisplayMath(t) => {
                for l in &mut open {
                    l.3.push_str(&t);
                }
            }
            Event::Code(t) => {
                code.push(range.clone());
                for l in &mut open {
                    l.3.push_str(&t);
                }
            }
            _ => {}
        }
    }
    // 标签和柚子链接照 Pomelo 认，代码和 front matter 里的不算
    code.extend(front_range);
    let masked = pomelo::mask(text, &code);
    // 注释里的不算标签
    out.tags = pomelo::tags(&pomelo::mask(&masked, &comments));
    let wikis = pomelo::wikis(text, &masked);
    let mut links: Vec<Link> = wikis
        .iter()
        .map(|w| Link {
            at: w.range.start,
            kind: if w.embed {
                LinkKind::Embed
            } else {
                LinkKind::Wiki
            },
            target: w.target.clone(),
            text: w.shown(),
        })
        .collect();
    // 和柚子链接重叠的 Markdown 链接（`[[x]](y)`）算柚子链接，Bear 也这样画
    links.extend(
        md_links
            .into_iter()
            .filter(|(_, r, _, _)| {
                !wikis
                    .iter()
                    .any(|w| r.start < w.range.end && w.range.start < r.end)
            })
            .map(|(kind, r, target, text)| Link {
                at: r.start,
                kind,
                target,
                text,
            }),
    );
    links.sort_by_key(|l| l.at);
    for mut link in links {
        let i = out.ranges.partition_point(|r| r.start <= link.at);
        if i > 0 && link.at < out.ranges[i - 1].end {
            link.at -= out.ranges[i - 1].start;
            out.units[i - 1].links.push(link);
        }
    }
    obsidian_marks(&mut out, &comments);
    Ok(out)
}

/// 代码和公式在原文里的区间（认注释前先涂掉）。
fn literal_ranges(source: &str) -> Vec<Range<usize>> {
    Parser::new_ext(source, MD)
        .into_offset_iter()
        .filter(|(event, _)| {
            matches!(
                event,
                Event::Start(Tag::CodeBlock(_))
                    | Event::Code(_)
                    | Event::InlineMath(_)
                    | Event::DisplayMath(_)
            )
        })
        .map(|(_, r)| r)
        .collect()
}

/// 给单元记上注释记号（find 比的字要去掉）和块编号（`^id`，进 `ids`）。单独一行的 `^id` 算前一个单元的。
fn obsidian_marks(out: &mut Parsed, comments: &[Range<usize>]) {
    for m in obsidian::markers(comments) {
        let i = out.ranges.partition_point(|r| r.start <= m.start);
        if i > 0 && m.end <= out.ranges[i - 1].start + out.units[i - 1].text.len() {
            let start = out.ranges[i - 1].start;
            out.units[i - 1]
                .comment_marks
                .push(m.start - start..m.end - start);
        }
    }
    for i in 0..out.units.len() {
        let unit = &out.units[i];
        if unit.kind == UnitKind::Code || !unit.text.contains('^') {
            continue;
        }
        let code: Vec<Range<usize>> = literal_ranges(&unit.text);
        let masked = pomelo::mask(&unit.text, &code);
        let every_line = unit.kind == UnitKind::ListItem;
        let found: Vec<Anchor> = obsidian::block_ids(&masked, every_line)
            .into_iter()
            .map(|(at, id)| Anchor { id: id.into(), at })
            .collect();
        match found.first() {
            Some(a) if i > 0 && a.id == unit.text.trim() => {
                let id = a.id.clone();
                out.units[i - 1].ids.push(Anchor { id, at: 0 });
            }
            _ => out.units[i].ids.extend(found),
        }
    }
}

/// 标题的字：去掉行内标记和 Bear 的记号（和 find 比的字一样）、整段 `%%注释%%` 和末尾的块编号，换行换成空格。
fn heading_title(raw: &str) -> String {
    let masked = pomelo::mask(raw, &literal_ranges(raw));
    let mut hidden = obsidian::comments(&masked);
    hidden.extend(
        obsidian::block_ids(&masked, true)
            .into_iter()
            .map(|(at, id)| at..at + id.len()),
    );
    let mut edits: Vec<_> = hidden.into_iter().map(|r| (r, String::new())).collect();
    edits.sort_by_key(|(r, _)| r.start);
    Plain::new(raw)
        .edit(raw, &edits)
        .text
        .replace('\n', " ")
        .trim()
        .to_string()
}

fn block_kind(tag: &Tag) -> Option<UnitKind> {
    Some(match tag {
        Tag::Paragraph | Tag::HtmlBlock | Tag::FootnoteDefinition(_) => UnitKind::Paragraph,
        Tag::CodeBlock(_) => UnitKind::Code,
        Tag::Table(_) => UnitKind::Table,
        Tag::BlockQuote(_) => UnitKind::Quote,
        _ => return None,
    })
}

/// 原文里的一段，去掉末尾的换行。
fn slice<'a>(text: &'a str, r: &Range<usize>) -> &'a str {
    text[r.clone()].trim_end_matches('\n')
}

fn push(
    out: &mut Parsed,
    text: &str,
    lines: &Lines,
    r: &Range<usize>,
    kind: UnitKind,
    path: &[(u8, String)],
    paragraph: u32,
) {
    let body = slice(text, r);
    if body.trim().is_empty() {
        return;
    }
    // `> [!NOTE]` 这类引用是提示框
    let kind = match (kind, pomelo::callout(body.lines().next().unwrap_or(""))) {
        (UnitKind::Quote, Some((callout, _))) => UnitKind::Callout { callout },
        (kind, _) => kind,
    };
    let (first, last) = lines.span(text, r);
    let loc = Loc::Section {
        path: path.iter().map(|(_, t)| t.clone()).collect(),
        paragraph,
        first,
        last,
    };
    out.units.push(Unit::new(loc, kind, body));
    out.ranges.push(r.clone());
}

/// 文件开头的 front matter 在原文里的区间（到结尾的分隔线为止，不含它后面的换行）：第一行是 `---`（YAML）或 `+++`
/// （TOML），第二行不是空行，后面有一行 `---` / `...`（YAML）或 `+++` 关上。别的地方的 `---` 是分隔线。
fn front_matter_range(text: &str) -> Option<Range<usize>> {
    let mut lines = text.split_inclusive('\n');
    let first = lines.next()?;
    let fence = match first.trim_end() {
        f @ ("---" | "+++") => f,
        _ => return None,
    };
    let mut at = first.len();
    let mut second = true;
    for line in lines {
        let l = line.trim_end();
        if second && l.is_empty() {
            return None;
        }
        second = false;
        if l == fence || (fence == "---" && l == "...") {
            return Some(0..at + line.trim_end_matches('\n').len());
        }
        at += line.len();
    }
    None
}

/// front matter：`raw` 是上下分隔线之间的原文，`fields` 是顶层单行的 `键: 值`（TOML 是 `键 = 值`）。
fn front_matter(text: &str, lines: &Lines, r: &Range<usize>) -> FrontMatter {
    let block = slice(text, r);
    let mut body: Vec<&str> = block.split('\n').collect();
    let toml = body.first().is_some_and(|l| l.trim() == "+++");
    // 去掉上下的分隔线
    if !body.is_empty() {
        body.remove(0);
    }
    if body
        .last()
        .is_some_and(|l| matches!(l.trim(), "---" | "..." | "+++"))
    {
        body.pop();
    }
    let raw = body.join("\n");
    let mut fields = vec![];
    let mut k = 0;
    while k < body.len() {
        let line = body[k];
        k += 1;
        if line.starts_with([' ', '\t', '-', '#']) {
            continue;
        }
        let sep = if toml { '=' } else { ':' };
        let Some((k_, v)) = line.split_once(sep) else {
            continue;
        };
        let (key, v) = (k_.trim(), v.trim());
        if key.is_empty() || key.contains(' ') {
            continue;
        }
        let (value, items) = if v.is_empty() && !toml {
            // `键:` 下面一行一个 `- 项`
            let items: Vec<String> = body[k..]
                .iter()
                .map_while(|l| {
                    let l = l.trim();
                    l.strip_prefix("- ").or((l == "-").then_some(""))
                })
                .map(|i| unquote(i.trim()).to_string())
                .collect();
            k += items.len();
            let items: Vec<String> = items.into_iter().filter(|i| !i.is_empty()).collect();
            (items.join(", "), items)
        } else {
            (unquote(v).to_string(), flow_list(v))
        };
        if value.is_empty() {
            continue;
        }
        fields.push(Field {
            key: key.to_string(),
            value,
            items,
        });
    }
    let (first, last) = lines.span(text, r);
    FrontMatter {
        raw,
        fields,
        first,
        last,
    }
}

/// 写在一行里的列表 `[a, "b, c"]` 的各项；不是列表（含 `[[链接]]`）交空的。
fn flow_list(v: &str) -> Vec<String> {
    let Some(inner) = v.strip_prefix('[').and_then(|v| v.strip_suffix(']')) else {
        return vec![];
    };
    if inner.starts_with('[') {
        return vec![];
    }
    let mut items = vec![];
    let (mut from, mut quote) = (0, None);
    for (i, c) in inner.char_indices() {
        match quote {
            Some(q) if c == q => quote = None,
            Some(_) => {}
            None if matches!(c, '"' | '\'') && inner[from..i].trim().is_empty() => quote = Some(c),
            None if c == ',' => {
                items.push(&inner[from..i]);
                from = i + 1;
            }
            None => {}
        }
    }
    items.push(&inner[from..]);
    items
        .into_iter()
        .map(|i| unquote(i.trim()).to_string())
        .filter(|i| !i.is_empty())
        .collect()
}

fn unquote(v: &str) -> &str {
    for q in ['"', '\''] {
        if v.len() >= 2 && v.starts_with(q) && v.ends_with(q) {
            return &v[1..v.len() - 1];
        }
    }
    v
}

fn find_field<'a>(f: &'a FrontMatter, keys: &[&str]) -> Option<&'a Field> {
    f.fields
        .iter()
        .find(|x| keys.iter().any(|k| x.key.eq_ignore_ascii_case(k)))
}

fn field(f: &FrontMatter, keys: &[&str]) -> Option<String> {
    find_field(f, keys).map(|x| x.value.clone())
}

/// front matter 里的属性当一段看（不是单元：读成单元的只有正文）：find 找得到，`txt_read` 的 `lines`、
/// `txt_edit` 的 `key` 指得到。位置是行号。
pub(crate) fn front_unit(doc: &Document) -> Option<Unit> {
    let fm = doc.meta.front_matter.as_ref()?;
    if doc.format != Format::Markdown || fm.raw.trim().is_empty() {
        return None;
    }
    let first = fm.first + 1;
    let last = first + fm.raw.matches('\n').count() as u32;
    let loc = Loc::Lines { first, last };
    let mut unit = Unit::new(loc, UnitKind::Paragraph, fm.raw.clone());
    unit.key = format!("fm-{}", engine_core::stable_id::of(&fm.raw));
    Some(unit)
}

/// 标题按层级建成树；跳级的（`#` 下面直接 `###`）挂在最近的上一级下面。
fn outline(headings: &[Heading]) -> Vec<OutlineItem> {
    let mut out = vec![];
    for h in headings {
        OutlineItem::insert(
            &mut out,
            OutlineItem {
                title: h.title.clone(),
                level: h.level,
                loc: h.loc.clone(),
                children: vec![],
            },
        );
    }
    out
}

/// find 用的文字：一个 Markdown 单元去掉行内标记（`**`、`` ` ``、`[文字](链接)`、标题的 `#`、列表和引用的记号）后的文字，
/// 外加每一小段在原文里的字节区间，命中后用 [`Plain::raw`] 换回原文的位置。
///
/// 见字如面的写法（`src/pomelo.rs`）也去掉：`==` 和色块、`~下划线~` 的 `~`、`:pm-图标:`、折叠记号、提示框的 `[!NOTE]`；
/// 柚子链接换成显示的字（`[[摸鱼读读/夜航西飞]]` → 夜航西飞，`[[目标|字]]` → 字）；公式留原文（不带 `$`）。
pub(crate) struct Plain {
    pub text: String,
    /// （在 `text` 里的起点，原文的区间）
    pieces: Vec<(usize, Range<usize>)>,
}

impl Plain {
    /// 单独一段原文的 find 比的字（注释记号按这一段里配对）。
    pub(crate) fn new(raw: &str) -> Self {
        let marks = if raw.contains("%%") {
            let comments = obsidian::comments(&pomelo::mask(raw, &literal_ranges(raw)));
            obsidian::markers(&comments).collect()
        } else {
            vec![]
        };
        Self::with(raw, &marks)
    }

    /// 一个单元的 find 比的字（注释记号照读整份时认出的）。
    pub(crate) fn of(unit: &Unit) -> Self {
        Self::with(&unit.text, &unit.comment_marks)
    }

    fn with(raw: &str, comment_marks: &[Range<usize>]) -> Self {
        let mut p = Plain {
            text: String::new(),
            pieces: vec![],
        };
        // 代码、公式的区间（里面的记号不去），各层引用从哪起（提示框的记号在它第一行）
        let mut code = vec![];
        let mut math = vec![];
        let mut quotes = vec![];
        for (event, r) in Parser::new_ext(raw, MD).into_offset_iter() {
            match event {
                Event::Start(Tag::BlockQuote(_)) => quotes.push(r.start),
                Event::Start(Tag::CodeBlock(_)) => code.push(r),
                Event::Code(t) => {
                    code.push(r.clone());
                    p.push(&t, r);
                }
                Event::InlineMath(t) | Event::DisplayMath(t) => {
                    math.push(r.clone());
                    p.push(&t, r);
                }
                Event::Text(t) | Event::Html(t) => p.push(&t, r),
                Event::SoftBreak | Event::HardBreak => p.push("\n", r),
                // 块和格子之间留一个换行，免得两边的字连成一个词
                Event::End(
                    TagEnd::Paragraph
                    | TagEnd::Item
                    | TagEnd::TableCell
                    | TagEnd::TableRow
                    | TagEnd::TableHead
                    | TagEnd::Heading(_)
                    | TagEnd::CodeBlock,
                ) if !p.text.ends_with('\n') && !p.text.is_empty() => p.push("\n", r.end..r.end),
                _ => {}
            }
        }
        let mut edits = bear_edits(raw, &code, &math, &quotes);
        edits.extend(comment_marks.iter().map(|r| (r.clone(), String::new())));
        edits.sort_by_key(|(r, _)| r.start);
        p.edit(raw, &edits).trim_start()
    }

    /// 去掉开头的换行（提示框的 `[!NOTE]` 那一行去掉后剩下的）。
    fn trim_start(mut self) -> Plain {
        let n = self.text.len() - self.text.trim_start_matches('\n').len();
        if n == 0 {
            return self;
        }
        self.text.drain(..n);
        let ends: Vec<usize> = self
            .pieces
            .iter()
            .skip(1)
            .map(|(s, _)| *s)
            .chain([self.text.len() + n])
            .collect();
        self.pieces = self
            .pieces
            .into_iter()
            .zip(ends)
            .filter(|(_, end)| *end > n)
            .map(|((start, r), _)| (start.saturating_sub(n), r))
            .collect();
        self
    }

    fn push(&mut self, s: &str, r: Range<usize>) {
        self.pieces.push((self.text.len(), r));
        self.text.push_str(s);
    }

    /// 照原文的区间改：区间里的字去掉，换成给的字（柚子链接换成显示的字，记号换成空的）。
    /// 原样照搬的小段按字切；转义过的小段整个在区间里才去掉。
    fn edit(self, raw: &str, edits: &[(Range<usize>, String)]) -> Plain {
        if edits.is_empty() {
            return self;
        }
        // 按起点排好，重叠的只留前一个
        let mut list: Vec<&(Range<usize>, String)> = vec![];
        for e in edits {
            if list.last().is_none_or(|l| l.0.end <= e.0.start) {
                list.push(e);
            }
        }
        let covering = |pos: usize| -> Option<&Range<usize>> {
            let i = list.partition_point(|(r, _)| r.start <= pos);
            (i > 0 && pos < list[i - 1].0.end).then(|| &list[i - 1].0)
        };
        let mut out = Plain {
            text: String::new(),
            pieces: vec![],
        };
        // 下一个还没放进去的改动；起点到了就先放它换上的字
        let mut next = 0;
        let mut emit = |out: &mut Plain, upto: usize| {
            while next < list.len() && list[next].0.start <= upto {
                let (r, with) = list[next];
                if !with.is_empty() {
                    out.push(with, r.clone());
                }
                next += 1;
            }
            list.get(next).map(|(r, _)| r.start)
        };
        for (k, (start, r)) in self.pieces.iter().enumerate() {
            let end = self.pieces.get(k + 1).map_or(self.text.len(), |(s, _)| *s);
            let s = &self.text[*start..end];
            let anchor = raw
                .get(r.clone())
                .and_then(|src| src.find(s))
                .filter(|_| !s.is_empty())
                .map(|off| r.start + off);
            match anchor {
                Some(a) => {
                    let end = a + s.len();
                    let mut cur = a;
                    while cur < end {
                        let upcoming = emit(&mut out, cur);
                        if let Some(e) = covering(cur) {
                            cur = e.end.min(end);
                            continue;
                        }
                        let stop = upcoming.map_or(end, |x| x.clamp(cur, end));
                        out.push(&s[cur - a..stop - a], cur..stop);
                        cur = stop;
                    }
                }
                None => {
                    emit(&mut out, r.start);
                    let covered = list.iter().any(|(e, _)| {
                        if r.is_empty() {
                            e.start < r.start && r.start < e.end
                        } else {
                            e.start <= r.start && r.end <= e.end
                        }
                    });
                    if !covered {
                        out.push(s, r.clone());
                    }
                }
            }
        }
        emit(&mut out, usize::MAX);
        out
    }

    /// `text` 里的字节区间 → 原文里的字节区间（原样照搬的小段精确到字，转义过的落在那一小段的起点）。
    /// 末尾的字节落在多字节字中间时，由 `Unit::locate` 收回字边。
    pub(crate) fn raw(&self, range: Range<usize>, raw: &str) -> Range<usize> {
        let map = |at: usize| -> usize {
            let k = self
                .pieces
                .partition_point(|(start, _)| *start <= at)
                .saturating_sub(1);
            let Some((start, r)) = self.pieces.get(k) else {
                return 0;
            };
            let end = self.pieces.get(k + 1).map_or(self.text.len(), |(s, _)| *s);
            let piece = &self.text[*start..end];
            // 原文里这一小段（行内代码的原文带着反引号）里找它从哪起；找不到（转义、实体）就落在起点
            match raw.get(r.clone()).and_then(|src| src.find(piece)) {
                Some(off) => (r.start + off + (at - start)).min(r.end),
                None => r.start,
            }
        };
        let start = map(range.start);
        let end = if range.end > range.start {
            map(range.end - 1) + 1
        } else {
            start
        };
        start..end.max(start).min(raw.len())
    }
}

/// 一个单元里见字如面的记号要怎么改（原文的区间，换上的字）：柚子链接换成显示的字；高亮、下划线、图标、折叠记号、
/// 提示框的 `[!NOTE]`（嵌套的也算）去掉。代码里的都不动，公式里的记号也不去。
fn bear_edits(
    raw: &str,
    code: &[Range<usize>],
    math: &[Range<usize>],
    quotes: &[usize],
) -> Vec<(Range<usize>, String)> {
    let wikis = pomelo::wikis(raw, &pomelo::mask(raw, code));
    let mut out: Vec<(Range<usize>, String)> =
        wikis.iter().map(|w| (w.range.clone(), w.shown())).collect();
    let mut hidden: Vec<Range<usize>> = code.iter().chain(math).cloned().collect();
    hidden.extend(wikis.iter().map(|w| w.range.clone()));
    out.extend(
        pomelo::marks(&pomelo::mask(raw, &hidden))
            .into_iter()
            .map(|r| (r, String::new())),
    );
    for &at in quotes {
        if let Some((_, r)) = pomelo::callout(raw[at..].lines().next().unwrap_or("")) {
            out.push((at + r.start..at + r.end, String::new()));
        }
    }
    out.sort_by_key(|(r, _)| r.start);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(s: &str) -> Document {
        read(s.as_bytes(), &Options::default()).unwrap()
    }

    fn sec(u: &Unit) -> (Vec<&str>, u32, u32, u32) {
        match &u.loc {
            Loc::Section {
                path,
                paragraph,
                first,
                last,
            } => (
                path.iter().map(String::as_str).collect(),
                *paragraph,
                *first,
                *last,
            ),
            _ => unreachable!(),
        }
    }

    #[test]
    fn sections_and_paragraphs() {
        let d = doc(
            "开头一段。\n\n# 一\n\n第一段\n两行。\n\n## 甲\n\n- a\n- b\n  - c\n\n# 二\n\n```\n# 不是标题\n```\n",
        );
        let got: Vec<_> = d
            .units
            .iter()
            .map(|u| (sec(u), u.kind, u.text.as_str()))
            .collect();
        assert_eq!(
            got,
            vec![
                ((vec![], 1, 1, 1), UnitKind::Paragraph, "开头一段。"),
                (
                    (vec!["一"], 0, 3, 3),
                    UnitKind::Heading { level: 1 },
                    "# 一"
                ),
                ((vec!["一"], 1, 5, 6), UnitKind::Paragraph, "第一段\n两行。"),
                (
                    (vec!["一", "甲"], 0, 8, 8),
                    UnitKind::Heading { level: 2 },
                    "## 甲"
                ),
                ((vec!["一", "甲"], 1, 10, 10), UnitKind::ListItem, "- a"),
                (
                    (vec!["一", "甲"], 2, 11, 12),
                    UnitKind::ListItem,
                    "- b\n  - c"
                ),
                (
                    (vec!["二"], 0, 14, 14),
                    UnitKind::Heading { level: 1 },
                    "# 二"
                ),
                (
                    (vec!["二"], 1, 16, 18),
                    UnitKind::Code,
                    "```\n# 不是标题\n```"
                ),
            ]
        );
        assert_eq!(d.meta.title.as_deref(), Some("一"));
        assert_eq!(d.outline.len(), 2);
        assert_eq!(d.outline[0].children[0].title, "甲");
        assert_eq!(d.units[4].loc.label(), "一 › 甲，第 1 段（第 10 行）");
    }

    #[test]
    fn setext_and_inline_markup_in_titles() {
        let d = doc("标题 *一*\n=====\n\n正文。\n\n小节 `二`\n----\n\n正文二。\n");
        assert_eq!(d.outline[0].title, "标题 一");
        assert_eq!(d.outline[0].children[0].title, "小节 二");
        assert_eq!(sec(&d.units[0]), (vec!["标题 一"], 0, 1, 2));
        assert_eq!(d.units[0].text, "标题 *一*\n=====");
        assert_eq!(sec(&d.units[3]), (vec!["标题 一", "小节 二"], 1, 9, 9));
    }

    #[test]
    fn front_matter_goes_to_meta() {
        let d = doc(
            "---\ntitle: \"笔记\"\nauthor: 某人\ntags:\n  - a\ndate: 2026-11-27\n---\n\n# 正文标题\n\n一段。\n",
        );
        let fm = d.meta.front_matter.as_ref().unwrap();
        assert_eq!((fm.first, fm.last), (1, 7));
        assert_eq!(
            fm.raw,
            "title: \"笔记\"\nauthor: 某人\ntags:\n  - a\ndate: 2026-11-27"
        );
        let keys: Vec<_> = fm
            .fields
            .iter()
            .map(|f| (f.key.as_str(), f.value.as_str()))
            .collect();
        assert_eq!(
            keys,
            vec![
                ("title", "笔记"),
                ("author", "某人"),
                ("tags", "a"),
                ("date", "2026-11-27")
            ]
        );
        assert_eq!(fm.fields[2].items, ["a"]);
        assert_eq!(d.meta.title.as_deref(), Some("笔记"));
        assert_eq!(d.meta.creators, vec!["某人".to_string()]);
        assert_eq!(d.units.len(), 2);
        assert_eq!(sec(&d.units[0]).2, 9);
        let toml = doc("+++\ntitle = 'T'\n+++\n\n正文\n");
        assert_eq!(toml.meta.title.as_deref(), Some("T"));
    }

    #[test]
    fn only_the_top_block_is_front_matter() {
        // 中间两条分隔线之间是正文（pulldown-cmark 会当成 front matter）
        let d = doc("# 标题\n\n- 一项\n\n---\n**中间**的一段\n\n### 小节\n\n---\n\n最后\n");
        assert!(d.meta.front_matter.is_none());
        let texts: Vec<_> = d.units.iter().map(|u| u.text.as_str()).collect();
        assert_eq!(
            texts,
            ["# 标题", "- 一项", "**中间**的一段", "### 小节", "最后"]
        );
        // 第二行是空行的是分隔线
        assert!(doc("---\n\n正文\n---\n").meta.front_matter.is_none());
        // 没关上的不算
        assert!(doc("---\ntitle: x\n\n正文\n").meta.front_matter.is_none());
        let fm = doc("---\ntitle: x\n...\n\n正文\n")
            .meta
            .front_matter
            .unwrap();
        assert_eq!((fm.raw.as_str(), fm.first, fm.last), ("title: x", 1, 3));
    }

    #[test]
    fn heading_anchors_go_to_ids() {
        let d = doc("# 简介 {#introduction}\n\n正文\n");
        assert_eq!(d.outline[0].title, "简介");
        assert_eq!(d.units[0].ids[0].id, "introduction");
        assert_eq!(d.units[0].text, "# 简介 {#introduction}");
        assert_eq!(Plain::new("# 简介 {#introduction}").text, "简介\n");
    }

    #[test]
    fn skipped_levels_hang_under_the_nearest() {
        let d = doc("# A\n\n### B\n\n## C\n\n# D\n");
        let a = &d.outline[0];
        assert_eq!(
            (a.children[0].title.as_str(), a.children[1].title.as_str()),
            ("B", "C")
        );
        assert_eq!(d.outline[1].title, "D");
    }

    #[test]
    fn plain_text_maps_back_to_the_source() {
        let raw = "背景的第二段，有**粗体**和`代码`，\n见[链接](https://x.y)。";
        let p = Plain::new(raw);
        assert_eq!(p.text, "背景的第二段，有粗体和代码，\n见链接。\n");
        let at = p.text.find("粗体和代码").unwrap();
        let r = p.raw(at..at + "粗体和代码".len(), raw);
        assert_eq!(&raw[r], "粗体**和`代码");
        let at = p.text.find("链接").unwrap();
        assert_eq!(&raw[p.raw(at..at + "链接".len(), raw)], "链接");
        assert_eq!(Plain::new("## 一、背景").text, "一、背景\n");
        assert_eq!(
            Plain::new("| a | b |\n| - | - |\n| 1 | 2 |").text,
            "a\nb\n1\n2\n"
        );
    }

    #[test]
    fn bear_marks_leave_the_find_text() {
        let raw = "她写==🟢最亮的一句==，[[摸鱼读读/夜航西飞]]和`==代码==`，$a_1$ :pm-star: ~线~";
        let p = Plain::new(raw);
        assert_eq!(p.text, "她写最亮的一句，夜航西飞和==代码==，a_1  线\n");
        let back = |q: &str| {
            let at = p.text.find(q).unwrap();
            &raw[p.raw(at..at + q.len(), raw)]
        };
        assert_eq!(back("最亮"), "最亮");
        assert_eq!(back("夜航西飞"), "夜航西飞");
        assert_eq!(back("一句，夜航"), "一句==，[[摸鱼读读/夜航");
        assert_eq!(back("==代码=="), "==代码==");
        assert_eq!(back("线"), "线");
        // 提示框的记号只在第一行；别处的 `[!NOTE]` 照留
        let p = Plain::new("> [!TIP]-\n> 提示");
        assert_eq!(p.text, "提示\n");
        assert_eq!(
            &"> [!TIP]-\n> 提示"[p.raw(0.."提示".len(), "> [!TIP]-\n> 提示")],
            "提示"
        );
        assert_eq!(Plain::new("正文 [!NOTE]").text, "正文 [!NOTE]\n");
        // 转义的不是链接
        assert_eq!(Plain::new("\\[\\[不是\\]\\]").text, "[[不是]]\n");
    }

    #[test]
    fn tables_and_quotes_are_one_unit_each() {
        let d = doc(
            "| a | b |\n| --- | --- |\n| 1 | 2 |\n\n> 引用\n> 两行\n\n---\n\n<div>html</div>\n",
        );
        let kinds: Vec<_> = d.units.iter().map(|u| u.kind).collect();
        assert_eq!(
            kinds,
            vec![UnitKind::Table, UnitKind::Quote, UnitKind::Paragraph]
        );
        assert_eq!(d.units[0].text, "| a | b |\n| --- | --- |\n| 1 | 2 |");
    }
}
