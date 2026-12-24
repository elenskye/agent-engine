//! 字幕 srt、vtt：一条一个单元，位置是第几条 + 起止时间（`docs/design.md` §3.4）。
//!
//! 按行找含 `-->` 的时间行，每个开一条；上面的是 cue id（srt 的序号、vtt 的标识），下面的是文字。
//! 漏了空行、两条挤在一起的（vtt 说不准是文字还是下一条标识的那行，留在文字里），
//! 序号、时间、文字之间都空一行的（真实的 srt 里有）都能拆对。文字去掉样式标记（`<i>`、`<c.xxx>`、`{\an8}`……），
//! `<v 说话人>` 写成「说话人：」，`<rt>` 注音去掉，常见的 HTML 实体换回字。

use crate::text::line_count;
use crate::{
    Anchor, Decoded, Document, Error, Format, Loc, Meta, Options, Unit, UnitKind, encoding,
};

/// 一份结构化字幕，含没有正文的条目。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Subtitles {
    pub title: Option<String>,
    pub cues: Vec<SubtitleCue>,
}

/// 原文件中的一条字幕。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SubtitleCue {
    /// 第几条（从 1 起，和 `Loc::Cue::index` 一样，没字的也算）。
    pub index: u32,
    pub id: Option<String>,
    pub start_ms: u64,
    pub end_ms: u64,
    pub voices: Vec<Voice>,
}

/// 一段说话人的文字，去掉样式标记、还原实体并保留换行。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Voice {
    pub speaker: Option<String>,
    pub text: String,
}

/// 读 srt / vtt 字幕，保留说话人和每条的原始顺序。
/// 结束早于开始、起始时间倒序的条目照原样交出，由调用方处理。
pub fn subtitles(bytes: &[u8], opts: &Options) -> Result<Subtitles, Error> {
    let d = decode_subtitles(bytes, opts)?;
    let (title, cues) = parse_cues(&d.text)?;
    // 只在这里查：`txt_*` 照旧把这种 vtt 当空文档打开
    if cues.is_empty() && has_vtt_body(&d.text) {
        return Err(Error::Damaged);
    }
    let mut parsed = Vec::with_capacity(cues.len());
    for (k, cue) in cues.iter().enumerate() {
        if k % 1024 == 0 {
            opts.cancel.check()?;
        }
        parsed.push(SubtitleCue {
            index: k as u32 + 1,
            id: cue.id.map(str::to_string),
            start_ms: cue.start,
            end_ms: cue.end,
            voices: structured_voices(&cue.lines.join("\n")),
        });
    }
    Ok(Subtitles {
        title,
        cues: parsed,
    })
}

fn decode_subtitles(bytes: &[u8], opts: &Options) -> Result<Decoded, Error> {
    if bytes.len() as u64 > opts.max_bytes {
        return Err(Error::TooLarge {
            limit: opts.max_bytes,
        });
    }
    opts.cancel.check()?;
    let d = encoding::decode(bytes, opts.encoding.as_deref())?;
    opts.cancel.check()?;
    Ok(d)
}

fn parse_cues(text: &str) -> Result<(Option<String>, Vec<Cue<'_>>), Error> {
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
    // srt 有文字却一条时间行都没有：不是字幕，或者坏了
    if cues.is_empty() && !vtt && !text.trim().is_empty() {
        return Err(Error::Damaged);
    }
    Ok((title, cues))
}

/// 一条都没认出来的 vtt 里还有没有内容：文件头、`NOTE`、`STYLE`、`REGION` 块不算，带 `-->` 的一定算。
fn has_vtt_body(text: &str) -> bool {
    let lines: Vec<&str> = text.trim_start().split('\n').collect();
    lines
        .split(|line| line.trim().is_empty())
        .enumerate()
        .any(|(k, block)| {
            let Some(first) = block.first() else {
                return false;
            };
            let note = ["NOTE", "STYLE", "REGION"]
                .iter()
                .any(|word| first.starts_with(word));
            !note && (k > 0 || block.iter().any(|line| line.contains("-->")))
        })
}

