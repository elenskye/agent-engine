//! 量字：宽用系统的字体度量，高用字体自身的行高，量不到时按字号的 1.2 倍。单位是磅。
//!
//! 规则都是照 `tests/fixtures/measure` 里 PowerPoint 报的数试出来的：西文带字偶距，行末的空格和中文标点可以
//! 伸出框外，第一段的段前、最后一段的段后不占地方。
use super::fonts::{self, Face};
use crate::model::{Bullet, Para, Spacing, SpanKind, TextBody};
use std::sync::Arc;

/// 一磅是多少 EMU。
pub(super) const POINT: f64 = 12700.0;
const LINE: f64 = 1.2;
/// 未设制表位时每英寸一个。
const TAB: f64 = 72.0;
/// 浮点数加起来的误差。
const SLACK: f64 = 0.01;

#[derive(Debug, Clone, Copy)]
pub(crate) struct Style<'a> {
    pub latin: &'a str,
    pub ea: &'a str,
    pub size: f64,
    pub bold: bool,
    pub italic: bool,
}

/// 一行不折时多宽。
pub(crate) fn width(text: &str, style: &Style<'_>) -> f64 {
    wrap(
        &glyphs(text, style),
        f64::MAX,
        f64::MAX,
        style.size * LINE,
        None,
    )
    .iter()
    .map(|l| l.width)
    .sum()
}

/// 一段字（不含换段）在这么宽里折成几行，至少一行。
pub(crate) fn lines(text: &str, style: &Style<'_>, available: f64) -> usize {
    wrap(
        &glyphs(text, style),
        available,
        available,
        style.size * LINE,
        None,
    )
    .len()
}

/// 自动缩字的程度：字号乘多少、行距的百分比减多少。
#[derive(Debug, Clone, Copy)]
pub(crate) struct Scale {
    pub font: f64,
    pub line_cut: f64,
}
impl Scale {
    pub const NONE: Self = Self {
        font: 1.0,
        line_cut: 0.0,
    };
}

/// 排出来的字，不含内边距。
#[derive(Debug, Clone)]
pub(crate) struct Flow {
    pub height: f64,
    /// 头一行的行距加大时上面空着的一截（算在 `height` 里，看不见字）。
    pub lead: f64,
    /// 到最后一行有字的为止多高：末尾的空行看不见。
    pub ink: f64,
    /// 最宽的一行。
    pub width: f64,
    /// 每一行的下沿（从最上面算起）和宽。
    pub lines: Vec<(f64, f64)>,
}

/// 在这么宽（磅，已经去掉内边距）的地方排一遍。
pub(crate) fn flow(body: &TextBody, available: f64, scale: Scale) -> Option<Flow> {
    if body.vertical.value != "horz" {
        return None;
    }
    let columns = f64::from(body.columns.value.max(1));
    let available = if body.wrap.value {
        (available - (columns - 1.0) * body.column_gap.value.max(0) as f64 / POINT).max(0.0)
            / columns
    } else {
        f64::MAX
    };
    let mut out = Flow {
        height: 0.0,
        lead: 0.0,
        ink: 0.0,
        width: 0.0,
        lines: vec![],
    };
    let mut gap = 0.0;
    for (i, para) in body.paras.iter().enumerate() {
        let rows = paragraph(para, available, scale.font)?;
        let space = |s, row: Option<&Line>| match s {
            Spacing::Percent(p) => p as f64 / 100_000.0 * row.map_or(0.0, |l| l.height),
            Spacing::Points(p) => p as f64 / 100.0,
        };
        if i > 0 {
            out.height += (gap + space(para.before.value, rows.first())).max(0.0);
        }
        gap = space(para.after.value, rows.last());
        for (n, row) in rows.iter().enumerate() {
            let plain = row.height;
            let line = match para.line.value {
                Spacing::Percent(p) => plain * (p as f64 / 100_000.0 - scale.line_cut),
                Spacing::Points(p) => p as f64 / 100.0,
            }
            .max(0.0);
            if i == 0 && n == 0 {
                out.lead = (line - plain).max(0.0) / 2.0;
            }
            out.height += line;
            out.width = out.width.max(row.width);
            out.lines.push((out.height, row.width));
            if row.width != 0.0 {
                out.ink = out.height;
            }
        }
    }
    out.height /= columns;
    out.ink /= columns;
    Some(out)
}

