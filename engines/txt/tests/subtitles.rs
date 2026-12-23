//! 字幕：生成样本 `movie.srt`（CRLF）、`talk.vtt`、`gbk.srt` 的每一条。

use engine_txt::samples;
use engine_txt::{Error, Format, Loc, Options, SubtitleCue, Subtitles, Voice, subtitles};

fn read(name: &str) -> engine_txt::Document {
    let all = samples::generate();
    let s = all.iter().find(|s| s.name == name).unwrap();
    engine_txt::from_bytes(&s.bytes, Some(s.name), &Options::default()).unwrap()
}

fn cues(d: &engine_txt::Document) -> Vec<(u32, u64, u64, String)> {
    d.units
        .iter()
        .map(|u| match u.loc {
            Loc::Cue {
                index,
                start_ms,
                end_ms,
            } => (index, start_ms, end_ms, u.text.clone()),
            _ => panic!("不是字幕的位置"),
        })
        .collect()
}

#[test]
fn srt() {
    let d = read("movie.srt");
    assert_eq!(d.format, Format::Subtitles);
    assert_eq!(
        cues(&d),
        vec![
            (1, 1000, 4000, "河水在三月里涨起来。".into()),
            (2, 4500, 7250, "岸边的柳树\n刚冒出新芽。".into()),
            (3, 62000, 65000, "我沿着河堤往北走。".into()),
            (4, 3_723_400, 3_726_100, "远处传来几声汽笛。".into()),
        ]
    );
    assert_eq!(d.units[3].loc.label(), "#4 01:02:03,400 → 01:02:06,100");
    assert_eq!(d.units[0].ids[0].id, "1");
}

#[test]
fn vtt() {
    let d = read("talk.vtt");
    assert_eq!(d.meta.title.as_deref(), Some("讲座字幕"));
    assert_eq!(
        cues(&d),
        vec![
            (1, 1000, 4000, "主讲人：欢迎大家来听讲座。".into()),
            (2, 4500, 8000, "今天讲编码的事。".into()),
            (3, 9000, 12000, "第一件事：先看 BOM。".into()),
        ]
    );
    assert_eq!(d.units[1].ids[0].id, "intro-2");
    assert!(d.units[0].ids.is_empty());
}

#[test]
fn gbk_srt() {
    let d = read("gbk.srt");
    assert_eq!(d.meta.encoding.as_ref().unwrap().label(), "GBK（猜的）");
    assert_eq!(cues(&d)[1], (2, 3500, 6000, "桥下有人在洗衣服。".into()));
}

#[test]
fn structured_samples() {
    let all = samples::generate();
    for name in ["movie.srt", "gbk.srt", "talk.vtt"] {
        let sample = all.iter().find(|s| s.name == name).unwrap();
        let parsed: Subtitles = subtitles(&sample.bytes, &Options::default()).unwrap();
        let legacy = read(name);
        assert_eq!(parsed.title, legacy.meta.title);
        assert_eq!(parsed.cues.len(), legacy.units.len());
        for (cue, unit) in parsed.cues.iter().zip(&legacy.units) {
            let SubtitleCue {
                index,
                id,
                start_ms,
                end_ms,
                voices,
            } = cue;
            assert_eq!(
                unit.loc,
                Loc::Cue {
                    index: *index,
                    start_ms: *start_ms,
                    end_ms: *end_ms,
                }
            );
            assert_eq!(id.as_deref(), unit.ids.first().map(|a| a.id.as_str()));
            assert_eq!(voices.len(), 1);
            let Voice { speaker, text } = &voices[0];
            if name == "talk.vtt" && *index == 1 {
                assert_eq!(speaker.as_deref(), Some("主讲人"));
                assert_eq!(text, "欢迎大家来听讲座。");
            } else {
                assert_eq!(speaker, &None);
                assert_eq!(text, &unit.text);
            }
        }
    }
}

#[test]
fn structured_utf16_and_order() {
    let s = "WEBVTT - 标题\r\n\r\nfirst\r\n00:05.000 --> 00:04.000\r\n<v 主讲人>你好\r\n世界\r\n\r\nempty\r\n00:02.000 --> 00:03.000\r\n\r\n00:01.000 --> 00:02.000\r\n无名\r\n";
    let mut bytes = vec![0xff, 0xfe];
    bytes.extend(s.encode_utf16().flat_map(u16::to_le_bytes));
    let parsed = subtitles(&bytes, &Options::default()).unwrap();
    assert_eq!(parsed.title.as_deref(), Some("标题"));
    let got: Vec<_> = parsed
        .cues
        .iter()
        .map(|c| (c.index, c.id.as_deref(), c.start_ms, c.end_ms))
        .collect();
    assert_eq!(
        got,
        vec![
            (1, Some("first"), 5000, 4000),
            (2, Some("empty"), 2000, 3000),
            (3, None, 1000, 2000),
        ]
    );
    assert_eq!(parsed.cues[0].voices[0].speaker.as_deref(), Some("主讲人"));
    assert_eq!(parsed.cues[0].voices[0].text, "你好\n世界");
    assert!(parsed.cues[1].voices.is_empty());
    assert_eq!(parsed.cues[2].voices[0].text, "无名");
    let legacy = engine_txt::from_bytes(&bytes, Some("test.vtt"), &Options::default()).unwrap();
    assert_eq!(cues(&legacy)[1], (3, 1000, 2000, "无名".into()));
}

