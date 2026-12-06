//! 站主给的真实副本（`local/`，不进 Git）的批量读取。环境变量 `ENGINE_TXT_LOCAL` 指向那个目录，没设就跳过：
//! `ENGINE_TXT_LOCAL=$PWD/local cargo test --test real_files -- --nocapture`
//!
//! `local/txt/chardet/<编码>-<语言>/`：chardet 测试集的真实文字（github.com/chardet/test-data，版权归原发布者）。
//! 目录名就是正确的编码：自己认出来的文字要和按目录名的编码强制解出来的逐字一样。
//!
//! v0.2 Phase 6 的公开材料（来源见 `local/SOURCES.md`）：`txt/novels/` 两版《红楼梦》和它们的 GBK、Big5、UTF-16 副本，
//! `subtitles/` Blender 开放电影的社区字幕和 web-platform-tests 的 WebVTT，`rtf/` LibreOffice 和 pandoc 的测试文件，
//! `md/` 几份公开的中英文文档。
//!
//! v0.3 站主给的：`md/pomelo/` 见字如面导出的笔记（带附件文件夹），`epub/` 七本电子书、一本 Apple Books 存成文件夹的
//! 《全球通史》、Pith 本机的两本《国富论》（`en-penguin-skinner.epub`、`zh-yang-jingnian-2011.epub`）。

use std::path::{Path, PathBuf};

mod common;

use engine_txt::testing::{DocumentExt, Span};
use engine_txt::{DetectedBy, Document, Format, Loc, Newline, Options, OutlineItem, Query};

fn root() -> Option<PathBuf> {
    let dir = PathBuf::from(std::env::var_os("ENGINE_TXT_LOCAL")?);
    dir.is_dir().then_some(dir)
}

fn walk(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let p = e.path();
        if p.file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with('.'))
        {
            continue;
        }
        // 对照程序（`compare/`，带它的 target）和存下的结果（`baseline/`）不是资料
        if p.is_dir()
            && p.file_name()
                .is_some_and(|n| n == "compare" || n == "baseline")
        {
            continue;
        }
        // Apple Books 存成文件夹的 EPUB 算一个文件
        if p.is_dir() && p.extension().is_none_or(|x| x != "epub") {
            walk(&p, out);
        } else {
            out.push(p);
        }
    }
}

/// chardet 的目录名 → 正确的编码名（WHATWG 写法）。
fn label_of(dir: &str) -> Option<&'static str> {
    Some(match dir.rsplit_once('-')?.0 {
        "big5" => "big5",
        "gb18030" | "gb2312" => "gb18030",
        "utf-16le" => "utf-16le",
        "utf-16be" => "utf-16be",
        "utf-16" | "utf-8-sig" => return None, // 有 BOM，照 BOM
        "utf-8" => "utf-8",
        "shift_jis" | "cp932" => "shift_jis",
        "hz-gb-2312" => "hz-gb-2312",
        _ => return None,
    })
}

/// 已知认不出的，和原因。
const KNOWN_MISSES: &[(&str, &str)] = &[];

#[test]
fn chardet_samples_decode_like_their_label() {
    let Some(root) = root() else {
        eprintln!("没设 ENGINE_TXT_LOCAL，跳过");
        return;
    };
    let dir = root.join("txt/chardet");
    let mut files = vec![];
    walk(&dir, &mut files);
    files.sort();
    let mut wrong = vec![];
    eprintln!("| 文件 | 认成 | 单元 | 行 | 对不对 |\n| --- | --- | --- | --- | --- |");
    for f in &files {
        let rel = f.strip_prefix(&dir).unwrap().display().to_string();
        let sub = rel.split('/').next().unwrap();
        let bytes = std::fs::read(f).unwrap();
        let ours = engine_txt::decode(&bytes, None);
        let expect = match label_of(sub) {
            Some(label) => engine_txt::decode(&bytes, Some(label)).map(|d| d.text),
            None => ours.clone().map(|d| d.text), // 有 BOM 的
        };
        let doc = engine_txt::from_bytes(
            &bytes,
            f.file_name().and_then(|n| n.to_str()),
            &Options::default(),
        );
        let (label, units, lines) = match (&ours, &doc) {
            (Ok(d), Ok(doc)) => (d.encoding.label(), doc.units.len(), doc.meta.lines),
            (Ok(d), Err(e)) => (format!("{}，读：{}", d.encoding.label(), e.kind()), 0, 0),
            (Err(e), _) => (format!("报错 {}", e.kind()), 0, 0),
        };
        let ok = matches!((&ours, &expect), (Ok(d), Ok(t)) if d.text == *t)
            && (!sub.starts_with("utf-16-")
                || ours
                    .as_ref()
                    .is_ok_and(|d| d.encoding.by == DetectedBy::Bom));
        let known = KNOWN_MISSES.iter().find(|(k, _)| *k == rel);
        let verdict = match (ok, known) {
            (true, _) => "对".to_string(),
            (false, Some((_, why))) => format!("已知：{why}"),
            (false, None) => {
                wrong.push(rel.clone());
                "**错**".to_string()
            }
        };
        eprintln!("| {rel} | {label} | {units} | {lines} | {verdict} |");
    }
    assert!(wrong.is_empty(), "认错了：{wrong:?}");
}

