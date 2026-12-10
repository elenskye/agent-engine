//! 「Word 的审阅认不认」（1.2.0 第 9 期，本机、默认不跑）：批注、修订交给本机装的 Word，问它数到几条批注、几条修订，
//! 再让它自己「全部接受」「全部拒绝」，把它得到的字和引擎的结果比。走 core 的槽位（`engine_core::office`），不用授权。
//!
//!   cargo test --features samples --test word_review -- --ignored --nocapture --test-threads 1
//!
//! 和 `word_app.rs` 一样同一时间只能跑一组（槽位自己排队）。

#![cfg(all(feature = "samples", target_os = "macos"))]

use std::time::Duration;

use engine_word::Document;
use engine_word::comments::{self, CommentOp, Stamp};
use engine_word::edit::{self, Edit, Options, Track};
use engine_word::read::ReadOptions;
use engine_word::revise::{self, Action, ReviseOps};
use engine_word::samples;

const DATE: &str = "2026-12-08T03:04:05Z";

/// Word 看到的：几条批注、几条修订、（做完 `act` 以后）还剩几条修订、正文的字
#[derive(Debug)]
struct Seen {
    comments: usize,
    revisions: usize,
    left: usize,
    text: String,
}

/// `act`：`none` 只看；`accept` / `reject` 让 Word 全部接受 / 全部拒绝以后再取字。文档不存就关
fn ask_word(bytes: &[u8], act: &str) -> Result<Seen, String> {
    use engine_core::{Cancel, office};
    const SCRIPT: &str = r#"on run argv
set docName to item 1 of argv
set act to item 2 of argv
with timeout of 240 seconds
tell application "Microsoft Word"
  repeat 200 times
    if (exists document docName) then exit repeat
    delay 0.2
  end repeat
  if not (exists document docName) then return "missing"
  set d to document docName
  set nc to count of Word comments of d
  set nr to count of revisions of d
  if act is "accept" then accept all revisions d
  if act is "reject" then reject all revisions d
  set nl to count of revisions of d
  set t to content of text object of d
  return (nc as text) & "|" & (nr as text) & "|" & (nl as text) & "|" & t
end tell
end timeout
end run"#;
    let cancel = Cancel::new();
    let mut slot = office::Slot::take(office::App::Word, &cancel).map_err(|e| e.to_string())?;
    let path = slot.put("docx", bytes).map_err(|e| e.to_string())?;
    slot.open(&path).map_err(|e| e.to_string())?;
    let name = office::Slot::name(&path);
    let said = slot
        .script(SCRIPT, &[name.as_str(), act], Duration::from_secs(300))
        .map_err(|e| e.to_string())?;
    let mut it = said.splitn(4, '|');
    let mut num = || {
        it.next()
            .and_then(|x| x.trim().parse::<usize>().ok())
            .ok_or_else(|| {
                format!(
                    "Word 的回答看不懂：{}",
                    said.chars().take(80).collect::<String>()
                )
            })
    };
    let (comments, revisions, left) = (num()?, num()?, num()?);
    Ok(Seen {
        comments,
        revisions,
        left,
        text: tidy(it.next().unwrap_or("")),
    })
}

