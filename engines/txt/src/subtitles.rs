//! 字幕 srt、vtt：一条一个单元，位置是第几条 + 起止时间（`docs/design.md` §3.4）。
//!
//! 按行找含 `-->` 的时间行，每个开一条；上面的是 cue id（srt 的序号、vtt 的标识），下面的是文字。
//! 漏了空行、两条挤在一起的，序号、时间、文字之间都空一行的（真实的 srt 里有）都能拆对。文字去掉样式标记（`<i>`、`<c.xxx>`、`{\an8}`……），
//! `<v 说话人>` 写成「说话人：」，`<rt>` 注音去掉，常见的 HTML 实体换回字。

use crate::text::line_count;
use crate::{Anchor, Document, Error, Format, Loc, Meta, Options, Unit, UnitKind, encoding};

pub(crate) fn read(bytes: &[u8], opts: &Options) -> Result<Document, Error> {
    opts.cancel.check()?;
    let d = encoding::decode(bytes, opts.encoding.as_deref())?;
    opts.cancel.check()?;
    let text = &d.text;
    let vtt = text.trim_start().starts_with("WEBVTT");
    let title = vtt
        .then(|| text.trim_start().lines().next().unwrap_or(""))
        .map(|l| {
            l.trim_start_matches("WEBVTT")
                .trim_start_matches([' ', '\t', '-'])
                .trim()
        })
        .filter(|t| !t.is_empty())
        .map(str::to_string);
    let lines: Vec<&str> = text.split('\n').collect();
    let cues = cues(&lines, vtt);
    let mut units = vec![];
    for (k, cue) in cues.iter().enumerate() {
        if k % 1024 == 0 {
            opts.cancel.check()?;
        }
        let body = clean(&cue.lines.join("\n"));
        if body.is_empty() {
            continue;
        }
        let loc = Loc::Cue {
            index: k as u32 + 1,
            start_ms: cue.start,
            end_ms: cue.end,
        };
        let mut unit = Unit::new(loc, UnitKind::Cue, body);
        if let Some(id) = cue.id {
            unit.ids.push(Anchor {
                id: id.to_string(),
                at: 0,
            });
        }
        units.push(unit);
    }
    // srt 有文字却一条时间行都没有：不是字幕，或者坏了
    if cues.is_empty() && !vtt && !text.trim().is_empty() {
        return Err(Error::Damaged);
    }
    let meta = Meta {
        title,
        encoding: Some(d.encoding),
        newline: d.newline,
        bytes: bytes.len() as u64,
        lines: line_count(text),
        ..Meta::default()
    };
    Ok(Document {
        format: Format::Subtitles,
        meta,
        outline: vec![],
        units,
    })
}

struct Cue<'a> {
    id: Option<&'a str>,
    start: u64,
    end: u64,
    lines: Vec<&'a str>,
    /// 这一条在原文里占的行（从 0 起，含首不含尾）：从序号或 cue id（没有就是时间行）到下一条之前。
    rows: std::ops::Range<usize>,
}

/// 一条字幕在原文里占的行（`txt_edit` 的 `cues`、`time` 范围用）。
pub(crate) struct CueRows {
    /// 第几条（从 1 起，和 `Loc::Cue::index` 一样，没字的也算）。
    pub index: u32,
    pub start_ms: u64,
    pub end_ms: u64,
    /// 起止行（从 1 起，含）。
    pub first: u32,
    pub last: u32,
}

/// 解出来的字幕文字里每一条占的行。
pub(crate) fn cue_rows(text: &str) -> Vec<CueRows> {
    let vtt = text.trim_start().starts_with("WEBVTT");
    let lines: Vec<&str> = text.split('\n').collect();
    cues(&lines, vtt)
        .iter()
        .enumerate()
        .map(|(k, c)| CueRows {
            index: k as u32 + 1,
            start_ms: c.start,
            end_ms: c.end,
            first: c.rows.start as u32 + 1,
            last: (c.rows.end.max(c.rows.start + 1)) as u32,
        })
        .collect()
}