#[test]
fn every_local_file_reads_or_says_why() {
    let Some(root) = root() else {
        eprintln!("没设 ENGINE_TXT_LOCAL，跳过");
        return;
    };
    let mut files = vec![];
    walk(&root, &mut files);
    files.sort();
    for f in &files {
        // 读不了的要报一个明白的错误，不能 panic。
        match engine_txt::open(f, &Options::default()) {
            Ok(doc) => assert!(doc.meta.bytes > 0 || doc.units.is_empty()),
            Err(e) => assert!(!e.to_string().is_empty()),
        }
    }
}

fn open(root: &Path, rel: &str) -> Option<Document> {
    let p = root.join(rel);
    p.is_file()
        .then(|| engine_txt::open(&p, &Options::default()).unwrap_or_else(|e| panic!("{rel}：{e}")))
}

/// 一样的文字、一样的单元（位置和文字）。
fn same_units(a: &Document, b: &Document) -> bool {
    a.units.len() == b.units.len()
        && a.units
            .iter()
            .zip(&b.units)
            .all(|(x, y)| x.loc == y.loc && x.text == y.text)
}

#[test]
fn novels_in_every_encoding_split_the_same() {
    let Some(root) = root() else {
        return eprintln!("没设 ENGINE_TXT_LOCAL，跳过");
    };
    let n = "txt/novels/";
    let Some(web) = open(&root, &format!("{n}hongloumeng-web.txt")) else {
        return eprintln!("没有 {n}，跳过");
    };
    let gbk = open(&root, &format!("{n}hongloumeng-web.gbk-crlf.txt")).unwrap();
    assert_eq!(gbk.meta.encoding.as_ref().unwrap().label(), "GBK（猜的）");
    assert_eq!(gbk.meta.newline, Some(Newline::Crlf));
    assert!(same_units(&web, &gbk), "GBK 副本和原文分出来的不一样");

    let gut = open(&root, &format!("{n}hongloumeng-gutenberg-24264.txt")).unwrap();
    let utf16 = open(&root, &format!("{n}hongloumeng-gutenberg.utf16-bom.txt")).unwrap();
    assert_eq!(
        utf16.meta.encoding.as_ref().unwrap().label(),
        "UTF-16LE（有 BOM）"
    );
    assert!(same_units(&gut, &utf16), "UTF-16 副本和原文分出来的不一样");
    // Big5 副本有 4 个字转不了（换成了 ?），所以和强制按 Big5 解的比
    let big5_bytes =
        std::fs::read(root.join(format!("{n}hongloumeng-gutenberg.big5.txt"))).unwrap();
    let auto = engine_txt::decode(&big5_bytes, None).unwrap();
    assert_eq!(auto.encoding.label(), "Big5（猜的）");
    assert_eq!(
        auto.text,
        engine_txt::decode(&big5_bytes, Some("big5")).unwrap().text
    );
    let big5 = open(&root, &format!("{n}hongloumeng-gutenberg.big5.txt")).unwrap();
    assert_eq!(big5.units.len(), gut.units.len());

    for (name, d) in [("网文版", &web), ("Gutenberg 版", &gut)] {
        let cjk: Vec<_> = d
            .units
            .iter()
            .filter(|u| {
                u.text
                    .chars()
                    .any(|c| ('\u{4e00}'..='\u{9fff}').contains(&c))
            })
            .collect();
        let indented = cjk
            .iter()
            .filter(|u| u.text.starts_with('\u{3000}'))
            .count();
        let inner = cjk.iter().filter(|u| u.text.contains("\n\u{3000}")).count();
        let longest = d
            .units
            .iter()
            .map(|u| u.text.chars().count())
            .max()
            .unwrap();
        let avg = d.chars() / d.units.len().max(1);
        eprintln!(
            "{name}：{} 行 → {} 段，平均 {avg} 字，最长 {longest} 字；中文段 {}，段首缩进的 {indented}，段中间还有缩进行的 {inner}",
            d.meta.lines,
            d.units.len(),
            cjk.len()
        );
        assert!(longest <= 2000);
        // 不缩进的是章回标题、「（本章完）」、单独一行的诗句
        assert!(indented * 10 >= cjk.len() * 7, "{name}：段首缩进的不到七成");
        assert_eq!(inner, 0, "{name}：有两段被拼在一起");
    }
}

fn flat(items: &[OutlineItem]) -> Vec<&OutlineItem> {
    let mut out = vec![];
    for i in items {
        out.push(i);
        out.extend(flat(&i.children));
    }
    out
}

