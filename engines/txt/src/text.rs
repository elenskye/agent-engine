//! 纯文本：空行分段，位置是行号（`docs/design.md` §3.1）。没有空行、靠段首缩进分段的（中文小说常见）在缩进处分段。
//! 认得出章回标题的（`chapters.rs`），位置改成章回 + 本节第几段 + 行号，交出目录。
//!
//! 一段超过 2000 字时切开：先按整行装（一行一段、没有空行的小说），单独一行超过 2000 字的
//! （网文常见）按句末切，找不到句末才硬切。切出来的每块都是原文的一段连续文字，行号照原文。

use crate::{Cancel, Document, Error, Format, Loc, Meta, Options, Unit, UnitKind, encoding};

/// 一个单元最多多少字（超过就切）。
pub(crate) const LONG: usize = 2000;

pub(crate) fn read(bytes: &[u8], opts: &Options) -> Result<Document, Error> {
    opts.cancel.check()?;
    let d = encoding::decode(bytes, opts.encoding.as_deref())?;
    opts.cancel.check()?;
    let mut units = paragraphs(&d.text, &opts.cancel)?;
    opts.cancel.check()?;
    let outline = crate::chapters::apply(&mut units);
    let meta = Meta {
        encoding: Some(d.encoding),
        newline: d.newline,
        bytes: bytes.len() as u64,
        lines: line_count(&d.text),
        outline_guessed: !outline.is_empty(),
        ..Meta::default()
    };
    Ok(Document {
        format: Format::Text,
        meta,
        outline,
        units,
    })
}

/// 行数：文末的换行不另算一行。
pub(crate) fn line_count(text: &str) -> u32 {
    if text.is_empty() {
        return 0;
    }
    let n = text.bytes().filter(|b| *b == b'\n').count() as u32;
    if text.ends_with('\n') { n } else { n + 1 }
}

fn blank(line: &str) -> bool {
    line.chars().all(char::is_whitespace)
}

/// 空行分段；每段记起止行。
pub(crate) fn paragraphs(text: &str, cancel: &Cancel) -> Result<Vec<Unit>, Error> {
    let mut units = vec![];
    // 当前这一段：起点字节、起始行、终点字节
    let mut current: Option<(usize, u32, usize)> = None;
    let mut pos = 0;
    for (i, line) in text.split('\n').enumerate() {
        if i % 1024 == 0 {
            cancel.check()?;
        }
        let line_no = i as u32 + 1;
        let (start, end) = (pos, pos + line.len());
        pos = end + 1;
        if blank(line) {
            if let Some((s, first, e)) = current.take() {
                push_paragraph(&mut units, &text[s..e], first);
            }
        } else {
            current = Some(match current {
                Some((s, first, _)) => (s, first, end),
                None => (start, line_no, end),
            });
        }
    }
    if let Some((s, first, e)) = current {
        push_paragraph(&mut units, &text[s..e], first);
    }
    Ok(units)
}

/// 一行一段（RTF 转出来的文字：每个段落一行，段之间不空行）。空行跳过，超长的行照样切。
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
pub(crate) fn lines_as_paragraphs(text: &str, cancel: &Cancel) -> Result<Vec<Unit>, Error> {
    let mut units = vec![];
    for (i, line) in text.split('\n').enumerate() {
        if i % 1024 == 0 {
            cancel.check()?;
        }
        if !blank(line) {
            push_block(&mut units, line, i as u32 + 1);
        }
    }
    Ok(units)
}

fn unit(text: &str, first: u32) -> Unit {
    let last = first + text.bytes().filter(|b| *b == b'\n').count() as u32;
    Unit::new(Loc::Lines { first, last }, UnitKind::Paragraph, text)
}