/// 按行找字幕条：每个时间行开一条。
///
/// - vtt：文字是时间行后面连着的非空行，遇到空行就完（`NOTE`、`STYLE`、`REGION` 块里没有时间行，自然跳过）；
///   紧挨着时间行上面的一行是 cue id。
/// - srt：文字是到下一条为止的所有非空行（有的 srt 在序号、时间、文字之间都空一行）；
///   下一条时间行上面最近的非空行是纯数字的，算下一条的序号。
fn cues<'a>(lines: &[&'a str], vtt: bool) -> Vec<Cue<'a>> {
    let timing: Vec<(usize, (u64, u64))> = lines
        .iter()
        .enumerate()
        .filter_map(|(i, l)| timing_line(l).map(|t| (i, t)))
        .collect();
    let blank = |i: usize| lines[i].trim().is_empty();
    // 第 j 个时间行的 id 在哪一行（不越过上一个时间行 `after`）
    let id_line = |j: usize, after: Option<usize>| -> Option<usize> {
        let floor = after.map_or(0, |a| a + 1);
        if vtt {
            (j > floor && !blank(j - 1)).then(|| j - 1)
        } else {
            (floor..j)
                .rev()
                .find(|&i| !blank(i))
                .filter(|&i| is_id(lines[i]))
        }
    };
    let mut out = vec![];
    for (k, &(i, (start, end))) in timing.iter().enumerate() {
        let prev = k.checked_sub(1).map(|p| timing[p].0);
        let id_at = id_line(i, prev);
        let id = id_at.map(|l| lines[l].trim());
        let next = timing
            .get(k + 1)
            .map(|&(j, _)| id_line(j, Some(i)).unwrap_or(j))
            .unwrap_or(lines.len());
        let body: Vec<&str> = if vtt {
            lines[i + 1..next]
                .iter()
                .take_while(|l| !l.trim().is_empty())
                .copied()
                .collect()
        } else {
            lines[i + 1..next]
                .iter()
                .filter(|l| !l.trim().is_empty())
                .copied()
                .collect()
        };
        out.push(Cue {
            id,
            start,
            end,
            lines: body,
            rows: id_at.unwrap_or(i)..next,
        });
    }
    out
}

fn is_id(line: &str) -> bool {
    let t = line.trim();
    !t.is_empty() && t.chars().all(|c| c.is_ascii_digit())
}

/// `00:00:01,000 --> 00:00:04,000`（vtt 用 `.`、小时可省，后面可以跟 cue 设置）。
fn timing_line(line: &str) -> Option<(u64, u64)> {
    let (a, b) = line.split_once("-->")?;
    let start = time(a.trim())?;
    let end = time(b.split_whitespace().next()?)?;
    Some((start, end))
}

/// `HH:MM:SS,mmm`、`HH:MM:SS.mmm`、`MM:SS.mmm` → 毫秒。毫秒位不足三位的按小数补（`1,5` 是 1.5 秒）。
pub(crate) fn time(s: &str) -> Option<u64> {
    let (clock, frac) = match s.rsplit_once([',', '.']) {
        Some((c, f)) if !f.is_empty() && f.len() <= 3 && f.chars().all(|c| c.is_ascii_digit()) => {
            (c, f)
        }
        _ => (s, "0"),
    };
    let ms: u64 = format!("{frac:0<3}").parse().ok()?;
    let parts: Vec<&str> = clock.split(':').collect();
    if !(2..=3).contains(&parts.len())
        || parts
            .iter()
            .any(|p| p.is_empty() || !p.chars().all(|c| c.is_ascii_digit()))
    {
        return None;
    }
    let nums: Vec<u64> = parts
        .iter()
        .map(|p| p.parse().ok())
        .collect::<Option<_>>()?;
    let (h, m, sec) = if nums.len() == 3 {
        (nums[0], nums[1], nums[2])
    } else {
        (0, nums[0], nums[1])
    };
    if m >= 60 || sec >= 60 {
        return None;
    }
    Some(((h * 60 + m) * 60 + sec) * 1000 + ms)
}

/// 去掉样式标记，留下字和换行。
fn clean(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let chars: Vec<char> = s.chars().collect();
    let mut i = 0;
    let mut skip_rt = false;
    while i < chars.len() {
        let c = chars[i];
        // ASS 的 `{\an8}`、`{\i1}`
        if c == '{'
            && chars.get(i + 1) == Some(&'\\')
            && let Some(close) = chars[i..].iter().position(|c| *c == '}')
        {
            i += close + 1;
            continue;
        }
        // `<i>`、`</i>`、`<c.yellow>`、`<v 说话人>`、`<00:01.000>`、`<font color=…>`
        if c == '<'
            && chars
                .get(i + 1)
                .is_some_and(|n| n.is_ascii_alphanumeric() || *n == '/')
            && let Some(close) = chars[i..].iter().position(|c| *c == '>')
        {
            let tag: String = chars[i + 1..i + close].iter().collect();
            let name = tag
                .trim_start_matches('/')
                .split(|c: char| c == '.' || c.is_whitespace())
                .next()
                .unwrap_or("")
                .to_ascii_lowercase();
            if name == "rt" {
                skip_rt = !tag.starts_with('/');
            } else if name == "v" && !tag.starts_with('/') {
                let speaker = tag
                    .split_once(char::is_whitespace)
                    .map(|(_, s)| s.trim())
                    .unwrap_or("");
                if !speaker.is_empty() {
                    out.push_str(speaker);
                    out.push('：');
                }
            }
            i += close + 1;
            continue;
        }
        if c == '&'
            && let Some((ch, len)) = entity(&chars[i..])
        {
            if !skip_rt {
                out.extend(ch);
            }
            i += len;
            continue;
        }
        if !skip_rt {
            out.push(c);
        }
        i += 1;
    }
    out.split('\n')
        .map(str::trim_end)
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string()
}