/// v0.3.2：两版《红楼梦》（五种编码）和四本 Gutenberg 的英文书认出章回目录；书前目录、正文里的句子不算，字一个不丢。
#[test]
fn novels_have_chapter_outlines() {
    let Some(root) = root() else {
        return eprintln!("没设 ENGINE_TXT_LOCAL，跳过");
    };
    // （文件，一共几个标题，最上一层几个，第一个，最后一个，按章回号读的写法）
    let web = (
        "第1章 甄士隐梦幻识通灵 贾雨村风尘怀闺秀",
        "第120章 甄士隐详说太虚情 贾雨村归结红楼梦",
    );
    let gut = (
        "第一回 甄士隱夢幻識通靈 賈雨村風塵怀閨秀",
        "第一二零回 甄士隱詳說太虛情 賈雨村歸結紅樓夢",
    );
    let want = [
        ("hongloumeng-web.txt", 120, 120, web, Some("第{}章")),
        (
            "hongloumeng-web.gbk-crlf.txt",
            120,
            120,
            web,
            Some("第{}章"),
        ),
        (
            "hongloumeng-gutenberg-24264.txt",
            120,
            120,
            gut,
            Some("第{}回"),
        ),
        (
            "hongloumeng-gutenberg.big5.txt",
            120,
            120,
            gut,
            Some("第{}回"),
        ),
        (
            "hongloumeng-gutenberg.utf16-bom.txt",
            120,
            120,
            gut,
            Some("第{}回"),
        ),
        (
            "moby-dick-gutenberg-2701.txt",
            136,
            136,
            ("CHAPTER 1. Loomings.", "Epilogue"),
            None,
        ),
        (
            "tale-of-two-cities-gutenberg-98.txt",
            48,
            3,
            (
                "Book the First--Recalled to Life",
                "CHAPTER XV. The Footsteps Die Out For Ever",
            ),
            None,
        ),
        (
            "pride-and-prejudice-gutenberg-1342.txt",
            61,
            61,
            ("Chapter I.", "CHAPTER LXI."),
            Some("chapter {}"),
        ),
        (
            "alice-gutenberg-11.txt",
            12,
            12,
            (
                "CHAPTER I. Down the Rabbit-Hole",
                "CHAPTER XII. Alice’s Evidence",
            ),
            Some("Chapter {}"),
        ),
    ];
    let mut checked = 0;
    for (name, total, top, (head, tail), by_number) in want {
        let Some(d) = open(&root, &format!("txt/novels/{name}")) else {
            eprintln!("没有 {name}，跳过");
            continue;
        };
        let items = flat(&d.outline);
        assert!(d.meta.outline_guessed, "{name}");
        assert_eq!(
            (items.len(), d.outline.len()),
            (total, top),
            "{name} 的章回数"
        );
        assert_eq!(items[0].title, head, "{name}");
        assert_eq!(items[total - 1].title, tail, "{name}");
        // 字一个不丢：单元里不算空白的字 = 原文不算空白的字
        let bytes = std::fs::read(root.join(format!("txt/novels/{name}"))).unwrap();
        let text = engine_txt::decode(&bytes, None).unwrap().text;
        assert_eq!(
            d.chars(),
            text.chars().filter(|c| !c.is_whitespace()).count(),
            "{name}"
        );
        let lines: Vec<&str> = text.split('\n').collect();
        let mut prev = 0;
        for (k, it) in items.iter().enumerate() {
            let Loc::Section { first, last, .. } = it.loc else {
                panic!("{name}")
            };
            assert!(first > prev, "{name}：第 {} 个标题的行号没往后走", k + 1);
            prev = last;
            // 标题就在它说的那几行里
            let at = lines[first as usize - 1..last as usize].join(" ");
            let at: String = at.split_whitespace().collect::<Vec<_>>().join(" ");
            let lead = it.title.split(' ').next().unwrap();
            assert!(
                at.contains(lead),
                "{name}：第 {first} 行不是「{}」",
                it.title
            );
            // 按目录序号读，从这个标题读起
            if d.outline.len() == items.len() {
                let e = d
                    .read(Some(&Span::section(&(k + 1).to_string())), 300)
                    .unwrap();
                assert!(
                    e.text.starts_with(&format!("〔第 {first}")),
                    "{name} 第 {} 项",
                    k + 1
                );
            }
        }
        // 按章回号读（第3回、chapter 3……），每一回都落在目录里的那一项上
        if let Some(fmt) = by_number {
            for (k, it) in items.iter().enumerate() {
                let q = fmt.replace("{}", &(k + 1).to_string());
                let r = d
                    .select(&Span::section(&q))
                    .unwrap_or_else(|e| panic!("{name} {q}：{e}"));
                assert_eq!(d.units[r.start].loc, it.loc, "{name} {q}");
            }
        }
        eprintln!(
            "{name}：{total} 个（最上一层 {top} 个），第一个在第 {} 行",
            match items[0].loc {
                Loc::Section { first, .. } => first,
                _ => 0,
            }
        );
        checked += 1;
    }
    // 别的 txt（chardet 的网页文字）照旧没有目录
    let mut files = vec![];
    walk(&root.join("txt/chardet"), &mut files);
    for f in &files {
        let d = engine_txt::open(f, &Options::default()).unwrap();
        assert!(
            d.outline.is_empty(),
            "{} 认出了 {} 个章回",
            f.display(),
            d.outline.len()
        );
    }
    eprintln!(
        "章回目录：{checked} 本；没有章回的 {} 份照旧没有目录",
        files.len()
    );
}

