//! txt 的章回目录（`docs/design.md` §3.1）：认单独一行的「第X回」「第X章」「Chapter N」这类标题。
//!
//! 先逐行看像不像章回标题（[`marker`]）、是不是单独一行（单独成段，或下一行是分隔线，见 [`split`]），
//! 再看前后：书前目录（一串紧挨着的同一种标题）、紧挨着重复的标题、编号和前后都接不上的，都不算。
//! 认出 3 个以上带编号的才算有目录：标题单独成一个单元，单元改成 Markdown 那样的节
//! （标题路径 + 本节第几段 + 行号），交出目录。认不出的文档一点不变。

use crate::{Loc, OutlineItem, Unit, UnitKind};

/// 整份至少认出几个带编号的标题才算有目录。
const MIN_NUMBERED: usize = 3;
/// 编号和前一个（或后一个）差 1 到这么多都算接得上（txt 里漏几回、缺几章的常见）。
const MAX_GAP: u32 = 5;
/// 同一种标题紧挨着出现几个以上（中间没有正文），当书前目录，不当章。
const TOC_RUN: usize = 3;
/// 两个一样的标题之间不到这么多字，后一个是重复的。
const DUP_GAP: usize = 50;

/// 标题的层级：卷、部、篇在上，回、章在下，节再往下。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum Tier {
    Part,
    Chapter,
    Section,
}

/// 认出来的一个章回标题。
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Marker {
    /// 哪一种：「回」「章」「卷」「chapter」「book」……；楔子、尾声这类没有编号的是「special」。
    pub kind: &'static str,
    pub number: Option<u32>,
    /// 给目录看的写法：去掉外面的括号，连着的空白（含全角空格）并成一个空格。
    pub title: String,
}

impl Marker {
    pub(crate) fn tier(&self) -> Tier {
        match self.kind {
            "卷" | "部" | "篇" | "集" | "册" | "book" | "part" | "volume" => Tier::Part,
            "节" => Tier::Section,
            _ => Tier::Chapter,
        }
    }
}

/// 认出章回就改单元、交回目录；认不出交回空的，单元不动。
pub(crate) fn apply(units: &mut Vec<Unit>) -> Vec<OutlineItem> {
    let pieces = split(units);
    let marks = select(&pieces);
    if marks.is_empty() {
        return vec![];
    }
    let levels = levels(&marks);
    let mut levels = levels.into_iter();
    let mut headings = vec![];
    let mut stack: Vec<(u8, String)> = vec![];
    let mut paragraph = 0;
    let mut out = Vec::with_capacity(units.len() + marks.len());
    for (mut unit, mark) in merge(pieces, marks) {
        let Loc::Lines { first, last } = unit.loc else {
            out.push(unit);
            continue;
        };
        if let Some(m) = mark {
            let level = levels.next().unwrap_or(1);
            while stack.last().is_some_and(|(l, _)| *l >= level) {
                stack.pop();
            }
            stack.push((level, m.title.clone()));
            paragraph = 0;
            unit.kind = UnitKind::Heading { level };
            unit.loc = section(&stack, 0, first, last);
            headings.push((level, m.title, unit.loc.clone()));
        } else {
            paragraph += 1;
            unit.loc = section(&stack, paragraph, first, last);
        }
        out.push(unit);
    }
    *units = out;
    outline(headings)
}

/// 每个标题的层级：出现了的几层（卷、回、节）从 1 起排；没有编号的（楔子、尾声）和前一个标题同级，
/// 在最前面的和后一个同级。
fn levels(marks: &[(usize, Marker)]) -> Vec<u8> {
    let mut tiers: Vec<Tier> = marks
        .iter()
        .filter(|(_, m)| m.number.is_some())
        .map(|(_, m)| m.tier())
        .collect();
    tiers.sort();
    tiers.dedup();
    let of = |m: &Marker| {
        tiers
            .iter()
            .position(|t| *t == m.tier())
            .map(|p| p as u8 + 1)
    };
    let mut out: Vec<Option<u8>> = marks.iter().map(|(_, m)| m.number.and(of(m))).collect();
    for k in 0..out.len() {
        if out[k].is_none() {
            out[k] = out[..k].iter().rev().flatten().next().copied();
        }
    }
    let first = out.iter().flatten().next().copied().unwrap_or(1);
    out.into_iter().map(|l| l.unwrap_or(first)).collect()
}

fn section(stack: &[(u8, String)], paragraph: u32, first: u32, last: u32) -> Loc {
    Loc::Section {
        path: stack.iter().map(|(_, t)| t.clone()).collect(),
        paragraph,
        first,
        last,
    }
}

fn outline(headings: Vec<(u8, String, Loc)>) -> Vec<OutlineItem> {
    fn insert(items: &mut Vec<OutlineItem>, item: OutlineItem) {
        match items.last_mut() {
            Some(last) if last.level < item.level => insert(&mut last.children, item),
            _ => items.push(item),
        }
    }
    let mut out = vec![];
    for (level, title, loc) in headings {
        insert(
            &mut out,
            OutlineItem {
                title,
                level,
                loc,
                children: vec![],
            },
        );
    }
    out
}