pub(crate) fn read(bytes: &[u8], opts: &Options) -> Result<Document, Error> {
    let d = decode_subtitles(bytes, opts)?;
    let text = &d.text;
    let (title, cues) = parse_cues(text)?;
    let mut units = vec![];
    for (k, cue) in cues.iter().enumerate() {
        if k % 1024 == 0 {
            opts.cancel.check()?;
        }
        let body = trim_body(&clean(&cue.lines.join("\n"), true, |out, speaker| {
            if let Some(speaker) = speaker {
                out.push_str(speaker);
                out.push('：');
            }
        }));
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
///   紧挨着时间行上面、又是一块开头的那行才是 cue id：漏了空行的说不准是不是上一条的文字，宁可留字。
/// - srt：文字是到下一条为止的所有非空行（有的 srt 在序号、时间、文字之间都空一行）；
///   下一条时间行上面最近的非空行是纯数字的，算下一条的序号。
///   头一条没有序号的文件多半都不写序号：数字上面空着一行才算，不然是上一条的文字。
fn cues<'a>(lines: &[&'a str], vtt: bool) -> Vec<Cue<'a>> {
    let timing: Vec<(usize, (u64, u64))> = lines
        .iter()
        .enumerate()
        .filter_map(|(i, l)| timing_line(l).map(|t| (i, t)))
        .collect();
    let blank = |i: usize| lines[i].trim().is_empty();
    let numbered = timing
        .first()
        .and_then(|&(first, _)| (0..first).rev().find(|&i| !blank(i)))
        .is_some_and(|i| is_id(lines[i]));
    // vtt 的文件头不是 id
    let header = (0..lines.len()).find(|&i| !blank(i));
    // 第 j 个时间行的 id 在哪一行（不越过上一个时间行 `after`）
    let id_line = |j: usize, after: Option<usize>| -> Option<usize> {
        let floor = after.map_or(0, |a| a + 1);
        if vtt {
            (j > floor + 1 && !blank(j - 1) && blank(j - 2) && header != Some(j - 1)).then(|| j - 1)
        } else {
            (floor..j)
                .rev()
                .find(|&i| !blank(i))
                .filter(|&i| is_id(lines[i]) && (numbered || i == 0 || blank(i - 1)))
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
    h.checked_mul(60)?
        .checked_add(m)?
        .checked_mul(60)?
        .checked_add(sec)?
        .checked_mul(1000)?
        .checked_add(ms)
}

/// `[start, end)` 这一条在不在所问的 `[from, to)` 里：起止相同的当一个时间点，算起点、不算终点。
pub(crate) fn overlaps(start: u64, end: u64, from: u64, to: u64) -> bool {
    start < to && (end > from || start == end && start >= from)
}

/// 去掉样式标记，留下字和换行；遇到说话人标记时交给调用方处理。
fn clean(
    s: &str,
    decode_entities: bool,
    mut on_voice: impl FnMut(&mut String, Option<&str>),
) -> String {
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
            } else if name == "v" {
                let speaker = if tag.starts_with('/') {
                    None
                } else {
                    tag.split_once(char::is_whitespace)
                        .map(|(_, s)| s.trim())
                        .filter(|s| !s.is_empty())
                };
                on_voice(&mut out, speaker);
            }
            i += close + 1;
            continue;
        }
        if skip_rt {
            i += 1;
        } else if decode_entities {
            i += append_text(&chars[i..], &mut out);
        } else {
            out.push(c);
            i += 1;
        }
    }
    out
}

fn trim_body(s: &str) -> String {
    s.split('\n')
        .map(str::trim_end)
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_string()
}

fn structured_voices(s: &str) -> Vec<Voice> {
    let mut voices = vec![];
    let mut speaker = None;
    let text = clean(s, false, |out, name| {
        push_voice(&mut voices, speaker.take(), std::mem::take(out));
        speaker = name.and_then(|name| {
            let decoded = decode_entities(name);
            let decoded = decoded.trim();
            (!decoded.is_empty()).then(|| decoded.to_string())
        });
    });
    push_voice(&mut voices, speaker, text);
    // 只修剪字幕排版的空白，实体明确写出的空白和换行应保留。
    for voice in &mut voices {
        voice.text = decode_entities(&trim_body(&voice.text));
    }
    voices.retain(|v| !v.text.trim().is_empty());
    voices
}

fn push_voice(voices: &mut Vec<Voice>, speaker: Option<String>, text: String) {
    let empty =
        text.trim().is_empty() || text.contains('&') && decode_entities(&text).trim().is_empty();
    if let Some(last) = voices.last_mut()
        && (last.speaker == speaker || (speaker.is_none() && empty))
    {
        // 同一说话人之间的空白（包括换行）也留下。
        last.text.push_str(&text);
    } else if !empty {
        voices.push(Voice { speaker, text });
    }
}

