//! 字幕：生成样本 `movie.srt`（CRLF）、`talk.vtt`、`gbk.srt` 的每一条（v0.2 Phase 3）。

use engine_txt::samples;
use engine_txt::{Format, Loc, Options};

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
