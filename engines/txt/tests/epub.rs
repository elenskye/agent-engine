//! EPUB：生成样本的容器结构（v0.3.0 Phase 1）；读取见下面各节（Phase 2 起）。

use std::io::Read;

use engine_txt::samples::{self, Sample, epub};
use engine_txt::{Format, PageSource};

fn epub_samples() -> Vec<Sample> {
    samples::generate()
        .into_iter()
        .filter(|s| engine_txt::detect(Some(s.name), &s.bytes) == Ok(Format::Epub))
        .collect()
}

fn get(name: &str) -> Sample {
    epub_samples()
        .into_iter()
        .find(|s| s.name == name)
        .unwrap_or_else(|| panic!("没有样本 {name}"))
}

fn archive(bytes: &[u8]) -> zip::ZipArchive<std::io::Cursor<&[u8]>> {
    zip::ZipArchive::new(std::io::Cursor::new(bytes)).expect("压缩包")
}

fn entry(bytes: &[u8], name: &str) -> Option<String> {
    let mut z = archive(bytes);
    let mut f = z.by_name(name).ok()?;
    let mut s = String::new();
    f.read_to_string(&mut s).ok()?;
    Some(s)
}

#[test]
fn every_epub_sample_is_there() {
    let names: Vec<&str> = epub_samples().iter().map(|s| s.name).collect();
    for want in [
        "wealth-en-epub3.epub",
        "wealth-en-epub2-split.epub",
        "wealth-zh-epub2.epub",
        "ncx-pagelist.epub",
        "anchors.epub",
        "font-obfuscation.epub",
        "sniff-epub",
        "encrypted.epub",
        "broken.epub",
        "no-container.epub",
        "empty-spine.epub",
    ] {
        assert!(names.contains(&want), "少了 {want}");
    }
}

#[test]
fn containers_follow_the_epub_rules() {
    for s in epub_samples() {
        if s.name == "broken.epub" {
            assert!(zip::ZipArchive::new(std::io::Cursor::new(&s.bytes[..])).is_err());
            continue;
        }
        // 第一项是不压缩的 mimetype，按开头就认得出
        assert_eq!(&s.bytes[30..38], b"mimetype", "{}", s.name);
        let mut z = archive(&s.bytes);
        let first = z.by_index(0).unwrap();
        assert_eq!(first.name().unwrap(), "mimetype", "{}", s.name);
        assert_eq!(first.compression(), zip::CompressionMethod::Stored);
        drop(first);
        assert_eq!(
            entry(&s.bytes, "mimetype").as_deref(),
            Some("application/epub+zip")
        );
        if s.name != "no-container.epub" {
            assert!(
                entry(&s.bytes, "META-INF/container.xml").is_some(),
                "{}",
                s.name
            );
        }
    }
}

#[test]
fn page_tables_are_where_the_expectation_says() {
    let has = |name: &str, file: &str| entry(&get(name).bytes, file);
    assert_eq!(
        get("wealth-en-epub3.epub").expect.page_source,
        Some(PageSource::Nav)
    );
    assert!(
        has("wealth-en-epub3.epub", "OEBPS/nav.xhtml")
            .unwrap()
            .contains("epub:type=\"page-list\"")
    );
    let pm = has("wealth-en-epub2-split.epub", "OEBPS/page-map.xml").unwrap();
    // 页码表写拆分之前的文件名，正文是拆过的
    assert!(pm.contains("href=\"book1.html#page_101\""));
    assert!(has("wealth-en-epub2-split.epub", "OEBPS/book1_split_001.html").is_some());
    assert!(
        has("ncx-pagelist.epub", "OEBPS/toc.ncx")
            .unwrap()
            .contains("<pageList>")
    );
    let c1 = has("anchors.epub", "OEBPS/c1.xhtml").unwrap();
    assert!(c1.contains("id=\"page1\"") && c1.contains("id=\"page-2\""));
    assert_eq!(
        get("anchors.epub").expect.page_source,
        Some(PageSource::Anchors)
    );
    assert_eq!(get("wealth-zh-epub2.epub").expect.page_source, None);
}

#[test]
fn encryption_marks_fonts_or_content() {
    let fonts = entry(
        &get("font-obfuscation.epub").bytes,
        "META-INF/encryption.xml",
    )
    .unwrap();
    assert!(fonts.contains("http://www.idpf.org/2008/embedding"));
    assert!(fonts.contains("http://ns.adobe.com/pdf/enc#RC"));
    assert!(!fonts.contains(".xhtml"));
    let drm = get("encrypted.epub");
    assert_eq!(drm.expect.error, Some("drm"));
    let enc = entry(&drm.bytes, "META-INF/encryption.xml").unwrap();
    assert!(enc.contains("aes128-cbc") && enc.contains("OEBPS/c1.xhtml"));
}

#[test]
fn english_sample_keeps_pith_paragraphing() {
    let (title, chapters) = epub::en_chapters();
    assert!(title.contains("PRODUCTIVE POWERS OF LABOUR"), "{title}");
    let counts: Vec<usize> = chapters.iter().map(|c| c.paragraphs.len()).collect();
    assert_eq!(counts, [11, 5, 8]);
    assert_eq!(epub::roman(14), "XIV");
    // 拆分版的正文文件和 EPUB 3 版一样多
    let count = |name: &str| {
        let bytes = get(name).bytes;
        let z = archive(&bytes);
        z.file_names()
            .filter(|n| n.as_ref().unwrap().ends_with("html"))
            .count()
    };
    assert_eq!(
        count("wealth-en-epub3.epub"),
        count("wealth-en-epub2-split.epub") + 1
    );
    let bare = epub::without_mimetype();
    assert_eq!(
        archive(&bare).by_index(0).unwrap().name().unwrap(),
        "META-INF/container.xml"
    );
}

