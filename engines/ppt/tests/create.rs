#![cfg(feature = "samples")]
//! 照模板生成：读回来和要写的一样、模板自己的部件不动、示例页不带、错误一次列全。

use engine_core::Cancel;
use engine_ppt::{
    Document, Limits, Open,
    edit::{Created, Refused, Spec, create},
    model::{AutoFit, Element, Frame, Kind, Page, SlotKind, Spacing, SpanKind, TextBody},
    samples, verify,
};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    io::{Cursor, Read, Write},
    sync::OnceLock,
};

type Parts = BTreeMap<String, Vec<u8>>;

fn unpack(bytes: &[u8]) -> Parts {
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    (0..zip.len())
        .map(|i| {
            let mut file = zip.by_index(i).unwrap();
            let mut data = Vec::new();
            let name = file.name().unwrap().into_owned();
            file.read_to_end(&mut data).unwrap();
            (name, data)
        })
        .collect()
}

fn pack(parts: &Parts) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in parts {
        let options = zip::write::SimpleFileOptions::default();
        zip.start_file(name, options).unwrap();
        zip.write_all(data).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

fn change(parts: &mut Parts, part: &str, from: &str, to: &str) {
    let s = String::from_utf8(parts[part].clone()).unwrap();
    assert!(s.contains(from), "{part}：{from}");
    parts.insert(part.into(), s.replacen(from, to, 1).into_bytes());
}

fn sample(name: &str) -> Vec<u8> {
    static SAMPLES: OnceLock<Vec<(String, Vec<u8>)>> = OnceLock::new();
    let all = SAMPLES.get_or_init(engine_image::samples::generate);
    let found = all.iter().find(|(n, _)| n == name);
    found.unwrap_or_else(|| panic!("没有样本 {name}")).1.clone()
}

/// 纯色的真 PNG：现拼一张 BMP 让图片引擎转。
fn png(width: u32, height: u32) -> Vec<u8> {
    let row = (width * 3).next_multiple_of(4);
    let mut b = b"BM".to_vec();
    b.extend((54 + row * height).to_le_bytes());
    b.extend([0, 0, 0, 0, 54, 0, 0, 0, 40, 0, 0, 0]);
    b.extend(width.to_le_bytes());
    b.extend(height.to_le_bytes());
    b.extend([1, 0, 24, 0]);
    b.resize(54 + (row * height) as usize, 0x80);
    b[30..54].fill(0);
    let limits = engine_image::office::OfficeLimits::default();
    let ready = engine_image::office::prepare(&b, "", &limits, &Cancel::new()).unwrap();
    assert_eq!(
        (ready.raster.extension(), ready.raster.width),
        ("png", width)
    );
    ready.raster.bytes
}

fn image(src: &str) -> Result<Vec<u8>, String> {
    Ok(match src {
        "wide.png" => png(400, 100),
        "again.png" => png(400, 100),
        "tall.png" => png(100, 400),
        "logo.gif" => sample("anim.gif"),
        "a.svg" => b"<!DOCTYPE svg [<!ENTITY a SYSTEM 'file:///x'>]><svg xmlns='http://www.w3.org/2000/svg'><text>&a;</text></svg>".to_vec(),
        "a.emf" => {
            let mut b = vec![0; 88];
            b[0] = 1;
            b[4] = 88;
            b[40..44].copy_from_slice(b" EMF");
            b
        }
        "a.pdf" => b"%PDF-1.7\n".to_vec(),
        "a.txt" => b"hello".to_vec(),
        "broken.png" => b"\x89PNG\r\n\x1a\n".to_vec(),
        "huge.png" => {
            let mut b = png(10, 10);
            b.resize(20 * 1024 * 1024 + 1, 0);
            b
        }
        s if s.starts_with("turn") => sample(&format!("oriented-{}.jpg", &s[4..5])),
        _ => return Err("读不了".into()),
    })
}

fn try_make(template: &[u8], pages: Value) -> Result<Created, Refused> {
    let spec: Spec = serde_json::from_value(json!({"name": "稿子.pptx", "pages": pages})).unwrap();
    create(template, &spec, &image, Limits::default(), &Cancel::new())
}

#[track_caller]
fn make(template: &[u8], pages: Value) -> (Created, Document) {
    let made = try_make(template, pages).unwrap_or_else(|e| panic!("{e}"));
    let doc = Document::open(made.bytes.clone(), &Open::default()).unwrap();
    (made, doc)
}

fn named<'a>(page: &'a Page, name: &str) -> &'a Element {
    page.elements
        .iter()
        .find(|e| e.name == name)
        .unwrap_or_else(|| panic!("没有「{name}」"))
}

fn frame(e: &Element) -> Frame {
    e.frame.as_ref().unwrap().value
}

fn text(e: &Element) -> String {
    e.text.as_ref().unwrap().plain()
}

const ALL: &[fn() -> Vec<u8>] = &[
    samples::report,
    samples::masters,
    samples::template,
    samples::wide43,
    samples::groups,
    samples::legacy_comments,
    samples::alternate,
];

/// 每种东西都有的两页；`key` 是正文版式的写法。
fn everything(key: &str) -> Value {
    json!([
        {
            "layout": key,
            "fill": [
                {"slot": "标题", "text": "高潮位 <最低> & \"两倍\""},
                {"slot": "内容", "text": "第一点\n  深一级 **要紧** 的\n\t\t再深\n\n            太深\nplain English"}
            ],
            "notes": "先讲趋势。\n再讲误差。"
        },
        {
            "layout": "M1/L5",
            "fill": [{"slot": "标题", "text": "各种东西"}],
            "objects": [
                {"name": "采样", "shape": "round_rect", "text": "采样", "grid": [3, 2, 1, 1]},
                {"name": "测定", "shape": "ellipse", "text": "测定", "grid": [3, 2, 2, 1], "fill": "accent2"},
                {"shape": "arrow", "link": ["采样", "测定"]},
                {"shape": "line", "box": [5, 90, 90, 0], "outline": "accent3"},
                {"text": "说明\n  第二行", "box": [5, 80, 20, 8], "font_size": 12, "align": "right"},
                {"grid": [3, 2, 3, 1, 1, 2], "table": {
                    "rows": [["潮位", "样方", "比例"], ["低", "1,200", "3.5%"], ["中", "", "−2 ± 0.5"], ["合计"]],
                    "merge": ["A4:B4"]
                }},
                {"grid": [3, 2, 1, 2], "picture": {"src": "wide.png", "alt": "现场 \"一\"\n照片"}},
                {"grid": [3, 2, 2, 2], "picture": {"src": "again.png", "alt": "同一张", "fit": "cover"}, "outline": "text1"}
            ]
        }
    ])
}