/// v0.3.3：段落的稳定编号。改一段、插一段、删一段、挪一回，再换编码、换换行，没动过的段编号都不变；
/// 所有真实文件里数一数撞号的（不同的字、同一个编号）。
#[test]
fn stable_keys_survive_edits() {
    use std::collections::{HashMap, HashSet};
    let Some(root) = root() else {
        return eprintln!("没设 ENGINE_TXT_LOCAL，跳过");
    };
    let n = "txt/novels/";
    let Some(web) = open(&root, &format!("{n}hongloumeng-web.txt")) else {
        return eprintln!("没有 {n}，跳过");
    };
    let keys = |d: &Document| d.units.iter().map(|u| u.key.clone()).collect::<Vec<_>>();
    // 换编码、换行：GBK + CRLF 副本、UTF-16 副本的编号逐个一样
    let gbk = open(&root, &format!("{n}hongloumeng-web.gbk-crlf.txt")).unwrap();
    assert_eq!(keys(&web), keys(&gbk));
    let gut = open(&root, &format!("{n}hongloumeng-gutenberg-24264.txt")).unwrap();
    let utf16 = open(&root, &format!("{n}hongloumeng-gutenberg.utf16-bom.txt")).unwrap();
    assert_eq!(keys(&gut), keys(&utf16));

    // 改一段（第 50 回里的一段）、插一段（开头）、删一段（第 80 回里的一段）、把第 3 回挪到最后
    let text = engine_txt::decode(
        &std::fs::read(root.join(format!("{n}hongloumeng-web.txt"))).unwrap(),
        None,
    )
    .unwrap()
    .text;
    let pick = |chapter: &str| {
        web.units
            .iter()
            .find(|u| {
                matches!(&u.loc, Loc::Section { path, paragraph, .. } if *paragraph == 5 && path[0].starts_with(chapter))
            })
            .unwrap()
            .text
            .clone()
    };
    let changed = pick("第50章 ");
    let deleted = pick("第80章 ");
    let start = text.find("[(第3章").unwrap();
    let end = text.find("[(第4章").unwrap();
    let mut edited = format!(
        "新插进来的一段，原书里没有。\n\n{}{}",
        &text[..start],
        &text[end..]
    );
    edited.push_str(&format!("\n{}", &text[start..end]));
    let edited = edited
        .replacen(&changed, &format!("{changed}（改了一个字）"), 1)
        .replacen(&deleted, "", 1);
    let after =
        engine_txt::from_bytes(edited.as_bytes(), Some("a.txt"), &Options::default()).unwrap();
    let now: HashMap<&str, &str> = after
        .units
        .iter()
        .map(|u| (u.key.as_str(), u.text.as_str()))
        .collect();
    let lost: Vec<&str> = web
        .units
        .iter()
        .filter(|u| now.get(u.key.as_str()) != Some(&u.text.as_str()))
        .map(|u| u.text.as_str())
        .collect();
    // 只有改了的、删了的两段对不上；重复的字（「(本章完)」这类）后缀会挪，也数进来看
    let repeats = lost
        .iter()
        .filter(|t| web.units.iter().filter(|u| u.text == **t).count() > 1)
        .count();
    eprintln!(
        "《红楼梦》网上版 {} 段：改一段、插一段、删一段、挪一回之后，编号对不上的 {} 段（其中重复的字 {} 段）",
        web.units.len(),
        lost.len(),
        repeats
    );
    assert!(lost.iter().any(|t| *t == changed) && lost.iter().any(|t| *t == deleted));
    assert_eq!(lost.len() - repeats, 2, "{:?}", &lost[..lost.len().min(5)]);

    // 撞号：同一个编号（去掉 -2 这类后缀）对着不同的字
    let mut files = vec![];
    walk(&root, &mut files);
    let (mut docs, mut units, mut clashes) = (0, 0, vec![]);
    for f in &files {
        let Ok(d) = engine_txt::open(f, &Options::default()) else {
            continue;
        };
        let mut by: HashMap<&str, HashSet<String>> = HashMap::new();
        for u in &d.units {
            let base = u.key.split('-').next().unwrap();
            by.entry(base)
                .or_default()
                .insert(engine_core::stable_id::normalized(&u.text));
        }
        for (k, texts) in by {
            if texts.len() > 1 {
                clashes.push(format!("{}：{k}", f.display()));
            }
        }
        let unique: HashSet<&str> = d.units.iter().map(|u| u.key.as_str()).collect();
        assert_eq!(unique.len(), d.units.len(), "{} 的编号重了", f.display());
        docs += 1;
        units += d.units.len();
    }
    eprintln!(
        "稳定编号：{docs} 份、{units} 个单元，撞号 {} 处 {clashes:?}",
        clashes.len()
    );
    assert!(clashes.len() <= 1, "{clashes:?}");
}

/// 确定的伪随机数（不引依赖）。
struct Lcg(u64);
impl Lcg {
    fn next(&mut self, n: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        ((self.0 >> 33) as usize) % n.max(1)
    }
}

/// 从原文随机截一段，模型照着打（去掉换行）去找，要在原来那几行找到。
fn snippets(d: &Document, count: usize, seed: u64, simplify: bool) -> (usize, usize, Vec<String>) {
    let mut rng = Lcg(seed);
    let (mut tried, mut ok, mut fails) = (0, 0, vec![]);
    while tried < count {
        let i = rng.next(d.units.len());
        let u = &d.units[i];
        let chars: Vec<(usize, char)> = u.text.char_indices().collect();
        if chars.len() < 12 {
            continue;
        }
        let len = 6 + rng.next(15);
        let start = rng.next(chars.len().saturating_sub(len));
        let end_byte = chars.get(start + len).map_or(u.text.len(), |(b, _)| *b);
        let raw = &u.text[chars[start].0..end_byte];
        // 从第一个不是空白的字算行（模型照着打的是字，不是换行）
        let lead = raw.len() - raw.trim_start().len();
        let raw = raw.trim_start();
        let at = chars[start].0 + lead;
        if raw.chars().filter(|c| c.is_alphanumeric()).count() < 4 {
            continue;
        }
        tried += 1;
        // 照着打：中文旁的换行不打，两边都是西文的打成空格
        let typed: String = {
            let cs: Vec<char> = raw.chars().collect();
            cs.iter()
                .enumerate()
                .filter_map(|(k, c)| match c {
                    '\n' if k > 0
                        && k + 1 < cs.len()
                        && cs[k - 1].is_ascii()
                        && cs[k + 1].is_ascii() =>
                    {
                        Some(' ')
                    }
                    '\n' => None,
                    c => Some(*c),
                })
                .collect()
        };
        let typed = if simplify {
            engine_core::find::normalize(&typed).text
        } else {
            typed
        };
        let want = u.locate(at..at + 1);
        // 认出章回的小说，位置是章回 + 第几段 + 行号
        let (Loc::Lines {
            first: want_line, ..
        }
        | Loc::Section {
            first: want_line, ..
        }) = want
        else {
            panic!()
        };
        let mut q = Query::new(typed.trim());
        q.max_hits = 100;
        let scope = Span::lines(&format!(
            "{}-{}",
            want_line.saturating_sub(2).max(1),
            want_line + 2
        ))
        .unwrap();
        let found =
            engine_txt::testing::find(d, &q, Some(&scope), &engine_txt::Cancel::new()).unwrap();
        let hit = found.hits.iter().any(|h| matches!(h.location, Loc::Lines { first, last } | Loc::Section { first, last, .. } if first <= want_line && want_line <= last.max(first)));
        if hit && found.hits[0].how == engine_txt::Match::Phrase {
            ok += 1;
        } else if fails.len() < 8 {
            fails.push(format!("第 {want_line} 行「{}」", raw.replace('\n', "⏎")));
        }
    }
    (tried, ok, fails)
}