// ---------- 读取（Phase 2） ----------

use engine_txt::{Cancel, Document, Error, Loc, Options, OutlineItem, Query, Unit, UnitKind};

fn read(name: &str) -> Document {
    let s = get(name);
    engine_txt::from_bytes(&s.bytes, Some(s.name), &Options::default())
        .unwrap_or_else(|e| panic!("{name}：{e}"))
}

fn epub_loc(u: &Unit) -> (u32, &str, &str, u32, Option<&str>) {
    let Loc::Epub {
        spine,
        file,
        chapter,
        paragraph,
        page,
    } = &u.loc
    else {
        panic!("不是 EPUB 的位置：{:?}", u.loc)
    };
    (
        *spine,
        file.as_str(),
        chapter.as_str(),
        *paragraph,
        page.as_deref(),
    )
}

fn texts(doc: &Document) -> Vec<&str> {
    doc.units.iter().map(|u| u.text.as_str()).collect()
}

fn unit_with<'a>(doc: &'a Document, text: &str) -> &'a Unit {
    doc.units
        .iter()
        .find(|u| u.text.contains(text))
        .unwrap_or_else(|| panic!("没有含「{text}」的单元"))
}

fn flat(items: &[OutlineItem], depth: usize, out: &mut Vec<(usize, String, String)>) {
    for it in items {
        out.push((depth, it.title.clone(), it.loc.label()));
        flat(&it.children, depth + 1, out);
    }
}

#[test]
fn every_epub_sample_reads_or_fails_as_expected() {
    for s in epub_samples() {
        let got = engine_txt::from_bytes(&s.bytes, Some(s.name), &Options::default());
        if let Some(kind) = s.expect.error {
            let err = got.expect_err(s.name);
            assert_eq!(err.kind(), kind, "{}：{err}", s.name);
            continue;
        }
        let doc = got.unwrap_or_else(|e| panic!("{}：{e}", s.name));
        assert_eq!(doc.format, Format::Epub);
        assert_eq!(doc.meta.page_source, s.expect.page_source, "{}", s.name);
        assert_eq!(doc.meta.bytes, s.bytes.len() as u64);
        assert!(doc.meta.encoding.is_none() && doc.meta.lines == 0);
        assert!(!doc.units.is_empty(), "{}", s.name);
        for u in &doc.units {
            let (spine, file, _, _, _) = epub_loc(u);
            assert!(spine >= 1 && !file.is_empty(), "{}", s.name);
            let h = u.html.as_ref().expect("EPUB 的单元带 HTML 线索");
            assert!(!h.tag.is_empty());
            // 位置都在字边上、不越界、按顺序
            for at in u
                .breaks
                .iter()
                .map(|b| b.at)
                .chain(u.ids.iter().map(|a| a.at))
                .chain(u.noterefs.iter().map(|n| n.at))
            {
                assert!(u.text.is_char_boundary(at), "{}：{at} 不在字边上", s.name);
            }
            assert!(u.breaks.windows(2).all(|w| w[0].at <= w[1].at));
        }
        // 书脊项不倒退
        let spines: Vec<u32> = doc.units.iter().map(|u| epub_loc(u).0).collect();
        assert!(spines.windows(2).all(|w| w[0] <= w[1]), "{}", s.name);
    }
}

#[test]
fn english_epub3_and_epub2_split_read_the_same() {
    let a = read("wealth-en-epub3.epub");
    let b = read("wealth-en-epub2-split.epub");
    assert_eq!(texts(&a), texts(&b));
    let pages = |d: &Document| -> Vec<(usize, String)> {
        d.units
            .iter()
            .enumerate()
            .flat_map(|(i, u)| {
                u.breaks
                    .iter()
                    .map(move |b| (i, format!("{}@{}", b.page, b.at)))
            })
            .collect()
    };
    assert_eq!(pages(&a), pages(&b));
    let (mut oa, mut ob) = (vec![], vec![]);
    flat(&a.outline, 0, &mut oa);
    flat(&b.outline, 0, &mut ob);
    assert_eq!(oa, ob);
    assert_eq!(
        a.meta.title.as_deref(),
        Some("The Wealth of Nations (test fixture)")
    );
    assert_eq!(a.meta.creators, ["Adam Smith"]);
    assert_eq!(a.meta.identifier.as_deref(), Some("urn:pith:fixture:en"));
    assert!(a.meta.warnings.is_empty() && b.meta.warnings.is_empty());
}

