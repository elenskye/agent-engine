//! 跨格式的全文查找，返回原文及引擎提供的位置。

mod normalize;

pub use normalize::{Mapping, Normalized, normalize};

use normalize::{fold, is_dash, is_han, is_latin_letter};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    ops::Range,
};
use unicode_general_category::{GeneralCategory, get_general_category};
use unicode_normalization::char::is_combining_mark;

/// 附在前一个字上的组合符：切字、插字都不能落在它前面。
pub fn combining(ch: char) -> bool {
    is_combining_mark(ch)
}

/// 默认最多交回几处。
pub const DEFAULT_MAX_HITS: usize = 20;
/// 默认前后各留多少字。
pub const DEFAULT_CONTEXT: usize = 40;

/// 一次查找。JSON 字段和 `<短名>_find` 的参数同名，引擎可以直接从参数反序列化（其他参数忽略）。
#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Query {
    #[serde(rename = "query")]
    pub text: String,
    #[serde(default = "default_max_hits")]
    pub max_hits: usize,
    #[serde(default = "default_context")]
    pub context: usize,
    /// `text` 是一条正则（`docs/design.md` §5.1）。只有用 [`Finder::regex`] 建的才照正则找；
    /// [`Finder::new`] 不管它，一律当字找（没开这个能力的引擎收到也不会变样）。
    #[serde(default)]
    pub regex: bool,
}

impl Query {
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            max_hits: DEFAULT_MAX_HITS,
            context: DEFAULT_CONTEXT,
            regex: false,
        }
    }
}

/// 正则编译后最多多大。
#[cfg(feature = "regex")]
pub const MAX_REGEX_BYTES: usize = 1 << 20;

const fn default_max_hits() -> usize {
    DEFAULT_MAX_HITS
}