#[test]
fn random_snippets_are_found_where_they_came_from() {
    let Some(root) = root() else {
        return eprintln!("没设 ENGINE_TXT_LOCAL，跳过");
    };
    for (rel, simplify) in [
        ("txt/novels/hongloumeng-web.gbk-crlf.txt", false),
        ("txt/novels/hongloumeng-gutenberg.big5.txt", false),
        // 繁体原文，用简体去找
        ("txt/novels/hongloumeng-gutenberg-24264.txt", true),
    ] {
        let Some(d) = open(&root, rel) else { continue };
        let (tried, ok, fails) = snippets(&d, 300, rel.len() as u64, simplify);
        eprintln!(
            "{rel}{}：{ok}/{tried} 整句找到；没找到的：{fails:?}",
            if simplify { "（简体去找）" } else { "" }
        );
        assert!(ok * 100 >= tried * 99, "{rel}：整句找到的不到 99%");
    }
    // 整本里找一次，看速度
    if let Some(d) = open(&root, "txt/novels/hongloumeng-web.gbk-crlf.txt") {
        let t = std::time::Instant::now();
        let f =
            engine_txt::testing::find(&d, &Query::new("林黛玉"), None, &engine_txt::Cancel::new())
                .unwrap();
        eprintln!(
            "整本找「林黛玉」：{} 处，{:?}（debug）",
            f.total,
            t.elapsed()
        );
        // 18 处在一行里，2 处被换行拆开（Python 数过）
        assert_eq!(f.total, 20);
    }
}

#[test]
fn real_subtitles_have_every_cue() {
    let Some(root) = root() else {
        return eprintln!("没设 ENGINE_TXT_LOCAL，跳过");
    };
    let mut files = vec![];
    walk(&root.join("subtitles"), &mut files);
    files.sort();
    for f in &files {
        let rel = f.file_name().unwrap().to_string_lossy().to_string();
        let d = engine_txt::open(f, &Options::default()).unwrap_or_else(|e| panic!("{rel}：{e}"));
        assert_eq!(d.format, Format::Subtitles);
        let decoded = engine_txt::decode(&std::fs::read(f).unwrap(), None)
            .unwrap()
            .text;
        let timing = decoded.lines().filter(|l| l.contains("-->")).count() as u32;
        let last = d
            .units
            .iter()
            .filter_map(|u| match u.loc {
                Loc::Cue { index, .. } => Some(index),
                _ => None,
            })
            .max()
            .unwrap_or(0);
        eprintln!(
            "{rel}：{}，{timing} 个时间行，{} 条有字",
            d.meta.encoding.as_ref().unwrap().label(),
            d.units.len()
        );
        if rel.ends_with(".srt") {
            assert_eq!(last, timing, "{rel}：时间行没全认出来");
        }
    }
    let chs = engine_txt::open(root.join("subtitles/sintel_chs.srt"), &Options::default()).unwrap();
    assert_eq!(chs.meta.encoding.unwrap().label(), "GBK（猜的）");
    let cn = engine_txt::open(root.join("subtitles/sintel_cn.srt"), &Options::default()).unwrap();
    assert_eq!(cn.meta.encoding.unwrap().label(), "UTF-16LE（有 BOM）");
    assert_eq!((chs.units.len(), cn.units.len()), (26, 26));
}

#[test]
fn real_rtf_and_markdown_read() {
    let Some(root) = root() else {
        return eprintln!("没设 ENGINE_TXT_LOCAL，跳过");
    };
    for dir in ["rtf", "md"] {
        let mut files = vec![];
        walk(&root.join(dir), &mut files);
        // 笔记的附件（图片）不归本引擎
        files.retain(|f| dir != "md" || f.extension().is_some_and(|x| x == "md"));
        files.sort();
        for f in &files {
            let rel = f.file_name().unwrap().to_string_lossy().to_string();
            match engine_txt::open(f, &Options::default()) {
                Ok(d) => {
                    let first = d
                        .units
                        .first()
                        .map(|u| {
                            u.text
                                .chars()
                                .take(30)
                                .collect::<String>()
                                .replace('\n', "⏎")
                        })
                        .unwrap_or_default();
                    eprintln!(
                        "{rel}：{}，{} 段，目录 {} 项，开头「{first}」",
                        d.format.label(),
                        d.units.len(),
                        d.outline.len()
                    );
                    if dir == "md" {
                        assert!(!d.outline.is_empty(), "{rel} 没有目录");
                    }
                }
                Err(e) if cfg!(not(target_os = "macos")) && dir == "rtf" => {
                    assert_eq!(e.kind(), "unsupported")
                }
                Err(e) => panic!("{rel}：{e}"),
            }
        }
    }
}