/// 一块：原来的一个单元，或者在像标题的那一行切开后的一截。
struct Piece {
    unit: Unit,
    /// 从第几个原单元切出来的（没认成标题的再拼回去）。
    from: usize,
    mark: Option<Marker>,
    /// 整块都是「------」这样的分隔线。
    rule: bool,
    /// 书前目录的一整块（几行都像标题、中间不空行）里有几个标题；不是目录块是 0。
    toc: usize,
}

/// 「------」「＊＊＊」「======」这样的分隔线（Gutenberg 的中文书标题下面常有一行）。
fn is_rule(line: &str) -> bool {
    let t = line.trim();
    t.chars().count() >= 3
        && t.chars()
            .all(|c| "-=*_~─━—–·•.＝－＊".contains(c) || c.is_whitespace())
}

/// 把单元在像标题的行处切开。单独一行的单元整块看；几行的单元里，像标题的行要满足下面之一才切：
/// 下一行是分隔线；或者（只限中文）是这一块的最后一行、第一行且下一行有段首缩进、
/// 回目有两句以上、又在这一块开头或上一行以句号收尾（硬折行的书里，标题夹在两段中间，后面还粘着下一段开头的一两个字）。
fn split(units: &[Unit]) -> Vec<Piece> {
    let mut out = Vec::with_capacity(units.len());
    for (from, u) in units.iter().enumerate() {
        let whole = |mark: Option<Marker>, toc: usize| Piece {
            unit: u.clone(),
            from,
            mark,
            rule: false,
            toc,
        };
        let Loc::Lines { first, .. } = u.loc else {
            out.push(whole(None, 0));
            continue;
        };
        let lines: Vec<&str> = u.text.split('\n').collect();
        let marks: Vec<Option<Marker>> = lines.iter().map(|l| marker(l, false)).collect();
        let n_marks = marks.iter().filter(|m| m.is_some()).count();
        if lines.len() > 1 && n_marks >= TOC_RUN {
            out.push(whole(None, n_marks));
            continue;
        }
        if let Some(m) = two_line_heading(&lines) {
            out.push(whole(Some(m), 0));
            continue;
        }
        let cut = |k: usize| -> Option<Marker> {
            let m = marks[k].clone()?;
            if lines.len() == 1 {
                return Some(m);
            }
            let next = lines.get(k + 1);
            let zh = lines[k].chars().any(is_han);
            if next.is_some_and(|n| is_rule(n))
                || (zh && k + 1 == lines.len())
                || (zh && k == 0 && next.is_some_and(|n| n.starts_with(char::is_whitespace)))
            {
                return Some(m);
            }
            let after_stop = k > 0 && lines[k - 1].trim_end().ends_with(STOPS);
            let couplet = m.title.split(' ').count() >= 3;
            if !(zh && couplet && (k == 0 || after_stop)) {
                return None;
            }
            // 粘着的一两个字（下一段的「話」「卻」）不进标题
            let mut m = m;
            if let Some((head, tail)) = m.title.rsplit_once(' ')
                && tail.chars().count() <= 2
                && head.split(' ').count() >= 3
            {
                m.title = head.to_string();
            }
            Some(m)
        };
        // 每一行在 text 里的字节起点
        let mut starts = Vec::with_capacity(lines.len());
        let mut at = 0;
        for l in &lines {
            starts.push(at);
            at += l.len() + 1;
        }
        let piece = |a: usize, b: usize, mark: Option<Marker>| {
            let text = &u.text[starts[a]..starts[b] + lines[b].len()];
            Piece {
                unit: Unit::new(
                    Loc::Lines {
                        first: first + a as u32,
                        last: first + b as u32,
                    },
                    u.kind,
                    text,
                ),
                from,
                rule: lines[a..=b].iter().all(|l| is_rule(l)),
                mark,
                toc: 0,
            }
        };
        let mut rest = 0;
        for k in 0..lines.len() {
            let Some(m) = cut(k) else { continue };
            if k > rest {
                out.push(piece(rest, k - 1, None));
            }
            out.push(piece(k, k, Some(m)));
            rest = k + 1;
        }
        if rest < lines.len() {
            out.push(piece(rest, lines.len() - 1, None));
        }
    }
    out
}

