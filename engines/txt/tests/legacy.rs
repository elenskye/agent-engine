//! 和 Pith、Pomelo 旧 `decode` 的对照（v0.2 Phase 2，`docs/compare-decode.md`）。
//!
//! 下面两个函数照抄自两个 App（只读），不改一个字；比的是统一换行、去掉 BOM 后的文字。
//! 生成样本每次都跑；真实文件设了 `ENGINE_TXT_LOCAL` 才跑：
//! `ENGINE_TXT_LOCAL=$PWD/local cargo test --features samples --test legacy -- --nocapture`

use engine_txt::samples;

/// Pith `src-tauri/src/research/content.rs::decode`（2026-11-27）。
fn pith_decode(bytes: &[u8], content_type: Option<&str>) -> String {
    if let Some((enc, bom)) = encoding_rs::Encoding::for_bom(bytes) {
        return enc
            .decode_without_bom_handling(&bytes[bom..])
            .0
            .into_owned();
    }
    let label_in = |s: &str| -> Option<&'static encoding_rs::Encoding> {
        let lower = s.to_ascii_lowercase();
        let at = lower.find("charset")?;
        let rest = lower[at + 7..]
            .trim_start()
            .strip_prefix('=')?
            .trim_start()
            .trim_start_matches(['"', '\'']);
        let label: String = rest
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '_'))
            .collect();
        encoding_rs::Encoding::for_label(label.as_bytes())
    };
    let declared = content_type
        .and_then(label_in)
        .or_else(|| label_in(&String::from_utf8_lossy(&bytes[..bytes.len().min(4096)])));
    if let Ok(s) = std::str::from_utf8(bytes) {
        return s.to_string();
    }
    let enc = declared
        .filter(|e| *e != encoding_rs::UTF_8)
        .unwrap_or(encoding_rs::GB18030);
    enc.decode_without_bom_handling(bytes).0.into_owned()
}

/// Pomelo `src-tauri/src/youzi/files.rs::decode`（2026-11-27）。
fn pomelo_decode(data: &[u8]) -> Result<String, String> {
    let bad = || "无法识别文件文字，请将文本另存为 UTF-8 后再添加".to_string();
    let text = if data.starts_with(&[0xFF, 0xFE]) || data.starts_with(&[0xFE, 0xFF]) {
        let le = data[0] == 0xFF;
        let units: Vec<u16> = data[2..]
            .as_chunks::<2>()
            .0
            .iter()
            .map(|c| {
                if le {
                    u16::from_le_bytes([c[0], c[1]])
                } else {
                    u16::from_be_bytes([c[0], c[1]])
                }
            })
            .collect();
        String::from_utf16(&units).map_err(|_| bad())?
    } else {
        String::from_utf8(data.to_vec()).map_err(|_| bad())?
    };
    if text.contains('\0') {
        return Err(bad());
    }
    Ok(text
        .replace("\r\n", "\n")
        .replace('\r', "\n")
        .trim_start_matches('\u{feff}')
        .to_string())
}

fn tidy(s: &str) -> String {
    s.replace("\r\n", "\n")
        .replace('\r', "\n")
        .trim_start_matches('\u{feff}')
        .to_string()
}

#[derive(Debug, PartialEq)]
enum Verdict {
    Same,
    Differs,
    Refused,
}

fn compare(bytes: &[u8]) -> (String, Verdict, Verdict) {
    let ours = engine_txt::decode(bytes, None);
    let (label, text) = match &ours {
        Ok(d) => (d.encoding.label(), Some(d.text.clone())),
        Err(e) => (format!("报错：{}", e.kind()), None),
    };
    let pith = tidy(&pith_decode(bytes, None));
    let pith_v = match &text {
        Some(t) if *t == pith => Verdict::Same,
        _ => Verdict::Differs,
    };
    let pomelo_v = match pomelo_decode(bytes) {
        Err(_) => Verdict::Refused,
        Ok(p) if text.as_ref() == Some(&p) => Verdict::Same,
        Ok(_) => Verdict::Differs,
    };
    (label, pith_v, pomelo_v)
}

