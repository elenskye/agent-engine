//! 图片：`word_outline` 列出图片、`word_image` 换、插、删（`docs/decisions.md`「表格、图片、题注」）。
//! 样本是 `samples::build_image_doc`（`v11-images.docx`），新图在 `samples/images/`。
//! 核对拦不拦得住改坏的包，在 `src/images/edit.rs` 的单元测试里。

#![cfg(feature = "samples")]

use std::collections::BTreeMap;

use engine_word::images::{self, Fit, ImageApplied, ImageOp, OpKind};
use engine_word::read::Container;
use engine_word::{Document, Error, ReadOptions, samples};
use serde_json::json;

mod common;
use common::call;

fn doc() -> Document {
    Document::open(&samples::build_image_doc().write().unwrap()).unwrap()
}

fn media() -> BTreeMap<String, Vec<u8>> {
    samples::sample_images()
        .into_iter()
        .map(|(n, b)| (n.to_string(), b))
        .collect()
}

fn op(kind: OpKind) -> ImageOp {
    ImageOp {
        op: Some(kind),
        ..ImageOp::default()
    }
}

fn replace(index: usize, src: &str) -> ImageOp {
    ImageOp {
        index: Some(index),
        src: Some(src.into()),
        ..op(OpKind::Replace)
    }
}

fn insert(para: usize, starts: &str, src: &str) -> ImageOp {
    ImageOp {
        para: Some(para),
        starts_with: Some(starts.into()),
        src: Some(src.into()),
        ..op(OpKind::Insert)
    }
}

fn delete(index: usize) -> ImageOp {
    ImageOp {
        index: Some(index),
        ..op(OpKind::Delete)
    }
}

fn run(ops: &[ImageOp]) -> ImageApplied {
    images::apply(&doc(), ops, &media()).unwrap()
}

fn listed(bytes: &[u8]) -> Vec<images::Image> {
    images::list(&Document::open(bytes).unwrap())
        .unwrap()
        .images
}

/// 正文每段的纯文字（段号从 1 起，下标 0 空着）
fn plains(bytes: &[u8]) -> Vec<String> {
    let r = Document::open(bytes)
        .unwrap()
        .read(&ReadOptions::ALL)
        .unwrap();
    std::iter::once(String::new())
        .chain(r.paras.iter().map(|p| p.plain.clone()))
        .collect()
}

fn main_xml(bytes: &[u8]) -> String {
    Document::open(bytes)
        .unwrap()
        .package()
        .get_str("word/document.xml")
        .unwrap()
}