#[test]
fn english_chapters_paragraphs_and_pages() {
    let d = read("wealth-en-epub3.epub");
    let (_, chapters) = epub::en_chapters();
    for (c, want) in chapters.iter().zip([11u32, 5, 8]) {
        let label = format!("Book One › CHAPTER {}", epub::roman(c.number));
        let body: Vec<&Unit> = d
            .units
            .iter()
            .filter(|u| epub_loc(u).2 == label && epub_loc(u).3 > 0)
            .collect();
        assert_eq!(body.len() as u32, want, "{label}");
        assert_eq!(epub_loc(body.last().unwrap()).3, want);
        // 第一段段首的小型大写读成一个词
        assert!(
            body[0]
                .text
                .starts_with(&c.paragraphs[0][..20].to_uppercase()[..1])
        );
    }
    let first = unit_with(&d, "THE greatest improvements");
    assert!(first.text.starts_with("THE greatest improvements"));
    // 页码从第 101 页起，每页一个分页点，不重不漏
    let all: Vec<u32> = d
        .units
        .iter()
        .flat_map(|u| u.breaks.iter().map(|b| b.page.parse::<u32>().unwrap()))
        .collect();
    assert_eq!(all[0], epub::FIRST_PAGE);
    assert!(all.windows(2).all(|w| w[1] == w[0] + 1));
    assert_eq!(epub_loc(unit_with(&d, "BOOK I")).4, Some("101"));
    // 段内分页点前后，命中的页码不一样
    let u = d
        .units
        .iter()
        .find(|u| u.breaks.iter().any(|b| b.at > 0))
        .unwrap();
    let br = u.breaks.iter().find(|b| b.at > 0).unwrap();
    let Loc::Epub { page: after, .. } = u.locate(br.at..br.at + 3) else {
        unreachable!()
    };
    assert_eq!(after.as_deref(), Some(br.page.as_str()));
    let Loc::Epub { page: before, .. } = u.locate(0..3) else {
        unreachable!()
    };
    assert_ne!(before, after);
    assert_eq!(before.as_deref(), epub_loc(u).4);
}

#[test]
fn english_outline_points_at_its_blocks() {
    let d = read("wealth-en-epub3.epub");
    let mut o = vec![];
    flat(&d.outline, 0, &mut o);
    let titles: Vec<(usize, &str)> = o.iter().map(|(d, t, _)| (*d, t.as_str())).collect();
    assert_eq!(
        titles,
        [
            (0, "Contents"),
            (0, "Editor’s Introduction"),
            (0, "Book One"),
            (1, "CHAPTER I"),
            (1, "CHAPTER II"),
            (1, "CHAPTER III"),
            (0, "Notes"),
        ]
    );
    // 目录项指到 #ch02 那一块：章名标题
    let ch2 = &d.outline[2].children[1];
    let Loc::Epub { file, page, .. } = &ch2.loc else {
        unreachable!()
    };
    assert_eq!(file, "OEBPS/book12.xhtml");
    assert!(page.is_some());
    let head = d
        .units
        .iter()
        .find(|u| u.ids.iter().any(|a| a.id == "ch02"))
        .unwrap();
    assert_eq!(head.text, "CHAPTER II");
    assert_eq!(head.kind, UnitKind::Heading { level: 2 });
    assert_eq!(epub_loc(head).2, "Book One › CHAPTER II");
    assert_eq!(ch2.title, "CHAPTER II");
}

#[test]
fn chinese_notes_quotes_and_titles() {
    let d = read("wealth-zh-epub2.epub");
    assert_eq!(d.meta.page_source, None);
    assert_eq!(d.meta.language.as_deref(), Some("zh"));
    // 章名是粗体、链回目录的 <p>：段落，整块粗体；换行留着
    let title = unit_with(&d, "论劳动分工");
    assert_eq!(title.text, "第一章\n论劳动分工");
    let h = title.html.as_ref().unwrap();
    assert!(h.emphatic && h.tag == "p");
    assert_eq!(title.kind, UnitKind::Paragraph);
    // 旁注是引用
    assert_eq!(unit_with(&d, "如制针业").kind, UnitKind::Quote);
    // 注释引用：标记不进正文，指向的 id 真有
    let refs: Vec<&engine_txt::NoteRef> = d.units.iter().flat_map(|u| &u.noterefs).collect();
    assert_eq!(refs.len(), 3);
    for r in &refs {
        assert!(!r.target.is_empty());
        let (file, id) = r.target.split_once('#').unwrap();
        assert!(
            d.units
                .iter()
                .any(|u| epub_loc(u).1 == file && u.ids.iter().any(|a| a.id == id)),
            "注释 {} 指向的 {} 找不到",
            r.marker,
            r.target
        );
    }
    let p = unit_with(&d, "首要原因");
    assert!(!p.text.contains('［'));
    assert_eq!(p.noterefs[0].marker, "1");
    // 引用在句末：位置是标记原来所在的字节
    assert_eq!(p.noterefs[0].at, p.text.len());
    // calibre 在每章末尾的分页 div：没有字、带着 id
    let pb: Vec<&Unit> = d
        .units
        .iter()
        .filter(|u| u.ids.iter().any(|a| a.id.starts_with("calibre_pb_")))
        .collect();
    assert_eq!(pb.len(), 7);
    assert!(pb.iter().all(|u| u.text.is_empty() && epub_loc(u).3 == 0));
    // 目录：第一编下面是导读和三章
    assert_eq!(d.outline.len(), 3);
    assert_eq!(d.outline[2].children.len(), 4);
}