#[test]
fn everything_reads_back() {
    let template = samples::report();
    let (made, doc) = make(&template, everything("标题和内容"));
    assert_eq!(verify::package(&made.bytes).unwrap(), []);
    assert_eq!(doc.format().label(), ".pptx");
    let [one, two] = &doc.deck().pages[..] else {
        panic!("要两页");
    };
    let body = named(one, "内容").text.as_ref().unwrap();
    let levels: Vec<_> = body.paras.iter().map(|p| p.level).collect();
    assert_eq!(levels, [0, 1, 2, 0, 4, 0]);
    assert_eq!(
        body.plain(),
        "第一点\n深一级 要紧 的\n再深\n\n太深\nplain English"
    );
    let spans = &body.paras[1].spans;
    assert_eq!(
        (spans[1].text.as_str(), spans[1].props.bold.value),
        ("要紧", true)
    );
    assert_eq!(body.paras[5].spans[0].props.lang.as_deref(), Some("en-US"));
    assert_eq!(text(named(one, "标题")), "高潮位 <最低> & \"两倍\"");
    assert_eq!(
        one.notes.as_ref().unwrap().text.plain(),
        "先讲趋势。\n再讲误差。"
    );

    let Kind::Table(table) = &named(two, "表格 1").kind else {
        panic!("不是表格");
    };
    assert_eq!(
        table.columns.iter().sum::<i64>(),
        frame(named(two, "表格 1")).width
    );
    assert_eq!(
        table.rows.iter().map(|r| r.height).sum::<i64>(),
        frame(named(two, "表格 1")).height
    );
    assert_eq!(table.rows[3].cells[0].col_span, 2);
    assert!(table.rows[3].cells[1].covered);
    assert_eq!(table.rows[1].cells[0].text.paras[0].align.value, "l");
    assert_eq!(table.rows[1].cells[1].text.paras[0].align.value, "r");
    assert_eq!(table.rows[2].cells[2].text.paras[0].align.value, "r");

    let shape = named(two, "采样").text.as_ref().unwrap();
    assert_eq!(shape.anchor.value, "ctr");
    let props = &shape.paras[0].spans[0].props;
    assert_eq!(props.size.value, 1800);
    assert_eq!(
        props.color.value.as_ref().unwrap().role.as_deref(),
        Some("bg1")
    );
    assert_eq!(props.ea.value.role.as_deref(), Some("+mn-ea"));
    let note = named(two, "文本框 1").text.as_ref().unwrap();
    assert!(matches!(note.autofit.value, AutoFit::None));
    assert_eq!(note.paras[0].align.value, "r");
    assert_eq!(note.paras[0].spans[0].props.size.value, 1200);

    let Kind::Connector { start, end, .. } = &named(two, "连线 1").kind else {
        panic!("不是线");
    };
    let id = |name: &str| named(two, name).id.0[0];
    assert_eq!(start.map(|j| (j.id, j.site)), Some((id("采样"), 3)));
    assert_eq!(end.map(|j| (j.id, j.site)), Some((id("测定"), 2)));
    let (a, b, line) = (
        frame(named(two, "采样")),
        frame(named(two, "测定")),
        frame(named(two, "连线 1")),
    );
    assert_eq!((line.x, line.x + line.width), (a.x + a.width, b.x));
    assert_eq!(line.height, 0);
    assert!((line.y * 2 - a.y * 2 - a.height).abs() <= 1);

    // 同样内容的图只存一份。
    let media: Vec<_> = unpack(&made.bytes)
        .into_keys()
        .filter(|n| n.starts_with("ppt/media/"))
        .collect();
    assert_eq!(media.len(), 1, "{media:?}");
    let ids: Vec<_> = two.elements.iter().map(|e| e.id.0[0]).collect();
    assert_eq!(ids, (2..2 + ids.len() as u32).collect::<Vec<_>>());

    let items: Vec<_> = made
        .items
        .iter()
        .map(|i| (i.index, i.page, i.after.as_str()))
        .collect();
    assert!(items.contains(&(1, 2, "表格 4 行 3 列")), "{items:?}");
    assert!(items.contains(&(1, 2, "图片")));
    assert!(items.contains(&(0, 1, "高潮位 <最低> & \"两倍\"")));
}

#[test]
fn template_parts_stay_and_samples_go() {
    for sample in ALL {
        let template = sample();
        let old = unpack(&template);
        let (made, _) = make(&template, everything("M1/L3"));
        assert_eq!(verify::package(&made.bytes).unwrap(), []);
        let new = unpack(&made.bytes);
        let kept = |n: &str| {
            [
                "ppt/slideMasters/",
                "ppt/slideLayouts/",
                "ppt/theme/",
                "ppt/fonts/",
                "ppt/notesMasters/",
            ]
            .iter()
            .any(|dir| n.starts_with(dir))
        };
        for (name, bytes) in old.iter().filter(|(n, _)| kept(n)) {
            assert_eq!(new.get(name), Some(bytes), "{name}");
        }
        for gone in [
            "comment",
            "uthors",
            "viewProps",
            "embeddings",
            "chart",
            "diagram",
            "customXml",
        ] {
            assert!(new.keys().all(|n| !n.contains(gone)), "{gone}");
        }
        let all = |parts: &Parts, pick: &dyn Fn(&str) -> bool| -> String {
            parts
                .iter()
                .filter(|(n, _)| pick(n) && (n.ends_with(".xml") || n.ends_with(".rels")))
                .map(|(_, b)| String::from_utf8(b.clone()).unwrap())
                .collect()
        };
        let mine = all(&old, &kept);
        let result = all(&new, &|_| true);
        let samples = all(&old, &|n| {
            [
                "ppt/slides/",
                "ppt/notesSlides/",
                "ppt/comments/",
                "ppt/charts/",
            ]
            .iter()
            .any(|dir| n.starts_with(dir))
        });
        let given = everything("").to_string();
        let mut words = 0;
        for piece in samples.split("<a:t>").skip(1) {
            let word = piece.split('<').next().unwrap();
            if word.chars().count() > 1 && !mine.contains(word) && !given.contains(word) {
                words += 1;
                assert!(!result.contains(word), "示例页的「{word}」带进来了");
            }
        }
        assert!(words > 0);
        assert!(!result.contains("林小柚") && !result.contains("sectionLst"));
        for (name, bytes) in &old {
            if name.starts_with("ppt/media/") {
                assert!(new.values().all(|b| b != bytes), "{name}");
            }
        }
    }
}