#[test]
fn every_local_file_reads_to_the_end_with_next() {
    let Some(root) = root() else {
        return eprintln!("没设 ENGINE_TXT_LOCAL，跳过");
    };
    let mut files = vec![];
    walk(&root, &mut files);
    files.sort();
    let mut checked = 0;
    for f in &files {
        let Ok(d) = engine_txt::open(f, &Options::default()) else {
            continue;
        };
        let want: usize = d
            .units
            .iter()
            .map(|u| u.text.chars().filter(|c| !c.is_whitespace()).count())
            .sum();
        let mut got = 0;
        let mut span = None;
        for round in 0.. {
            let e = d.read(span.as_ref(), 3000).unwrap();
            got += e.chars;
            match e.next {
                Some(n) => span = Some(n),
                None => break,
            }
            assert!(round < 5000, "{} 读不完", f.display());
        }
        // chars 数的是交出的字（含空白），所以至少有原文不算空白的那么多
        assert!(
            got >= want,
            "{}：读到 {got} 字，原文 {want} 字",
            f.display()
        );
        checked += 1;
    }
    eprintln!("顺着 next 读到底：{checked} 份");
}

fn epubs(root: &Path) -> Vec<PathBuf> {
    let mut files = vec![];
    walk(&root.join("epub"), &mut files);
    files.retain(|f| f.extension().is_some_and(|x| x == "epub"));
    files.sort();
    files
}

#[test]
fn real_epubs_read_with_outline_pages_and_notes() {
    let Some(root) = root() else {
        return eprintln!("没设 ENGINE_TXT_LOCAL，跳过");
    };
    let books = epubs(&root);
    for f in &books {
        let name = f.file_name().unwrap().to_string_lossy().to_string();
        let t = std::time::Instant::now();
        let d = engine_txt::open(f, &Options::default()).unwrap_or_else(|e| panic!("{name}：{e}"));
        let ms = t.elapsed().as_millis();
        assert_eq!(d.format, Format::Epub);
        assert!(d.meta.title.is_some(), "{name} 没有书名");
        assert!(!d.outline.is_empty(), "{name} 没有目录");
        let with_text = d.units.iter().filter(|u| !u.text.is_empty()).count();
        assert!(with_text * 10 >= d.units.len() * 8, "{name}：没字的块太多");
        let pages: usize = d.units.iter().map(|u| u.breaks.len()).sum();
        let notes: Vec<&engine_txt::NoteRef> = d.units.iter().flat_map(|u| &u.noterefs).collect();
        // 注释引用指向的 id 真有
        let ids: std::collections::HashSet<(String, String)> = d
            .units
            .iter()
            .flat_map(|u| {
                let Loc::Epub { file, .. } = &u.loc else {
                    unreachable!()
                };
                u.ids.iter().map(move |a| (file.clone(), a.id.clone()))
            })
            .collect();
        let dangling = notes
            .iter()
            .filter(|n| {
                n.target
                    .split_once('#')
                    .is_none_or(|(f, id)| !ids.contains(&(f.to_string(), id.to_string())))
            })
            .count();
        eprintln!(
            "{name}：{} 块（{with_text} 块有字），{} 字，目录 {} 项，页码 {:?} {pages} 个，注释引用 {}（指向找不到的 {dangling}），提示 {:?}，{ms} ms（debug）",
            d.units.len(),
            d.chars(),
            d.outline.len(),
            d.meta.page_source,
            notes.len(),
            d.meta.warnings
        );
        assert!(
            dangling * 50 <= notes.len(),
            "{name}：注释引用指向找不到的太多"
        );
        // 有页码表的书：第一个分页点以后的块都有页码
        if d.meta.page_source.is_some() {
            let first = d.units.iter().position(|u| !u.breaks.is_empty()).unwrap();
            assert!(
                d.units[first..]
                    .iter()
                    .all(|u| matches!(&u.loc, Loc::Epub { page: Some(_), .. })),
                "{name}：有的块没页码"
            );
        }
    }
    // Pith 本机的两本：和 Pith concept-engine 认出来的一样（Pith `tests/real_books.rs`）
    if let Some(en) = books
        .iter()
        .find(|f| f.ends_with("en-penguin-skinner.epub"))
    {
        let d = engine_txt::open(en, &Options::default()).unwrap();
        // 企鹅版同时有 ncx 的 pageList 和 page-map.xml：照 Pith 的顺序先用 ncx
        assert_eq!(d.meta.page_source, Some(engine_txt::PageSource::Ncx));
        let body: Vec<&engine_txt::Unit> = d
            .units
            .iter()
            .filter(|u| matches!(&u.loc, Loc::Epub { chapter, .. } if chapter.contains("Book One") && ["CHAPTER I", "CHAPTER II", "CHAPTER III"].iter().any(|c| chapter.ends_with(&format!("› {c}")))))
            .collect();
        let pages: Vec<u32> = body
            .iter()
            .filter_map(|u| match &u.loc {
                Loc::Epub { page, .. } => page.as_ref().and_then(|p| p.parse().ok()),
                _ => None,
            })
            .collect();
        eprintln!(
            "企鹅版第一篇第 1–3 章：{} 块，页码 {:?}–{:?}",
            body.len(),
            pages.iter().min(),
            pages.iter().max()
        );
        assert_eq!(pages.iter().min(), Some(&109));
        assert_eq!(pages.iter().max(), Some(&126));
    }
    if let Some(zh) = books
        .iter()
        .find(|f| f.ends_with("zh-yang-jingnian-2011.epub"))
    {
        let d = engine_txt::open(zh, &Options::default()).unwrap();
        assert_eq!(d.meta.language.as_deref(), Some("zh"));
        assert_eq!(d.meta.page_source, None, "中文版没有页码");
    }
}

