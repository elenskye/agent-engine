//! 改文件（`txt_edit`，`docs/design.md` §8）：照原编码、BOM、换行写回，没改的行逐字节照搬，整批一起过。

use engine_core::encoding::encoding_rs::{BIG5, Encoding, GBK, SHIFT_JIS};
use engine_txt::{EditRequest, Edited, Error, Options, RejectKind, TextEdit, edit};

fn change(old: &str, new: &str) -> TextEdit {
    TextEdit {
        old: old.into(),
        new: new.into(),
        ..TextEdit::default()
    }
}

fn run_with(name: &str, bytes: &[u8], edits: Vec<TextEdit>, encoding: Option<&str>) -> Edited {
    let opts = Options {
        encoding: encoding.map(str::to_string),
        ..Options::default()
    };
    let req = EditRequest {
        edits,
        check_only: false,
    };
    edit(bytes, Some(name), &req, &opts).unwrap()
}

fn run(name: &str, bytes: &[u8], edits: Vec<TextEdit>) -> Edited {
    run_with(name, bytes, edits, None)
}

fn enc(e: &'static Encoding, s: &str) -> Vec<u8> {
    let (b, _, bad) = e.encode(s);
    assert!(!bad);
    b.into_owned()
}

fn utf16(s: &str, le: bool, bom: bool) -> Vec<u8> {
    let mut out = vec![];
    if bom {
        out.extend(if le { [0xFF, 0xFE] } else { [0xFE, 0xFF] });
    }
    for u in s.encode_utf16() {
        out.extend(if le { u.to_le_bytes() } else { u.to_be_bytes() });
    }
    out
}

const GBK_TEXT: &str = "第一回 甄士隐梦幻识通灵\n老李堃在桥头卖茶，\n茶是新茶。\n";

#[test]
fn gbk_rewrites_only_the_touched_line() {
    let old = enc(GBK, GBK_TEXT);
    let r = run_with("a.txt", &old, vec![change("卖茶", "卖凉茶")], Some("gbk"));
    assert!(r.rejected.is_empty(), "{:?}", r.rejected);
    let new = r.bytes.unwrap();
    assert_eq!(new, enc(GBK, &GBK_TEXT.replace("卖茶", "卖凉茶")));
    // 第 1、3 行原字节照搬
    let first = enc(GBK, "第一回 甄士隐梦幻识通灵\n");
    assert!(new.starts_with(&first));
    assert!(new.ends_with(&enc(GBK, "\n茶是新茶。\n")));
    assert_eq!(r.changes[0].label, "第 2 行");
    assert_eq!(r.encoding.name, "GBK");
}

#[test]
fn gbk_cannot_write_emoji_and_nothing_is_changed() {
    let old = enc(GBK, GBK_TEXT);
    let r = run_with(
        "a.txt",
        &old,
        vec![change("第一回", "第1回"), change("卖茶", "卖茶😀")],
        Some("gbk"),
    );
    assert!(r.bytes.is_none() && r.changes.is_empty());
    assert_eq!(r.rejected.len(), 1);
    assert_eq!(r.rejected[0].edit, 2);
    assert_eq!(r.rejected[0].kind, RejectKind::Unencodable);
    assert!(
        r.rejected[0].why.contains("GBK 写不出"),
        "{}",
        r.rejected[0].why
    );
}

#[test]
fn every_problem_is_reported_at_once() {
    let old = enc(GBK, GBK_TEXT);
    let r = run_with(
        "a.txt",
        &old,
        vec![
            change("茶", "水"),
            change("卖茶", "卖😀"),
            change("没有的字", "x"),
        ],
        Some("gbk"),
    );
    let kinds: Vec<_> = r.rejected.iter().map(|r| (r.edit, r.kind)).collect();
    assert_eq!(
        kinds,
        [
            (1, RejectKind::Ambiguous),
            (2, RejectKind::Unencodable),
            (3, RejectKind::NotFound)
        ]
    );
    assert!(r.bytes.is_none());
}