/// 排好宽度的一个字。
#[derive(Clone, Copy)]
struct Glyph {
    c: char,
    width: f64,
    size: f64,
    height: f64,
}
#[derive(Clone, Copy, Default)]
struct Line {
    width: f64,
    /// 这一行最大的自然行高。
    height: f64,
}

/// 一段折成的行；里面有公式的是 `None`。
fn paragraph(para: &Para, available: f64, scale: f64) -> Option<Vec<Line>> {
    let mut chars: Vec<char> = vec![];
    // 每一截到第几个字为止，和它的样子。
    let mut parts = vec![];
    for span in &para.spans {
        if span.what == SpanKind::Math {
            return None;
        }
        let p = &span.props;
        let small = p.caps.value == "small";
        for c in span.text.chars() {
            match c {
                '\u{b}' => chars.push('\n'),
                c if p.caps.value != "none" => chars.extend(c.to_uppercase()),
                c => chars.push(c),
            }
        }
        let size = f64::from(p.size.value) / 100.0 * scale;
        let style = Style {
            latin: &p.latin.value.name,
            ea: &p.ea.value.name,
            size,
            bold: p.bold.value,
            italic: p.italic.value,
        };
        let drawn = if small { 0.8 } else { 1.0 }
            * if p.baseline.value == 0 {
                1.0
            } else {
                2.0 / 3.0
            };
        let spacing = p.spacing.value as f64 / 100.0 * scale;
        parts.push((chars.len(), style, drawn, spacing));
    }
    let wide = east_asian(&chars);
    let mut glyphs = Vec::with_capacity(chars.len());
    for (end, style, drawn, spacing) in parts {
        let from = glyphs.len();
        shape(&chars[from..end], &wide[from..end], &style, &mut glyphs);
        for g in &mut glyphs[from..] {
            g.width = g.width * drawn + spacing;
        }
    }
    let end_size = f64::from(para.end_size.value) / 100.0 * scale;
    let margin = para.margin_left.value as f64 / POINT;
    let mut first = margin + para.indent.value as f64 / POINT;
    if let Some(g) = glyphs.first() {
        // 编号、符号放在缩进里；放不下就把字往后推。
        let bullet = match para.bullet.value {
            Bullet::None => 0.0,
            Bullet::Char(_) | Bullet::Picture => 0.6,
            Bullet::Number { .. } => 1.2,
        } * g.size;
        if bullet > 0.0 {
            first = if para.indent.value < 0 {
                margin.max(first + bullet)
            } else {
                first + bullet
            };
        }
    }
    let mut rows = vec![];
    let mut segments = glyphs.split(|g| g.c == '\n').peekable();
    let mut at = 0;
    while let Some(segment) = segments.next() {
        at += segment.len() + 1;
        // 空行多高看结束它的那个换行符；段末的看 `endParaRPr`。
        let empty = if segments.peek().is_some() {
            glyphs[at - 1].height
        } else {
            glyphs
                .last()
                .filter(|g| g.size > 0.0)
                .map_or(LINE, |g| g.height / g.size)
                * end_size
        };
        let indent = if rows.is_empty() { first } else { margin };
        let mut part = wrap(
            segment,
            available - indent,
            available - margin,
            empty,
            Some(para),
        );
        // 空行的宽留着 0。
        let drawn = part.iter_mut().enumerate().filter(|(_, r)| r.width > 0.0);
        for (i, row) in drawn {
            row.width += if i == 0 { indent } else { margin };
        }
        rows.append(&mut part);
    }
    Some(rows)
}

fn glyphs(text: &str, style: &Style<'_>) -> Vec<Glyph> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = Vec::with_capacity(chars.len());
    shape(&chars, &east_asian(&chars), style, &mut out);
    out
}

/// 中日韩的字和全角的标点。
pub(super) fn is_wide(c: char) -> bool {
    matches!(c,
        '\u{1100}'..='\u{11ff}' | '\u{2e80}'..='\u{a4cf}' | '\u{a960}'..='\u{a97f}' | '\u{ac00}'..='\u{d7ff}'
        | '\u{f900}'..='\u{faff}' | '\u{fe30}'..='\u{fe4f}' | '\u{ff00}'..='\u{ffef}' | '\u{20000}'..='\u{3ffff}')
}