#[test]
fn random_epub_snippets_are_found_where_they_came_from() {
    let Some(root) = root() else {
        return eprintln!("没设 ENGINE_TXT_LOCAL，跳过");
    };
    for f in epubs(&root) {
        let name = f.file_name().unwrap().to_string_lossy().to_string();
        let d = engine_txt::open(&f, &Options::default()).unwrap();
        let mut rng = Lcg(name.len() as u64 * 7919);
        let (mut tried, mut ok, mut fails) = (0, 0, vec![]);
        while tried < 300 {
            let i = rng.next(d.units.len());
            let u = &d.units[i];
            let chars: Vec<(usize, char)> = u.text.char_indices().collect();
            if chars.len() < 12 {
                continue;
            }
            let len = 6 + rng.next(15);
            let start = rng.next(chars.len().saturating_sub(len));
            let end = chars.get(start + len).map_or(u.text.len(), |(b, _)| *b);
            let raw = u.text[chars[start].0..end].trim();
            if raw.chars().filter(|c| c.is_alphanumeric()).count() < 4 {
                continue;
            }
            tried += 1;
            let mut q = Query::new(raw.replace(['\n', '\t'], " "));
            q.max_hits = 1000;
            // 只在前后几块里找（整本找 300 次在 debug 下太慢）；位置要对上原来那一块
            let lo = i.saturating_sub(2);
            let near = Document {
                format: d.format,
                meta: d.meta.clone(),
                outline: vec![],
                units: d.units[lo..(i + 3).min(d.units.len())].to_vec(),
            };
            let found =
                engine_txt::testing::find(&near, &q, None, &engine_txt::Cancel::new()).unwrap();
            let at = chars[start].0
                + (u.text[chars[start].0..end].len()
                    - u.text[chars[start].0..end].trim_start().len());
            let want = u.locate(at..at + 1);
            if found.hits.iter().any(|h| h.location == want)
                && found.hits[0].how == engine_txt::Match::Phrase
            {
                ok += 1;
            } else if fails.len() < 5 {
                fails.push(format!("{}「{raw}」", want.label()));
            }
        }
        eprintln!("{name}：{ok}/{tried} 整句找到原处；没找到的：{fails:?}");
        assert!(ok * 100 >= tried * 98, "{name}：整句找到原处的不到 98%");
    }
}

/// v0.3.0 Phase 4：每本书顺着 next 读到底、每一节、（有页码的）每一页单读，都不重不漏。
#[test]
fn real_epubs_read_by_section_and_page_without_gaps() {
    let Some(root) = root() else {
        return eprintln!("没设 ENGINE_TXT_LOCAL，跳过");
    };
    fn numbered(items: &[OutlineItem], prefix: &str, out: &mut Vec<String>) {
        for (k, it) in items.iter().enumerate() {
            let n = if prefix.is_empty() {
                (k + 1).to_string()
            } else {
                format!("{prefix}.{}", k + 1)
            };
            out.push(n.clone());
            numbered(&it.children, &n, out);
        }
    }
    eprintln!("| 书 | 整本读了几次 | 节 | 页 |\n| --- | --- | --- | --- |");
    for f in epubs(&root) {
        let d = engine_txt::open(&f, &Options::default()).unwrap();
        let name = f.file_name().unwrap().to_string_lossy().to_string();
        let text = |r: std::ops::Range<usize>| -> String {
            d.units[r].iter().map(|u| common::plain(&u.text)).collect()
        };
        let (all, rounds) = common::read_all(&d, None, 20_000);
        assert_eq!(all, text(0..d.units.len()), "{name}");
        // 每一节（目录序号）：读到的是这一节的单元，一个字不多不少
        let mut numbers = vec![];
        numbered(&d.outline, "", &mut numbers);
        for n in &numbers {
            let span = Span::section(n);
            let r = d
                .select(&span)
                .unwrap_or_else(|e| panic!("{name} {n}：{e}"));
            assert!(!r.is_empty(), "{name} {n}");
            let (got, _) = common::read_all(&d, Some(span), 20_000);
            assert_eq!(got, text(r), "{name} {n}");
        }
        // 每一页单读，合起来是第一页到最后一页
        let marks = common::marks(&d);
        if let (Some(first), Some(last)) = (marks.first(), marks.last()) {
            let each: String = marks
                .iter()
                .map(|m| common::read_all(&d, Some(Span::pages(&m.2).unwrap()), 20_000).0)
                .collect();
            assert_eq!(each, common::page_text(&d, &first.2, &last.2), "{name}");
        }
        eprintln!(
            "| {name} | {rounds} | {} | {} |",
            numbers.len(),
            marks.len()
        );
    }
}