const fn default_context() -> usize {
    DEFAULT_CONTEXT
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Match {
    Phrase,
    Words,
    /// 照正则找到的（原文，不归一化）。
    Regex,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    Text,
    Ocr,
    /// 语音识别的文字。
    Asr,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Hit<L> {
    pub location: L,
    pub before: String,
    pub matched: String,
    pub after: String,
    pub how: Match,
    pub source: Source,
}

#[derive(Clone, Debug, Deserialize, Serialize, PartialEq, Eq)]
pub struct Found<L> {
    pub hits: Vec<Hit<L>>,
    pub total: usize,
    pub truncated: bool,
}

impl<L> Found<L> {
    /// 给模型看的命中：一处一行，后面说只列了几处；只计数（`max_hits = 0`）时什么都不写。
    pub fn list(&self, label: impl Fn(&L) -> String) -> String {
        let flat = |s: &str| s.replace(['\n', '\t'], " ");
        let mut text = String::new();
        for hit in &self.hits {
            text += &format!(
                "\n- {}：{}**{}**{}",
                label(&hit.location),
                flat(&hit.before),
                flat(&hit.matched),
                flat(&hit.after)
            );
        }
        if self.truncated && !self.hits.is_empty() {
            text += &format!(
                "\n\n一共 {} 处，只列了前 {} 处。",
                self.total,
                self.hits.len()
            );
        }
        text
    }
}

impl<L: Serialize> Found<(L, String)> {
    /// 位置连着单元稳定编号的，写成工具的 `data`：和 `Found<L>` 一样，编号另放在每处的 `key`。
    pub fn keyed_data(&self) -> serde_json::Result<Value> {
        let mut data = serde_json::to_value(self)?;
        for hit in data["hits"].as_array_mut().into_iter().flatten() {
            let [location, key] = [0, 1].map(|i| hit["location"][i].take());
            hit["location"] = location;
            hit["key"] = key;
        }
        Ok(data)
    }
}

/// 每次扫描一个由引擎定义的单元，最后按全局命中方式返回结果。
pub struct Finder<L> {
    phrase: String,
    /// 查询开头、结尾的横线紧挨着拉丁字母：原文里夹在两个字母中间的横线归一化时去掉了，
    /// 所以整句不带它找，找到后再看原文那一侧是不是横线（`-MM` 找得到 `YYYY-MM`）。
    dash: Edges,
    words: BTreeMap<String, usize>,
    max_hits: usize,
    context: usize,
    phrase_hits: Vec<Hit<L>>,
    phrase_total: usize,
    word_hits: Vec<Hit<L>>,
    word_total: usize,
    #[cfg(feature = "regex")]
    pattern: Option<regex::Regex>,
}

impl<L> Finder<L> {
    pub fn new(query: &Query) -> Self {
        let folded = fold(&query.text);
        let (phrase, dash) = trim_dashes(Normalized::from_folded(&folded).text);
        let separated: String = folded.iter().map(|scalar| scalar.ch).collect();
        let mut words = BTreeMap::new();
        for word in separated
            .split(is_separator)
            .filter(|word| !word.is_empty())
        {
            *words.entry(word.to_owned()).or_insert(0) += 1;
        }
        Self {
            phrase,
            dash,
            words,
            max_hits: query.max_hits,
            context: query.context,
            phrase_hits: Vec::new(),
            phrase_total: 0,
            word_hits: Vec::new(),
            word_total: 0,
            #[cfg(feature = "regex")]
            pattern: None,
        }
    }

    /// 照正则找（feature `regex`）：`query.text` 是一条 Rust `regex` 写法的正则，在原文上找，不归一化、不按词退。
    /// `^`、`$` 按行算，`.` 不跨行，大小写照写的（要不分就写 `(?i)`）。写错了、太大交回一句中文说哪里不对。
    #[cfg(feature = "regex")]
    pub fn regex(query: &Query) -> Result<Self, String> {
        let pattern = regex::RegexBuilder::new(&query.text)
            .multi_line(true)
            .crlf(true)
            .size_limit(MAX_REGEX_BYTES)
            .dfa_size_limit(MAX_REGEX_BYTES)
            .build()
            .map_err(|e| match e {
                regex::Error::CompiledTooBig(_) => "正则太大，拆成几条简单的分别找。".to_owned(),
                e => format!(
                    "正则写得不对：{}",
                    e.to_string().lines().last().unwrap_or("")
                ),
            })?;
        let mut finder = Self::new(&Query {
            text: String::new(),
            ..query.clone()
        });
        finder.pattern = Some(pattern);
        Ok(finder)
    }

    /// locate 收到当前单元原文中的 UTF-8 字节区间，可在引擎中映射到页框、行号等。
    pub fn scan(&mut self, text: &str, source: Source, mut locate: impl FnMut(Range<usize>) -> L) {
        #[cfg(feature = "regex")]
        if self.pattern.is_some() {
            return self.scan_regex(text, 0, source, locate);
        }
        if self.phrase.is_empty() {
            return;
        }
        let normalized = normalize(text);
        let mut previous_end = 0;
        let mut next = 0;
        while let Some(offset) = normalized.text[next..].find(&self.phrase) {
            let start = next + offset;
            let end = start + self.phrase.len();
            let range = self
                .dash
                .extend(text, normalized.original_range(start..end).unwrap());
            let Some(range) = range.filter(|range| range.start >= previous_end) else {
                next = start + normalized.text[start..].chars().next().unwrap().len_utf8();
                continue;
            };
            next = end;
            previous_end = range.end;
            self.phrase_total += 1;
            if self.phrase_total == 1 {
                self.word_hits.clear();
            }
            if self.phrase_hits.len() < self.max_hits {
                let location = locate(range.clone());
                self.phrase_hits.push(hit(
                    text,
                    range,
                    self.context,
                    location,
                    Match::Phrase,
                    source,
                ));
            }
        }
        if self.phrase_total == 0 && !self.words.is_empty() {
            // 每个词各算一处：取本单元里离得最近的那一组，各自带位置和前后文。
            for range in nearest_words(text, &normalized, &self.words) {
                self.word_total += 1;
                if self.word_hits.len() < self.max_hits {
                    let location = locate(range.clone());
                    self.word_hits.push(hit(
                        text,
                        range,
                        self.context,
                        location,
                        Match::Words,
                        source,
                    ));
                }
            }
        }
    }

    /// 照正则找，只要从 `from`（字的边界）起的：前面的字只给 `^`、`\b` 当上文，不进命中。不是 [`Finder::regex`] 建的什么也不找。
    #[cfg(feature = "regex")]
    pub fn scan_regex(
        &mut self,
        text: &str,
        from: usize,
        source: Source,
        mut locate: impl FnMut(Range<usize>) -> L,
    ) {
        let Some(pattern) = &self.pattern else {
            return;
        };
        let mut at = from;
        while let Some(m) = pattern.find_at(text, at) {
            at = m.end();
            if m.is_empty() {
                // 空匹配不算，往后挪一个字
                match text[at..].chars().next() {
                    Some(ch) => at += ch.len_utf8(),
                    None => return,
                }
                continue;
            }
            self.phrase_total += 1;
            if self.phrase_hits.len() < self.max_hits {
                let location = locate(m.range());
                self.phrase_hits.push(hit(
                    text,
                    m.range(),
                    self.context,
                    location,
                    Match::Regex,
                    source,
                ));
            }
        }
    }

    /// 只找整句，用于整句和按词各有不同查找单元的引擎。
    pub fn phrases_only(query: &Query) -> Self {
        let mut finder = Self::new(query);
        finder.words.clear();
        finder
    }

    pub fn finish(self) -> Found<L> {
        let (hits, total) = if self.phrase_total > 0 {
            (self.phrase_hits, self.phrase_total)
        } else {
            (self.word_hits, self.word_total)
        };
        Found {
            truncated: total > hits.len(),
            hits,
            total,
        }
    }
}

/// 整句两头去掉的横线。
#[derive(Clone, Copy, Debug, Default)]
struct Edges {
    start: bool,
    end: bool,
}

impl Edges {
    /// 原文命中处那一侧（隔着空白、软连字符也算）要有横线，范围连横线一起交回；没有就不算命中。
    fn extend(self, text: &str, mut range: Range<usize>) -> Option<Range<usize>> {
        let skip = |ch: &char| ch.is_whitespace() || *ch == '\u{00ad}';
        if self.start {
            let (at, _) = text[..range.start]
                .char_indices()
                .rev()
                .find(|(_, ch)| !skip(ch))
                .filter(|(_, ch)| is_dash(*ch))?;
            range.start = at;
        }
        if self.end {
            let (at, ch) = text[range.end..]
                .char_indices()
                .find(|(_, ch)| !skip(ch))
                .filter(|(_, ch)| is_dash(*ch))?;
            range.end += at + ch.len_utf8();
        }
        Some(range)
    }
}

/// 归一化后的整句开头、结尾的横线紧挨着拉丁字母时去掉（见 `Finder::dash`）。
fn trim_dashes(phrase: String) -> (String, Edges) {
    let start = phrase.trim_start_matches('-');
    let start_cut = start.len() < phrase.len() && start.chars().next().is_some_and(is_latin_letter);
    let kept = if start_cut { start } else { phrase.as_str() };
    let end = kept.trim_end_matches('-');
    let end_cut = end.len() < kept.len() && end.chars().next_back().is_some_and(is_latin_letter);
    let kept = if end_cut { end } else { kept };
    (
        kept.to_owned(),
        Edges {
            start: start_cut,
            end: end_cut,
        },
    )
}

fn hit<L>(
    text: &str,
    range: Range<usize>,
    context: usize,
    location: L,
    how: Match,
    source: Source,
) -> Hit<L> {
    let before = text[..range.start]
        .char_indices()
        .rev()
        .take(context)
        .last()
        .map_or(range.start, |(offset, _)| offset);
    let after = text[range.end..]
        .char_indices()
        .nth(context)
        .map_or(text.len(), |(offset, _)| range.end + offset);
    Hit {
        location,
        before: text[before..range.start].to_owned(),
        matched: text[range.clone()].to_owned(),
        after: text[range.end..after].to_owned(),
        how,
        source,
    }
}

/// 所有词（重复的词按次数）都在本单元时，交回覆盖它们的最短原文范围里每个词的位置，按原文顺序。
fn nearest_words(
    original: &str,
    normalized: &Normalized,
    words: &BTreeMap<String, usize>,
) -> Vec<Range<usize>> {
    let occurrences: Vec<_> = words
        .keys()
        .map(|word| word_occurrences(normalized, word))
        .collect();
    let Some(window) = shortest_window(original, &occurrences, words) else {
        return Vec::new();
    };
    let mut chosen = Vec::new();
    for (found, &required) in occurrences.iter().zip(words.values()) {
        // 已按结束位置排好，从左往右取不重叠的，窗口里一定够数。
        let mut end = window.start;
        let inside = found.iter().filter(|range| {
            let take = range.start >= end && range.end <= window.end;
            if take {
                end = range.end;
            }
            take
        });
        chosen.extend(inside.take(required).cloned());
    }
    chosen.sort_unstable_by_key(|range| (range.start, range.end));
    chosen.dedup();
    chosen
}

fn shortest_window(
    original: &str,
    occurrences: &[Vec<Range<usize>>],
    words: &BTreeMap<String, usize>,
) -> Option<Range<usize>> {
    let mut windows = Vec::new();
    for (index, (occurrences, &required)) in occurrences.iter().zip(words.values()).enumerate() {
        if occurrences.len() < required {
            return None;
        }
        // 对每个结束位置保留满足本词次数的最晚起点。
        let mut starts: Vec<_> = occurrences.iter().map(|range| Some(range.start)).collect();
        for _ in 1..required {
            let prefix: Vec<_> = starts
                .iter()
                .scan(None, |best, &start| {
                    *best = (*best).max(start);
                    Some(*best)
                })
                .collect();
            for (start, range) in starts.iter_mut().zip(occurrences) {
                let prior = occurrences.partition_point(|prior| prior.end <= range.start);
                *start = prior.checked_sub(1).and_then(|i| prefix[i]);
            }
            if !starts.iter().any(Option::is_some) {
                return None;
            }
        }
        windows.extend(
            starts
                .into_iter()
                .zip(occurrences)
                .filter_map(|(start, range)| Some((index, start?..range.end))),
        );
    }

    windows.sort_unstable_by_key(|(_, range)| range.end);
    let char_starts: Vec<_> = original
        .char_indices()
        .map(|(start, _)| start)
        .chain(std::iter::once(original.len()))
        .collect();
    let mut best = None;
    let mut latest_starts = vec![None; words.len()];
    let mut starts_in_order = BTreeSet::new();
    for (index, range) in windows {
        // 扫到当前右端时，每个词都用其已出现的最晚起点。
        if let Some(previous) = latest_starts[index] {
            if previous >= range.start {
                continue;
            }
            starts_in_order.remove(&(previous, index));
        }
        latest_starts[index] = Some(range.start);
        starts_in_order.insert((range.start, index));
        if starts_in_order.len() == words.len() {
            let start = starts_in_order.first().unwrap().0;
            let start_char = char_starts.binary_search(&start).unwrap();
            let end_char = char_starts.binary_search(&range.end).unwrap();
            let candidate = (end_char - start_char, start, range.end);
            if best.is_none_or(|best| candidate < best) {
                best = Some(candidate);
            }
        }
    }
    best.map(|(_, start, end)| start..end)
}

fn word_occurrences(normalized: &Normalized, word: &str) -> Vec<Range<usize>> {
    let text = &normalized.text;
    let left_han = word.chars().next().is_some_and(is_han);
    let right_han = word.chars().next_back().is_some_and(is_han);
    let mut occurrences = Vec::new();
    let mut next = 0;
    while let Some(offset) = text[next..].find(word) {
        let start = next + offset;
        let end = start + word.len();
        next = start + text[start..].chars().next().unwrap().len_utf8();
        if (left_han || !text[..start].chars().next_back().is_some_and(word_neighbor))
            && (right_han || !text[end..].chars().next().is_some_and(word_neighbor))
        {
            occurrences.push(normalized.original_range(start..end).unwrap());
        }
    }
    occurrences.sort_unstable_by_key(|range| (range.end, range.start));
    occurrences.dedup();
    occurrences
}

fn word_neighbor(ch: char) -> bool {
    !is_han(ch) && (ch.is_alphanumeric() || is_combining_mark(ch))
}

fn is_separator(ch: char) -> bool {
    ch.is_whitespace()
        || matches!(
            get_general_category(ch),
            GeneralCategory::ConnectorPunctuation
                | GeneralCategory::DashPunctuation
                | GeneralCategory::OpenPunctuation
                | GeneralCategory::ClosePunctuation
                | GeneralCategory::InitialPunctuation
                | GeneralCategory::FinalPunctuation
                | GeneralCategory::OtherPunctuation
        )
}

/// 中日文字和全角标点：排版里一个字大约一个字号宽。
pub fn wide(ch: char) -> bool {
    matches!(ch,
        '\u{3000}'..='\u{30FF}' | '\u{3400}'..='\u{4DBF}' | '\u{4E00}'..='\u{9FFF}'
        | '\u{F900}'..='\u{FAFF}' | '\u{FF00}'..='\u{FFEF}')
}

/// 把原文的换行排成一行给模型看：中文之间的换行直接去掉，其余换成空格。
pub fn one_line(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '\r' && ch != '\n' {
            out.push(ch);
            continue;
        }
        while chars
            .next_if(|&next| next == '\r' || next == '\n')
            .is_some()
        {}
        let joined =
            out.chars().next_back().is_some_and(wide) && chars.peek().is_some_and(|&c| wide(c));
        if !joined {
            out.push(' ');
        }
    }
    out
}

#[cfg(test)]
mod one_line_tests {
    use super::one_line;

    #[test]
    fn joins_lines_without_spaces_inside_chinese() {
        assert_eq!(one_line("内外政\n治效能感"), "内外政治效能感");
        assert_eq!(one_line("quan-\r\ntile sketch"), "quan- tile sketch");
        assert_eq!(one_line("2010\n年"), "2010 年");
        assert_eq!(one_line("末尾\n"), "末尾 ");
    }
}