/// 两行一段（中间可以夹一行分隔线）、第一行像标题、合起来又很短的，整段是标题：
/// 「CHAPTER I.」下一行是章名（Gutenberg 的英文书常这样），标题太长折成两行的，「第五回」「------」下一行是回目。
fn two_line_heading(lines: &[&str]) -> Option<Marker> {
    let text: Vec<&str> = lines.iter().copied().filter(|l| !is_rule(l)).collect();
    if !(2..=3).contains(&lines.len()) || text.len() != 2 || is_rule(lines[0]) {
        return None;
    }
    let m = marker(text[0], false)?;
    // 第二行自己也像标题：是紧挨着的下一个，不并
    if marker(text[1], false).is_some() {
        return None;
    }
    let second = squash(text[1]);
    let zh = text[1].chars().any(is_han);
    let n = m.title.chars().count() + 1 + second.chars().count();
    let short = if zh {
        n <= 40 && !second.contains(SENTENCE)
    } else {
        n <= 100 && second.split(' ').count() <= 12
    };
    short.then(|| Marker {
        title: format!("{} {second}", m.title),
        ..m
    })
}

/// 没认成标题的几截拼回原来的单元；认成标题的单独成一个单元，前后各成一个。
fn merge(pieces: Vec<Piece>, marks: Vec<(usize, Marker)>) -> Vec<(Unit, Option<Marker>)> {
    let mut marks = marks.into_iter().peekable();
    let mut out: Vec<(Unit, Option<Marker>, usize)> = Vec::with_capacity(pieces.len());
    for (i, p) in pieces.into_iter().enumerate() {
        let mark = marks.next_if(|(at, _)| *at == i).map(|(_, m)| m);
        if mark.is_none()
            && let Some((last, None, from)) = out.last_mut()
            && *from == p.from
            && let (Loc::Lines { last: end, .. }, Loc::Lines { last: to, .. }) =
                (&mut last.loc, &p.unit.loc)
        {
            *end = *to;
            last.text.push('\n');
            last.text.push_str(&p.unit.text);
            continue;
        }
        out.push((p.unit, mark, p.from));
    }
    out.into_iter().map(|(u, m, _)| (u, m)).collect()
}

/// 认得出的章回标题：（块的下标，标题），按原文顺序。不够 `MIN_NUMBERED` 个带编号的就是空的。
fn select(pieces: &[Piece]) -> Vec<(usize, Marker)> {
    let mut cands: Vec<(usize, Marker)> = pieces
        .iter()
        .enumerate()
        .filter_map(|(i, p)| p.mark.clone().map(|m| (i, m)))
        .collect();
    drop_toc(&mut cands, pieces);
    drop_repeats(&mut cands, pieces);
    // 编号前后都接不上的去掉；去掉以后邻居变了，再看一遍
    for _ in 0..2 {
        let keep = consistent(&cands);
        let mut k = keep.iter();
        cands.retain(|_| *k.next().unwrap());
    }
    let numbered = cands.iter().filter(|(_, m)| m.number.is_some()).count();
    if numbered < MIN_NUMBERED {
        return vec![];
    }
    cands
}

/// 两块之间只有分隔线、目录块（或什么都没有）。
fn adjacent(pieces: &[Piece], a: usize, b: usize) -> bool {
    pieces[a + 1..b].iter().all(|p| p.rule || p.toc > 0)
}

/// 书前目录里的标题不当章：
/// - 下一个标题紧挨着（中间只有分隔线、目录块）又是同一种的，是目录的一项（正文里两回之间总有正文）；
/// - 一串紧挨着的（连同中间目录块里的标题有 `TOC_RUN` 个以上）里，后文还有一模一样的标题的，也是目录的一项。
///
/// 卷名后面紧跟第一章（「Book the First」「CHAPTER I.」）、目录后面紧跟第一章，都留着。
fn drop_toc(cands: &mut Vec<(usize, Marker)>, pieces: &[Piece]) {
    let n = cands.len();
    let mut drop = vec![false; n];
    for k in 0..n.saturating_sub(1) {
        if cands[k + 1].1.kind == cands[k].1.kind && adjacent(pieces, cands[k].0, cands[k + 1].0) {
            drop[k] = true;
        }
    }
    let mut last = std::collections::HashMap::new();
    for (k, (_, m)) in cands.iter().enumerate() {
        last.insert(m.title.as_str(), k);
    }
    let mut start = 0;
    while start < n {
        let mut end = start + 1;
        while end < n && adjacent(pieces, cands[end - 1].0, cands[end].0) {
            end += 1;
        }
        let inside: usize = pieces[cands[start].0..=cands[end - 1].0]
            .iter()
            .map(|p| p.toc)
            .sum();
        if end - start + inside >= TOC_RUN {
            for (k, d) in drop.iter_mut().enumerate().take(end).skip(start) {
                *d |= last[cands[k].1.title.as_str()] > k;
            }
        }
        start = end;
    }
    let mut d = drop.iter();
    cands.retain(|_| !*d.next().unwrap());
}