/// 常见的 HTML 实体：交回换成的字（`&lrm;` 这类方向标记换成空）和吃掉的字数。
fn entity(chars: &[char]) -> Option<(Option<char>, usize)> {
    let end = chars.iter().take(10).position(|c| *c == ';')?;
    let name: String = chars[1..end].iter().collect();
    let ch = match name.as_str() {
        "amp" => Some('&'),
        "lt" => Some('<'),
        "gt" => Some('>'),
        "quot" => Some('"'),
        "apos" => Some('\''),
        "nbsp" => Some('\u{a0}'),
        "lrm" | "rlm" => None,
        n if n.starts_with("#x") || n.starts_with("#X") => {
            Some(char::from_u32(u32::from_str_radix(&n[2..], 16).ok()?)?)
        }
        n if n.starts_with('#') => Some(char::from_u32(n[1..].parse().ok()?)?),
        _ => return None,
    };
    Some((ch, end + 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc(s: &str) -> Document {
        read(s.as_bytes(), &Options::default()).unwrap()
    }

    fn cue(u: &Unit) -> (u32, u64, u64, &str) {
        match u.loc {
            Loc::Cue {
                index,
                start_ms,
                end_ms,
            } => (index, start_ms, end_ms, u.text.as_str()),
            _ => unreachable!(),
        }
    }

    #[test]
    fn times() {
        assert_eq!(time("00:12:03,400"), Some(723_400));
        assert_eq!(time("01:02:03.4"), Some(3_723_400));
        assert_eq!(time("02:03.040"), Some(123_040));
        assert_eq!(time("100:00:00,000"), Some(360_000_000));
        assert_eq!(time("00:61:00,000"), None);
        assert_eq!(time("abc"), None);
        assert_eq!(
            timing_line("00:00:01.000 --> 00:00:02.500 align:start"),
            Some((1000, 2500))
        );
    }

    #[test]
    fn srt_with_styles_and_missing_blank_line() {
        let d = doc(
            "1\n00:00:01,000 --> 00:00:02,000\n<i>你好</i>，<font color=\"red\">世界</font>\n2\n00:00:03,000 --> 00:00:04,000\n{\\an8}第二条\n第二行\n\n3\n00:00:05,000 --> 00:00:06,000\n&lt;3 &amp; more\n",
        );
        let got: Vec<_> = d.units.iter().map(cue).collect();
        assert_eq!(
            got,
            vec![
                (1, 1000, 2000, "你好，世界"),
                (2, 3000, 4000, "第二条\n第二行"),
                (3, 5000, 6000, "<3 & more")
            ]
        );
        assert_eq!(d.units[1].ids[0].id, "2");
    }

    #[test]
    fn vtt_header_notes_ids_and_voices() {
        let d = doc(
            "WEBVTT - 讲座\n\nNOTE 注释\n不算\n\nSTYLE\n::cue { color: red }\n\n00:01.000 --> 00:02.000\n<v.loud 主讲人>欢迎。</v>\n\nintro\n00:00:03.000 --> 00:00:04.000 line:0\n<c.yellow>编码</c><00:00:03.500>和<ruby>漢<rt>かん</rt></ruby>字\n",
        );
        assert_eq!(d.meta.title.as_deref(), Some("讲座"));
        let got: Vec<_> = d.units.iter().map(cue).collect();
        assert_eq!(
            got,
            vec![
                (1, 1000, 2000, "主讲人：欢迎。"),
                (2, 3000, 4000, "编码和漢字")
            ]
        );
        assert_eq!(d.units[1].ids[0].id, "intro");
        assert!(d.units[0].ids.is_empty());
    }

    #[test]
    fn srt_with_blank_lines_everywhere() {
        // 《Tears of Steel》中文字幕的样子：序号、时间、文字之间都空一行，有的条只有空白
        let d = doc(
            "00:00:04,000 --> 00:00:06\n\n主张开始启动\n\n\n\n1\n\n00:00:23,000 --> 00:00:24,500\n\n你太无耻了, Thom.\n\n \n\n2\n\n00:00:25,000 --> 00:00:27,000\n\n第二行\n",
        );
        let got: Vec<_> = d.units.iter().map(cue).collect();
        assert_eq!(
            got,
            vec![
                (1, 4000, 6000, "主张开始启动"),
                (2, 23000, 24500, "你太无耻了, Thom."),
                (3, 25000, 27000, "第二行")
            ]
        );
        assert!(d.units[0].ids.is_empty());
        assert_eq!(d.units[2].ids[0].id, "2");
    }

    #[test]
    fn not_subtitles() {
        assert_eq!(
            read("随便一段文字\n没有时间行".as_bytes(), &Options::default()).unwrap_err(),
            Error::Damaged
        );
        assert!(doc("WEBVTT\n").units.is_empty());
        assert!(doc("").units.is_empty());
    }
}
