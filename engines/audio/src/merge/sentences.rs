use super::{Frame, HashMap, Plan, SECOND, Segment, Token, Word};

pub(super) fn emit(
    plan: &Plan,
    tokens: &mut [Token],
    safe_end: Option<Frame>,
    segments: &mut Vec<Segment>,
    speakers: &mut HashMap<u32, u32>,
) {
    // 时间有轻微抖动时保住字序。
    let mut previous = 0;
    for token in tokens.iter_mut() {
        token.start = token.start.max(previous);
        token.end = token.end.max(token.start);
        previous = token.start;
    }
    for i in 1..tokens.len() {
        tokens[i - 1].end = tokens[i - 1].end.min(tokens[i].start);
    }
    let mut at = 0;
    for i in 0..tokens.len() {
        let next = tokens.get(i + 1);
        let changed =
            next.is_some_and(|n| n.speaker != tokens[i].speaker || n.timed != tokens[i].timed);
        let punctuation = !tokens[i].native_sentences && sentence_end(&tokens[at..=i], next);
        let natural = tokens[i].boundary || changed || punctuation;
        if let Some(safe) = safe_end
            && changed
            && !tokens[i].boundary
            && !punctuation
            && next.is_some_and(|n| n.start > safe)
        {
            break;
        }
        if !natural && next.is_some() {
            continue;
        }
        if let Some(safe) = safe_end
            && (!natural || tokens[i].end > safe || tokens[i].start > safe)
        {
            break;
        }
        split_long(plan, &tokens[at..=i], segments, speakers);
        at = i + 1;
    }
}

fn sentence_end(sentence: &[Token], next: Option<&Token>) -> bool {
    let closing = ['”', '’', '"', '\'', '）', ')', '』', '」', ']'];
    if next.is_some_and(|n| {
        !n.text.trim().is_empty() && n.text.trim().chars().all(|c| closing.contains(&c))
    }) {
        return false;
    }
    let Some(text) = sentence
        .iter()
        .rev()
        .map(|t| t.text.trim_end().trim_end_matches(closing).trim_end())
        .find(|t| !t.is_empty())
    else {
        return false;
    };
    if text.ends_with(['。', '！', '？', '!', '?', '…', '；', ';']) || text.ends_with("...") {
        return true;
    }
    let Some(stem) = text.strip_suffix('.') else {
        return false;
    };
    let previous = stem.split_whitespace().last().unwrap_or_else(|| {
        sentence
            .iter()
            .rev()
            .skip_while(|t| t.text.trim() != ".")
            .nth(1)
            .map_or("", |t| t.text.trim())
    });
    let lower = previous.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        "mr" | "mrs"
            | "ms"
            | "dr"
            | "prof"
            | "sr"
            | "jr"
            | "st"
            | "vs"
            | "etc"
            | "e.g"
            | "i.e"
            | "no"
            | "fig"
    ) {
        return false;
    }
    // 首字母缩写及 U.S. 一类。
    if !previous.is_empty()
        && previous
            .split('.')
            .all(|part| part.len() == 1 && part.as_bytes()[0].is_ascii_alphabetic())
    {
        return false;
    }
    !(previous.ends_with(|c: char| c.is_ascii_digit())
        && next.is_some_and(|n| n.text.starts_with(|c: char| c.is_ascii_digit())))
}

fn split_long(
    plan: &Plan,
    tokens: &[Token],
    segments: &mut Vec<Segment>,
    speakers: &mut HashMap<u32, u32>,
) {
    let mut at = 0;
    while at < tokens.len() {
        let mut end = at;
        let mut chars = 0;
        while end < tokens.len() {
            chars += tokens[end].text.chars().count();
            if end > at && (chars > 120 || tokens[end].end - tokens[at].start > 30 * SECOND) {
                break;
            }
            end += 1;
        }
        if end < tokens.len() && end > at + 1 {
            // 在能放进上限的前缀里，优先最长停顿，同分尽量靠后。
            end = (at + 1..=end)
                .max_by_key(|&i| {
                    tokens[i]
                        .start
                        .saturating_sub(tokens[i - 1].word_end.unwrap_or(tokens[i - 1].start))
                })
                .unwrap();
        }
        let slice = &tokens[at..end];
        let first = &slice[0];
        let last = slice.last().unwrap();
        let start_ms = plan.origin.ms(first.start);
        let end_ms = plan.origin.ms(last.end).max(start_ms);
        let text: String = slice.iter().map(|t| t.text.as_str()).collect();
        let words: Vec<Word> = slice
            .iter()
            .filter(|token| token.timed)
            .map(|token| Word {
                start_ms: plan.origin.ms(token.start),
                end_ms: token.word_end.map(|f| {
                    plan.origin
                        .ms(f)
                        .min(end_ms)
                        .max(plan.origin.ms(token.start))
                }),
                text: token.text.clone(),
            })
            .collect();
        if !text.trim().is_empty() {
            let n = speakers.len() as u32 + 1;
            let speaker = first
                .speaker
                .map(|s| format!("S{}", speakers.entry(s).or_insert(n)));
            segments.push(Segment {
                n: 0,
                start_ms,
                end_ms,
                speaker,
                text,
                seam: slice.iter().any(|t| t.seam),
                words,
            });
        }
        at = end;
    }
}