#[test]
fn generated_samples() {
    use Verdict::*;
    let mut rows = vec![];
    for s in samples::generate()
        .into_iter()
        .filter(|s| s.expect.encoding.is_some())
    {
        let (label, pith, pomelo) = compare(&s.bytes);
        rows.push(format!("| {} | {label} | {pith:?} | {pomelo:?} |", s.name));
        // 设计稿 §0：UTF-8、带 BOM 的、GBK 和 Pith 一致；UTF-8、带 BOM 的 UTF-16 和 Pomelo 一致。
        match s.name {
            "utf8.txt" | "utf8-bom.txt" | "crlf.txt" | "notes.md" => {
                assert_eq!((pith, pomelo), (Same, Same), "{}", s.name)
            }
            "gbk.txt" | "gb18030.txt" | "gbk.srt" => {
                assert_eq!((pith, pomelo), (Same, Refused), "{}", s.name)
            }
            "utf16le-bom.txt" | "utf16be-bom.txt" => {
                assert_eq!((pith, pomelo), (Same, Same), "{}", s.name)
            }
            // 改进：Pith 当 GB18030 解（乱码）、Pomelo 拒收。
            "big5.txt" | "shift_jis.txt" | "windows-1252.txt" | "utf16le.txt" | "utf16be.txt" => {
                assert_eq!((pith, pomelo), (Differs, Refused), "{}", s.name)
            }
            _ => {}
        }
    }
    eprintln!(
        "| 样本 | engine-txt | Pith | Pomelo |\n| --- | --- | --- | --- |\n{}",
        rows.join("\n")
    );
}

#[test]
fn real_files() {
    let Some(root) = std::env::var_os("ENGINE_TXT_LOCAL")
        .map(std::path::PathBuf::from)
        .filter(|p| p.is_dir())
    else {
        eprintln!("没设 ENGINE_TXT_LOCAL，跳过");
        return;
    };
    let dir = root.join("txt/chardet");
    let mut rows = vec![];
    for sub in std::fs::read_dir(&dir).unwrap().flatten() {
        for f in std::fs::read_dir(sub.path()).unwrap().flatten() {
            let bytes = std::fs::read(f.path()).unwrap();
            let (label, pith, pomelo) = compare(&bytes);
            rows.push(format!(
                "| {}/{} | {label} | {pith:?} | {pomelo:?} |",
                sub.file_name().to_string_lossy(),
                f.file_name().to_string_lossy()
            ));
        }
    }
    rows.sort();
    eprintln!(
        "| 文件 | engine-txt | Pith | Pomelo |\n| --- | --- | --- | --- |\n{}",
        rows.join("\n")
    );
}

// ---------- Markdown 切节：和 Pomelo `split_text` 比（v0.2 Phase 3） ----------

const SEGMENT_CHARS: usize = 6000;

#[allow(dead_code)]
struct Segment {
    ordinal: i64,
    page_start: Option<i64>,
    page_end: Option<i64>,
    heading: Option<String>,
    content: String,
}

/// Pomelo `src-tauri/src/youzi/files.rs::split_text`（2026-11-27），照抄。
fn split_text(text: &str, markdown: bool) -> Vec<Segment> {
    let mut sections: Vec<(Option<String>, String)> = vec![];
    let (mut heading, mut current, mut fence): (Option<String>, String, Option<char>) =
        (None, String::new(), None);
    let lines: Vec<&str> = text.split('\n').collect();
    for (i, line) in lines.iter().enumerate() {
        let t = line.trim();
        let marker = if t.starts_with("```") {
            Some('`')
        } else if t.starts_with("~~~") {
            Some('~')
        } else {
            None
        };
        if let Some(m) = marker {
            if fence == Some(m) {
                fence = None;
            } else if fence.is_none() {
                fence = Some(m);
            }
        }
        let hashes = t.chars().take_while(|c| *c == '#').count();
        let is_heading = markdown
            && fence.is_none()
            && (1..=6).contains(&hashes)
            && t[hashes..].starts_with(char::is_whitespace);
        if is_heading {
            if !current.is_empty() {
                sections.push((heading.clone(), std::mem::take(&mut current)));
            }
            heading = Some(t[hashes..].trim().to_string());
        }
        current.push_str(line);
        if i < lines.len() - 1 {
            current.push('\n');
        }
    }
    if !current.is_empty() {
        sections.push((heading, current));
    }
    let mut out = vec![];
    for (h, content) in sections {
        let chars: Vec<char> = content.chars().collect();
        for piece in chars.chunks(SEGMENT_CHARS) {
            out.push(Segment {
                ordinal: out.len() as i64,
                page_start: None,
                page_end: None,
                heading: h.clone(),
                content: piece.iter().collect(),
            });
        }
    }
    out
}

/// Pomelo 在哪些行开新节：每节第一块的起点（同一节里按 6000 字切出来的块不算）。
fn pomelo_section_lines(text: &str) -> Vec<u32> {
    let mut out = vec![];
    let (mut offset, mut section_start) = (0usize, 0usize);
    let mut prev: Option<(Option<String>, usize)> = None;
    for seg in split_text(text, true) {
        let len = seg.content.chars().count();
        let continued = prev.as_ref().is_some_and(|(h, l)| {
            *h == seg.heading
                && *l == SEGMENT_CHARS
                && (offset - section_start) % SEGMENT_CHARS == 0
        });
        if !continued {
            section_start = offset;
            if seg.heading.is_some() {
                let byte: usize = text.chars().take(offset).map(char::len_utf8).sum();
                out.push(text[..byte].matches('\n').count() as u32 + 1);
            }
        }
        prev = Some((seg.heading.clone(), len));
        offset += len;
    }
    out
}