#[test]
fn ncx_page_list_cover_and_linear_no() {
    let d = read("ncx-pagelist.epub");
    assert_eq!(d.meta.creators, ["张三", "李四"]);
    assert_eq!(d.meta.publisher.as_deref(), Some("样本出版社"));
    assert_eq!(d.meta.date.as_deref(), Some("2026-11-28"));
    assert_eq!(d.meta.language.as_deref(), Some("zh-CN"));
    assert_eq!(d.meta.warnings, ["页码表里有 1 项指向找不到的文件，跳过。"]);
    // 封面只有一张图：只剩分页点的块
    let cover = &d.units[0];
    assert_eq!(cover.html.as_ref().unwrap().tag, "#page");
    assert!(cover.text.is_empty());
    assert_eq!(epub_loc(cover), (1, "OEBPS/cover.xhtml", "", 0, Some("1")));
    // 第 2 页从段中间起，第 3 页是一段的开头
    let p = unit_with(&d, "岸边的柳树");
    assert_eq!(&p.text[p.breaks[0].at..], "岸边的柳树刚冒出新芽。");
    assert_eq!(p.breaks[0].page, "2");
    assert_eq!(
        epub_loc(p),
        (2, "OEBPS/text/ch1.xhtml", "第一章 河水", 1, Some("1"))
    );
    assert_eq!(epub_loc(unit_with(&d, "今年的雨")).4, Some("3"));
    assert_eq!(epub_loc(unit_with(&d, "老李")).2, "第二章 石桥 › 一、桥上");
    // linear="no" 的不读
    assert!(!texts(&d).iter().any(|t| t.contains("不在书脊里")));
    let mut o = vec![];
    flat(&d.outline, 0, &mut o);
    assert_eq!(
        o,
        [
            (0, "第一章 河水".into(), "第一章 河水，第 1 页".into()),
            (0, "第二章 石桥".into(), "第二章 石桥，第 3 页".into()),
            (
                1,
                "一、桥上".into(),
                "第二章 石桥 › 一、桥上，第 3 页".into()
            ),
        ]
    );
}

#[test]
fn anchors_kinds_and_epub3_notes() {
    let d = read("anchors.epub");
    let pages: Vec<&str> = d
        .units
        .iter()
        .flat_map(|u| u.breaks.iter().map(|b| b.page.as_str()))
        .collect();
    // filepos1234、pagebreak 这种 id 不算页码
    assert_eq!(pages, ["iv", "v", "1", "2"]);
    assert_eq!(epub_loc(unit_with(&d, "测正文里的分页锚点")).4, Some("iv"));
    assert_eq!(epub_loc(unit_with(&d, "引用的一句话")).4, Some("2"));
    let first = unit_with(&d, "开头一段");
    assert_eq!(first.text, "开头一段，有粗体和斜体，还有一个注释，再一个。");
    let marks: Vec<(&str, &str)> = first
        .noterefs
        .iter()
        .map(|n| (n.marker.as_str(), n.target.as_str()))
        .collect();
    assert_eq!(
        marks,
        [("1", "OEBPS/notes.xhtml#n1"), ("2", "OEBPS/notes.xhtml#n2")]
    );
    // 回链用的 id 照记
    assert!(first.ids.iter().any(|a| a.id == "r1"));
    assert!(first.ids.iter().any(|a| a.id == "r2"));
    // 没有链接的上标是指数
    assert!(unit_with(&d, "是指数").text.contains("x2 是指数"));
    assert!(unit_with(&d, "是指数").noterefs.is_empty());
    let kind = |t: &str| unit_with(&d, t).kind;
    assert_eq!(kind("第一章　编码"), UnitKind::Heading { level: 1 });
    assert_eq!(kind("一节"), UnitKind::Heading { level: 2 });
    assert_eq!(kind("第一项"), UnitKind::ListItem);
    assert_eq!(kind("引用的一句话"), UnitKind::Quote);
    assert_eq!(kind("价格表"), UnitKind::Table);
    let code = unit_with(&d, "fn main");
    assert_eq!(code.kind, UnitKind::Code);
    assert_eq!(code.text, "fn main() {\n    println!(\"hi\");\n}");
    assert_eq!(unit_with(&d, "价格表").text, "价格表\n年份\t价格\n1202\t12");
    // HTML 线索：脚注的语义、外层元素
    let foot = unit_with(&d, "就地的脚注");
    let h = foot.html.as_ref().unwrap();
    assert_eq!(h.semantics, ["chapter", "footnote"]);
    assert_eq!(h.ancestors, ["body", "section", "aside"]);
    let note = unit_with(&d, "第一条注释");
    assert_eq!(note.kind, UnitKind::ListItem);
    assert!(
        note.html
            .as_ref()
            .unwrap()
            .semantics
            .contains(&"endnote".to_string())
    );
    assert_eq!(epub_loc(note).2, "注释");
}

#[test]
fn drm_damaged_and_obfuscated_fonts() {
    let d = read("font-obfuscation.epub");
    assert_eq!(texts(&d), ["混淆了字体的书照样能读。"]);
    assert!(d.meta.warnings.is_empty());
    for (name, kind) in [
        ("encrypted.epub", "drm"),
        ("broken.epub", "damaged"),
        ("no-container.epub", "damaged"),
        ("empty-spine.epub", "damaged"),
    ] {
        let s = get(name);
        let e = engine_txt::from_bytes(&s.bytes, Some(name), &Options::default()).unwrap_err();
        assert_eq!(e.kind(), kind, "{name}");
    }
    assert_eq!(Error::Drm.to_string(), "这本 EPUB 有版权保护，读不了。");
    // 没有 mimetype 照读
    let bare = engine_txt::from_bytes(
        &epub::without_mimetype(),
        Some("bare.epub"),
        &Options::default(),
    )
    .unwrap();
    assert_eq!(texts(&bare), ["压缩包里没有 mimetype 也照读。"]);
}