/// 中文排版的段首缩进：行首是全角空格，或两个以上半角空格（或 Tab）后面接非 ASCII 的字。
/// 代码、英文的缩进（后面接 ASCII）不算。
fn indented(line: &str) -> bool {
    if line.starts_with('\u{3000}') {
        return true;
    }
    let rest = line.trim_start_matches([' ', '\t']);
    let spaces = line.len() - rest.len();
    (spaces >= 2 || line.starts_with('\t')) && rest.chars().next().is_some_and(|c| !c.is_ascii())
}

/// 一个空行分出来的块：里面有两行以上段首缩进的（没有空行、靠缩进分段的中文小说），在每个缩进的行前分段；
/// 没缩进的行接在上一段后面（折行），除非上一行明显比折行的宽度短（不到四分之三）——那是一段的末行，
/// 下面没缩进的是章回标题、「（本章完）」、诗句这类单独的一行。折行的宽度取这一块里最常见的行长（至少 20 字才算硬折行）；
/// 没缩进、以汉字为主的块也照短行收段。
fn push_paragraph(units: &mut Vec<Unit>, par: &str, first: u32) {
    let lines: Vec<&str> = par.split('\n').collect();
    let by_indent = lines.iter().filter(|l| indented(l)).count() >= 2;
    let lens: Vec<usize> = lines.iter().map(|l| l.trim_end().chars().count()).collect();
    let width = wrap_width(&lens);
    // 短行收段只在中文的硬折行里用（英文是参差的右边，短一截的行也可能在段中间）
    let by_short = width >= 20 && (by_indent || mostly_han(par));
    if lines.len() < 2 || !(by_indent || by_short) {
        push_block(units, par, first);
        return;
    }
    let (mut pos, mut start, mut start_line) = (0, 0, first);
    for (i, line) in lines.iter().enumerate() {
        let after_short = by_short && i > 0 && lens[i - 1] * 4 < width * 3;
        // 中文硬折行的块里，哪怕只有一行缩进也是新段
        if i > 0 && ((by_indent || by_short) && indented(line) || after_short) {
            push_block(units, &par[start..pos - 1], start_line);
            start = pos;
            start_line = first + i as u32;
        }
        pos += line.len() + 1;
    }
    push_block(units, &par[start..], start_line);
}

/// 不算空白，一半以上是汉字。
fn mostly_han(s: &str) -> bool {
    let (mut han, mut all) = (0, 0);
    for c in s.chars().filter(|c| !c.is_whitespace()) {
        all += 1;
        if matches!(c, '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' | '\u{f900}'..='\u{faff}')
        {
            han += 1;
        }
    }
    han * 2 >= all && all > 0
}

/// 折行的宽度：十个字以上的行里最常见的长度（一样多取长的）；没有就取最长的。
fn wrap_width(lens: &[usize]) -> usize {
    let mut counts = std::collections::BTreeMap::new();
    for &n in lens.iter().filter(|n| **n >= 10) {
        *counts.entry(n).or_insert(0usize) += 1;
    }
    counts
        .into_iter()
        .max_by_key(|&(n, c)| (c, n))
        .map_or_else(|| lens.iter().copied().max().unwrap_or(0), |(n, _)| n)
}

fn push_block(units: &mut Vec<Unit>, par: &str, first: u32) {
    if par.chars().count() <= LONG {
        units.push(unit(par, first));
        return;
    }
    // 先按整行装，每块不超过 LONG 字。
    let mut chunk: Option<(usize, u32, usize, usize)> = None; // 起点、起始行、终点、字数
    let mut pos = 0;
    for (i, line) in par.split('\n').enumerate() {
        let line_no = first + i as u32;
        let (start, end) = (pos, pos + line.len());
        pos = end + 1;
        let n = line.chars().count();
        if n > LONG {
            if let Some((s, f, e, _)) = chunk.take() {
                units.push(unit(&par[s..e], f));
            }
            split_line(units, line, line_no);
            continue;
        }
        chunk = match chunk {
            Some((s, f, e, count)) if count + 1 + n > LONG => {
                units.push(unit(&par[s..e], f));
                Some((start, line_no, end, n))
            }
            Some((s, f, _, count)) => Some((s, f, end, count + 1 + n)),
            None => Some((start, line_no, end, n)),
        };
    }
    if let Some((s, f, e, _)) = chunk {
        units.push(unit(&par[s..e], f));
    }
}