/// 把文档写进临时目录，交回路径
fn file(name: &str, bytes: &[u8]) -> String {
    let dir = std::env::temp_dir().join(format!("engine-word-images-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join(name);
    std::fs::write(&path, bytes).unwrap();
    path.to_string_lossy().to_string()
}

#[test]
fn sample_image_files_match_the_generator() {
    for (name, bytes) in samples::sample_images() {
        let path = format!("samples/images/{name}");
        if std::env::var_os("WORD_WRITE_SAMPLE_IMAGES").is_some() {
            std::fs::create_dir_all("samples/images").unwrap();
            std::fs::write(&path, &bytes).unwrap();
        }
        assert_eq!(std::fs::read(&path).unwrap(), bytes, "{path}");
    }
}

#[test]
fn headers_of_png_jpeg_gif() {
    let probe =
        |name: &str| images::probe(&std::fs::read(format!("samples/images/{name}")).unwrap());
    let p = probe("wide.png");
    assert_eq!((p.format, p.pixels, p.dpi), ("png", Some((320, 120)), None));
    let p = probe("tall-300dpi.png");
    assert_eq!(p.pixels, Some((90, 160)));
    assert!(
        p.dpi
            .is_some_and(|(x, y)| (x - 300.0).abs() < 0.01 && (y - 300.0).abs() < 0.01)
    );
    let p = probe("photo.jpg");
    assert_eq!(
        (p.format, p.pixels, p.dpi),
        ("jpeg", Some((160, 90)), Some((150.0, 150.0)))
    );
    let p = probe("photo-nodpi.jpg");
    assert_eq!((p.format, p.pixels, p.dpi), ("jpeg", Some((160, 90)), None));
    let p = probe("anim.gif");
    assert_eq!((p.format, p.pixels), ("gif", Some((160, 90))));
    assert_eq!(
        images::image_ext(&std::fs::read("samples/images/vector.svg").unwrap()),
        None
    );
}

#[test]
fn lists_every_kind_of_image() {
    let l = images::list(&doc()).unwrap();
    let got: Vec<(usize, &str, &str, f64, f64)> = l
        .images
        .iter()
        .map(|i| (i.para, i.kind, i.format.as_str(), i.width_cm, i.height_cm))
        .collect();
    assert_eq!(got.len(), 8, "{got:?}");
    let i = &l.images;
    // 1：正文嵌入，和表格、文本框、页眉共用一个媒体部件，下一段是图题
    assert_eq!(
        (i[0].para, i[0].kind, i[0].container.clone()),
        (2, "inline", Container::Body)
    );
    assert_eq!(
        (i[0].width_cm, i[0].height_cm, i[0].pixels),
        (4.0, 2.25, Some([160, 90]))
    );
    assert!(i[0].shared);
    assert_eq!(i[0].alt.as_deref(), Some("示意图"));
    assert_eq!(i[0].caption.as_deref(), Some("图 1 系统结构"));
    // 2：浮动，自己的部件，前一段的图题不算它的
    assert_eq!((i[1].para, i[1].kind, i[1].shared), (4, "floating", false));
    assert_eq!(i[1].caption, None);
    // 3：表格格子
    assert_eq!(
        i[2].container,
        Container::Table {
            table: 1,
            row: 1,
            col: 1
        }
    );
    // 4：GIF，SEQ 图题
    assert_eq!((i[3].para, i[3].caption.as_deref()), (7, Some("图 2 动图")));
    assert!(i[3].format.eq_ignore_ascii_case("gif"));
    // 5：链接的外部图：只列
    assert!(i[4].linked && i[4].part.is_none());
    // 6：JPEG
    assert!(i[5].format.eq_ignore_ascii_case("jpeg"));
    assert_eq!(
        (i[5].width_cm, i[5].caption.as_deref()),
        (5.0, Some("图 3 照片"))
    );
    // 7：文本框里（兼容副本不重复列）；8：页眉
    assert_eq!(
        (i[6].para, i[6].container.clone()),
        (13, Container::TextBox)
    );
    assert!(i[7].label.contains("页眉"), "{}", i[7].label);
    assert_eq!((l.charts, l.smartart, l.objects), (0, 0, 0));
}

#[test]
fn outline_lists_images_and_leaves_other_documents_alone() {
    let path = file("图.docx", &samples::build_image_doc().write().unwrap());
    let o = call("word_outline", json!({ "file": path })).unwrap();
    assert!(o.text.contains("图片（8 张）"), "{}", o.text);
    assert!(
        o.text.contains(
            "- 图片 1 · 第 2 段 · 嵌入 · 4.0×2.2 cm · PNG 160×90 · 和别处共用 · 图 1 系统结构"
        ),
        "{}",
        o.text
    );
    assert!(o.text.contains("链接的外部图"), "{}", o.text);
    assert!(o.text.contains("word_image"), "{}", o.text);
    let imgs = o.data["images"].as_array().unwrap();
    assert_eq!(imgs.len(), 8);
    assert_eq!(imgs[0]["para"], 2);
    assert_eq!(imgs[0]["caption"], "图 1 系统结构");
    assert_eq!(imgs[4]["linked"], true);
    assert_eq!(o.data["charts"], 0);

    // 没有图片的文档：结果里不多出东西
    let (name, pkg) = samples::all()
        .into_iter()
        .find(|(_, p)| {
            images::list(&Document::open(&p.write().unwrap()).unwrap())
                .unwrap()
                .images
                .is_empty()
        })
        .expect("有一份没有图片的样本");
    let path = file(&format!("{name}.docx"), &pkg.write().unwrap());
    let o = call("word_outline", json!({ "file": path })).unwrap();
    assert!(o.data.get("images").is_none());
    assert!(o.data.get("charts").is_none());
    assert!(!o.text.contains("图片（"), "{}", o.text);
    assert!(!o.text.contains("word_image"), "{}", o.text);
}

#[test]
fn replace_fits_box_width_or_original() {
    // box：套进原来 4.0×2.25 的框，宽的图按宽缩
    let a = run(&[replace(1, "wide.png")]);
    assert_eq!(a.changed.len(), 1, "{:?}", a.rejected);
    let c = &a.changed[0];
    assert_eq!(
        (c.index, c.width_cm, c.height_cm),
        (1, Some(4.0), Some(1.5))
    );
    assert!(
        c.label
            .contains("图片 1（第 2 段）换成了 wide.png（4.0×1.5 cm）"),
        "{}",
        c.label
    );
    let after = listed(&a.bytes);
    assert_eq!(after.len(), 8);
    assert_eq!(
        (after[0].width_cm, after[0].height_cm, after[0].pixels),
        (4.0, 1.5, Some([320, 120]))
    );
    let pkg = Document::open(&a.bytes).unwrap().into_package();
    assert_eq!(
        pkg.get(after[0].part.as_deref().unwrap()),
        Some(media()["wide.png"].as_slice())
    );
    // 共用的另外几张没变，老部件还在
    let before = listed(&samples::build_image_doc().write().unwrap());
    for k in [2, 6, 7] {
        assert_eq!(after[k].part, before[k].part);
        assert_eq!(after[k].width_cm, before[k].width_cm);
    }
    assert!(pkg.get(before[0].part.as_deref().unwrap()).is_some());
    assert!(!after[0].shared);

    // width：宽照 width_cm，高照比例
    let mut o = replace(1, "tall-300dpi.png");
    o.fit = Some(Fit::Width);
    o.width_cm = Some(4.0);
    let a = run(&[o]);
    let c = &a.changed[0];
    assert_eq!((c.width_cm, c.height_cm), (Some(4.0), Some(7.11)));
    // original：照图自己的 DPI（300）
    let mut o = replace(1, "tall-300dpi.png");
    o.fit = Some(Fit::Original);
    let c = &run(&[o]).changed[0];
    assert_eq!((c.width_cm, c.height_cm), (Some(0.76), Some(1.35)));
    // width_cm 给了就照它
    let mut o = replace(6, "photo.jpg");
    o.width_cm = Some(3.0);
    let a = run(&[o]);
    let c = &a.changed[0];
    assert_eq!((c.width_cm, c.height_cm), (Some(3.0), Some(1.69)));
    let after = listed(&a.bytes);
    assert!(after[5].format.eq_ignore_ascii_case("jpeg"));
    assert_eq!(after[5].caption.as_deref(), Some("图 3 照片"));
}

#[test]
fn replace_alt_and_prune_the_old_part() {
    let before = listed(&samples::build_image_doc().write().unwrap());
    let old = before[1].part.clone().unwrap();
    let mut o = replace(2, "anim.gif");
    o.alt = Some("新的动图".into());
    let a = run(&[o]);
    let after = listed(&a.bytes);
    assert_eq!(after[1].kind, "floating");
    assert_eq!(after[1].alt.as_deref(), Some("新的动图"));
    assert!(after[1].format.eq_ignore_ascii_case("gif"));
    let pkg = Document::open(&a.bytes).unwrap().into_package();
    assert!(pkg.get(&old).is_none(), "没人用的 {old} 要删掉");
    assert!(a.parts.contains(&old), "{:?}", a.parts);
    // 原来的裁剪去掉了，提醒
    assert!(
        a.warnings.iter().any(|w| w.contains("裁剪")),
        "{:?}",
        a.warnings
    );
    // 别的段原样
    assert_eq!(
        plains(&a.bytes),
        plains(&samples::build_image_doc().write().unwrap())
    );
}

#[test]
fn insert_with_a_seq_caption_in_the_middle_renumbers_the_rest() {
    // 样本的三个图题都换成 SEQ 域，再在第 2 段（浮动图那段）后面插带图题的图
    let mut pkg = samples::build_image_doc();
    let xml = pkg.get_str("word/document.xml").unwrap();
    let seq = |n: u32, title: &str| {
        format!(
            r#"<w:r><w:t xml:space="preserve">图 </w:t></w:r><w:fldSimple w:instr=" SEQ 图 \* ARABIC "><w:r><w:t>{n}</w:t></w:r></w:fldSimple><w:r><w:t xml:space="preserve"> {title}</w:t></w:r>"#
        )
    };
    let plain = |s: &str| format!(r#"<w:r><w:t xml:space="preserve">{s}</w:t></w:r>"#);
    assert!(xml.contains(&plain("图 1 系统结构")));
    let xml = xml
        .replace(&plain("图 1 系统结构"), &seq(1, "系统结构"))
        .replace(&plain("图 3 照片"), &seq(3, "照片"));
    pkg.set("word/document.xml", xml.into_bytes());
    let d = Document::open(&pkg.write().unwrap()).unwrap();
    let mut o = insert(4, "正文里有", "tall-300dpi.png");
    o.caption = Some("新图".into());
    let a = images::apply(&d, &[o], &media()).unwrap();
    assert_eq!(a.changed.len(), 1, "{:?}", a.rejected);
    assert_eq!(a.changed[0].caption.as_deref(), Some("图 2 新图"));
    let p = plains(&a.bytes);
    assert!(p.contains(&"图 2 新图".to_string()), "{p:?}");
    assert!(p.contains(&"图 3 动图".to_string()), "{p:?}");
    assert!(p.contains(&"图 4 照片".to_string()), "{p:?}");
    assert_eq!(a.fields.len(), 2, "{:?}", a.fields);
    assert!(
        a.warnings
            .iter()
            .any(|w| w.starts_with("后面的编号和引用都已改好")),
        "{:?}",
        a.warnings
    );
    assert!(
        !a.warnings.iter().any(|w| w.contains("F9")),
        "{:?}",
        a.warnings
    );
    // 删掉新图（连图题），后面的编号回来
    let d2 = Document::open(&a.bytes).unwrap();
    let new_index = listed(&a.bytes)
        .iter()
        .find(|i| i.caption.as_deref() == Some("图 2 新图"))
        .unwrap()
        .index;
    let b = images::apply(&d2, &[delete(new_index)], &media()).unwrap();
    let p = plains(&b.bytes);
    assert!(p.contains(&"图 2 动图".to_string()), "{p:?}");
    assert!(p.contains(&"图 3 照片".to_string()), "{p:?}");
}

#[test]
fn insert_with_caption_at_the_end() {
    let mut o = insert(15, "结尾", "tall-300dpi.png");
    o.caption = Some("竖的示意图".into());
    let a = run(&[o]);
    assert_eq!(a.changed.len(), 1, "{:?}", a.rejected);
    let c = &a.changed[0];
    assert_eq!(c.index, 8);
    assert_eq!(c.caption.as_deref(), Some("图 4 竖的示意图"));
    let after = listed(&a.bytes);
    assert_eq!(after.len(), 9);
    assert_eq!((after[7].para, after[7].kind), (16, "inline"));
    assert_eq!((after[7].width_cm, after[7].height_cm), (0.76, 1.35));
    assert_eq!(after[7].caption.as_deref(), Some("图 4 竖的示意图"));
    let p = plains(&a.bytes);
    assert_eq!(p.len(), 18);
    assert_eq!(p[15], "结尾的一段。");
    assert_eq!(p[17], "图 4 竖的示意图");
    // 新图的 docPr id 和原有的都不重（文本框的兼容副本本来就和正本同号）
    let ids = |xml: &str| -> Vec<String> {
        xml.split("docPr id=\"")
            .skip(1)
            .map(|s| s.split('"').next().unwrap().to_string())
            .collect()
    };
    let (new, old) = (
        ids(&main_xml(&a.bytes)),
        ids(&main_xml(&samples::build_image_doc().write().unwrap())),
    );
    assert_eq!(new.len(), old.len() + 1);
    assert_eq!(
        new.iter().filter(|i| !old.contains(i)).count(),
        1,
        "{new:?}"
    );
}

#[test]
fn insert_without_caption_shifts_the_rest() {
    let a = run(&[insert(1, "第一章", "wide.png")]);
    let c = &a.changed[0];
    assert_eq!(c.index, 1);
    assert_eq!(c.caption, None);
    assert_eq!(a.shifts.len(), 1);
    assert_eq!((a.shifts[0].after, a.shifts[0].by), (1, 1));
    let after = listed(&a.bytes);
    assert_eq!(after.len(), 9);
    assert_eq!(
        (after[0].para, after[0].width_cm, after[0].height_cm),
        (2, 8.47, 3.18)
    );
    assert_eq!(
        (after[1].para, after[1].caption.as_deref()),
        (3, Some("图 1 系统结构"))
    );
    // 插在只有图片的段后面也行
    let a = run(&[insert(2, "", "photo-nodpi.jpg")]);
    let after = listed(&a.bytes);
    assert_eq!((after[1].para, after[1].width_cm), (3, 4.23));
}

#[test]
fn insert_in_a_cell_and_cap_at_the_text_width() {
    let a = run(&[insert(6, "格子里", "wide.png")]);
    assert_eq!(a.changed.len(), 1, "{:?}", a.rejected);
    let after = listed(&a.bytes);
    assert_eq!(
        after[3].container,
        Container::Table {
            table: 1,
            row: 1,
            col: 2
        }
    );
    assert_eq!(after[3].para, 7);
    // 太宽：缩到版心宽
    let mut o = insert(15, "结尾", "wide.png");
    o.width_cm = Some(50.0);
    let a = run(&[o]);
    assert!(
        a.warnings.iter().any(|w| w.contains("版心")),
        "{:?}",
        a.warnings
    );
    assert!(a.changed[0].width_cm.unwrap() < 20.0);
}

#[test]
fn insert_beside_and_inside_text_boxes() {
    // 12 带着文本框（13 是框里的段，14 是副本）：新图排在副本后面，是第 15 段
    let a = run(&[insert(12, "这一段", "wide.png")]);
    assert_eq!((a.shifts[0].after, a.shifts[0].by), (14, 1));
    // 框里的：正本、副本各多一段
    let a = run(&[insert(13, "", "wide.png")]);
    assert_eq!(a.shifts.len(), 2);
    assert!(
        a.changed[0].label.contains("插了图片 8（"),
        "{}",
        a.changed[0].label
    );
    assert_eq!(a.changed[0].index, 8);
}

#[test]
fn delete_the_whole_paragraph_with_its_caption() {
    let a = run(&[delete(1)]);
    let c = &a.changed[0];
    assert!(
        c.label
            .contains("删了图片 1（第 2 段，连这一段）和图题「图 1 系统结构」"),
        "{}",
        c.label
    );
    let p = plains(&a.bytes);
    assert_eq!(p.len(), 14);
    assert_eq!(p[2], "正文里有一张浮动图，文字绕着它排。");
    assert_eq!(listed(&a.bytes).len(), 7);
    // 不删图题
    let mut o = delete(1);
    o.with_caption = Some(false);
    let a = run(&[o]);
    let p = plains(&a.bytes);
    assert_eq!(p.len(), 15);
    assert_eq!(p[2], "图 1 系统结构");
}

#[test]
fn delete_keeps_paragraphs_that_must_stay() {
    let before = main_xml(&samples::build_image_doc().write().unwrap());
    // 4：段里有书签，段留着（空段）；SEQ 图题删了，提醒后面的编号
    let a = run(&[delete(4)]);
    let p = plains(&a.bytes);
    assert_eq!(p.len(), 15, "删了图题一段");
    assert_eq!(p[7], "");
    assert_eq!(p[8], "", "原来第 9 段（链接的图）挪上来");
    let xml = main_xml(&a.bytes);
    assert_eq!(
        xml.matches("bookmarkStart").count(),
        before.matches("bookmarkStart").count()
    );
    assert!(!a.warnings.is_empty());
    // 2：浮动图在有字的段里，只删图
    let a = run(&[delete(2)]);
    let p = plains(&a.bytes);
    assert_eq!(p.len(), 16);
    assert_eq!(p[4], "正文里有一张浮动图，文字绕着它排。");
    // 3：格子里唯一的一段，段留着
    let a = run(&[delete(3)]);
    let r = Document::open(&a.bytes)
        .unwrap()
        .read(&ReadOptions::ALL)
        .unwrap();
    assert_eq!(
        r.paras[4].container,
        Container::Table {
            table: 1,
            row: 1,
            col: 1
        }
    );
    // 7、8：文本框里、页眉里的只删图
    let a = run(&[delete(7), delete(8)]);
    assert_eq!(a.changed.len(), 2, "{:?}", a.rejected);
    assert_eq!(listed(&a.bytes).len(), 6);
    assert_eq!(plains(&a.bytes).len(), 16);
}

#[test]
fn bad_images_and_unsupported_targets() {
    let mut m = media();
    m.insert("junk.png".into(), b"not an image at all".to_vec());
    let mut emf = vec![0; 100];
    emf[0] = 1;
    emf[40..44].copy_from_slice(b" EMF");
    m.insert("a/chart.emf".into(), emf);
    let a = images::apply(
        &doc(),
        &[
            replace(1, "a/chart.emf"),
            replace(2, "junk.png"),
            replace(5, "wide.png"),
            replace(6, "photo.jpg"),
        ],
        &m,
    )
    .unwrap();
    let kinds: Vec<(usize, &str)> = a.rejected.iter().map(|r| (r.op, r.kind)).collect();
    assert_eq!(
        kinds,
        [(0, "bad_image"), (1, "bad_image"), (2, "not_editable")]
    );
    assert_eq!(
        a.rejected[0].why,
        "图片「chart.emf」是 EMF，转不了：请先另存成 PNG"
    );
    // 部分成功：剩下那处照做
    assert_eq!(a.changed.len(), 1);
    assert_eq!(a.changed[0].op, 3);
    // 没有这张
    let a = run(&[replace(99, "wide.png")]);
    assert_eq!(a.rejected[0].kind, "bad_range");
}

#[test]
fn clashes_refuse_the_whole_batch() {
    let e = images::apply(&doc(), &[delete(1), replace(1, "wide.png")], &media()).unwrap_err();
    assert!(matches!(e, Error::BadRange(_)), "{e:?}");
    let e = images::apply(&doc(), &[delete(1), insert(2, "", "wide.png")], &media()).unwrap_err();
    assert!(matches!(e, Error::BadRange(_)), "{e:?}");
    // 多写了字段、没写 op 要的字段
    let mut o = delete(1);
    o.src = Some("wide.png".into());
    assert!(images::edit::check(&[o]).is_err());
    assert!(images::edit::check(&[op(OpKind::Replace)]).is_err());
    assert!(images::edit::check(&[]).is_err());
}

#[test]
fn several_captions_are_reported_with_their_final_numbers() {
    // 没有图题的新文档：图题编号是域，插完一起重算
    let made = call(
        "word_create",
        json!({ "markdown": "# 记录\n\n正文一。\n\n正文二。" }),
    )
    .unwrap();
    let engine_core::call::AttachmentContent::Bytes(bytes) = &made.attachments[0].content else {
        panic!("附件应是字节");
    };
    let path = file("记录.docx", bytes);
    let insert = |para: usize, starts_with: &str, caption: &str| {
        json!({ "op": "insert", "para": para, "starts_with": starts_with,
            "src": "samples/images/photo.jpg", "caption": caption })
    };
    let ops = [
        insert(2, "正文一", "甲"),
        insert(2, "正文一", "乙"),
        insert(3, "正文二", "丙"),
    ];
    let o = call("word_image", json!({ "file": path, "ops": ops })).unwrap();
    for (i, want) in ["图 1 甲", "图 2 乙", "图 3 丙"].into_iter().enumerate() {
        assert!(o.text.contains(&format!("图题「{want}」")), "{}", o.text);
        assert_eq!(o.data["changed"][i]["caption"], want);
    }
}

#[test]
fn tool_writes_and_check_only() {
    let path = file("论文.docx", &samples::build_image_doc().write().unwrap());
    let args = json!({
        "file": path,
        "ops": [
            { "op": "replace", "image": 1, "src": "samples/images/wide.png" },
            { "op": "insert", "para": 15, "starts_with": "结尾", "src": "samples/images/photo.jpg", "caption": "照片二" }
        ]
    });
    let o = call("word_image", args.clone()).unwrap();
    assert!(o.text.starts_with("改好了「论文.docx」："), "{}", o.text);
    assert!(
        o.text
            .contains("图片 1（第 2 段）换成了 wide.png（4.0×1.5 cm）"),
        "{}",
        o.text
    );
    assert!(o.text.contains("图题「图 4 照片二」"), "{}", o.text);
    assert_eq!(o.attachments.len(), 1);
    assert_eq!(o.data["changed"].as_array().unwrap().len(), 2);
    assert_eq!(o.data["changed"][1]["index"], 8);

    let mut args = args;
    args["check_only"] = json!(true);
    let o = call("word_image", args).unwrap();
    assert!(o.attachments.is_empty());
    assert_eq!(o.data["check_only"], true);

    let e = call("word_image", json!({ "file": path })).unwrap_err();
    assert_eq!(e.kind, "bad_args");
    let e = call("word_image", json!({ "file": path, "ops": [{ "op": "replace", "image": 1, "src": "samples/spec/thesis-sample.json" }] })).unwrap_err();
    assert_eq!(e.kind, "bad_image");
}

#[test]
fn floating_insert() {
    let mut o = json!({"op":"insert","para":4,"starts_with":"正文里有","src":"tall-300dpi.png"});
    o["float"] =
        json!({"wrap":"square","x_from":"margin","x_cm":-1,"y_from":"paragraph","y_cm":0.5});
    let op: ImageOp = serde_json::from_value(o.clone()).unwrap();
    let xml = main_xml(&run(&[op]).bytes);
    assert!(xml.contains(">-360000<") && xml.contains(">180000<") && xml.contains("wrapSquare"));
    for (mode, ename, layer) in [
        ("top_bottom", "wrapTopAndBottom", "0"),
        ("behind", "wrapNone", "1"),
        ("front", "wrapNone", "0"),
    ] {
        o["float"]["wrap"] = json!(mode);
        let op: ImageOp = serde_json::from_value(o.clone()).unwrap();
        let xml = main_xml(&run(&[op]).bytes);
        assert!(xml.contains(ename) && xml.contains(&format!(r#"behindDoc="{layer}""#)));
    }
    o["caption"] = json!("图题");
    assert!(images::edit::check(&[serde_json::from_value(o).unwrap()]).is_err());
}