/// 哪些字用中文字体。引号、破折号这些中西文共用码位的跟着挨着的字走，有一边是中文就算中文。
fn east_asian(chars: &[char]) -> Vec<bool> {
    let shared = |c| matches!(c, '‘' | '’' | '“' | '”' | '—' | '…' | '·');
    let mut out: Vec<bool> = chars.iter().map(|&c| is_wide(c)).collect();
    let mut near = false;
    for (&c, wide) in chars.iter().zip(&mut out) {
        near = if shared(c) { near } else { *wide };
        *wide = near;
    }
    near = false;
    for (&c, wide) in chars.iter().zip(&mut out).rev() {
        near = if shared(c) { near } else { *wide };
        *wide |= near;
    }
    out
}

/// 量出每个字的宽，接在 `out` 后面。
fn shape(chars: &[char], wide: &[bool], style: &Style<'_>, out: &mut Vec<Glyph>) {
    let face = |east_asian| {
        let name = if east_asian { style.ea } else { style.latin };
        fonts::find(name, east_asian, style.bold, style.italic)
    };
    let (mut latin, mut ea, mut spare) = (None, None, None);
    let mut at = 0;
    for part in wide.chunk_by(|a, b| a == b) {
        let text = &chars[at..at + part.len()];
        at += part.len();
        let mut push = |c, width, height| {
            out.push(Glyph {
                c,
                width: width * style.size,
                size: style.size,
                height: height * style.size,
            });
        };
        if part[0] {
            let ea: &Option<Arc<Face>> = ea.get_or_insert_with(|| face(true));
            let height = ea.as_ref().map_or(LINE, |f| fonts::line_height(f));
            for &c in text {
                if let Some(width) = ea.as_ref().and_then(|f| f.advance(c)) {
                    push(c, width, height);
                } else if let Some(f) = spare
                    .get_or_insert_with(|| fonts::spare(style.bold))
                    .as_ref()
                    && let Some(width) = f.advance(c)
                {
                    push(c, width, fonts::line_height(f));
                } else {
                    push(c, table(c, style.bold), height);
                }
            }
        } else {
            let latin: &Option<Arc<Face>> = latin.get_or_insert_with(|| face(false));
            let height = latin.as_ref().map_or(LINE, |f| fonts::line_height(f));
            match latin.as_ref().and_then(|f| f.advances(text)) {
                Some(widths) => text
                    .iter()
                    .zip(widths)
                    .for_each(|(&c, w)| push(c, w, height)),
                None => text
                    .iter()
                    .for_each(|&c| push(c, table(c, style.bold), height)),
            }
        }
    }
}

/// 没有字体可量时的字宽：全角一个字号，西文照 Arial。
fn table(c: char, bold: bool) -> f64 {
    #[rustfmt::skip]
    const ARIAL: [u16; 95] = [
        278, 278, 355, 556, 556, 889, 667, 191, 333, 333, 389, 584, 278, 333, 278, 278, 556, 556, 556, 556, 556, 556,
        556, 556, 556, 556, 278, 278, 584, 584, 584, 556, 1015, 667, 667, 722, 722, 667, 611, 778, 722, 278, 500, 667,
        556, 833, 722, 778, 667, 778, 722, 667, 611, 722, 667, 944, 667, 667, 611, 278, 278, 278, 469, 556, 333, 556,
        556, 500, 556, 556, 278, 556, 556, 222, 222, 500, 222, 833, 556, 556, 556, 556, 333, 500, 278, 556, 500, 722,
        500, 500, 500, 334, 260, 334, 584,
    ];
    if is_wide(c) || matches!(c, '—' | '…' | '\u{1f000}'..='\u{1ffff}') {
        return 1.0;
    }
    if c.is_control() {
        return 0.0;
    }
    let width = (c as usize)
        .checked_sub(32)
        .and_then(|i| ARIAL.get(i))
        .map_or(0.556, |&w| f64::from(w) / 1000.0);
    if bold { width * 1.05 } else { width }
}

/// 中文排版里不能放在行首的。
fn no_start(c: char) -> bool {
    "!),.:;?]}%¨·ˇˉ―‖’”…∶、。〃々〉》」』】〕〗！＂＇％），．：；？］｀｜｝～￠".contains(c)
}
/// 不能放在行尾的。
fn no_end(c: char) -> bool {
    "([{·‘“〈《「『【〔〖（．［｛￡￥".contains(c)
}
/// 行末放不下时可以伸到框外的。
fn hangs(c: char) -> bool {
    "，。、；：？！）》」』】〕〉".contains(c)
}

fn breaks_before(glyphs: &[Glyph], i: usize) -> bool {
    let (a, b) = (glyphs[i - 1].c, glyphs[i].c);
    if b == ' ' || no_start(b) || no_end(a) {
        return false;
    }
    let after_dash = matches!(a, '-' | '–' | '—') && i > 1 && glyphs[i - 2].c != ' ';
    matches!(a, ' ' | '\t') || after_dash || is_wide(a) || is_wide(b)
}