/// 一行超过 LONG 字：在 LONG 字以内找最后一个句末切开，找不到就在第 LONG 字处切。
fn split_line(units: &mut Vec<Unit>, line: &str, line_no: u32) {
    let mut rest = line;
    while rest.chars().count() > LONG {
        let limit = rest
            .char_indices()
            .nth(LONG)
            .map(|(i, _)| i)
            .unwrap_or(rest.len());
        let cut = last_sentence_end(&rest[..limit])
            .filter(|c| *c > 0)
            .unwrap_or(limit);
        units.push(unit(&rest[..cut], line_no));
        rest = &rest[cut..];
    }
    if !rest.is_empty() {
        units.push(unit(rest, line_no));
    }
}

/// 最后一个句末之后的字节位置：句末标点（和紧跟着的引号、括号、空白）之后。英文句号要后面跟空白才算。
pub(crate) fn last_sentence_end(s: &str) -> Option<usize> {
    const ENDS: &[char] = &['。', '！', '？', '；', '…', '!', '?', ';'];
    const CLOSERS: &[char] = &['”', '’', '」', '』', '）', ')', '】', '》', '"', '\''];
    let chars: Vec<(usize, char)> = s.char_indices().collect();
    let mut best = None;
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i].1;
        let english_stop = c == '.' && chars.get(i + 1).is_some_and(|(_, n)| n.is_whitespace());
        if ENDS.contains(&c) || english_stop {
            let mut j = i + 1;
            while j < chars.len() && (CLOSERS.contains(&chars[j].1) || ENDS.contains(&chars[j].1)) {
                j += 1;
            }
            while j < chars.len() && chars[j].1.is_whitespace() {
                j += 1;
            }
            best = Some(chars.get(j).map(|(b, _)| *b).unwrap_or(s.len()));
            i = j;
        } else {
            i += 1;
        }
    }
    best
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(u: &Unit) -> (u32, u32) {
        match u.loc {
            Loc::Lines { first, last } => (first, last),
            _ => unreachable!(),
        }
    }

    #[test]
    fn blank_lines_split_paragraphs() {
        let text = "\n第一段第一行\n第一段第二行\n\n\u{3000}\u{3000}\n第二段\n\n";
        let units = paragraphs(text, &Cancel::new()).unwrap();
        assert_eq!(units.len(), 2);
        assert_eq!(units[0].text, "第一段第一行\n第一段第二行");
        assert_eq!(lines(&units[0]), (2, 3));
        assert_eq!(units[1].text, "第二段");
        assert_eq!(lines(&units[1]), (6, 6));
        assert_eq!(line_count(text), 7);
        assert_eq!(line_count("a"), 1);
        assert_eq!(line_count(""), 0);
    }

    #[test]
    fn indented_lines_start_paragraphs() {
        let text = "\u{3000}\u{3000}第一段，\n折到下一行。\n\u{3000}\u{3000}第二段。\n    第三段（半角缩进）。\n";
        let units = paragraphs(text, &Cancel::new()).unwrap();
        let got: Vec<_> = units.iter().map(|u| (lines(u), u.text.as_str())).collect();
        assert_eq!(
            got,
            vec![
                ((1, 2), "\u{3000}\u{3000}第一段，\n折到下一行。"),
                ((3, 3), "\u{3000}\u{3000}第二段。"),
                ((4, 4), "    第三段（半角缩进）。"),
            ]
        );
        // 硬折行的小说：没缩进的章回标题单独成段
        let wrapped = "\u{3000}\u{3000}一二三四五六七八九十一二三四五六七八\n九十一二三四五六七八九十一二三四五六七八九十\n末行。\n第二回　标题\n\u{3000}\u{3000}一二三四五六七八九十一二三四五六七八\n九十一二三四五六七八九十一二三四五六七八九十\n末。";
        let got: Vec<_> = paragraphs(wrapped, &Cancel::new())
            .unwrap()
            .iter()
            .map(lines)
            .collect();
        assert_eq!(got, vec![(1, 3), (4, 4), (5, 7)]);
        // 没缩进的中文块：短行后面另起一段
        let plain = "（本章完）\n第十二回　王熙凤毒设相思局　贾天祥正照风月鉴";
        assert_eq!(paragraphs(plain, &Cancel::new()).unwrap().len(), 2);
        // 英文的参差右边不拆
        let english = "This line is fairly long, about as long as the others in it.\nShort one here,\nand then the paragraph goes on for a while longer still.";
        assert_eq!(paragraphs(english, &Cancel::new()).unwrap().len(), 1);
        // 只有一行缩进的不拆；代码的缩进不算。
        assert_eq!(
            paragraphs("\u{3000}\u{3000}一段\n接着", &Cancel::new())
                .unwrap()
                .len(),
            1
        );
        assert_eq!(
            paragraphs(
                "fn main() {\n    let a = 1;\n    let b = 2;\n}",
                &Cancel::new()
            )
            .unwrap()
            .len(),
            1
        );
    }

    #[test]
    fn long_paragraph_is_packed_by_lines() {
        let line = "天色渐渐暗下来，街上的灯一盏一盏亮了。".repeat(5); // 95 字
        let text: String = (0..60).map(|_| format!("{line}\n")).collect();
        let units = paragraphs(&text, &Cancel::new()).unwrap();
        assert!(units.len() > 1);
        let mut next = 1;
        for u in &units {
            assert!(u.text.chars().count() <= LONG);
            let (first, last) = lines(u);
            assert_eq!(first, next);
            next = last + 1;
        }
        assert_eq!(next, 61);
        // 切开的块连起来就是原文。
        let joined: Vec<&str> = units.iter().map(|u| u.text.as_str()).collect();
        assert_eq!(format!("{}\n", joined.join("\n")), text);
    }

    #[test]
    fn long_line_is_split_at_sentence_ends() {
        let line: String = (1..=200)
            .map(|i| format!("第{i}句话写的是河边的风景，风从北边吹过来。"))
            .collect();
        let units = paragraphs(&line, &Cancel::new()).unwrap();
        assert!(units.len() >= 3);
        for u in &units {
            assert!(u.text.chars().count() <= LONG);
            assert!(u.text.ends_with('。'));
            assert_eq!(lines(u), (1, 1));
        }
        assert_eq!(
            units.iter().map(|u| u.text.as_str()).collect::<String>(),
            line
        );
    }

    #[test]
    fn long_line_without_sentence_ends_is_cut_hard() {
        let line = "字".repeat(LONG * 2 + 10);
        let units = paragraphs(&line, &Cancel::new()).unwrap();
        assert_eq!(
            units
                .iter()
                .map(|u| u.text.chars().count())
                .collect::<Vec<_>>(),
            vec![LONG, LONG, 10]
        );
    }

    #[test]
    fn english_stops_need_a_space() {
        assert_eq!(last_sentence_end("Pi is 3.14 and e is 2.71"), None);
        assert_eq!(
            last_sentence_end("One. Two. Three"),
            Some("One. Two. ".len())
        );
        assert_eq!(
            last_sentence_end("他说：“好。”然后"),
            Some("他说：“好。”".len())
        );
    }

    #[test]
    fn cancel_stops_splitting() {
        let c = Cancel::new();
        c.cancel();
        assert_eq!(paragraphs("a\n\nb", &c), Err(Error::Cancelled));
    }
}