/// 同一种、同一个编号的标题紧挨着又出现一次（中间不算分隔线不到 `DUP_GAP` 字），后一个当正文。
fn drop_repeats(cands: &mut Vec<(usize, Marker)>, pieces: &[Piece]) {
    let mut out: Vec<(usize, Marker)> = Vec::with_capacity(cands.len());
    for (i, m) in cands.drain(..) {
        let repeat = m.number.is_some()
            && out
                .iter()
                .rev()
                .find(|(_, x)| x.kind == m.kind)
                .is_some_and(|(j, x)| {
                    x.number == m.number
                        && pieces[*j + 1..i]
                            .iter()
                            .filter(|p| !p.rule)
                            .map(|p| p.unit.chars())
                            .sum::<usize>()
                            < DUP_GAP
                });
        if !repeat {
            out.push((i, m));
        }
    }
    *cands = out;
}

/// 每个标题留不留：带编号的要和同一种的前一个或后一个接得上（差 1 到 `MAX_GAP`）；
/// 只出现一次的卷、部、篇留着（一本书只有「卷一」也常见），回、章不留。没有编号的都留。
fn consistent(cands: &[(usize, Marker)]) -> Vec<bool> {
    let step = |a: u32, b: u32| b > a && b - a <= MAX_GAP;
    let mut keep = vec![true; cands.len()];
    let mut kinds: Vec<&str> = cands.iter().map(|(_, m)| m.kind).collect();
    kinds.sort();
    kinds.dedup();
    for kind in kinds {
        let idx: Vec<usize> = (0..cands.len())
            .filter(|&k| cands[k].1.kind == kind && cands[k].1.number.is_some())
            .collect();
        if idx.len() == 1 {
            keep[idx[0]] = cands[idx[0]].1.tier() == Tier::Part;
            continue;
        }
        for (p, &k) in idx.iter().enumerate() {
            let n = cands[k].1.number.unwrap();
            let before = p > 0 && step(cands[idx[p - 1]].1.number.unwrap(), n);
            let after = p + 1 < idx.len() && step(n, cands[idx[p + 1]].1.number.unwrap());
            keep[k] = before || after;
        }
    }
    keep
}

/// 一行字像不像章回标题。`query` 为真时是模型写的范围（「第3回」「chapter 3」），不看大小写和长度。
pub(crate) fn marker(line: &str, query: bool) -> Option<Marker> {
    let s = unwrap(line.trim());
    if s.is_empty() || s.contains('\n') {
        return None;
    }
    let n = s.chars().count();
    let limit = if s.chars().any(is_han) { 40 } else { 80 };
    if !query && n > limit {
        return None;
    }
    let title = || squash(s);
    if let Some((kind, number, head)) = chinese(s) {
        return Some(Marker {
            kind,
            number: Some(number),
            title: squash(head),
        });
    }
    if let Some((kind, number)) = english(s, query) {
        return Some(Marker {
            kind,
            number: Some(number),
            title: title(),
        });
    }
    (!query && n <= 20 && special(s)).then(|| Marker {
        kind: "special",
        number: None,
        title: title(),
    })
}

/// 去掉外面成对的括号（网上的 txt 有写成 `[(第1章  标题)]` 的），最多两层。
fn unwrap(mut s: &str) -> &str {
    const PAIRS: &[(char, char)] = &[
        ('[', ']'),
        ('(', ')'),
        ('（', '）'),
        ('【', '】'),
        ('〖', '〗'),
        ('〔', '〕'),
    ];
    for _ in 0..2 {
        let Some(&(_, close)) = PAIRS.iter().find(|(o, _)| s.starts_with(*o)) else {
            break;
        };
        if !s.ends_with(close) || s.chars().count() < 3 {
            break;
        }
        let open_len = s.chars().next().unwrap().len_utf8();
        s = s[open_len..s.len() - close.len_utf8()].trim();
    }
    // 跨段的括号只剩一半（插图说明「[Illustration: …\n\nChapter I.]」）
    for &(open, close) in PAIRS {
        if s.ends_with(close) && !s.contains(open) {
            s = s[..s.len() - close.len_utf8()].trim_end();
        }
        if s.starts_with(open) && !s.contains(close) {
            s = s[open.len_utf8()..].trim_start();
        }
    }
    s
}