#[test]
fn only_theme_colors_and_fonts() {
    let (made, _) = make(&samples::report(), everything("标题和内容"));
    let parts = unpack(&made.bytes);
    let slides = |parts: &Parts| -> Vec<String> {
        parts
            .iter()
            .filter(|(n, _)| n.starts_with("ppt/slides/slide"))
            .map(|(_, b)| String::from_utf8(b.clone()).unwrap())
            .collect()
    };
    for xml in slides(&parts) {
        assert!(!xml.contains("srgbClr"));
        assert!(!xml.contains("<a:bu"));
        for font in xml.split("typeface=\"").skip(1) {
            assert!(font.starts_with("+mn-") || font.starts_with("+mj-"));
        }
        // 占位符里的字不带格式。
        for sp in xml.split("<p:sp>").skip(1).filter(|s| s.contains("<p:ph")) {
            let sp = sp.split("</p:sp>").next().unwrap();
            assert!(
                sp.contains("<p:spPr></p:spPr>") || sp.contains("<p:spPr/>"),
                "{sp}"
            );
            assert!(!sp.contains(" sz=\"1") && !sp.contains("solidFill"), "{sp}");
        }
    }
    let (made, _) = make(
        &samples::report(),
        json!([{"layout": "空白", "objects": [{"shape": "rect", "fill": "#ffee00", "text": "字", "box": [1, 1, 20, 20]}]}]),
    );
    let xml = slides(&unpack(&made.bytes)).concat();
    assert_eq!(xml.matches("srgbClr").count(), 1);
    // 亮黄底上挑深色字。
    assert!(xml.contains(r#"<a:schemeClr val="tx1"/></a:solidFill><a:latin"#));
}

#[test]
fn same_input_same_bytes() {
    for sample in ALL {
        let template = sample();
        let a = try_make(&template, everything("M1/L3")).unwrap();
        let b = try_make(&template, everything("M1/L3")).unwrap();
        assert_eq!(a.bytes, b.bytes);
    }
}

#[test]
fn positions() {
    let template = samples::report();
    let (_, doc) = make(
        &template,
        json!([
            {"layout": "仅标题", "objects": [
                {"name": "左", "shape": "rect", "grid": [2, 1, 1, 1]},
                {"name": "右", "shape": "rect", "grid": [2, 1, 2, 1]},
                {"name": "全", "shape": "rect", "grid": [12, 12, 1, 1, 12, 12]},
                {"name": "外", "shape": "rect", "box": [-50, -50, 150, 150], "rotate": -90}
            ]},
            {"layout": "空白", "objects": [{"name": "全", "shape": "rect", "grid": [1, 1, 1, 1]}]},
            {"layout": "标题和内容", "objects": [
                {"name": "借位置", "shape": "diamond", "area": "内容"}
            ]},
            {"layout": "标题和内容", "objects": [
                {"area": "内容", "table": {"rows": [["a", "b"]]}},
                {"area": "标题", "text": "大字", "font_size": 50, "color": "accent2", "align": "center"}
            ]},
            {"layout": "标题和内容", "objects": [
                {"area": "标题", "table": {"rows": [["a", "b"]]}},
                {"area": "内容", "picture": {"src": "wide.png", "alt": "图"}}
            ]}
        ]),
    );
    let deck = doc.deck();
    let (w, h) = (deck.size.width, deck.size.height);
    let px = 9525;
    let p = &deck.pages[0];
    let all = frame(named(p, "全"));
    // 标题到 130 像素，隔页宽的 1.5%；母版的正文到 635 像素，页脚在它下面；左右照母版的正文。
    assert_eq!(all.y, 130 * px + w * 15 / 1000);
    assert_eq!(all.y + all.height, 635 * px);
    assert_eq!((all.x, all.width), (50 * px, 1180 * px));
    let (a, b) = (frame(named(p, "左")), frame(named(p, "右")));
    assert_eq!(a.x, all.x);
    assert!((b.x + b.width - all.x - all.width).abs() <= 1);
    assert_eq!(b.x - a.x - a.width, w / 40);
    let out = frame(named(p, "外"));
    assert_eq!((out.x, out.y, out.width), (-w / 2, -h / 2, w * 3 / 2));
    assert_eq!(out.rotation, 270 * 60_000);
    // 没有标题：从页边 5% 起。
    assert_eq!(frame(named(&deck.pages[1], "全")).y, h / 20);

    let slot = deck.page_layout(&deck.pages[2]).unwrap().elements[1].clone();
    let borrowed = named(&deck.pages[2], "借位置");
    assert_eq!(frame(borrowed), frame(&slot));
    assert!(borrowed.slot.is_none());
    let table = named(&deck.pages[3], "表格 1");
    assert_eq!(table.slot.as_ref().unwrap().kind, SlotKind::Object);
    assert_eq!(frame(table).width, frame(&slot).width);
    let title = named(&deck.pages[3], "标题").text.as_ref().unwrap();
    assert_eq!(title.paras[0].align.value, "ctr");
    assert_eq!(title.paras[0].spans[0].props.size.value, 5000);
    // 标题占位符放不了表格：借位置，不带占位符。
    assert!(named(&deck.pages[4], "表格 1").slot.is_none());
    let picture = named(&deck.pages[4], "图片 1");
    assert_eq!(picture.slot.as_ref().unwrap().kind, SlotKind::Object);
    let f = frame(picture);
    assert_eq!(f.width, frame(&slot).width);
    assert_eq!(f.height, (f.width as f64 / 4.0).round() as i64);
}

#[test]
fn stacking_and_names() {
    let (_, doc) = make(
        &samples::report(),
        json!([{
            "layout": "标题和内容",
            "fill": [{"slot": "内容", "text": "字"}, {"slot": "标题", "text": "题"}],
            "objects": [
                {"shape": "rect", "layer": "front", "grid": [1, 1, 1, 1]},
                {"shape": "rect", "grid": [1, 1, 1, 1]},
                {"name": "形状 1", "shape": "rect", "layer": "back", "grid": [1, 1, 1, 1]}
            ]
        }]),
    );
    let names: Vec<_> = doc.deck().pages[0]
        .elements
        .iter()
        .map(|e| e.name.as_str())
        .collect();
    assert_eq!(names, ["形状 1", "标题", "内容", "形状 3", "形状 2"]);
}

#[test]
fn connectors_pick_the_nearest_sites() {
    let shape = |name: &str, kind: &str, x: f64, y: f64, rotate: f64| json!({"name": name, "shape": kind, "box": [x, y, 10, 20], "rotate": rotate});
    let (_, doc) = make(
        &samples::groups(),
        json!([{"layout": "空白", "objects": [
            {"shape": "line", "link": ["箭", "尖"]},
            shape("箭", "right_arrow", 70.0, 10.0, 0.0),
            shape("尖", "chevron", 40.0, 10.0, 0.0),
            shape("圆", "ellipse", 40.0, 70.0, 0.0),
            {"shape": "line", "link": ["尖", "圆"]},
            shape("转", "rect", 10.0, 70.0, 90.0),
            {"shape": "line", "link": ["圆", "转"]}
        ]}]),
    );
    let page = &doc.deck().pages[0];
    let sites = |name: &str| match &named(page, name).kind {
        Kind::Connector { start, end, .. } => (start.unwrap().site, end.unwrap().site),
        _ => panic!("不是线"),
    };
    // 箭头的左边接尖头的右边：往左画，要翻转。
    assert_eq!(sites("连线 1"), (1, 3));
    let line = frame(named(page, "连线 1"));
    assert!(line.flip_h && !line.flip_v);
    let arrow = frame(named(page, "箭"));
    let tip = frame(named(page, "尖"));
    assert_eq!((line.x, line.x + line.width), (tip.x + tip.width, arrow.x));
    // 尖头的下边接在下面那条直边的中点，不在肩上（PowerPoint 量的）。
    assert_eq!(sites("连线 2"), (2, 0));
    let line = frame(named(page, "连线 2"));
    let circle = frame(named(page, "圆"));
    let head = tip.width.min(tip.height) / 2;
    assert!((line.x - (tip.x + (tip.width - head) / 2)).abs() <= 1);
    assert_eq!(line.y + line.height, circle.y);
    // 转了 90 度的框，它的上边朝右。
    assert_eq!(sites("连线 3"), (2, 0));
    let turned = frame(named(page, "转"));
    let line = frame(named(page, "连线 3"));
    let right = turned.x + turned.width / 2 + turned.height / 2;
    assert!((line.x - right).abs() <= 1, "{line:?}");
}

#[test]
fn pictures_fit_crop_and_turn() {
    let put = |src: &str, fit: &str| json!({"name": format!("{src} {fit}"), "box": [10, 10, 20, 40], "picture": {"src": src, "alt": "图", "fit": fit}});
    let (made, doc) = make(
        &samples::report(),
        json!([{"layout": "空白", "objects": [
            put("wide.png", "contain"), put("wide.png", "cover"), put("tall.png", "cover"),
            put("turn6.jpg", "contain"), put("turn6.jpg", "cover"), put("turn3.jpg", "contain"),
            put("turn8.jpg", "contain"), put("turn2.jpg", "contain"), put("logo.gif", "contain")
        ]}]),
    );
    let page = &doc.deck().pages[0];
    let area = {
        let s = doc.deck().size;
        (s.width / 5, (s.height as f64 * 0.4).round() as i64)
    };
    let get = |name: &str| {
        let e = named(page, name);
        match &e.kind {
            Kind::Picture(p) => (frame(e), p.crop),
            _ => panic!("不是图片"),
        }
    };
    let (f, crop) = get("wide.png contain");
    assert_eq!((f.width, crop), (area.0, [0; 4]));
    let (f, crop) = get("wide.png cover");
    assert_eq!((f.width, f.height), area);
    let keep = area.0 as f64 / area.1 as f64 / 4.0;
    let cut = ((1.0 - keep) * 50_000.0).round() as i64;
    assert_eq!(crop, [cut, 0, cut, 0]);
    assert_eq!(get("tall.png cover").1[0], 0);
    assert!(get("tall.png cover").1[1] > 0);
    // 照片先转正再放：对象不转，宽高是看到的。
    let near = |f: Frame, w: i64, h: i64| {
        assert_eq!(f.rotation, 0);
        assert!((f.width * h - f.height * w).abs() <= 4 * w.max(h), "{f:?}");
        assert!(f.width <= area.0 && f.height <= area.1);
    };
    near(get("turn6.jpg contain").0, 480, 640);
    near(get("turn8.jpg contain").0, 480, 640);
    near(get("turn3.jpg contain").0, 640, 480);
    near(get("turn2.jpg contain").0, 640, 480);
    let (f, crop) = get("turn6.jpg cover");
    assert_eq!((f.width, f.height, f.rotation), (area.0, area.1, 0));
    assert_eq!(crop[0], crop[2]);
    // 转了什么一张说一遍，原样放的不说。
    for turn in [2, 3, 6, 8] {
        let name = format!("turn{turn}.jpg");
        let told: Vec<_> = made.warnings.iter().filter(|w| w.contains(&name)).collect();
        assert_eq!(told.len(), 1, "{:?}", made.warnings);
        assert!(told[0].contains("转正"));
    }
    assert!(
        !made
            .warnings
            .iter()
            .any(|w| w.contains("png") || w.contains("gif"))
    );
}

#[test]
fn picture_placeholder() {
    let mut parts = unpack(&samples::template());
    let layout = "ppt/slideLayouts/slideLayout3.xml";
    change(
        &mut parts,
        layout,
        r#"<p:ph idx="1"/>"#,
        r#"<p:ph type="pic" idx="1" hasCustomPrompt="1"/>"#,
    );
    let pages = |fit: Value| json!([{"layout": "标题和内容", "objects": [{"area": "内容", "picture": {"src": "wide.png", "alt": "图", "fit": fit}}]}]);
    let slide = |made: &Created| {
        String::from_utf8(unpack(&made.bytes)["ppt/slides/slide1.xml"].clone()).unwrap()
    };
    let spec = |v: Value| {
        let mut v = v;
        if v[0]["objects"][0]["picture"]["fit"].is_null() {
            v[0]["objects"][0]["picture"]
                .as_object_mut()
                .unwrap()
                .remove("fit");
        }
        v
    };
    // 默认铺满：位置跟版式，不写；形状版式上有，也不写。
    let (made, doc) = make(&pack(&parts), spec(pages(Value::Null)));
    let xml = slide(&made);
    let pic = xml.split("<p:pic>").nth(1).unwrap();
    assert!(pic.contains(r#"<p:ph type="pic" idx="1"/>"#), "{pic}");
    assert!(
        pic.contains("<a:srcRect") && pic.contains("<p:spPr></p:spPr>"),
        "{pic}"
    );
    assert_eq!(
        doc.deck().pages[0].elements[0].slot.as_ref().unwrap().kind,
        SlotKind::Picture
    );
    let (made, _) = make(&pack(&parts), pages(json!("contain")));
    assert!(
        slide(&made)
            .split("<p:pic>")
            .nth(1)
            .unwrap()
            .contains("<a:xfrm>")
    );
    // 版式、母版都没写形状：图上自己写，否则 PowerPoint 整张不画。
    let geometry = r#"<a:prstGeom prst="rect"><a:avLst/></a:prstGeom>"#;
    for part in [layout, "ppt/slideMasters/slideMaster1.xml"] {
        let xml = String::from_utf8(parts[part].clone()).unwrap();
        parts.insert(part.into(), xml.replace(geometry, "").into_bytes());
    }
    let (made, _) = make(&pack(&parts), spec(pages(Value::Null)));
    assert!(
        slide(&made)
            .split("<p:pic>")
            .nth(1)
            .unwrap()
            .contains(geometry)
    );
    let e = try_make(
        &pack(&parts),
        json!([{"layout": "标题和内容", "fill": [{"slot": "内容", "text": "字"}]}]),
    )
    .unwrap_err();
    assert!(
        e.kind == "bad_args" && e.to_string().contains("picture"),
        "{e}"
    );
}

#[test]
fn table_sizes() {
    let long = "这一格的字很长很长很长很长很长很长很长很长很长很长很长很长";
    let (_, doc) = make(
        &samples::report(),
        json!([{"layout": "空白", "objects": [
            {"name": "比例", "box": [5, 5, 50, 80], "font_size": 14, "table": {"rows": [["甲", "乙", "丙"], ["1", "2", "3"]], "widths": [2, 1, 1]}},
            {"name": "长字", "box": [60, 5, 20, 5], "table": {"rows": [["甲", long], ["1", "2"]], "header": false}},
            {"name": "竖跨", "box": [60, 50, 20, 5], "table": {"rows": [[long, "甲"], ["", "乙"]], "merge": ["A1:A2"], "widths": [1, 1]}}
        ]}]),
    );
    let page = &doc.deck().pages[0];
    let table = |name: &str| match &named(page, name).kind {
        Kind::Table(t) => t.clone(),
        _ => panic!("不是表格"),
    };
    let t = table("比例");
    assert!((t.columns[0] - t.columns[1] * 2).abs() <= 2);
    assert_eq!(
        t.rows[0].cells[0].text.paras[0].spans[0].props.size.value,
        1400
    );
    // 一行 14 磅字：1.2 倍行高加上下边距，富余时最多放宽三成。
    let one = (14.0 * 1.2 + 7.2) * 12_700.0;
    assert!((t.rows[0].height as f64 - one * 1.3).abs() < 2.0);
    let t = table("长字");
    assert!(t.columns[1] > t.columns[0]);
    assert!(
        t.rows[0].height > 2 * t.rows[1].height,
        "{:?}",
        t.rows[0].height
    );
    let t = table("竖跨");
    assert_eq!(
        (t.rows[0].cells[0].row_span, t.rows[1].cells[0].covered),
        (2, true)
    );
    assert!(t.rows[1].height > t.rows[0].height);
}

#[test]
fn notes_with_and_without_a_master() {
    for (template, had) in [(samples::report(), true), (samples::wide43(), false)] {
        let old = unpack(&template);
        assert_eq!(old.keys().any(|n| n.contains("notesMaster")), had);
        let (made, doc) = make(
            &template,
            json!([{"layout": "M1/L5"}, {"layout": "M1/L5", "notes": "讲稿\n  第二层"}]),
        );
        assert!(doc.deck().pages[0].notes.is_none());
        let notes = doc.deck().pages[1].notes.as_ref().unwrap();
        assert_eq!(notes.text.plain(), "讲稿\n第二层");
        assert_eq!(notes.text.paras[1].level, 1);
        let new = unpack(&made.bytes);
        let count = |parts: &Parts, dir: &str| {
            parts
                .keys()
                .filter(|n| n.starts_with(dir) && n.ends_with(".xml"))
                .count()
        };
        assert_eq!(count(&new, "ppt/notesMasters/notesMaster"), 1);
        assert_eq!(
            count(&new, "ppt/theme/"),
            count(&old, "ppt/theme/") + usize::from(!had)
        );
        assert_eq!(verify::package(&made.bytes).unwrap(), []);
    }
}

#[test]
fn empty_slots_footers_and_numbers() {
    let mut parts = unpack(&samples::template());
    // 「仅标题」没有示例页；页脚里有字，从第 5 页起编号。
    let layout = "ppt/slideLayouts/slideLayout5.xml";
    change(
        &mut parts,
        layout,
        r#"<p:ph type="ftr" idx="11" sz="quarter"/></p:nvPr></p:nvSpPr><p:spPr><a:xfrm><a:off x="3333750" y="6334125"/><a:ext cx="2857500" cy="333375"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr><p:txBody><a:bodyPr/><a:lstStyle/><a:p/>"#,
        r#"<p:ph type="ftr" idx="11" sz="quarter"/></p:nvPr></p:nvSpPr><p:spPr><a:xfrm><a:off x="3333750" y="6334125"/><a:ext cx="2857500" cy="333375"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr><p:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:t>海岸组</a:t></a:r></a:p>"#,
    );
    change(
        &mut parts,
        "ppt/presentation.xml",
        "<p:presentation ",
        r#"<p:presentation firstSlideNum="5" "#,
    );
    let (made, doc) = make(
        &pack(&parts),
        json!([
            {"layout": "仅标题", "fill": [{"slot": "标题", "text": ""}]},
            {"layout": "仅标题", "fill": [{"slot": "ftr", "text": "另写的"}, {"slot": "dt", "text": "2026 年"}, {"slot": "sldNum", "text": ""}]},
            {"layout": "封面"},
            {"layout": "标题和内容"}
        ]),
    );
    let pages = &doc.deck().pages;
    let texts = |p: &Page| p.elements.iter().map(text).collect::<Vec<_>>();
    assert_eq!(texts(&pages[0]), ["海岸组", "5"]);
    let number = named(&pages[0], "sldNum").text.as_ref().unwrap();
    assert_eq!(
        number.paras[0].spans[0].what,
        SpanKind::Field("slidenum".into())
    );
    assert_eq!(texts(&pages[1]), ["2026 年", "另写的"]);
    // 标题页不写页码；「标题和内容」的示例页没有页码，也不写。
    assert!(texts(&pages[2]).is_empty() && texts(&pages[3]).is_empty());
    assert_eq!(
        made.warnings,
        [
            "第 2 页没填的占位符已去掉：「标题」。",
            "第 3 页没填的占位符已去掉：「标题」、「副标题」。",
            "第 4 页没填的占位符已去掉：「标题」、「内容」。",
            "页脚照模板写的是「海岸组」；不对就在每页的 fill 里写 slot「ftr」，留空串就不要页脚。"
        ]
    );

    change(
        &mut parts,
        "ppt/slideLayouts/slideLayout3.xml",
        r#"<p:ph idx="1"/>"#,
        r#"<p:ph type="chart" idx="1"/>"#,
    );
    let (made, _) = make(
        &pack(&parts),
        json!([{"layout": "标题和内容", "fill": [{"slot": "标题", "text": "图"}]}]),
    );
    assert!(made.warnings[0].contains("ppt_chart") && made.warnings[0].contains("「内容」"));
}

#[test]
fn same_name_layouts_need_a_reference() {
    let template = samples::masters();
    let e = try_make(&template, json!([{"layout": "标题和内容"}])).unwrap_err();
    assert_eq!(e.kind, "no_layout");
    assert!(e.to_string().contains("M1/L3、M2/L3"), "{e}");
    let (_, doc) = make(
        &template,
        json!([{"layout": "M2/L3", "fill": [{"slot": "#2", "text": "右边"}]}]),
    );
    let page = &doc.deck().pages[0];
    assert_eq!(doc.deck().page_layout(page).unwrap().reference, "M2/L3");
    assert_eq!(text(named(page, "内容二")), "右边");
}

#[test]
fn refusals() {
    let template = samples::report();
    let long = vec![vec!["a"]; 101];
    let wide = vec![vec!["a"; 31]];
    for (object, kind, says) in [
        (
            json!({"grid": [1, 1, 1, 1]}),
            "bad_args",
            "table、picture、shape 或 text",
        ),
        (
            json!({"shape": "rect", "table": {"rows": [["a"]]}, "grid": [1, 1, 1, 1]}),
            "bad_args",
            "table、shape",
        ),
        (json!({"shape": "rect"}), "bad_args", "要写位置"),
        (
            json!({"shape": "rect", "grid": [1, 1, 1, 1], "box": [1, 1, 1, 1]}),
            "bad_args",
            "只留一种",
        ),
        (
            json!({"shape": "rect", "area": "没有"}),
            "no_slot",
            "「没有」",
        ),
        (json!({"text": "再填", "area": "标题"}), "bad_args", "两次"),
        (
            json!({"shape": "rect", "grid": [2, 1, 3, 1]}),
            "bad_args",
            "越界",
        ),
        (
            json!({"shape": "rect", "grid": [2, 1, 2, 1, 2, 1]}),
            "bad_args",
            "越界",
        ),
        (
            json!({"shape": "rect", "grid": [13, 1, 1, 1]}),
            "bad_args",
            "越界",
        ),
        (
            json!({"shape": "rect", "grid": [i64::MAX, 1, i64::MAX, 1, i64::MAX, 1]}),
            "bad_args",
            "越界",
        ),
        (
            json!({"shape": "rect", "grid": [2, 1, 0, 1]}),
            "bad_args",
            "越界",
        ),
        (
            json!({"shape": "rect", "grid": [2, 1, 1]}),
            "bad_args",
            "4 个或 6 个",
        ),
        (
            json!({"shape": "rect", "box": [0, 0, 0, 10]}),
            "bad_args",
            "大于 0",
        ),
        (
            json!({"shape": "rect", "box": [0, 0, 151, 10]}),
            "bad_args",
            "150",
        ),
        (
            json!({"shape": "rect", "box": [0, 0, 1]}),
            "bad_args",
            "4 个数",
        ),
        (
            json!({"shape": "rect", "box": [0, 0, 9, 9], "rotate": 361}),
            "bad_args",
            "rotate",
        ),
        (
            json!({"shape": "rect", "box": [0, 0, 9, 9], "fill": "red"}),
            "bad_args",
            "「red」",
        ),
        (
            json!({"shape": "rect", "box": [0, 0, 9, 9], "color": "none"}),
            "bad_args",
            "「none」",
        ),
        (
            json!({"shape": "rect", "box": [0, 0, 9, 9], "font_size": 1000}),
            "bad_args",
            "font_size",
        ),
        (
            json!({"shape": "rect", "box": [0, 0, 9, 9], "link": ["标题", "甲"]}),
            "bad_args",
            "link",
        ),
        (
            json!({"shape": "line", "link": ["标题", "甲"]}),
            "bad_args",
            "这一页有：「标题」",
        ),
        (
            json!({"shape": "line", "link": ["标题", "标题"]}),
            "bad_args",
            "同一个",
        ),
        (
            json!({"shape": "line", "link": ["标题"]}),
            "bad_args",
            "两个",
        ),
        (
            json!({"shape": "line", "box": [1, 1, 5, 5], "text": "字"}),
            "bad_args",
            "text",
        ),
        (
            json!({"name": "标题", "shape": "rect", "box": [1, 1, 5, 5]}),
            "bad_args",
            "两个「标题」",
        ),
        (
            json!({"text": " ", "box": [1, 1, 5, 5]}),
            "bad_args",
            "空的",
        ),
        (
            json!({"box": [1, 1, 5, 5], "table": {}}),
            "bad_args",
            "rows",
        ),
        (
            json!({"box": [1, 1, 5, 5], "table": {"rows": long}}),
            "bad_args",
            "100 行",
        ),
        (
            json!({"box": [1, 1, 5, 5], "table": {"rows": wide}}),
            "bad_args",
            "30 列",
        ),
        (
            json!({"box": [1, 1, 5, 5], "table": {"rows": [["a", "b"]], "widths": [1]}}),
            "bad_args",
            "widths",
        ),
        (
            json!({"box": [1, 1, 5, 5], "table": {"rows": [["a", "b"]], "widths": [1, 0]}}),
            "bad_args",
            "widths",
        ),
        (
            json!({"box": [1, 1, 5, 5], "table": {"rows": [["a", "b"]], "widths": [1, 1e-300]}}),
            "bad_args",
            "太窄",
        ),
        (
            json!({"box": [1, 1, 5, 5], "table": {"rows": [["a", "b"]], "merge": ["A1:B1"]}}),
            "bad_args",
            "盖住 B1",
        ),
        (
            json!({"box": [1, 1, 5, 5], "table": {"rows": [["a", ""]], "merge": ["A1:C1"]}}),
            "bad_args",
            "出了表格",
        ),
        (
            json!({"box": [1, 1, 5, 5], "table": {"rows": [["a", "", ""]], "merge": ["A1:B1", "B1:C1"]}}),
            "bad_args",
            "重叠",
        ),
        (
            json!({"box": [1, 1, 5, 5], "table": {"rows": [["a"]], "merge": ["A1"]}}),
            "bad_args",
            "A1:B1",
        ),
        (
            json!({"box": [1, 1, 5, 5], "table": {"rows": [["a"]]}, "text": "字"}),
            "bad_args",
            "table.rows",
        ),
        (
            json!({"box": [1, 1, 5, 5], "picture": {"src": "wide.png"}}),
            "bad_args",
            "缺 alt",
        ),
        (
            json!({"box": [1, 1, 5, 5], "picture": {}}),
            "bad_args",
            "缺 src、alt",
        ),
        (
            json!({"box": [1, 1, 5, 5], "picture": {"src": "x/没有.png", "alt": "图"}}),
            "bad_image",
            "「没有.png」读不了",
        ),
        (
            json!({"box": [1, 1, 5, 5], "picture": {"src": "a.svg", "alt": "图"}}),
            "bad_image",
            "SVG",
        ),
        (
            json!({"box": [1, 1, 5, 5], "picture": {"src": "a.emf", "alt": "图"}}),
            "bad_image",
            "「a.emf」用不了：EMF",
        ),
        (
            json!({"box": [1, 1, 5, 5], "picture": {"src": "a.pdf", "alt": "图"}}),
            "bad_image",
            "PDF",
        ),
        (
            json!({"box": [1, 1, 5, 5], "picture": {"src": "a.txt", "alt": "图"}}),
            "bad_image",
            "「a.txt」不是认得的图片",
        ),
        (
            json!({"box": [1, 1, 5, 5], "picture": {"src": "broken.png", "alt": "图"}}),
            "bad_image",
            "坏了",
        ),
        (
            json!({"box": [1, 1, 5, 5], "picture": {"src": "huge.png", "alt": "图"}}),
            "bad_image",
            "20.0 MB",
        ),
    ] {
        let pages = json!([{"layout": "仅标题", "fill": [{"slot": "标题", "text": "题"}], "objects": [object]}]);
        let e = try_make(&template, pages.clone()).expect_err(&pages.to_string());
        assert_eq!(e.kind, kind, "{pages}\n{e}");
        assert_eq!(e.reasons.len(), 1, "{pages}\n{e}");
        assert!(e.to_string().contains(says), "{pages}\n{e}");
        assert!(e.to_string().starts_with("第 1 页"), "{e}");
    }
    assert_eq!(try_make(&template, json!([])).unwrap_err().kind, "bad_args");
    let page = json!([{"layout": "封面"}]);
    assert_eq!(
        try_make(&samples::strict(), page.clone()).unwrap_err().kind,
        "unsupported"
    );
    assert_eq!(try_make(b"PK??", page.clone()).unwrap_err().kind, "damaged");
    assert_eq!(
        try_make(b"hello", page.clone()).unwrap_err().kind,
        "not_pptx"
    );
    let cancel = Cancel::new();
    cancel.cancel();
    let spec: Spec = serde_json::from_value(json!({"name": "a", "pages": page})).unwrap();
    let e = create(&template, &spec, &image, Limits::default(), &cancel).unwrap_err();
    assert_eq!(e.kind, "cancelled");
}

#[test]
fn a_batch_lists_every_problem() {
    let e = try_make(
        &samples::report(),
        json!([
            {"layout": "没有的"},
            {"layout": "仅标题", "fill": [{"slot": "没有", "text": "字"}], "objects": [
                {"name": "甲", "shape": "rect", "color": "红", "font_size": 900},
                {"picture": {"src": "a.svg", "alt": "图"}, "grid": [1, 1, 2, 1]}
            ]}
        ]),
    )
    .unwrap_err();
    let kinds: Vec<_> = e.reasons.iter().map(|r| r.kind).collect();
    assert_eq!(
        kinds,
        [
            "no_layout",
            "no_slot",
            "bad_args",
            "bad_args",
            "bad_args",
            "bad_args",
            "bad_image"
        ],
        "{e}"
    );
    let e = try_make(
        &samples::report(),
        json!([{"layout": "空白", "objects": [{"shape": "line", "link": ["甲", "乙"], "box": [1, 1, 5, 5]}]}]),
    )
    .unwrap_err();
    assert!(e.to_string().contains("不用写位置"), "{e}");
    let many: Vec<_> = (0..30).map(|_| json!({"shape": "rect"})).collect();
    let e = try_make(
        &samples::report(),
        json!([{"layout": "仅标题", "objects": many}]),
    )
    .unwrap_err();
    assert_eq!((e.reasons.len(), e.more), (20, 10));
    assert!(e.to_string().ends_with("……另有 10 处"));
}

/// 野生的写法：绝对路径、`..`、百分号转义、大小写不一样、Content Types 只有 Default。
#[test]
fn wild_packages() {
    let mut parts = unpack(&samples::template());
    let pres = "ppt/_rels/presentation.xml.rels";
    change(
        &mut parts,
        pres,
        "slideMasters/slideMaster1.xml",
        "/ppt/slideMasters/slideMaster1.xml",
    );
    change(
        &mut parts,
        pres,
        "tableStyles.xml",
        "../ppt/./Table%53tyles.xml",
    );
    let master = "ppt/slideMasters/_rels/slideMaster1.xml.rels";
    change(
        &mut parts,
        master,
        "../theme/theme1.xml",
        "../theme/%E4%B8%BB%E9%A2%98%201.xml",
    );
    let theme = parts.remove("ppt/theme/theme1.xml").unwrap();
    parts.insert("ppt/theme/主题 1.xml".into(), theme.clone());
    change(
        &mut parts,
        "[Content_Types].xml",
        "/ppt/theme/theme1.xml",
        "/ppt/theme/%E4%B8%BB%E9%A2%98%201.xml",
    );
    let layout = parts.remove("ppt/slideLayouts/slideLayout5.xml").unwrap();
    parts.insert("ppt/slideLayouts/SlideLayout5.XML".into(), layout);
    let template = pack(&parts);
    let (made, doc) = make(
        &template,
        json!([{"layout": "仅标题", "fill": [{"slot": "标题", "text": "题"}], "notes": "备注"}]),
    );
    assert_eq!(text(&doc.deck().pages[0].elements[0]), "题");
    let new = unpack(&made.bytes);
    assert_eq!(new["ppt/theme/主题 1.xml"], theme);
    assert!(new.contains_key("ppt/slideLayouts/SlideLayout5.XML"));

    // 图片的类型已有 Default 的就不再写 Override。
    let mut parts = unpack(&samples::template());
    change(
        &mut parts,
        "[Content_Types].xml",
        "<Default ",
        r#"<Default Extension="PNG" ContentType="image/png"/><Default "#,
    );
    let (made, _) = make(
        &pack(&parts),
        json!([{"layout": "空白", "objects": [{"grid": [1, 1, 1, 1], "picture": {"src": "wide.png", "alt": "图"}}]}]),
    );
    let types = String::from_utf8(unpack(&made.bytes)["[Content_Types].xml"].clone()).unwrap();
    assert!(!types.contains("/ppt/media/"), "{types}");
    assert_eq!(verify::package(&made.bytes).unwrap(), []);
}

/// 模板带着的别的东西：写保护、宏、自定义 XML、缩略图、放映设置、跳到示例页的版式。
#[test]
fn leftovers_are_dropped() {
    let mut parts = unpack(&samples::report());
    let pres = "ppt/presentation.xml";
    change(
        &mut parts,
        pres,
        "<p:defaultTextStyle",
        r#"<p:custDataLst><p:custData r:id="cx"/></p:custDataLst><p:modifyVerifier algorithmName="SHA-512" hashValue="x" saltValue="y" spinCount="1"/><p:defaultTextStyle"#,
    );
    let rel = |id: &str, kind: &str, target: &str| {
        format!(
            r#"<Relationship Id="{id}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/{kind}" Target="{target}"/></Relationships>"#
        )
    };
    change(
        &mut parts,
        "ppt/_rels/presentation.xml.rels",
        "</Relationships>",
        &rel("cx", "customXml", "../customXml/item1.xml"),
    );
    change(
        &mut parts,
        "ppt/_rels/presentation.xml.rels",
        "</Relationships>",
        &rel("vba", "vbaProject", "vbaProject.bin"),
    );
    change(
        &mut parts,
        "_rels/.rels",
        "</Relationships>",
        &rel("thumb", "thumbnail", "docProps/thumbnail.jpeg"),
    );
    let layout = "ppt/slideLayouts/_rels/slideLayout5.xml.rels";
    change(
        &mut parts,
        layout,
        "</Relationships>",
        &rel("jump", "slide", "../slides/slide2.xml"),
    );
    change(
        &mut parts,
        "ppt/presProps.xml",
        "></p:presentationPr>",
        r#"><p:showPr useTimings="0"><p:custShow id="1"/><p:penClr><a:srgbClr val="FF0000"/></p:penClr></p:showPr></p:presentationPr>"#,
    );
    change(
        &mut parts,
        "[Content_Types].xml",
        "<Default ",
        r#"<Default Extension="bin" ContentType="application/vnd.ms-office.vbaProject"/><Default Extension="jpeg" ContentType="image/jpeg"/><Default "#,
    );
    change(
        &mut parts,
        "[Content_Types].xml",
        "<Override ",
        r#"<Override PartName="/customXml/item1.xml" ContentType="application/xml"/><Override "#,
    );
    change(
        &mut parts,
        "[Content_Types].xml",
        "application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml",
        "application/vnd.ms-powerpoint.presentation.macroEnabled.main+xml",
    );
    parts.insert("customXml/item1.xml".into(), b"<secret/>".to_vec());
    parts.insert("ppt/vbaProject.bin".into(), b"macro".to_vec());
    parts.insert("docProps/thumbnail.jpeg".into(), b"thumb".to_vec());

    let (made, doc) = make(
        &pack(&parts),
        json!([{"layout": "仅标题", "fill": [{"slot": "标题", "text": "新的 & 标题"}]}]),
    );
    assert_eq!(verify::package(&made.bytes).unwrap(), []);
    assert_eq!(doc.format().label(), ".pptx");
    assert!(doc.deck().sections.is_empty() && doc.deck().shows.is_empty());
    let new = unpack(&made.bytes);
    let read = |name: &str| String::from_utf8(new[name].clone()).unwrap();
    for gone in [
        "customXml/item1.xml",
        "ppt/vbaProject.bin",
        "docProps/thumbnail.jpeg",
    ] {
        assert!(!new.contains_key(gone), "{gone}");
    }
    let xml = read(pres);
    for gone in [
        "modifyVerifier",
        "custData r:id",
        "sectionLst",
        "custShow",
        "<p:extLst",
    ] {
        assert!(!xml.contains(gone), "{gone}：{xml}");
    }
    let props = read("ppt/presProps.xml");
    assert!(
        !props.contains("custShow") && props.contains("penClr") && props.contains("useTimings")
    );
    let core = read("docProps/core.xml");
    assert!(core.contains("<dc:title>新的 &amp; 标题</dc:title>") && !core.contains("creator"));
    // 版式部件不动，链接改指新的第一页。
    assert_eq!(
        new["ppt/slideLayouts/slideLayout5.xml"],
        parts["ppt/slideLayouts/slideLayout5.xml"]
    );
    assert!(read(layout).contains("../slides/slide1.xml"));
    assert!(
        made.warnings.iter().any(|w| w.contains("版式「仅标题」")),
        "{:?}",
        made.warnings
    );
    assert!(made.warnings.iter().any(|w| w.contains("宏")));
}

/// 没动的部分一个字节都不变：只换页清单，去掉点名的几样。
#[test]
fn presentation_is_patched_in_place() {
    let template = samples::template();
    let old = String::from_utf8(unpack(&template)["ppt/presentation.xml"].clone()).unwrap();
    let (made, _) = make(&template, json!([{"layout": "空白"}]));
    let new = String::from_utf8(unpack(&made.bytes)["ppt/presentation.xml"].clone()).unwrap();
    let cut = |s: &str| {
        let (head, rest) = s.split_once("<p:sldIdLst>").unwrap();
        let (_, tail) = rest.split_once("</p:sldIdLst>").unwrap();
        (head.to_owned(), tail.to_owned())
    };
    assert_eq!(cut(&old), cut(&new));
}

#[test]
fn spacing_is_left_to_the_layout() {
    let (_, doc) = make(
        &samples::report(),
        json!([{"layout": "标题和内容", "fill": [{"slot": "内容", "text": "字"}]}]),
    );
    let para = &named(&doc.deck().pages[0], "内容")
        .text
        .as_ref()
        .unwrap()
        .paras[0];
    assert!(matches!(para.line.value, Spacing::Percent(_)));
    assert_ne!(para.line.from, engine_ppt::model::Layer::Direct);
}

/// 模板的某个部件截断、少字：可以拒绝，不能 panic，也不能交出核对不过的文件。
#[test]
fn damaged_templates_never_panic() {
    let parts = unpack(&samples::template());
    for name in parts.keys().filter(|n| !n.starts_with("ppt/slides/")) {
        for cut in [1, 4, 7] {
            let mut broken = parts.clone();
            let data = &parts[name];
            let at = data.len() * cut / 9;
            // 先整个截断，再只挖掉中间一小段。
            for bytes in [
                data[..at].to_vec(),
                [&data[..at], &data[(at + 7).min(data.len())..]].concat(),
            ] {
                broken.insert(name.clone(), bytes);
                if let Ok(made) = try_make(&pack(&broken), everything("M1/L3")) {
                    Document::open(made.bytes, &Open::default()).unwrap();
                }
            }
            broken.remove(name);
            let _ = try_make(&pack(&broken), everything("M1/L3"));
        }
    }
}

/// 公开的真实文稿当模板：每个版式一页，能填的都填上，全部过核对。
/// `cargo test -p engine-ppt --features samples --test create -- --ignored --nocapture`
#[test]
#[ignore]
fn real_templates() {
    let mut files = Vec::new();
    for dir in ["../../local/ppt/samples/poi", "../../local/ppt/masters"] {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
            if matches!(ext, "pptx" | "potx" | "pptm") {
                files.push(path);
            }
        }
    }
    files.sort();
    assert!(!files.is_empty());
    let mut failed = BTreeSet::new();
    for path in files {
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        let template = std::fs::read(&path).unwrap();
        let doc = Document::open(template.clone(), &Open::default()).unwrap();
        let mut pages = Vec::new();
        for layout in doc.deck().masters.iter().flat_map(|m| &m.layouts) {
            let (mut fill, mut objects) = (Vec::new(), Vec::new());
            for e in &layout.elements {
                let Some(slot) = &e.slot else { continue };
                let key = format!("#{}", slot.idx);
                let alone = layout
                    .elements
                    .iter()
                    .filter(|e| e.slot.as_ref().is_some_and(|s| s.idx == slot.idx))
                    .count()
                    == 1;
                let placed = e
                    .frame
                    .as_ref()
                    .is_some_and(|f| f.value.width > 0 && f.value.height > 0);
                if !alone || !placed {
                    println!("{name} {} {key} 用不了", layout.reference);
                    continue;
                }
                match slot.kind {
                    SlotKind::Picture => objects
                        .push(json!({"area": key, "picture": {"src": "wide.png", "alt": "图"}})),
                    SlotKind::Table => objects
                        .push(json!({"area": key, "table": {"rows": [["甲", "乙"], ["1", "2"]]}})),
                    SlotKind::Object if fill.len() % 2 == 1 => objects
                        .push(json!({"area": key, "picture": {"src": "turn6.jpg", "alt": "图"}})),
                    SlotKind::Number
                    | SlotKind::Date
                    | SlotKind::Chart
                    | SlotKind::Media
                    | SlotKind::Diagram
                    | SlotKind::ClipArt => {}
                    _ => fill.push(json!({"slot": key, "text": "第一行\n  **第二** 行"})),
                }
            }
            objects.push(
                json!({"name": "甲", "shape": "ellipse", "text": "甲", "grid": [3, 2, 1, 1]}),
            );
            objects.push(
                json!({"name": "乙", "shape": "chevron", "text": "乙", "grid": [3, 2, 3, 2]}),
            );
            objects.push(json!({"shape": "arrow", "link": ["甲", "乙"]}));
            pages.push(json!({"layout": layout.reference, "fill": fill, "objects": objects, "notes": "讲稿"}));
        }
        match try_make(&template, json!(pages)) {
            Ok(made) => {
                println!(
                    "{name}：{} 页，{} 字节，提醒 {:?}",
                    pages.len(),
                    made.bytes.len(),
                    made.warnings
                );
                let new = unpack(&made.bytes);
                for (part, bytes) in unpack(&template) {
                    if part.starts_with("ppt/slideMasters/slide")
                        || part.starts_with("ppt/slideLayouts/slide")
                    {
                        assert_eq!(new.get(&part), Some(&bytes), "{name} {part}");
                    }
                }
            }
            Err(e) => {
                println!("{name}：{} {e}", e.kind);
                failed.insert(name);
            }
        }
    }
    assert_eq!(failed, BTreeSet::new());
}

/// 强调色 1 太浅：默认填充的形状和表头改用看得清的主题色；够深的照主题的搭配，不写表头的颜色。
#[test]
fn pale_accents_get_dark_text() {
    let template = samples::report();
    let pages = json!([{"layout": "仅标题", "objects": [
        {"name": "块", "shape": "rect", "text": "字", "grid": [2, 1, 1, 1]},
        {"name": "表", "grid": [2, 1, 2, 1], "table": {
            "rows": [["站点", "春季", ""], ["", "速率", "有机碳"], ["北滩", "3.2", "1.8%"]],
            "merge": ["A1:A2", "B1:C1"]
        }}
    ]}]);
    let look = |doc: &Document| {
        let page = &doc.deck().pages[0];
        let Kind::Table(table) = &named(page, "表").kind else {
            panic!("不是表");
        };
        // 合并成两行的表头不算数据：第二、三列是数字，靠右。
        assert_eq!(table.rows[2].cells[1].text.paras[0].align.value, "r");
        assert_eq!(table.rows[2].cells[0].text.paras[0].align.value, "l");
        assert_eq!(table.rows[0].cells[1].text.paras[0].align.value, "ctr");
        let role = |t: &TextBody| {
            t.paras[0].spans[0]
                .props
                .color
                .value
                .as_ref()
                .and_then(|c| c.role.clone())
        };
        let cell = |r: usize| role(&table.rows[r].cells[0].text);
        (
            role(named(page, "块").text.as_ref().unwrap()),
            cell(0),
            cell(2),
        )
    };
    let (_, usual) = make(&template, pages.clone());
    let usual = look(&usual);
    assert_eq!(usual.0.as_deref(), Some("bg1"));
    let mut parts = unpack(&template);
    change(&mut parts, "ppt/theme/theme1.xml", "197E80", "F8E080");
    let (_, pale) = make(&pack(&parts), pages);
    let pale = look(&pale);
    assert_eq!(pale.0.as_deref(), Some("tx1"));
    assert_eq!(pale.1.as_deref(), Some("tx1"));
    assert_ne!(usual.1, pale.1);
    assert_eq!(usual.2, pale.2);
}

#[test]
fn p1_presprops_external_relationship_without_xml_changes() {
    let mut parts = unpack(&samples::shows());
    let path = "ppt/presProps.xml";
    let xml = br#"<p:presentationPr xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main"/>"#.to_vec();
    parts.insert(path.into(), xml);
    let rels = "ppt/_rels/presProps.xml.rels";
    parts.insert(rels.into(), br#"<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/hyperlink" Target="https://example.invalid" TargetMode="External"/></Relationships>"#.to_vec());
    let (made, _) = make(&pack(&parts), json!([{"layout":"M1/L5"}]));
    let new = unpack(&made.bytes);
    assert!(
        !new.get(rels)
            .is_some_and(|b| String::from_utf8_lossy(b).contains("External"))
    );
}

#[test]
fn macro_template_controls() {
    let mut parts = unpack(&samples::report());
    change(
        &mut parts,
        "[Content_Types].xml",
        "application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml",
        "application/vnd.ms-powerpoint.template.macroEnabled.main+xml",
    );
    let master = "ppt/slideMasters/slideMaster1.xml";
    change(
        &mut parts,
        master,
        "</p:spTree>",
        r#"</p:spTree><p:controls><p:control name="Click" r:id="rControl"/></p:controls>"#,
    );
    change(
        &mut parts,
        "ppt/slideMasters/_rels/slideMaster1.xml.rels",
        "</Relationships>",
        r#"<Relationship Id="rControl" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/control" Target="../activeX/activeX1.xml"/></Relationships>"#,
    );
    change(
        &mut parts,
        "[Content_Types].xml",
        "</Types>",
        r#"<Override PartName="/ppt/activeX/activeX1.xml" ContentType="application/vnd.ms-office.activeX+xml"/></Types>"#,
    );
    parts.insert("ppt/activeX/activeX1.xml".into(), b"<control/>".to_vec());
    let (made, doc) = make(&pack(&parts), json!([{"layout":"M1/L3"}]));
    assert_eq!(doc.format().label(), ".pptx");
    let parts = unpack(&made.bytes);
    assert!(!parts.contains_key("ppt/activeX/activeX1.xml"));
    assert!(
        !std::str::from_utf8(&parts[master])
            .unwrap()
            .contains("p:controls")
    );
}