#[test]
fn bytes_that_do_not_round_trip_block_only_their_own_line() {
    // 第 2 行有一个解不通的字节（0x80 0x20 在 GBK 里不成字）
    let mut old = enc(GBK, "第一行\n");
    old.extend([b'a', 0xFF, b'b', b'\n']);
    old.extend(enc(GBK, "第三行\n"));
    let r = run_with("a.txt", &old, vec![change("第三行", "第3行")], Some("gbk"));
    let new = r.bytes.expect("别的行有坏字节不影响");
    assert_eq!(&new[..old.len() - 7], &old[..old.len() - 7]);
    let r = run_with("a.txt", &old, vec![change("a", "A")], Some("gbk"));
    assert_eq!(r.rejected[0].kind, RejectKind::Unwritable);
    assert!(r.bytes.is_none());
}

#[test]
fn big5_and_shift_jis_round_trip() {
    let text = "第一章 春天\n河邊的柳樹\n";
    let old = enc(BIG5, text);
    let r = run_with("a.txt", &old, vec![change("柳樹", "楊柳")], Some("big5"));
    assert_eq!(r.bytes.unwrap(), enc(BIG5, &text.replace("柳樹", "楊柳")));

    let text = "第一章\n川のほとり\n";
    let old = enc(SHIFT_JIS, text);
    let r = run_with(
        "a.txt",
        &old,
        vec![change("ほとり", "ほとりで")],
        Some("shift_jis"),
    );
    assert_eq!(
        r.bytes.unwrap(),
        enc(SHIFT_JIS, &text.replace("ほとり", "ほとりで"))
    );
}

#[test]
fn utf16_keeps_its_byte_order_and_bom() {
    let text = "第一行\r\n第二行\r\n";
    let want = text.replace("第二行", "第2行");
    for (le, bom) in [(true, true), (false, true), (true, false), (false, false)] {
        let old = utf16(text, le, bom);
        let encoding = match (bom, le) {
            (true, _) => None,
            (false, true) => Some("utf-16le"),
            (false, false) => Some("utf-16be"),
        };
        let r = run_with("a.txt", &old, vec![change("第二行", "第2行")], encoding);
        assert!(r.rejected.is_empty(), "{le} {bom}: {:?}", r.rejected);
        assert_eq!(r.bytes.unwrap(), utf16(&want, le, bom), "{le} {bom}");
    }
}

#[test]
fn utf8_bom_and_crlf_stay() {
    let old = b"\xEF\xBB\xBFone\r\ntwo\r\nthree".to_vec();
    let r = run("a.txt", &old, vec![change("two", "2\n2b")]);
    assert_eq!(
        r.bytes.unwrap(),
        b"\xEF\xBB\xBFone\r\n2\r\n2b\r\nthree".to_vec()
    );
    assert_eq!(
        (r.changes[0].new_lines.first, r.changes[0].new_lines.last),
        (2, 3)
    );
}

#[test]
fn mixed_newlines_follow_the_lines_they_replace() {
    let old = b"a\r\nb\nc\rd".to_vec();
    let r = run("a.txt", &old, vec![change("b\nc", "B\nX\nC")]);
    assert_eq!(r.bytes.unwrap(), b"a\r\nB\nX\nC\rd".to_vec());
    assert_eq!(r.changes[0].label, "第 2–3 行");
    // old 里写成 \r\n 也认
    let r = run("a.txt", &old, vec![change("a\r\nb", "ab")]);
    assert_eq!(r.bytes.unwrap(), b"ab\nc\rd".to_vec());
}

#[test]
fn cr_only_files() {
    let old = b"one\rtwo\rthree\r".to_vec();
    let r = run("a.txt", &old, vec![change("two", "2\n2b")]);
    assert_eq!(r.bytes.unwrap(), b"one\r2\r2b\rthree\r".to_vec());
}

#[test]
fn check_only_previews_without_bytes() {
    let req = EditRequest {
        edits: vec![change("two", "2")],
        check_only: true,
    };
    let r = edit(b"one\ntwo\n", Some("a.txt"), &req, &Options::default()).unwrap();
    assert!(r.bytes.is_none() && r.rejected.is_empty());
    assert_eq!(r.changes.len(), 1);
}