/// 折行：第一行放得下 `first`，以后每行 `rest`；至少一行，没有字的那行照 `empty` 的字号算高。
fn wrap(glyphs: &[Glyph], first: f64, rest: f64, empty: f64, para: Option<&Para>) -> Vec<Line> {
    if glyphs.is_empty() {
        return vec![Line {
            width: 0.0,
            height: empty,
        }];
    }
    let mut out = vec![];
    let mut start = 0;
    while start < glyphs.len() {
        let room = if out.is_empty() { first } else { rest } + SLACK;
        // 到目前为止的宽，含行末的空格。
        let mut x = 0.0;
        // `seen` 是排到这里的一行，`line` 是断在 `cut`（最后一处能断的地方）的一行。
        let (mut seen, mut line) = (Line::default(), Line::default());
        let mut cut = None;
        let mut i = start;
        while i < glyphs.len() {
            let g = glyphs[i];
            if i > start && breaks_before(glyphs, i) {
                cut = Some(i);
                line = seen;
            }
            let width = if g.c == '\t' {
                let origin = if out.is_empty() { first } else { rest };
                let offset =
                    para.map_or(0., |p| p.margin_left.value as f64 / POINT) + rest - origin;
                let pos = x + offset;
                let interval = para
                    .filter(|p| p.default_tab > 0)
                    .map_or(TAB, |p| p.default_tab as f64 / POINT);
                if let Some((stop, align)) = para.and_then(|p| {
                    p.tabs.get(
                        p.tabs
                            .partition_point(|t| t.0 as f64 / POINT <= pos + SLACK),
                    )
                }) {
                    let field = &glyphs[i + 1..];
                    let field_width = if align == "l" {
                        0.
                    } else {
                        field
                            .iter()
                            .take_while(|g| {
                                !matches!(g.c, '\t' | '\n') && !(align == "dec" && g.c == '.')
                            })
                            .map(|g| g.width)
                            .sum::<f64>()
                    };
                    let shift = if align == "ctr" {
                        field_width / 2.
                    } else {
                        field_width
                    };
                    (*stop as f64 / POINT - pos - shift).max(0.)
                } else {
                    interval - pos.rem_euclid(interval)
                }
            } else {
                g.width
            };
            let space = matches!(g.c, ' ' | '\t');
            if !space && x + width > room && i > start {
                let next_breaks =
                    i + 1 == glyphs.len() || glyphs[i + 1].c == ' ' || breaks_before(glyphs, i + 1);
                if !(hangs(g.c) && x <= room && next_breaks) {
                    break;
                }
            }
            x += width;
            if !space {
                seen.width = x;
            }
            seen.height = seen.height.max(g.height);
            i += 1;
        }
        start = match cut {
            Some(cut) if i < glyphs.len() => cut,
            _ => {
                line = seen;
                i
            }
        };
        out.push(line);
        while start < glyphs.len() && start > 0 && glyphs[start].c == ' ' {
            start += 1;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Document, Open, model::AutoFit};
    use std::path::Path;

    /// 和 PowerPoint 报的字高、行数逐个比：一共几个、行数差几行的各是哪个。
    fn compare(name: &str, pptx: &[u8], tsv: &str) -> (usize, Vec<(usize, String)>) {
        let doc = Document::open(pptx, &Open::default()).unwrap();
        let (mut total, mut off) = (0, vec![]);
        for row in tsv.lines().filter(|r| !r.is_empty()) {
            let v: Vec<f64> = row.split('\t').map(|x| x.parse().unwrap()).collect();
            let (page, nth, tall, lines) = (v[0] as usize, v[1] as usize, v[2], v[4] as usize);
            let element = &doc.deck().pages[page - 1].elements[nth - 1];
            let text = element.text.as_ref().unwrap();
            let width = element.frame.as_ref().unwrap().value.width;
            // 它报的是缩过以后的。
            let scale = match text.autofit.value {
                AutoFit::Shrink { scale, line_cut } => Scale {
                    font: scale as f64 / 1e5,
                    line_cut: line_cut as f64 / 1e5,
                },
                _ => Scale::NONE,
            };
            let room = (width - text.insets[0].value - text.insets[2].value) as f64 / POINT;
            let flow = flow(text, room, scale).unwrap();
            // 末尾的空行它不数，高还是算的；分栏的它报总高。
            let empty_end = flow.lines.len() > 1 && text.plain().ends_with(['\n', '\u{b}']);
            let got = flow.lines.len() - usize::from(empty_end);
            let height = (flow.height - flow.lead) * f64::from(text.columns.value);
            let label = format!(
                "{name} {page}/{nth}「{}」：行 {got}，它 {lines}；高 {height:.1}，它 {tall:.1}",
                element.name
            );
            total += 1;
            if name != "grid" && text.columns.value == 1 && text.autofit.value == AutoFit::None {
                // 用不自动缩字的框抽查体检临界值。行高是 PowerPoint 回报的实测值。
                let frame = element.frame.as_ref().unwrap().value.height as f64 / POINT;
                let padding = (text.insets[1].value + text.insets[3].value) as f64 / POINT;
                if frame > 1.
                    && height + padding > super::super::TOLERANCE * frame
                    && height > frame
                    && tall <= frame
                {
                    println!(
                        "可能误报：{page}/{nth}，估高 {height:.1}，实高 {tall:.1}，框高 {frame:.1}"
                    );
                }
            }
            if got != lines {
                off.push((got.abs_diff(lines), label));
            } else if (height - tall).abs() > 0.08 * tall {
                println!("高差得多：{label}");
            }
        }
        (total, off)
    }

    #[test]
    fn grid() {
        if fonts::spare(false).is_none() {
            println!("没有 PowerPoint 自带的字体，跳过");
            return;
        }
        let (total, off) = compare(
            "grid",
            include_bytes!("../../tests/fixtures/measure/grid.pptx"),
            include_str!("../../tests/fixtures/measure/grid.tsv"),
        );
        assert_eq!(total, 180);
        assert!(
            off.len() <= 10 && off.iter().all(|(n, _)| *n == 1),
            "{off:#?}"
        );
    }

    /// 真实文稿：`cargo test -p engine-ppt --lib measure -- --ignored --nocapture`。
    #[test]
    #[ignore]
    fn live() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../local");
        let mut truth: Vec<_> = std::fs::read_dir(root.join("ppt/live/measure"))
            .unwrap()
            .map(|f| f.unwrap().path())
            .collect();
        truth.sort();
        let (mut total, mut off) = (0, vec![]);
        for path in truth {
            let name = path.file_stem().unwrap().to_str().unwrap();
            let Some(pptx) = [
                "ppt/masters",
                "ppt/samples/poi",
                "tmp/default",
                "ppt/readback/orig",
            ]
            .iter()
            .find_map(|d| std::fs::read(root.join(d).join(format!("{name}.pptx"))).ok()) else {
                println!("缺源文稿，跳过这份标尺");
                continue;
            };
            let (n, bad) = compare(name, &pptx, &std::fs::read_to_string(&path).unwrap());
            println!("{name}：{n} 个，行数不一样的 {} 个", bad.len());
            total += n;
            off.extend(bad);
        }
        println!("一共 {total} 个，行数不一样的 {off:#?}");
        assert!(total > 0 && off.len() * 20 <= total);
    }

    const ARIAL: Style<'_> = Style {
        latin: "Arial",
        ea: "Arial",
        size: 10.0,
        bold: false,
        italic: false,
    };

    #[test]
    fn table_is_arial() {
        let Some(face) = fonts::find("Arial", false, false, false) else {
            return;
        };
        for c in ' '..='~' {
            let real = face.advance(c).unwrap();
            assert!((table(c, false) - real).abs() < 0.002, "{c} {real}");
        }
    }

    #[test]
    fn breaking() {
        let texts = |text: &str, n: f64| lines(text, &ARIAL, n * 10.0);
        // 逐字能断；行末放不下的标点伸出去，不另起一行；左引号、左括号不留在行尾。
        assert_eq!(texts("一二三四五六七八", 4.0), 2);
        assert_eq!(texts("一二三四。", 4.0), 1);
        assert_eq!(texts("一二三（四五", 4.0), 2);
        // 西文按词断，比整行还长的词硬断；行末的空格不占宽。
        assert_eq!(texts("mmmm mmmm", 5.0), 2);
        assert_eq!(texts("mmmm          m", 4.0), 2);
        assert!(texts(&"m".repeat(100), 10.0) >= 9);
        assert_eq!(texts("", 4.0), 1);
        // 一个字也放不下的照样往前走。
        assert_eq!(texts("一二三", 0.0), 3);
        assert_eq!(texts("一二三", -5.0), 3);
    }
}