/// 连着的空白（含全角空格）并成一个空格。
fn squash(s: &str) -> String {
    s.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn is_han(c: char) -> bool {
    matches!(c, '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' | '\u{f900}'..='\u{faff}')
}

/// 标题里不该有的句中标点：有就是正文里的一句（「第四回中既将薛家母子……」）。
/// 半角的「?」「!」不算：中文 txt 里多半是转码时丢的字（网上版《红楼梦》的回目里就有）。
const SENTENCE: &[char] = &['，', '。', '！', '？', '；', '…', '．', ',', ';', '、'];
/// 一句话收尾的标点（Gutenberg 的中文书用全角的「．」当句号）。
const STOPS: &[char] = &['。', '！', '？', '．', '」', '”', '』', '…', '）'];
/// 「第X回」后面、回目前面可以有的分隔。
const SEPARATORS: &[char] = &['：', ':', '.', '．', '·', '—', '–', '-', '、'];

/// 「第X回」「第十二章」「第1章」「第一一九回」「卷一」「卷之三」：交回（哪一种，编号，标题那一截）。
///
/// 回目后面粘着正文开头的（「第一零四回　醉金剛小鰍生大浪　痴公子余痛触前情 話說賈雨村剛欲過渡，」），
/// 回目有两句以上、句中标点只在最后一截里，就去掉最后一截。
fn chinese(s: &str) -> Option<(&'static str, u32, &str)> {
    if let Some(rest) = s.strip_prefix('卷') {
        let rest = rest.strip_prefix('之').unwrap_or(rest);
        let (number, title) = leading_number(rest)?;
        let spaced = title.is_empty()
            || title.starts_with(|c: char| c.is_whitespace() || SEPARATORS.contains(&c));
        return (spaced && !title.contains(SENTENCE)).then_some(("卷", number, s));
    }
    let (number, rest) = leading_number(s.strip_prefix('第')?.trim_start())?;
    let rest = rest.trim_start();
    let c = rest.chars().next()?;
    let kind = match c {
        '回' => "回",
        '章' => "章",
        '节' | '節' => "节",
        '卷' => "卷",
        '部' => "部",
        '篇' => "篇",
        '集' => "集",
        '册' | '冊' => "册",
        '折' => "折",
        '幕' => "幕",
        _ => return None,
    };
    let after = &rest[c.len_utf8()..];
    let title = after.trim_start_matches(|c: char| c.is_whitespace() || SEPARATORS.contains(&c));
    let mut head = s;
    if title.contains(SENTENCE) {
        let cut = title.trim_end().rfind(char::is_whitespace)?;
        let kept = title[..cut].trim_end();
        if kept.contains(SENTENCE) || kept.split_whitespace().count() < 2 {
            return None;
        }
        head = &s[..s.len() - title.len() + kept.len()];
    }
    // 「第一回了」「第三章里」这类：编号后面紧跟着一个字（回目一般隔一个空格，或有好几个字）
    let tight = !after.starts_with(|c: char| c.is_whitespace() || SEPARATORS.contains(&c));
    if tight && title.chars().count() == 1 {
        return None;
    }
    Some((kind, number, head))
}

/// 开头的编号（汉字数、阿拉伯数字、全角数字，最多 8 个字）和后面的字。
fn leading_number(s: &str) -> Option<(u32, &str)> {
    let end = s
        .char_indices()
        .find(|(_, c)| zh_value(*c).is_none() && !c.is_ascii_digit() && !is_wide_digit(*c))
        .map_or(s.len(), |(i, _)| i);
    let (digits, rest) = s.split_at(end);
    if digits.is_empty() || digits.chars().count() > 8 {
        return None;
    }
    Some((zh_number(digits)?, rest))
}

fn is_wide_digit(c: char) -> bool {
    ('０'..='９').contains(&c)
}

/// 一个汉字数字的值：数字是 0–9，单位是 10、100、1000、10000；廿、卅、卌是 20、30、40。
fn zh_value(c: char) -> Option<u32> {
    Some(match c {
        '〇' | '零' => 0,
        '一' | '壹' => 1,
        '二' | '两' | '兩' | '贰' | '貳' => 2,
        '三' | '叁' | '參' => 3,
        '四' | '肆' => 4,
        '五' | '伍' => 5,
        '六' | '陆' | '陸' => 6,
        '七' | '柒' => 7,
        '八' | '捌' => 8,
        '九' | '玖' => 9,
        '十' | '拾' => 10,
        '百' | '佰' => 100,
        '千' | '仟' => 1000,
        '万' | '萬' => 10000,
        '廿' => 20,
        '卅' => 30,
        '卌' => 40,
        _ => return None,
    })
}

/// 编号：阿拉伯数字（含全角）、汉字数（「一百二十」「两百零三」），没有十百千的逐位读（「一一九」「一二零」）。
fn zh_number(s: &str) -> Option<u32> {
    if s.chars().all(|c| c.is_ascii_digit() || is_wide_digit(c)) {
        let ascii: String = s
            .chars()
            .map(|c| {
                if is_wide_digit(c) {
                    char::from(b'0' + (c as u32 - '０' as u32) as u8)
                } else {
                    c
                }
            })
            .collect();
        return ascii.parse().ok();
    }
    let values: Vec<u32> = s.chars().map(zh_value).collect::<Option<_>>()?;
    if values.iter().all(|v| *v < 10) {
        return values
            .iter()
            .try_fold(0u32, |n, d| n.checked_mul(10)?.checked_add(*d));
    }
    let (mut total, mut section, mut digit) = (0u32, 0u32, 0u32);
    for v in values {
        match v {
            0..=9 => digit = v,
            20 | 30 | 40 => {
                section += v;
                digit = 0;
            }
            10000 => {
                total += (section + digit) * 10000;
                section = 0;
                digit = 0;
            }
            unit => {
                section += digit.max(1) * unit;
                digit = 0;
            }
        }
    }
    Some(total + section + digit)
}

/// 「Chapter 12」「CHAPTER IV.」「Chapter One: Title」「Book the First—Recalled to Life」：交回（哪一种，编号）。
fn english(s: &str, query: bool) -> Option<(&'static str, u32)> {
    let (word, rest) = s.split_once(char::is_whitespace)?;
    let word = word.trim_end_matches('.');
    // 正文里小写开头的「chapter 3 shows…」不算；模型写的范围不管大小写
    if !query && !word.starts_with(|c: char| c.is_ascii_uppercase()) {
        return None;
    }
    let kind = match word.to_ascii_lowercase().as_str() {
        "chapter" | "chap" => "chapter",
        "book" => "book",
        "part" => "part",
        "volume" | "vol" => "volume",
        _ => return None,
    };
    let rest = rest.trim_start();
    let rest = rest
        .strip_prefix("the ")
        .or_else(|| rest.strip_prefix("The "))
        .or_else(|| rest.strip_prefix("THE "))
        .map_or(rest, str::trim_start);
    let end = rest
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
        .unwrap_or(rest.len());
    // 「First--Recalled」：两个连字符是分隔，不是数词里的
    let end = rest[..end].find("--").unwrap_or(end);
    let (token, after) = rest.split_at(end);
    let token = token.trim_end_matches('-');
    let number = token
        .parse::<u32>()
        .ok()
        .or_else(|| roman(token))
        .or_else(|| word_number(token))?;
    let separated =
        after.is_empty() || after.starts_with(|c: char| SEPARATORS.contains(&c) || c == ',');
    let title = after
        .trim_start_matches(|c: char| c.is_whitespace() || SEPARATORS.contains(&c) || c == ',');
    // 编号后面没有分隔、直接接小写的词：是正文的一句（「Book I bought…」）
    if !query && !separated && title.starts_with(|c: char| c.is_lowercase()) {
        return None;
    }
    Some((kind, number))
}

/// 罗马数字（I 到 MMMCMXCIX）。
fn roman(s: &str) -> Option<u32> {
    if s.is_empty() || s.len() > 15 {
        return None;
    }
    let value = |c: char| {
        Some(match c.to_ascii_uppercase() {
            'I' => 1,
            'V' => 5,
            'X' => 10,
            'L' => 50,
            'C' => 100,
            'D' => 500,
            'M' => 1000,
            _ => return None,
        })
    };
    // 大小写要一致（「Mix」「Did」这类不算）
    if !(s.chars().all(|c| c.is_ascii_uppercase()) || s.chars().all(|c| c.is_ascii_lowercase())) {
        return None;
    }
    let values: Vec<u32> = s.chars().map(value).collect::<Option<_>>()?;
    let mut n = 0;
    for (i, v) in values.iter().enumerate() {
        if values.get(i + 1).is_some_and(|next| next > v) {
            n -= *v as i64;
        } else {
            n += *v as i64;
        }
    }
    (1..=3999).contains(&n).then_some(n as u32)
}

/// 英文的数词：one … ninety-nine，first … ninety-ninth（「Chapter One」「Book the First」）。
fn word_number(s: &str) -> Option<u32> {
    const ONES: &[(&str, &str)] = &[
        ("zero", "zeroth"),
        ("one", "first"),
        ("two", "second"),
        ("three", "third"),
        ("four", "fourth"),
        ("five", "fifth"),
        ("six", "sixth"),
        ("seven", "seventh"),
        ("eight", "eighth"),
        ("nine", "ninth"),
        ("ten", "tenth"),
        ("eleven", "eleventh"),
        ("twelve", "twelfth"),
        ("thirteen", "thirteenth"),
        ("fourteen", "fourteenth"),
        ("fifteen", "fifteenth"),
        ("sixteen", "sixteenth"),
        ("seventeen", "seventeenth"),
        ("eighteen", "eighteenth"),
        ("nineteen", "nineteenth"),
    ];
    const TENS: &[(&str, &str, u32)] = &[
        ("twenty", "twentieth", 20),
        ("thirty", "thirtieth", 30),
        ("forty", "fortieth", 40),
        ("fifty", "fiftieth", 50),
        ("sixty", "sixtieth", 60),
        ("seventy", "seventieth", 70),
        ("eighty", "eightieth", 80),
        ("ninety", "ninetieth", 90),
    ];
    let s = s.to_ascii_lowercase();
    let one = |w: &str| {
        ONES.iter()
            .position(|(a, b)| *a == w || *b == w)
            .map(|n| n as u32)
    };
    let ten = |w: &str| {
        TENS.iter()
            .find(|(a, b, _)| *a == w || *b == w)
            .map(|(_, _, n)| *n)
    };
    match s.split_once('-') {
        Some((t, o)) => Some(ten(t)? + one(o).filter(|n| (1..10).contains(n))?),
        None => one(&s).or_else(|| ten(&s)),
    }
}

/// 没有编号的：楔子、引子、序章、尾声、后记、番外、Prologue、Epilogue，后面可以跟一个短标题。
fn special(s: &str) -> bool {
    const ZH: &[&str] = &[
        "楔子", "引子", "序章", "序言", "序", "前言", "尾声", "尾聲", "后记", "後記", "终章",
        "終章", "番外",
    ];
    const EN: &[&str] = &["Prologue", "PROLOGUE", "Epilogue", "EPILOGUE"];
    let head = s.split_whitespace().next().unwrap_or(s);
    let head = head.trim_end_matches(SEPARATORS);
    if s.contains(SENTENCE) {
        return false;
    }
    // 「番外一」「番外篇」也算
    ZH.contains(&head)
        || EN.contains(&head)
        || head.strip_prefix("番外").is_some_and(|r| {
            r.chars().count() <= 3
                && r.chars()
                    .all(|c| zh_value(c).is_some() || c.is_ascii_digit() || c == '篇')
        })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Cancel;

    fn kind_number(s: &str) -> Option<(&'static str, Option<u32>)> {
        marker(s, false).map(|m| (m.kind, m.number))
    }

    #[test]
    fn chinese_numbers() {
        for (s, n) in [
            ("一", 1),
            ("十", 10),
            ("十二", 12),
            ("二十", 20),
            ("一百零三", 103),
            ("一百二十", 120),
            ("两百", 200),
            ("一千零一", 1001),
            ("一一九", 119),
            ("一二零", 120),
            ("一〇三", 103),
            ("廿三", 23),
            ("12", 12),
            ("１２", 12),
            ("壹佰贰拾", 120),
        ] {
            assert_eq!(zh_number(s), Some(n), "{s}");
        }
        assert_eq!(roman("XLIV"), Some(44));
        assert_eq!(roman("iv"), Some(4));
        assert_eq!(roman("Mix"), None);
        assert_eq!(word_number("Twenty-One"), Some(21));
        assert_eq!(word_number("first"), Some(1));
        assert_eq!(word_number("thirteenth"), Some(13));
        assert_eq!(word_number("ninety"), Some(90));
    }

    #[test]
    fn headings_and_sentences() {
        for (s, want) in [
            (
                "第一回　甄士隱夢幻識通靈　賈雨村風塵怀閨秀",
                Some(("回", Some(1))),
            ),
            (
                "第一二零回　　甄士隱詳說太虛情　賈雨村歸結紅樓夢",
                Some(("回", Some(120))),
            ),
            (
                "[(第1章  甄士隐梦幻识通灵 贾雨村风尘怀闺秀)]",
                Some(("章", Some(1))),
            ),
            ("　　第三回", Some(("回", Some(3)))),
            ("第十二章：归来", Some(("章", Some(12)))),
            ("卷一", Some(("卷", Some(1)))),
            ("卷之三　秋", Some(("卷", Some(3)))),
            ("卷首语，写在前面", None),
            ("第一卷 春", Some(("卷", Some(1)))),
            ("第二节", Some(("节", Some(2)))),
            ("CHAPTER IV.", Some(("chapter", Some(4)))),
            ("CHAPTER 1. Loomings.", Some(("chapter", Some(1)))),
            ("Chapter One: The Boy", Some(("chapter", Some(1)))),
            ("Book the First—Recalled to Life", Some(("book", Some(1)))),
            (
                "Book the Second--the Golden Thread",
                Some(("book", Some(2))),
            ),
            ("Chapter I.]", Some(("chapter", Some(1)))),
            ("Chapter 12", Some(("chapter", Some(12)))),
            ("楔子", Some(("special", None))),
            ("尾声　归去", Some(("special", None))),
            ("番外二", Some(("special", None))),
            ("Epilogue", Some(("special", None))),
            // 正文里的句子
            (
                "第四回中既將薛家母子在榮府內寄居等事略已表明，此回則暫不能寫矣．如",
                None,
            ),
            ("第二回了．你怎么嘗不出來？", None),
            ("第二个削肩细腰，长挑身材", None),
            ("第三日再把我们两府里的伴儿请一请。", None),
            ("第二天，拿话去探贾政", None),
            ("第一回了", None),
            ("chapter 3 shows the results.", None),
            ("Book I bought yesterday", None),
            ("Chapters of a life", None),
            ("序：一个很长的句子，说了很多话。", None),
        ] {
            assert_eq!(kind_number(s), want, "{s}");
        }
        assert_eq!(
            marker("[(第1章  甄士隐梦幻识通灵　贾雨村风尘怀闺秀)]", false)
                .unwrap()
                .title,
            "第1章 甄士隐梦幻识通灵 贾雨村风尘怀闺秀"
        );
        // 模型写的范围不管大小写
        assert_eq!(marker("chapter 3", true).map(|m| m.number), Some(Some(3)));
        assert_eq!(marker("第3回", true).map(|m| m.number), Some(Some(3)));
    }

    fn doc(text: &str) -> (Vec<Unit>, Vec<OutlineItem>) {
        let mut units = crate::text::paragraphs(text, &Cancel::new()).unwrap();
        let outline = apply(&mut units);
        (units, outline)
    }

    fn titles(items: &[OutlineItem]) -> Vec<String> {
        items.iter().map(|i| i.title.clone()).collect()
    }

    #[test]
    fn a_novel_gets_sections() {
        let body = |n: u32| format!("　　第{n}回的正文，写的是一件事。\n\n　　又一段。\n\n");
        let mut text =
            String::from("红楼梦\n\n目录\n\n第一回 甲\n第二回 乙\n第三回 丙\n第四回 丁\n\n");
        for (n, t) in [
            (1, "第一回 甲"),
            (2, "第二回 乙"),
            (3, "第三回 丙"),
            (4, "第四回 丁"),
        ] {
            text.push_str(&format!("{t}\n\n"));
            if n == 2 {
                // 重复的标题
                text.push_str(&format!("{t}\n\n"));
                // 行首就是「第四回」的一句正文
                text.push_str("第四回中既将薛家母子之事表明，此回暂不写了。\n\n");
            }
            text.push_str(&body(n));
        }
        let (units, outline) = doc(&text);
        assert_eq!(
            titles(&outline),
            ["第一回 甲", "第二回 乙", "第三回 丙", "第四回 丁"]
        );
        // 书前目录还是正文
        assert!(
            units
                .iter()
                .any(|u| u.text == "第一回 甲\n第二回 乙\n第三回 丙\n第四回 丁"
                    && u.kind == UnitKind::Paragraph)
        );
        // 紧挨着重复的标题只算一个（留后一个，前一个是正文）
        let twice: Vec<_> = units.iter().filter(|u| u.text == "第二回 乙").collect();
        assert_eq!(twice.len(), 2);
        assert_eq!(twice[0].kind, UnitKind::Paragraph);
        let heading = units
            .iter()
            .position(|u| u.text == "第二回 乙" && u.kind != UnitKind::Paragraph)
            .unwrap();
        assert_eq!(units[heading].kind, UnitKind::Heading { level: 1 });
        assert_eq!(
            units[heading + 1].loc,
            Loc::Section {
                path: vec!["第二回 乙".into()],
                paragraph: 1,
                first: units[heading + 1].loc_first(),
                last: units[heading + 1].loc_first(),
            }
        );
        assert_eq!(units[heading + 1].kind, UnitKind::Paragraph);
        // 开头的书名在第一个标题之前
        assert!(
            matches!(&units[0].loc, Loc::Section { path, paragraph: 1, .. } if path.is_empty())
        );
    }

    #[test]
    fn parts_and_chapters_nest() {
        let mut text = String::new();
        for (b, book) in [
            "Book the First—Recalled to Life",
            "Book the Second—The Golden Thread",
        ]
        .iter()
        .enumerate()
        {
            text.push_str(&format!("{book}\n\n"));
            for c in ["I", "II", "III"] {
                text.push_str(&format!(
                    "CHAPTER {c}.\nThe title\n\nSome text of book {b}.\n\n"
                ));
            }
        }
        // 「CHAPTER I.\nThe title」两行一段：下一行是章名
        let (_, outline) = doc(&text);
        assert_eq!(outline.len(), 2);
        assert_eq!(outline[0].level, 1);
        assert_eq!(
            titles(&outline[1].children),
            [
                "CHAPTER I. The title",
                "CHAPTER II. The title",
                "CHAPTER III. The title"
            ]
        );
        assert_eq!(outline[1].children[0].level, 2);
        // 章名另起一段也行
        let (_, outline) = doc(&text.replace(".\nThe title", ".\n\nThe title"));
        assert_eq!(
            titles(&outline[1].children),
            ["CHAPTER I.", "CHAPTER II.", "CHAPTER III."]
        );
    }

    #[test]
    fn too_few_or_scattered_headings_mean_no_outline() {
        let (units, outline) =
            doc("第一章　春天的河\n\n　　河水涨起来。\n\n第二章 夏天\n\n　　热。\n");
        assert!(outline.is_empty());
        assert!(units.iter().all(|u| matches!(u.loc, Loc::Lines { .. })));
        // 编号乱跳的不算
        let (_, outline) = doc("第三章\n\n正文。\n\n第四十章\n\n正文。\n\n第九章\n\n正文。\n");
        assert!(outline.is_empty());
    }

    impl Unit {
        fn loc_first(&self) -> u32 {
            match self.loc {
                Loc::Section { first, .. } | Loc::Lines { first, .. } => first,
                _ => 0,
            }
        }
    }
}