#[test]
fn ambiguous_all_and_scopes() {
    let old = "桥\n桥\n桥\n桥\n".as_bytes();
    let r = run("a.txt", old, vec![change("桥", "橋")]);
    assert_eq!(r.rejected[0].kind, RejectKind::Ambiguous);
    assert!(r.rejected[0].why.contains("4 处"));
    let r = run(
        "a.txt",
        old,
        vec![TextEdit {
            all: true,
            lines: Some("2-3".into()),
            ..change("桥", "橋")
        }],
    );
    assert_eq!(r.bytes.unwrap(), "桥\n橋\n橋\n桥\n".as_bytes());
    assert_eq!(r.changes.len(), 2);
    let r = run(
        "a.txt",
        old,
        vec![TextEdit {
            lines: Some("9".into()),
            ..change("桥", "橋")
        }],
    );
    assert_eq!(r.rejected[0].kind, RejectKind::BadRange);
    let r = run(
        "a.txt",
        old,
        vec![TextEdit {
            lines: Some("1".into()),
            section: Some("x".into()),
            ..change("桥", "橋")
        }],
    );
    assert_eq!(r.rejected[0].kind, RejectKind::BadRange);
}

#[test]
fn markdown_sections_and_raw_markup() {
    let md = "# 一\n\n背景\n\n## 二\n\n背景，有**粗体**。\n";
    let r = run(
        "a.md",
        md.as_bytes(),
        vec![TextEdit {
            section: Some("二".into()),
            ..change("背景", "前情")
        }],
    );
    assert_eq!(
        String::from_utf8(r.bytes.unwrap()).unwrap(),
        md.replace("背景，", "前情，")
    );
    assert!(r.changes[0].label.contains("二"), "{}", r.changes[0].label);
    // 去掉标记后的字找不到原样的，提示里带上原文的写法（连着两头的记号）
    let r = run("a.md", md.as_bytes(), vec![change("有粗体", "x")]);
    assert_eq!(r.rejected[0].kind, RejectKind::NotFound);
    assert!(
        r.rejected[0].why.contains("「有**粗体**」"),
        "{}",
        r.rejected[0].why
    );
}

#[test]
fn a_zero_length_cue_is_edited_at_its_start() {
    let srt = "1\n00:00:01,000 --> 00:00:01,000\n河\n\n2\n00:00:02,000 --> 00:00:02,000\n河\n";
    let r = run(
        "a.srt",
        srt.as_bytes(),
        vec![TextEdit {
            time: Some("00:00:01-00:00:02".into()),
            ..change("河", "江")
        }],
    );
    assert_eq!(
        String::from_utf8(r.bytes.unwrap()).unwrap(),
        srt.replacen('河', "江", 1)
    );
}

#[test]
fn subtitles_by_cue() {
    let srt = "1\n00:00:01,000 --> 00:00:02,000\n河\n\n2\n00:00:03,000 --> 00:00:04,000\n河\n";
    let r = run(
        "a.srt",
        srt.as_bytes(),
        vec![TextEdit {
            cues: Some("2".into()),
            ..change("河", "江")
        }],
    );
    assert_eq!(
        String::from_utf8(r.bytes.unwrap()).unwrap(),
        srt.replacen("河\n", "江\n", 2).replacen("江\n", "河\n", 1)
    );
    assert!(
        r.changes[0].label.starts_with("#2"),
        "{}",
        r.changes[0].label
    );
    let r = run(
        "a.srt",
        srt.as_bytes(),
        vec![TextEdit {
            time: Some("00:00:00-00:00:02.500".into()),
            ..change("河", "江")
        }],
    );
    assert!(
        String::from_utf8(r.bytes.unwrap())
            .unwrap()
            .starts_with("1\n00:00:01,000 --> 00:00:02,000\n江\n")
    );
}

#[test]
fn overlapping_edits_are_rejected() {
    let r = run(
        "a.txt",
        b"abcdef",
        vec![change("abcd", "x"), change("cdef", "y")],
    );
    assert!(r.rejected.iter().all(|r| r.kind == RejectKind::Overlap));
    assert_eq!(r.rejected.len(), 2);
    // 挨着的不算
    let r = run(
        "a.txt",
        b"abcdef",
        vec![change("abc", "x"), change("def", "y")],
    );
    assert_eq!(r.bytes.unwrap(), b"xy");
}

#[test]
fn bad_text() {
    let r = run("a.txt", b"abc", vec![change("", "x"), change("b", "\0")]);
    assert!(r.rejected.iter().all(|r| r.kind == RejectKind::BadText));
    assert_eq!(r.rejected.len(), 2);
}