/// engine-txt 在哪些行开新节，和哪些是 Setext 标题。
fn our_section_lines(text: &str) -> (Vec<u32>, Vec<u32>) {
    let doc = engine_txt::from_bytes(
        text.as_bytes(),
        Some("x.md"),
        &engine_txt::Options::default(),
    )
    .unwrap();
    let mut all = vec![];
    let mut setext = vec![];
    for u in &doc.units {
        if let (
            engine_txt::UnitKind::Heading { .. },
            engine_txt::Loc::Section { first, last, .. },
        ) = (u.kind, &u.loc)
        {
            all.push(*first);
            if last > first {
                setext.push(*first);
            }
        }
    }
    (all, setext)
}

#[test]
fn markdown_sections_match_pomelo() {
    let mut files: Vec<(String, String)> =
        vec![("notes.md（生成样本）".into(), samples::MARKDOWN.to_string())];
    for p in [
        "README.md",
        "../../ROADMAP.md",
        "../../HANDOFF.md",
        "../../CHANGELOG.md",
        "docs/design.md",
        "docs/toolkit.md",
        "docs/compare-decode.md",
    ] {
        files.push((p.into(), std::fs::read_to_string(p).unwrap()));
    }
    // 设了 ENGINE_TXT_LOCAL 就加上 local/md/ 下的全部：公开文档（来源见 local/SOURCES.md）和见字如面的笔记（v0.3）
    if let Some(dir) =
        std::env::var_os("ENGINE_TXT_LOCAL").map(|d| std::path::PathBuf::from(d).join("md"))
    {
        fn walk(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
            for e in std::fs::read_dir(dir).into_iter().flatten().flatten() {
                let p = e.path();
                if p.is_dir() {
                    walk(&p, out);
                } else if p.extension().is_some_and(|x| x == "md") {
                    out.push(p);
                }
            }
        }
        let mut md = vec![];
        walk(&dir, &mut md);
        md.sort();
        for p in md {
            files.push((
                format!("local/md/{}", p.strip_prefix(&dir).unwrap().display()),
                std::fs::read_to_string(&p).unwrap(),
            ));
        }
    }
    eprintln!(
        "| 文件 | 节数（engine-txt / Pomelo） | 只有 engine-txt 开新节的行 | 只有 Pomelo 开新节的行 |\n| --- | --- | --- | --- |"
    );
    for (name, text) in &files {
        let pomelo = pomelo_section_lines(text);
        let (ours, setext) = our_section_lines(text);
        let only_ours: Vec<u32> = ours
            .iter()
            .copied()
            .filter(|l| !pomelo.contains(l))
            .collect();
        let only_pomelo: Vec<u32> = pomelo
            .iter()
            .copied()
            .filter(|l| !ours.contains(l))
            .collect();
        eprintln!(
            "| {name} | {} / {} | {only_ours:?} | {only_pomelo:?} |",
            ours.len(),
            pomelo.len()
        );
        // 只差 Setext 标题（Pomelo 不认）
        assert!(
            only_ours.iter().all(|l| setext.contains(l)),
            "{name}：engine-txt 多出的不是 Setext：{only_ours:?}"
        );
        assert!(
            only_pomelo.is_empty(),
            "{name}：Pomelo 多出的：{only_pomelo:?}"
        );
    }
}

#[test]
fn where_pomelo_and_commonmark_differ() {
    // 已知的差别，记进 docs/compare-markdown.md
    let cases = [
        ("Setext 标题", "标题\n===\n\n正文\n", vec![1], vec![]),
        (
            "缩进四格的代码",
            "正文\n\n    # 代码里的井号\n",
            vec![],
            vec![3],
        ),
        (
            "front matter 里的注释",
            "---\n# 注释\ntitle: x\n---\n\n正文\n",
            vec![],
            vec![2],
        ),
        (
            "HTML 块里的井号",
            "<div>\n# 不是标题\n</div>\n",
            vec![],
            vec![2],
        ),
    ];
    for (what, text, want_ours, want_pomelo) in cases {
        let (ours, _) = our_section_lines(text);
        assert_eq!(ours, want_ours, "{what}：engine-txt");
        assert_eq!(pomelo_section_lines(text), want_pomelo, "{what}：Pomelo");
    }
}
