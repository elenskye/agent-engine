use super::{Audio, bad, read, times};
use crate::{time, transcript::Segment};
use engine_core::{
    call::{Ctx, Output, Quote, ToolError},
    find::{Finder, Found, Query, Source, one_line, wide},
};
use serde::Serialize;
use serde_json::Value;
use std::ops::Range;

#[derive(Serialize)]
struct Location {
    segments: [u32; 2],
    start_ms: u64,
    end_ms: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    speaker: Option<String>,
    /// 命中的每个字的起止；没有逐字时间的段是整段的。
    #[serde(skip)]
    words: Vec<[u64; 2]>,
}

fn word_times(s: &Segment, range: Range<usize>) -> Vec<[u64; 2]> {
    let mut offset = 0;
    let mut times = vec![];
    for (i, w) in s.words.iter().enumerate() {
        let next = offset + w.text.len();
        if offset < range.end && next > range.start {
            let end = w
                .end_ms
                .or_else(|| s.words.get(i + 1).map(|n| n.start_ms))
                .unwrap_or(s.end_ms);
            times.push([w.start_ms, end]);
        }
        offset = next;
    }
    if times.is_empty() {
        times.push([s.start_ms, s.end_ms]);
    }
    times
}

/// 只留和所问时间有重叠的字；没有逐字时间的整段留着。
fn clipped(s: &Segment, from: Option<u64>, to: Option<u64>) -> Segment {
    let mut s = s.clone();
    if s.words.is_empty() {
        return s;
    }
    // 先补齐每个字的结束：裁掉后面的字以后就算不出了。
    let mut next = s.end_ms;
    for w in s.words.iter_mut().rev() {
        w.end_ms.get_or_insert(next);
        next = w.start_ms;
    }
    s.words.retain(|w| {
        from.is_none_or(|a| w.end_ms > Some(a) || w.start_ms >= a)
            && to.is_none_or(|b| w.start_ms < b)
    });
    s.text = s.words.iter().map(|w| w.text.as_str()).collect();
    s
}

fn scan_run(finder: &mut Finder<Location>, segments: &[Segment], source: Source) {
    let mut text = String::new();
    let mut offsets = vec![];
    for s in segments {
        if !text.is_empty()
            && !s.text.is_empty()
            && !(text.chars().next_back().is_some_and(wide)
                && s.text.chars().next().is_some_and(wide))
        {
            text.push(' ');
        }
        let start = text.len();
        text.push_str(&s.text);
        offsets.push(start..text.len());
    }
    finder.scan(&text, source, |r| {
        let first = offsets.iter().position(|o| o.end > r.start).unwrap_or(0);
        let last = offsets
            .iter()
            .rposition(|o| o.start < r.end)
            .unwrap_or(first);
        let a = &segments[first];
        let b = &segments[last];
        // 抢话时后一段可能更早结束：取命中的各段里最早的起点、最晚的终点。
        let words: Vec<_> = (first..=last)
            .filter(|&i| !offsets[i].is_empty())
            .flat_map(|i| {
                let o = &offsets[i];
                let from = r.start.saturating_sub(o.start);
                word_times(&segments[i], from..r.end.min(o.end) - o.start)
            })
            .collect();
        let [start, end] = words
            .iter()
            .copied()
            .reduce(|x, y| [x[0].min(y[0]), x[1].max(y[1])])
            .expect("命中的段有字");
        Location {
            segments: [a.n, b.n],
            start_ms: start,
            end_ms: end.max(start),
            // 一句跨了两个人，写谁都不对
            speaker: segments[first..=last]
                .iter()
                .all(|s| s.speaker == a.speaker)
                .then(|| a.speaker.clone())
                .flatten(),
            words,
        }
    });
}

pub(super) fn run(
    audio: &Audio,
    args: &Value,
    ctx: &Ctx<'_>,
    _: Option<&Quote>,
) -> Result<Output, ToolError> {
    let query: Query = serde_json::from_value(args.clone()).map_err(|_| bad("查找参数不对"))?;
    if query.text.trim().is_empty() {
        return Err(bad("query 不能为空"));
    }
    let (doc, selected) = read::selected(audio, args, ctx)?;
    // 段和所问时间有重叠就选中了，命中处不一定在里面：按时间问时找全了再筛、再计数。
    let [from, to] = times(args)?;
    let timed = from.is_some() || to.is_some();
    let all = Query {
        max_hits: if timed { usize::MAX } else { query.max_hits },
        ..query.clone()
    };
    let within = |found: &mut Found<Location>| {
        if timed {
            // 至少有一个字在里面：只落在两个字中间的停顿里不算。
            found.hits.retain(|hit| {
                hit.location.words.iter().any(|&[start, end]| {
                    from.is_none_or(|a| end > a || start == end && start == a)
                        && to.is_none_or(|b| start < b)
                })
            });
            found.total = found.hits.len();
        }
    };
    let mut finder = Finder::phrases_only(&all);
    // 连续段拼成一块，整句只扫描一次；筛掉的段断开。
    for run in selected.chunk_by(|a, b| *b == *a + 1) {
        ctx.cancel.check()?;
        scan_run(
            &mut finder,
            &doc.segments[run[0]..=run[run.len() - 1]],
            doc.source,
        );
    }
    let mut found = finder.finish();
    within(&mut found);
    let phrase = found.total > 0;
    if !phrase {
        // 按词退回时每段才是一个查找单元。各段分开找、按时间问时先裁：时间外的字不能挡住里面的。
        for &i in &selected {
            ctx.cancel.check()?;
            let mut finder = Finder::new(&all);
            let segment = clipped(&doc.segments[i], from, to);
            scan_run(&mut finder, &[segment], doc.source);
            let mut unit = finder.finish();
            within(&mut unit);
            found.total += unit.total;
            found.hits.append(&mut unit.hits);
            found.hits.truncate(query.max_hits);
        }
    }
    found.hits.truncate(query.max_hits);
    found.truncated = found.total > found.hits.len();
    let mut text = if !phrase && found.total > 0 {
        format!("整句没有找到，按词找到 {} 处。", found.total)
    } else {
        format!("找到 {} 处。", found.total)
    };
    text.push_str(&format!("时间精度：{}。", doc.precision_label()));
    if selected.is_empty() {
        let speakers = doc.speakers();
        if args["speaker"]
            .as_str()
            .is_some_and(|s| !speakers.contains(s))
        {
            text.push_str(&format!(
                "\n没有这个说话人。已有说话人：{}。",
                if speakers.is_empty() {
                    "无".into()
                } else {
                    speakers.into_iter().collect::<Vec<_>>().join("、")
                }
            ));
        } else {
            text.push_str("\n所选范围没有段。");
        }
    }
    for hit in &found.hits {
        let l = &hit.location;
        let [a, b] = l.segments;
        let n = if a == b {
            a.to_string()
        } else {
            format!("{a}–{b}")
        };
        let speaker = l
            .speaker
            .as_ref()
            .map(|s| format!(" {s}"))
            .unwrap_or_default();
        text.push_str(&format!(
            "\n[{}]{speaker}（第 {n} 段）：{}【{}】{}",
            time::label(l.start_ms),
            one_line(&hit.before),
            one_line(&hit.matched),
            one_line(&hit.after)
        ));
    }
    if found.truncated {
        text.push_str(&format!(
            "\n共 {} 处，仅列 {} 处。",
            found.total,
            found.hits.len()
        ));
    }
    let mut data = serde_json::to_value(found).expect("查找结果");
    data["precision"] = serde_json::json!(doc.precision);
    Ok(Output {
        text,
        data,
        ..Default::default()
    })
}