#[test]
fn files_that_cannot_be_edited() {
    let req = EditRequest {
        edits: vec![change("a", "b")],
        check_only: false,
    };
    let opts = Options::default();
    let rtf = b"{\\rtf1\\ansi hello}";
    assert!(matches!(
        edit(rtf, Some("a.rtf"), &req, &opts),
        Err(Error::ReadOnlyFormat(_))
    ));
    let html = b"<!doctype html><html><body>a</body></html>";
    assert_eq!(
        edit(html, Some("a.html"), &req, &opts).unwrap_err().kind(),
        "other_engine"
    );
    let hz = Options {
        encoding: Some("hz-gb-2312".into()),
        ..Options::default()
    };
    let e = edit(b"a~{<:~}", Some("a.txt"), &req, &hz).unwrap_err();
    assert!(
        matches!(e, Error::ReadOnlyEncoding(_) | Error::BadEncodingName(_)),
        "{e:?}"
    );
    let big = Options {
        max_bytes: 4,
        ..Options::default()
    };
    assert_eq!(
        edit(b"abcdef", Some("a.txt"), &req, &big)
            .unwrap_err()
            .kind(),
        "too_large"
    );
    let many = EditRequest {
        edits: vec![change("a", "b"); 201],
        check_only: false,
    };
    assert_eq!(
        edit(b"a", Some("a.txt"), &many, &opts).unwrap_err().kind(),
        "bad_args"
    );
}

#[test]
fn guessed_encoding_is_a_warning() {
    let old = enc(GBK, &GBK_TEXT.repeat(20));
    let r = run(
        "a.txt",
        &old,
        vec![change(
            "第一回 甄士隐梦幻识通灵\n老",
            "第一回 甄士隐梦幻识通灵\n老",
        )],
    );
    assert!(
        r.warnings.iter().any(|w| w.contains("猜的")),
        "{:?}",
        r.warnings
    );
}

#[test]
fn line_ranges_include_their_endings() {
    let line = |l: &str| TextEdit {
        lines: Some(l.into()),
        ..change("", "")
    };
    // 删掉一整行
    let r = run(
        "a.txt",
        b"a\nb\nc\n",
        vec![TextEdit {
            old: "b\n".into(),
            ..line("2")
        }],
    );
    assert_eq!(r.bytes.unwrap(), b"a\nc\n");
    let r = run(
        "a.txt",
        b"a\r\nb\r\nc\r\n",
        vec![TextEdit {
            old: "b\r\n".into(),
            ..line("2")
        }],
    );
    assert_eq!(r.bytes.unwrap(), b"a\r\nc\r\n");
    // 全是空行的范围
    let r = run(
        "a.txt",
        b"a\n\n\nb\n",
        vec![TextEdit {
            old: "\n\n".into(),
            new: "\n".into(),
            ..line("2-3")
        }],
    );
    assert_eq!(r.bytes.unwrap(), b"a\n\nb\n");
    // 最后一行没有行尾、到文末的范围
    let r = run(
        "a.txt",
        b"a\nb",
        vec![TextEdit {
            old: "b".into(),
            new: "B".into(),
            ..line("2-")
        }],
    );
    assert_eq!(r.bytes.unwrap(), b"a\nB");
    // 下一行的字不算在范围里
    let r = run(
        "a.txt",
        b"a\nb\nc\n",
        vec![TextEdit {
            old: "b\nc".into(),
            ..line("2")
        }],
    );
    assert_eq!(r.rejected[0].kind, RejectKind::NotFound);
    // 超出的照读的说明
    let r = run(
        "a.txt",
        b"a\nb\n",
        vec![TextEdit {
            old: "a".into(),
            ..line("9")
        }],
    );
    assert!(
        r.rejected[0].why.contains("一共 2 行"),
        "{}",
        r.rejected[0].why
    );
}

#[test]
fn replacement_char_cannot_be_written() {
    let r = run(
        "a.txt",
        "一\n二\n".as_bytes(),
        vec![change("二", "二\u{FFFD}")],
    );
    assert_eq!(r.rejected.len(), 1);
    assert_eq!(r.rejected[0].kind, RejectKind::BadText);
    assert!(
        r.rejected[0].why.contains("U+FFFD"),
        "{}",
        r.rejected[0].why
    );
    assert!(r.bytes.is_none());
}