/// 一本正文很大、压缩得很小的书（压缩炸弹的样子）。
fn bomb(size: usize) -> Vec<u8> {
    use std::io::Write;
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let deflate = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    let file = |w: &mut zip::ZipWriter<_>, name: &str, body: &[u8]| {
        w.start_file(name, deflate).unwrap();
        w.write_all(body).unwrap();
    };
    file(
        &mut w,
        "META-INF/container.xml",
        br#"<container><rootfiles><rootfile full-path="c.opf"/></rootfiles></container>"#,
    );
    file(&mut w, "c.opf", br#"<package><manifest><item id="a" href="a.xhtml" media-type="application/xhtml+xml"/></manifest><spine><itemref idref="a"/></spine></package>"#);
    let mut body = b"<html><body><p>".to_vec();
    body.resize(size, b'a');
    body.extend_from_slice(b"</p></body></html>");
    file(&mut w, "a.xhtml", &body);
    w.finish().unwrap().into_inner()
}

#[test]
fn decompression_is_limited() {
    let bytes = bomb(3 * 1024 * 1024);
    assert!(bytes.len() < 64 * 1024, "压得很小：{}", bytes.len());
    let small = Options {
        max_bytes: 1024 * 1024,
        ..Options::default()
    };
    assert_eq!(
        engine_txt::from_bytes(&bytes, Some("bomb.epub"), &small).unwrap_err(),
        Error::TooLarge { limit: 1024 * 1024 }
    );
    let d = engine_txt::from_bytes(&bytes, Some("bomb.epub"), &Options::default()).unwrap();
    assert!(d.units[0].text.len() > 3_000_000);
    assert_eq!(engine_txt::ENTRY_MAX, 64 * 1024 * 1024);
}

#[test]
fn cancel_stops_reading() {
    let opts = Options::default();
    opts.cancel.cancel();
    let s = get("wealth-en-epub3.epub");
    assert_eq!(
        engine_txt::from_bytes(&s.bytes, Some(s.name), &opts).unwrap_err(),
        Error::Cancelled
    );
}

#[test]
fn apple_books_folder_reads_like_the_zip() {
    let s = get("ncx-pagelist.epub");
    let dir = std::env::temp_dir().join(format!("engine-txt-folder-{}.epub", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    let mut z = archive(&s.bytes);
    z.extract(&dir).unwrap();
    let folder = engine_txt::open(&dir, &Options::default()).unwrap();
    let zipped = read("ncx-pagelist.epub");
    assert_eq!(texts(&folder), texts(&zipped));
    assert_eq!(folder.outline, zipped.outline);
    assert_eq!(folder.meta.warnings, zipped.meta.warnings);
    assert!(folder.meta.bytes > 0);
    // 别的文件夹照旧不是文字
    let plain = dir.join("OEBPS");
    assert_eq!(
        engine_txt::open(&plain, &Options::default()).unwrap_err(),
        Error::NotText
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn find_narrows_to_the_page_inside_a_paragraph() {
    let d = read("ncx-pagelist.epub");
    let f = engine_txt::find(&d, &Query::new("老李在桥头卖茶"), None, &Cancel::new()).unwrap();
    assert_eq!(f.hits.len(), 1);
    assert_eq!(
        f.hits[0].location.label(),
        "第二章 石桥 › 一、桥上，第 1 段，第 4 页"
    );
    let f = engine_txt::find(&d, &Query::new("桥下有人"), None, &Cancel::new()).unwrap();
    assert_eq!(
        f.hits[0].location.label(),
        "第二章 石桥 › 一、桥上，第 1 段，第 3 页"
    );
    // 简体找繁体之类的归一化照旧
    let f = engine_txt::find(&d, &Query::new("鎮上的人"), None, &Cancel::new()).unwrap();
    assert_eq!(f.hits[0].location.label(), "第一章 河水，第 2 段，第 3 页");
}

#[test]
fn pages_span_needs_an_epub_with_a_page_list() {
    let span = engine_txt::Span::pages("1-2").unwrap();
    let zh = read("wealth-zh-epub2.epub");
    assert_eq!(
        zh.select(&span).unwrap_err(),
        Error::BadRange("这本书没有纸书页码，用 section".into())
    );
    let md = engine_txt::from_bytes(b"# a\n", Some("a.md"), &Options::default()).unwrap();
    assert_eq!(md.select(&span).unwrap_err().kind(), "bad_range");
}

// ---------- Phase 4：按目录、按页读和找，接着读 ----------

mod common;
use common::{marks, page_text, plain, read_all};
use engine_txt::Span;

#[test]
fn sections_by_number_and_path() {
    let d = read("wealth-en-epub3.epub");
    let r = d.select(&Span::section("3.2")).unwrap();
    for s in [
        "CHAPTER II",
        "Book One › CHAPTER II",
        "book one > chapter ii",
    ] {
        assert_eq!(d.select(&Span::section(s)).unwrap(), r, "{s}");
    }
    let (c1, c3) = (
        d.select(&Span::section("3.1")).unwrap(),
        d.select(&Span::section("3.3")).unwrap(),
    );
    assert_eq!(
        (c1.end, r.end),
        (r.start, c3.start),
        "一节到下一个同级的为止"
    );
    let book = d.select(&Span::section("3")).unwrap();
    assert!(
        book.start <= c1.start && book.end == c3.end,
        "上一级含下面的小节"
    );
    // 每一节都只在自己的章里
    for i in r.clone() {
        assert!(epub_loc(&d.units[i]).2.ends_with("CHAPTER II"));
    }
    let e = d.read(Some(&Span::section("3.2")), 100_000).unwrap();
    assert!(
        e.text
            .starts_with("〔Book One › CHAPTER II〕\n\n〔第 114 页〕\n## CHAPTER II\n\n### OF THE PRINCIPLE WHICH GIVES OCCASION TO THE DIVISION OF LABOUR.\n\n〔第 1 段，第 114 页〕\nTHIS division"),
        "{}",
        &e.text[..200]
    );
    assert!(e.next.is_none());
    // 三章分开读，合起来是整篇去掉篇名
    let parts: String = ["3.1", "3.2", "3.3"]
        .iter()
        .map(|s| read_all(&d, Some(Span::section(s)), 100_000).0)
        .collect();
    let whole = read_all(&d, Some(Span::section("3")), 100_000).0;
    assert!(whole.starts_with("BOOKIOFTHECAUSES") && whole.ends_with(&parts));
    assert_eq!(read_all(&d, Some(Span::section("3")), 50).0, whole);
    // 中文目录：章名是粗体的 <p>
    let zh = read("wealth-zh-epub2.epub");
    let e = zh.read(Some(&Span::section("第二章")), 100_000).unwrap();
    assert!(e.text.starts_with("〔第一编"), "{}", e.text);
    assert!(!e.text.contains("第三章 论分工受市场范围的限制"));
    assert_eq!(
        zh.select(&Span::section("第二章")).unwrap(),
        zh.select(&Span::section("第二章 论分工的原由")).unwrap()
    );
    // 「CHAPTER I」只找「CHAPTER I」，不找「CHAPTER II」
    assert_eq!(
        d.select(&Span::section("CHAPTER I")).unwrap(),
        d.select(&Span::section("3.1")).unwrap()
    );
    // 出错
    let err = d.select(&Span::section("9")).unwrap_err();
    assert_eq!(err.kind(), "bad_range");
    assert!(err.to_string().contains("目录里没有「9」"), "{err}");
    let err = d.select(&Span::lines("1-3").unwrap()).unwrap_err();
    assert!(err.to_string().contains("EPUB 没有行号"), "{err}");
    assert!(err.to_string().contains("页码从 101 到 127"), "{err}");
}

#[test]
fn pages_start_and_end_at_page_breaks() {
    let d = read("wealth-en-epub3.epub");
    for (first, last) in [
        ("101", "101"),
        ("102", "103"),
        ("114", "119"),
        ("127", "127"),
    ] {
        let span = Span::pages(&format!("{first}-{last}")).unwrap();
        let want = page_text(&d, first, last);
        assert!(!want.is_empty());
        for max in [100_000, 300, 7] {
            assert_eq!(
                read_all(&d, Some(span.clone()), max).0,
                want,
                "{first}-{last} max={max}"
            );
        }
    }
    // 从段中间起：标出第几个字起、哪一页
    let e = d.read(Some(&Span::pages("102").unwrap()), 100_000).unwrap();
    assert!(
        e.text
            .starts_with("〔Book One › CHAPTER I〕\n\n〔第 3 段，第 32 字起，第 102 页〕\n"),
        "{}",
        &e.text[..120]
    );
    // 跨页的段：段中间插分页标记
    let e = d
        .read(Some(&Span::pages("102-103").unwrap()), 100_000)
        .unwrap();
    assert!(e.text.contains("〔第 103 页〕"));
    // 一页一页读，合起来不重不漏
    for name in [
        "wealth-en-epub3.epub",
        "wealth-en-epub2-split.epub",
        "ncx-pagelist.epub",
        "anchors.epub",
    ] {
        let d = read(name);
        let m = marks(&d);
        let pages: Vec<String> = m.iter().map(|x| x.2.clone()).collect();
        let each: String = pages
            .iter()
            .map(|p| read_all(&d, Some(Span::pages(p).unwrap()), 50).0)
            .collect();
        assert_eq!(
            each,
            page_text(&d, &pages[0], pages.last().unwrap()),
            "{name}"
        );
        // 读到最后
        let open = Span::pages(&format!("{}-", pages[0])).unwrap();
        assert_eq!(
            read_all(&d, Some(open), 100_000).0,
            page_text(&d, &pages[0], pages.last().unwrap()),
            "{name}"
        );
    }
}

#[test]
fn page_errors_say_what_pages_there_are() {
    let d = read("wealth-en-epub3.epub");
    let err = d.select(&Span::pages("999").unwrap()).unwrap_err();
    assert_eq!(
        err.to_string(),
        "没有这一段：没有第 999 页；这本书的页码从 101 到 127，一共 27 页。"
    );
    let err = d.select(&Span::pages("110-105").unwrap()).unwrap_err();
    assert!(
        err.to_string().contains("第 105 页在第 110 页前面"),
        "{err}"
    );
    // 页码不分大小写（anchors.epub 有罗马数字页 iv）
    let a = read("anchors.epub");
    assert_eq!(
        a.select(&Span::pages("IV").unwrap()).unwrap(),
        a.select(&Span::pages("iv").unwrap()).unwrap()
    );
}

#[test]
fn resume_points_round_trip() {
    let pages = Span::pages("102").unwrap();
    let r = Span::resume("4:5", Some(pages.clone())).unwrap();
    assert_eq!(
        serde_json::to_value(&r).unwrap(),
        serde_json::json!({ "pages": "102", "from": "4:5" })
    );
    assert_eq!(
        serde_json::to_value(r.clone().from_column(814)).unwrap(),
        serde_json::json!({ "pages": "102", "from": "4:5", "column": 814 })
    );
    assert_eq!(
        serde_json::to_value(Span::resume(" 3:12 ", None).unwrap()).unwrap(),
        serde_json::json!({ "from": "3:12" })
    );
    for bad in ["0:1", "3:0", "a:b", "3", ""] {
        assert_eq!(
            Span::resume(bad, None).unwrap_err().kind(),
            "bad_range",
            "{bad}"
        );
    }
    assert!(Span::resume("1:1", Some(r)).is_err(), "不能套着接着读");
    let d = read("wealth-en-epub3.epub");
    // 不在范围里
    let out = Span::resume("1:1", Some(Span::pages("114").unwrap())).unwrap();
    assert_eq!(d.select(&out).unwrap_err().kind(), "bad_range");
    // 没有这一块
    assert!(d.select(&Span::resume("4:999", None).unwrap()).is_err());
    // 别的格式不用 from
    let md = engine_txt::from_bytes(b"# a\n\nb\n", Some("a.md"), &Options::default()).unwrap();
    assert_eq!(
        md.select(&Span::resume("1:1", None).unwrap())
            .unwrap_err()
            .kind(),
        "bad_range"
    );
    // 整本书顺着 next 读到底：每个字一次
    let all: String = d.units.iter().map(|u| plain(&u.text)).collect();
    let (got, rounds) = read_all(&d, None, 2000);
    assert_eq!(got, all);
    assert!(rounds > 10);
}

#[test]
fn find_within_pages_and_sections() {
    let d = read("wealth-en-epub3.epub");
    // 段中间换页处：前后各取一截去找，页码各是各的
    let (i, at, page) = marks(&d).into_iter().find(|m| m.1 > 20).unwrap();
    let t = &d.units[i].text;
    let after: String = t[at..].chars().take(15).collect();
    let before: String = t[..at]
        .chars()
        .rev()
        .take(15)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect();
    let prev = marks(&d)
        .into_iter()
        .take_while(|m| (m.0, m.1) < (i, at))
        .last()
        .unwrap()
        .2;
    let hit_page = |q: &str, span: Option<&Span>| -> Vec<String> {
        engine_txt::find(&d, &Query::new(q), span, &Cancel::new())
            .unwrap()
            .hits
            .iter()
            .map(|h| match &h.location {
                Loc::Epub { page, .. } => page.clone().unwrap_or_default(),
                _ => String::new(),
            })
            .collect()
    };
    assert_eq!(hit_page(&after, None), vec![page.clone()], "{after}");
    assert_eq!(hit_page(&before, None), vec![prev.clone()], "{before}");
    // 只在这一页里找：前一页的那截找不到
    let this = Span::pages(&page).unwrap();
    assert_eq!(hit_page(&after, Some(&this)), vec![page.clone()]);
    assert!(hit_page(&before, Some(&this)).is_empty());
    assert_eq!(
        hit_page(&before, Some(&Span::pages(&prev).unwrap())),
        vec![prev]
    );
    // 按章找
    let f = engine_txt::find(
        &d,
        &Query::new("pin"),
        Some(&Span::section("3.2")),
        &Cancel::new(),
    )
    .unwrap();
    for h in &f.hits {
        assert!(
            h.location.label().contains("CHAPTER II"),
            "{}",
            h.location.label()
        );
    }
    let all = engine_txt::find(&d, &Query::new("pin"), None, &Cancel::new()).unwrap();
    assert!(all.total > f.total);
}

/// 压缩包里换掉几个文件（别的照搬）。
fn replace_entries(epub: &[u8], with: &[(&str, &[u8])]) -> Vec<u8> {
    use std::io::{Read, Write};
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(epub)).unwrap();
    let names: Vec<String> = zip
        .file_names()
        .filter_map(|n| n.ok().map(|n| n.to_string()))
        .collect();
    let mut out = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let opts =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    for name in names {
        let mut body = vec![];
        zip.by_name(&name).unwrap().read_to_end(&mut body).unwrap();
        if let Some((_, b)) = with.iter().find(|(n, _)| *n == name) {
            body = b.to_vec();
        }
        out.start_file(name.as_str(), opts).unwrap();
        out.write_all(&body).unwrap();
    }
    out.finish().unwrap().into_inner()
}

#[test]
fn drm_in_its_several_shapes() {
    let all = samples::generate();
    let get = |n: &str| all.iter().find(|s| s.name == n).unwrap().bytes.clone();
    let read = |b: &[u8]| engine_txt::from_bytes(b, Some("a.epub"), &Options::default());
    for n in [
        "encrypted.epub",
        "drm-readium-lcp.epub",
        "drm-apple-fairplay.epub",
        "drm-kobo.epub",
    ] {
        assert_eq!(read(&get(n)).unwrap_err(), engine_txt::Error::Drm, "{n}");
    }
    // 只凭 encryption.xml 也认：正文换成明文，LCP 写的百分号编码的中文文件名照样对得上
    let plain = "<?xml version=\"1.0\"?><html xmlns=\"http://www.w3.org/1999/xhtml\"><body><p>明文</p></body></html>";
    let lcp = replace_entries(
        &get("drm-readium-lcp.epub"),
        &[
            ("OEBPS/第一章 河.xhtml", plain.as_bytes()),
            ("OEBPS/第二章 山.xhtml", plain.as_bytes()),
        ],
    );
    assert_eq!(read(&lcp).unwrap_err(), engine_txt::Error::Drm);
    // Kobo 那样没有 encryption.xml 的，正文换成明文就照读（是看正文认出来的）
    let kobo = replace_entries(
        &get("drm-kobo.epub"),
        &[
            ("OEBPS/c1.xhtml", plain.as_bytes()),
            ("OEBPS/c2.xhtml", plain.as_bytes()),
        ],
    );
    assert_eq!(read(&kobo).unwrap().units.len(), 2);
    // 只加密了图片：照读，记一句
    let d = read(&get("encrypted-images.epub")).unwrap();
    assert!(d.units.iter().any(|u| u.text.contains("正文没加密")));
    assert_eq!(d.meta.warnings, ["有 1 个文件（图片之类）加了密，跳过。"]);
    // 对照：Apple 的显示设置、iTunesMetadata、calibre 书签加混淆字体，不是版权保护
    let d = read(&get("apple-fonts.epub")).unwrap();
    assert!(d.units.iter().any(|u| u.text.contains("照样能读")));
    assert!(d.meta.warnings.is_empty(), "{:?}", d.meta.warnings);
}

/// v0.4.0：一本有图、有几个标识、有注释、段落跨页的小书。
fn pictured() -> Vec<u8> {
    use std::io::Write;
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let opt = zip::write::SimpleFileOptions::default();
    let mut file = |name: &str, body: &[u8]| {
        w.start_file(name, opt).unwrap();
        w.write_all(body).unwrap();
    };
    file(
        "META-INF/container.xml",
        br#"<container><rootfiles><rootfile full-path="OEBPS/c.opf"/></rootfiles></container>"#,
    );
    file(
        "OEBPS/c.opf",
        r#"<package unique-identifier="uid"><metadata><dc:title>图</dc:title><dc:identifier id="uid">urn:uuid:1234</dc:identifier><dc:identifier>9787224094282</dc:identifier></metadata>
           <manifest><item id="a" href="text/a.xhtml" media-type="application/xhtml+xml"/><item id="n" href="text/notes.xhtml" media-type="application/xhtml+xml"/><item id="p" href="img/pin.png" media-type="image/png"/></manifest>
           <spine><itemref idref="a"/><itemref idref="n"/></spine></package>"#
            .as_bytes(),
    );
    file(
        "OEBPS/text/a.xhtml",
        r#"<html><body>
           <p>别针工厂<a epub:type="noteref" href="notes.xhtml#n1">1</a>分十八道工序，<span epub:type="pagebreak" title="12"/>十个人一天四万八千枚。</p>
           <div><img src="../img/pin.png" alt="别针工厂的示意图"/></div>
           <p class="caption">图 1 别针工厂</p>
           <p>行内的<img src="../img/Pin.PNG" alt="※"/>小图。</p>
           </body></html>"#
            .as_bytes(),
    );
    file("OEBPS/text/notes.xhtml", r#"<html><body><aside id="n1" epub:type="footnote"><p>1. 见第一章。</p></aside></body></html>"#.as_bytes());
    file("OEBPS/img/pin.png", b"\x89PNG fake bytes");
    w.finish().unwrap().into_inner()
}

#[test]
fn pictures_identifiers_page_spans_and_note_targets() {
    let bytes = pictured();
    let d = engine_txt::from_bytes(&bytes, Some("图.epub"), &Options::default()).unwrap();
    // 全部标识：unique-identifier 指的那个，和别的（ISBN）
    assert_eq!(d.meta.identifier.as_deref(), Some("urn:uuid:1234"));
    assert_eq!(d.meta.identifiers, ["urn:uuid:1234", "9787224094282"]);
    // 段落跨页
    let first = &d.units[0];
    assert_eq!(
        first.page_span().as_deref(),
        Some("12"),
        "{:?} {:?}",
        first.loc,
        first.breaks
    );
    // 只有图的块：图记在下一块（图注）的开头；行内的图记在那个位置，很短的 alt 照旧当字
    let caption = d.units.iter().find(|u| u.text.starts_with("图 1")).unwrap();
    assert_eq!(caption.images.len(), 1);
    assert_eq!(
        (
            caption.images[0].at,
            caption.images[0].src.as_str(),
            caption.images[0].alt.as_str()
        ),
        (0, "OEBPS/img/pin.png", "别针工厂的示意图")
    );
    let inline = d
        .units
        .iter()
        .find(|u| u.text.starts_with("行内的"))
        .unwrap();
    assert_eq!(inline.text, "行内的※小图。");
    assert_eq!(
        (inline.images[0].at, inline.images[0].src.as_str()),
        ("行内的".len(), "OEBPS/img/Pin.PNG")
    );
    // 按路径取图的字节，大小写对不上也找得到；没有的报找不到
    assert_eq!(
        engine_txt::epub_entry(&bytes, "OEBPS/img/pin.png").unwrap(),
        b"\x89PNG fake bytes"
    );
    assert_eq!(
        engine_txt::epub_entry(&bytes, &inline.images[0].src).unwrap(),
        b"\x89PNG fake bytes"
    );
    assert!(engine_txt::epub_entry(&bytes, "OEBPS/img/none.png").is_err());
    // 注释配对：引用指的是注释那一段（id 记在 aside 上、落在空块时往后取有字的）
    let r = &first.noterefs[0];
    let to = d.note_target(r).expect("找得到注释");
    assert_eq!(d.units[to].text, "1. 见第一章。");
    assert_eq!(
        d.note_target(&engine_txt::NoteRef {
            at: 0,
            marker: "9".into(),
            target: "OEBPS/text/notes.xhtml#none".into()
        }),
        None
    );
}

#[test]
fn page_spans_cover_breaks_inside_a_paragraph() {
    let s = get("ncx-pagelist.epub");
    let d = engine_txt::from_bytes(&s.bytes, Some(s.name), &Options::default()).unwrap();
    let spanning = d
        .units
        .iter()
        .find(|u| u.breaks.iter().any(|b| b.at > 0))
        .expect("样本里有段中间的分页");
    let span = spanning.page_span().unwrap();
    assert!(span.contains('–'), "{span}");
    assert!(span.ends_with(&spanning.breaks.last().unwrap().page));
}