#[test]
fn structured_errors_and_empty() {
    let opts = Options::default();
    assert_eq!(
        subtitles(b"invalid srt", &opts).unwrap_err(),
        Error::Damaged
    );
    assert!(subtitles(b"WEBVTT\n", &opts).unwrap().cues.is_empty());
    assert!(subtitles(b"", &opts).unwrap().cues.is_empty());
    let limited = Options {
        max_bytes: 4,
        ..Options::default()
    };
    assert_eq!(
        subtitles(b"WEBVTT\n", &limited).unwrap_err(),
        Error::TooLarge { limit: 4 }
    );
    opts.cancel.cancel();
    assert_eq!(subtitles(b"WEBVTT\n", &opts).unwrap_err(), Error::Cancelled);
}

/// 一条都没解析出来、正文却还在的 vtt 是坏了，不是空稿；`txt_*` 照旧当空文档打开。
#[test]
fn structured_damaged_vtt() {
    let opts = Options::default();
    for text in [
        "WEBVTT\n\n00:00:XX.000 --> 00:00:02.000\n内容\n",
        "WEBVTT\n00:00:XX.000 --> 00:00:02.000\n内容\n",
        "WEBVTT\n\n没有时间行的正文\n",
        "WEBVTT\r\n\r\nintro\r\n内容\r\n",
    ] {
        assert_eq!(
            subtitles(text.as_bytes(), &opts).unwrap_err(),
            Error::Damaged,
            "{text:?}"
        );
        let d = engine_txt::from_bytes(text.as_bytes(), Some("a.vtt"), &opts).unwrap();
        assert!(d.units.is_empty());
    }
    for text in [
        "WEBVTT\n\n",
        "WEBVTT - 标题\nKind: captions\nLanguage: en\n\n",
        "WEBVTT\n\nNOTE 只有注释\n第二行\n\nSTYLE\n::cue {}\n\nREGION\nid:a\n",
    ] {
        assert!(
            subtitles(text.as_bytes(), &opts).unwrap().cues.is_empty(),
            "{text:?}"
        );
    }
}

/// 时间行上面那行只有在块开头才是 id；漏了空行、挤在一起的是上一条的文字。
#[test]
fn vtt_ids_only_start_a_block() {
    let read = |text: &str| -> Vec<(Option<String>, String)> {
        subtitles(text.as_bytes(), &Options::default())
            .unwrap()
            .cues
            .into_iter()
            .map(|c| (c.id, c.voices.into_iter().map(|v| v.text).collect()))
            .collect()
    };
    let cue = |id: Option<&str>, text: &str| (id.map(str::to_owned), text.to_owned());
    let (a, b) = ("00:01.000 --> 00:02.000", "00:02.000 --> 00:03.000");
    for (text, want) in [
        (
            format!("WEBVTT\n\n{a}\nhello\n{b}\nworld\n"),
            [cue(None, "hello"), cue(None, "world")],
        ),
        // 说不准是文字还是下一条的 id：留在文字里
        (
            format!("WEBVTT\n\none\n{a}\nhello\ntwo\n{b}\nworld\n"),
            [cue(Some("one"), "hello\ntwo"), cue(None, "world")],
        ),
        (
            format!("WEBVTT\r\n\r\none\r\n{a}\r\nhello\r\n\r\n2\r\n{b}\r\nworld\r\n"),
            [cue(Some("one"), "hello"), cue(Some("2"), "world")],
        ),
        // 文件头不是 id
        (
            format!("WEBVTT\n{a}\nhello\n\n\n{b}\nworld\n"),
            [cue(None, "hello"), cue(None, "world")],
        ),
    ] {
        assert_eq!(read(&text), want, "{text:?}");
    }
    // srt 挤在一起时，纯数字的序号照旧不进文字
    let srt = "1\n00:00:01,000 --> 00:00:02,000\nhello\n2\n00:00:02,000 --> 00:00:03,000\nworld\n";
    assert_eq!(
        read(srt),
        [cue(Some("1"), "hello"), cue(Some("2"), "world")]
    );
}