/// Word 的字：段落用 `\r` 分，表格格子末尾带 `\u{7}`；比的时候只留字
fn tidy(s: &str) -> String {
    s.split(['\r', '\n'])
        .map(|l| l.replace('\u{7}', "").trim().to_string())
        .filter(|l| !l.is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

fn track() -> Options {
    Options {
        track: Some(Track {
            author: "验收".into(),
            date: DATE.into(),
        }),
    }
}

/// `word_edit` 写成修订的两份：改字、改格式、加段；删段
fn tracked_cases() -> Vec<(&'static str, Vec<u8>, Vec<Edit>)> {
    let polish = samples::build_polish().write().unwrap();
    vec![
        (
            "改字、改格式、加段",
            polish.clone(),
            vec![
                Edit::body(
                    2,
                    "政治效能感",
                    "政治效能感是公民参与政治的关键前提（Campbell 等，1954）。后来的研究更进一步区分了内在效能感与外在效能感（Niemi 等，1991）。",
                ),
                Edit::body(
                    3,
                    "国内研究",
                    "国内研究（张三，2020）多以*问卷*为主，缺少追踪数据。",
                ),
                Edit::body(
                    4,
                    "详见",
                    "详见国家统计局门户的数据。\n\n新加的第一段。\n\n新加的第二段。",
                ),
            ],
        ),
        (
            "删段、改成标题",
            polish,
            vec![
                Edit::body(4, "详见", ""),
                Edit::body(7, "本文的研究问题", "# 本文的三个研究问题"),
                Edit::body(14, "甲市", "甲市（省会）"),
            ],
        ),
    ]
}

/// 不开 Word：上面那几份造得出来（平时的检查里跑）
#[test]
fn the_tracked_files_for_word_build() {
    for (name, bytes, edits) in tracked_cases() {
        let doc = Document::open(&bytes).unwrap();
        let t = edit::apply_with(&doc, &edits, &track()).unwrap();
        assert!(t.rejected.is_empty(), "{name}：{:#?}", t.rejected);
        let d = edit::apply(&doc, &edits).unwrap();
        assert_eq!(t.changed.len(), d.changed.len(), "{name}");
    }
}

/// Word 自己全部接受 = 直接改的结果，全部拒绝 = 原文（都拿 Word 读到的字比）
#[test]
#[ignore = "要本机装的 Word；走 core 的槽位，不用授权"]
fn word_accepts_and_rejects_tracked_edits() {
    for (name, bytes, edits) in tracked_cases() {
        let doc = Document::open(&bytes).unwrap();
        let t = edit::apply_with(&doc, &edits, &track()).unwrap();
        let d = edit::apply(&doc, &edits).unwrap();
        let original = ask_word(&bytes, "none").unwrap();
        let direct = ask_word(&d.bytes, "none").unwrap();
        let accepted = ask_word(&t.bytes, "accept").unwrap();
        let rejected = ask_word(&t.bytes, "reject").unwrap();
        println!(
            "{name}：Word 数到 {} 条修订，接受后剩 {}，拒绝后剩 {}",
            accepted.revisions, accepted.left, rejected.left
        );
        assert!(accepted.revisions > 0, "{name}：Word 没看到修订");
        assert_eq!((accepted.left, rejected.left), (0, 0), "{name}");
        assert_eq!(
            accepted.text, direct.text,
            "{name}：全部接受和直接改的不一样"
        );
        assert_eq!(rejected.text, original.text, "{name}：全部拒绝和原文不一样");
        assert_ne!(accepted.text, original.text, "{name}");
    }
}

/// Word 数到的批注条数和「读」的一样，正文的字没变
#[test]
#[ignore = "要本机装的 Word；走 core 的槽位，不用授权"]
fn word_counts_the_comments_we_wrote() {
    let stamp = Stamp {
        author: "验收".into(),
        date: DATE.into(),
    };
    let cases = [
        (
            "新式线程",
            samples::build_comments().write().unwrap(),
            vec![
                CommentOp::add(5, "第二段", Some("结束"), "这里要改。"),
                CommentOp::add(2, "这项", None, "整段的意见。\n第二段意见。"),
                CommentOp::reply(1, "改好了。"),
                CommentOp::resolve(1, true),
                CommentOp::delete(5),
            ],
        ),
        (
            "老式批注",
            samples::build_comments_legacy().write().unwrap(),
            vec![CommentOp::reply(1, "已改。"), CommentOp::resolve(1, true)],
        ),
    ];
    for (name, bytes, ops) in cases {
        let out = comments::apply(&Document::open(&bytes).unwrap(), &ops, &stamp).unwrap();
        assert!(out.rejected.is_empty(), "{name}：{:#?}", out.rejected);
        let read = Document::open(&out.bytes)
            .unwrap()
            .read(&ReadOptions::ALL)
            .unwrap();
        let ours = read.comments.iter().filter(|c| c.para == 1).count();
        let before = ask_word(&bytes, "none").unwrap();
        let after = ask_word(&out.bytes, "none").unwrap();
        println!(
            "{name}：Word 数到批注 {} → {} 条，「读」数到 {ours} 条",
            before.comments, after.comments
        );
        assert_eq!(after.comments, ours, "{name}");
        assert_eq!(after.text, before.text, "{name}：正文的字变了");
    }
}

/// 批注部件在默认路径上、正文的关系和内容类型里都没有它（Word 看不见）：`word_comment` 补上关系以后，Word 数到的批注
/// 和「读」的一样（1.2.0 第 16 期）
#[test]
#[ignore = "要本机装的 Word；走 core 的槽位，不用授权"]
fn word_sees_comments_after_the_relationship_is_added() {
    let mut pkg = samples::build_comments_legacy();
    let cut = |xml: &str, open: &str, has: &str| -> String {
        let mut at = 0;
        while let Some(i) = xml[at..].find(open) {
            let start = at + i;
            let end = start + xml[start..].find("/>").expect("自闭合") + 2;
            if xml[start..end].contains(has) {
                return format!("{}{}", &xml[..start], &xml[end..]);
            }
            at = end;
        }
        panic!("没找到 {has}");
    };
    let rels = pkg.get_str("word/_rels/document.xml.rels").unwrap();
    let rels = cut(&rels, "<Relationship ", "relationships/comments\"");
    pkg.set("word/_rels/document.xml.rels", rels.into_bytes());
    let ct = pkg.get_str("[Content_Types].xml").unwrap();
    let ct = cut(&ct, "<Override ", "/word/comments.xml\"");
    pkg.set("[Content_Types].xml", ct.into_bytes());
    let bytes = pkg.write().unwrap();
    let stamp = Stamp {
        author: "验收".into(),
        date: DATE.into(),
    };
    let out = comments::apply(
        &Document::open(&bytes).unwrap(),
        &[CommentOp::add(1, "请检查", None, "补上关系。")],
        &stamp,
    )
    .unwrap();
    assert!(out.rejected.is_empty(), "{:#?}", out.rejected);
    let ours = Document::open(&out.bytes)
        .unwrap()
        .read(&ReadOptions::ALL)
        .unwrap()
        .comments
        .iter()
        .filter(|c| c.para == 1)
        .count();
    // 拿掉关系的那份 Word 自己打不开（正文里的批注标记指着一个没挂上的部件），正文的字和原样本比
    let before = ask_word(&samples::build_comments_legacy().write().unwrap(), "none").unwrap();
    let after = ask_word(&out.bytes, "none").unwrap();
    println!(
        "没有关系的批注：原样本 Word 数到 {} 条，补上关系并加一条后 {} 条，「读」数到 {ours} 条",
        before.comments, after.comments
    );
    assert_eq!(after.comments, ours);
    assert_eq!(after.text, before.text, "正文的字变了");
}

/// 带各种修订的样本：Word 自己全部接受 / 全部拒绝得到的字 = `word_revise` 交回的文件在 Word 里的字
#[test]
#[ignore = "要本机装的 Word；走 core 的槽位，不用授权"]
fn word_agrees_with_word_revise() {
    let bytes = samples::build_revisions().write().unwrap();
    let doc = Document::open(&bytes).unwrap();
    let ours = doc.read(&ReadOptions::ALL).unwrap().counts.revisions;
    for (name, action, act) in [
        ("全部接受", Action::Accept, "accept"),
        ("全部拒绝", Action::Reject, "reject"),
    ] {
        let out = revise::apply(
            &doc,
            &ReviseOps {
                all: Some(action),
                ..ReviseOps::default()
            },
        )
        .unwrap();
        let word = ask_word(&bytes, act).unwrap();
        let mine = ask_word(&out.bytes, "none").unwrap();
        println!(
            "{name}：Word 数到 {} 条修订（「读」合并后 {ours} 条），Word 做完剩 {}；word_revise 做了 {} 条、没做 {} 条，交回的文件 Word 数到 {} 条",
            word.revisions,
            word.left,
            out.changed.len(),
            out.rejected.len(),
            mine.revisions
        );
        for r in &out.rejected {
            println!("  没做：修订 {}（{}）{}", r.revision, r.what, r.why);
        }
        assert_eq!(mine.revisions, out.left, "{name}：剩的条数 Word 数的不一样");
        // 样本里有一个日期域：Word 打开文件时会把它刷成今天（修订里的不刷），这一行不比
        let stable = |t: &str| {
            t.lines()
                .filter(|l| !l.contains("日期"))
                .collect::<Vec<_>>()
                .join("\n")
        };
        if out.rejected.is_empty() {
            assert_eq!(
                stable(&mine.text),
                stable(&word.text),
                "{name}：和 Word 自己做的不一样"
            );
        }
    }
}