/// v0.3.0 Phase 6：有页码的书（企鹅版、`paged_epub` 造的两本中文书），每个落在段中间的分页点，前后各截一段去找，
/// 页码各是各的：前面那段是上一页，后面那段是这一页。
#[test]
fn real_epub_page_breaks_are_found_on_both_sides() {
    let Some(root) = root() else {
        return eprintln!("没设 ENGINE_TXT_LOCAL，跳过");
    };
    for f in epubs(&root) {
        let name = f.file_name().unwrap().to_string_lossy().to_string();
        let d = engine_txt::open(&f, &Options::default()).unwrap();
        if d.meta.page_source.is_none() {
            continue;
        }
        let (mut tried, mut ok, mut fails) = (0, 0, vec![]);
        for (i, u) in d.units.iter().enumerate() {
            for (k, b) in u.breaks.iter().enumerate() {
                if b.at == 0 || b.at >= u.text.len() {
                    continue;
                }
                // 前后各取八个字，不跨过相邻的分页点
                let lo = if k > 0 { u.breaks[k - 1].at } else { 0 };
                let hi = u.breaks.get(k + 1).map_or(u.text.len(), |n| n.at);
                let before: String = {
                    let s: Vec<char> = u.text[lo..b.at].chars().collect();
                    s[s.len().saturating_sub(8)..].iter().collect()
                };
                let after: String = u.text[b.at..hi].chars().take(8).collect();
                let near = Document {
                    format: d.format,
                    meta: d.meta.clone(),
                    outline: vec![],
                    units: d.units[i.saturating_sub(1)..(i + 2).min(d.units.len())].to_vec(),
                };
                for (snippet, at) in [
                    (
                        before.trim(),
                        b.at - before.len() + (before.len() - before.trim_start().len()),
                    ),
                    (
                        after.trim(),
                        b.at + (after.len() - after.trim_start().len()),
                    ),
                ] {
                    if snippet.chars().filter(|c| c.is_alphanumeric()).count() < 4 {
                        continue;
                    }
                    tried += 1;
                    let mut q = Query::new(snippet.replace(['\n', '\t'], " "));
                    q.max_hits = 1000;
                    let found =
                        engine_txt::testing::find(&near, &q, None, &engine_txt::Cancel::new())
                            .unwrap();
                    let want = u.locate(at..at + 1);
                    if found.hits.iter().any(|h| h.location == want) {
                        ok += 1;
                    } else if fails.len() < 5 {
                        fails.push(format!("{}「{snippet}」", want.label()));
                    }
                }
            }
        }
        eprintln!("{name}：段中间换页处前后 {ok}/{tried} 找到原处、页码对；没对上的：{fails:?}");
        assert!(tried > 0, "{name}：没有落在段中间的分页点");
        assert_eq!(ok, tried, "{name}");
    }
}

/// v0.3.0 Phase 6：`local/md/` 下的 Markdown（站主见字如面的笔记和公开文档），从 find 比的字里随机截一段（模型照着
/// 读到的样子打），要找到原来那一节的那一段。
#[cfg(feature = "samples")]
#[test]
fn random_markdown_snippets_are_found_where_they_came_from() {
    let Some(root) = root() else {
        return eprintln!("没设 ENGINE_TXT_LOCAL，跳过");
    };
    let mut files = vec![];
    walk(&root.join("md"), &mut files);
    files.retain(|f| f.extension().is_some_and(|x| x == "md"));
    files.sort();
    let (mut tried, mut ok, mut fails) = (0, 0, vec![]);
    let key = |l: &Loc| match l {
        Loc::Section {
            path, paragraph, ..
        } => (path.clone(), *paragraph),
        _ => unreachable!(),
    };
    for (n, f) in files.iter().enumerate() {
        let d = engine_txt::open(f, &Options::default()).unwrap();
        let mut rng = Lcg(n as u64 * 104_729 + 17);
        let mut here = 0;
        for _ in 0..200 {
            if here >= 30 || d.units.is_empty() {
                break;
            }
            let i = rng.next(d.units.len());
            let u = &d.units[i];
            let plain = engine_txt::markdown_plain(&u.text);
            let chars: Vec<char> = plain.chars().collect();
            if chars.len() < 12 {
                continue;
            }
            let len = 6 + rng.next(15);
            let start = rng.next(chars.len().saturating_sub(len));
            let snippet: String = chars[start..(start + len).min(chars.len())]
                .iter()
                .collect();
            // 截在连字符上的（「-machine-」）模型不会这样打：字母间的连字符 find 会折掉
            let snippet = snippet.trim().trim_matches(['-', '_']).trim();
            if snippet.chars().filter(|c| c.is_alphanumeric()).count() < 4 {
                continue;
            }
            here += 1;
            tried += 1;
            let mut q = Query::new(snippet.replace(['\n', '\t'], " "));
            q.max_hits = 1000;
            let near = Document {
                format: d.format,
                meta: d.meta.clone(),
                outline: vec![],
                units: d.units[i.saturating_sub(2)..(i + 3).min(d.units.len())].to_vec(),
            };
            let found =
                engine_txt::testing::find(&near, &q, None, &engine_txt::Cancel::new()).unwrap();
            if found.hits.iter().any(|h| key(&h.location) == key(&u.loc))
                && found.hits[0].how == engine_txt::Match::Phrase
            {
                ok += 1;
            } else if fails.len() < 8 {
                fails.push(format!(
                    "{}：{}「{snippet}」",
                    f.file_name().unwrap().to_string_lossy(),
                    u.loc.label()
                ));
            }
        }
    }
    eprintln!(
        "{} 份 Markdown：{ok}/{tried} 整句找到原来那一段；没找到的：{fails:#?}",
        files.len()
    );
    assert!(ok * 100 >= tried * 99, "整句找到的不到 99%");
}