fn decode_entities(text: &str) -> String {
    let chars: Vec<_> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        i += append_text(&chars[i..], &mut out);
    }
    out
}

/// 写一个字或实体，交回吃掉的字数。
fn append_text(chars: &[char], out: &mut String) -> usize {
    if chars[0] == '&'
        && let Some((ch, len)) = entity(chars)
    {
        out.extend(ch);
        return len;
    }
    out.push(chars[0]);
    1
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
        // 装得下的最大一毫秒；再大的不回绕
        assert_eq!(time("5124095576030:25:51.615"), Some(u64::MAX));
        assert_eq!(time("5124095576030:25:51.616"), None);
        assert_eq!(time("5124095576031:00:00.000"), None);
        // 起止相同的算起点、不算终点；结束早于开始的不当成一个时间点
        assert!(overlaps(2000, 2000, 2000, 3000) && !overlaps(3000, 3000, 2000, 3000));
        assert!(!overlaps(2500, 1000, 2000, 3000));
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
    fn digits_as_text_without_sequence_numbers() {
        let ids = |s: &str| -> Vec<(Option<String>, String)> {
            subtitles(s.as_bytes(), &Options::default())
                .unwrap()
                .cues
                .into_iter()
                .map(|c| {
                    let text = c.voices.into_iter().map(|v| v.text).collect();
                    (c.id, text)
                })
                .collect()
        };
        let plain = "00:00:01,000 --> 00:00:02,000\n42\n\n00:00:03,000 --> 00:00:04,000\n第一句\n43\n\n00:00:05,000 --> 00:00:06,000\n好\n";
        assert_eq!(
            ids(plain),
            [
                (None, "42".into()),
                (None, "第一句\n43".into()),
                (None, "好".into())
            ]
        );
        // 头一条的序号丢了，后面的照认
        let lost = "00:00:01,000 --> 00:00:02,000\n一\n\n2\n00:00:03,000 --> 00:00:04,000\n42\n";
        assert_eq!(
            ids(lost),
            [(None, "一".into()), (Some("2".into()), "42".into())]
        );
        // 有序号的文件里，正文是数字的照旧
        let numbered =
            "1\n00:00:01,000 --> 00:00:02,000\n42\n\n2\n00:00:03,000 --> 00:00:04,000\n好\n";
        assert_eq!(
            ids(numbered),
            [
                (Some("1".into()), "42".into()),
                (Some("2".into()), "好".into())
            ]
        );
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

    #[test]
    fn structured_voices() {
        let s = "WEBVTT - 讲座\n\n00:01.000 --> 00:02.000\n开头<v.loud A&amp;B><i>你好</i>\n<ruby>漢<rt>かん</rt></ruby>&lt;3</v><v A&amp;B>！</v><v S2>第二人<v S2>继续</v><v>无名</v>结尾\n";
        let parsed = subtitles(s.as_bytes(), &Options::default()).unwrap();
        let got: Vec<_> = parsed.cues[0]
            .voices
            .iter()
            .map(|v| (v.speaker.as_deref(), v.text.as_str()))
            .collect();
        assert_eq!(
            got,
            vec![
                (None, "开头"),
                (Some("A&B"), "你好\n漢<3！"),
                (Some("S2"), "第二人继续"),
                (None, "无名结尾"),
            ]
        );
        assert_eq!(
            doc(s).units[0].text,
            "开头A&amp;B：你好\n漢<3A&amp;B：！S2：第二人S2：继续无名结尾"
        );
    }

    #[test]
    fn structured_empty_and_repeated_voices() {
        let s = "WEBVTT\n\n00:01.000 --> 00:02.000\n<v S1>第一行</v>\n<v S2><i>&nbsp;</i></v><v S1>第二行</v><v S3> </v>\n\n00:02.000 --> 00:03.000\n<v Empty><i></i></v>\n\n00:03.000 --> 00:04.000\n普通字幕\n";
        let parsed = subtitles(s.as_bytes(), &Options::default()).unwrap();
        assert_eq!(parsed.cues.len(), 3);
        let voices = &parsed.cues[0].voices;
        assert_eq!(voices.len(), 1);
        assert_eq!(voices[0].speaker.as_deref(), Some("S1"));
        assert_eq!(voices[0].text, "第一行\n第二行");
        assert!(parsed.cues[1].voices.is_empty());
        assert_eq!(parsed.cues[2].index, 3);
        assert_eq!(parsed.cues[2].voices[0].speaker, None);
        assert_eq!(parsed.cues[2].voices[0].text, "普通字幕");
    }
}
