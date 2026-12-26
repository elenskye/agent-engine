#![cfg(feature = "samples")]
//! 体检：手工拼的稿子，每种一正一反，再加几种极端的。
use engine_core::Cancel;
use engine_ppt::{
    Deck, Document, Open,
    check::{Finding, FindingKind, check},
    model::*,
    samples,
};
use serde_json::json;

fn at<T>(value: T) -> Sourced<T> {
    Sourced {
        value,
        from: Layer::Direct,
    }
}
fn rgb(hex: &str) -> Color {
    Color {
        role: None,
        changes: vec![],
        rgb: hex.parse().unwrap(),
        alpha: 100_000,
    }
}
fn solid(hex: &str) -> Option<Sourced<Fill>> {
    Some(at(Fill::Solid(rgb(hex))))
}
fn props(size: u32, color: &str) -> CharProps {
    let font = |name: &str| {
        at(Font {
            role: None,
            name: name.into(),
        })
    };
    CharProps {
        size: at(size * 100),
        bold: at(false),
        italic: at(false),
        underline: at("none".into()),
        strike: at("noStrike".into()),
        baseline: at(0),
        caps: at("none".into()),
        spacing: at(0),
        color: at(Some(rgb(color))),
        latin: font("Arial"),
        ea: font("Songti SC"),
        cs: font(""),
        lang: None,
    }
}
/// 一行一段，没有内边距。
fn body(text: &str, size: u32) -> TextBody {
    let para = |line: &str| Para {
        tabs: vec![],
        default_tab: 914400,
        level: 0,
        spans: vec![Span {
            what: SpanKind::Text,
            text: line.into(),
            props: props(size, "000000"),
            link: None,
        }],
        align: at("l".into()),
        margin_left: at(0),
        indent: at(0),
        line: at(Spacing::Percent(100_000)),
        before: at(Spacing::Points(0)),
        after: at(Spacing::Points(0)),
        bullet: at(Bullet::None),
        end_size: at(size * 100),
    };
    TextBody {
        paras: text.split('\n').map(para).collect(),
        insets: [0; 4].map(at),
        anchor: at("t".into()),
        vertical: at("horz".into()),
        wrap: at(true),
        column_gap: at(0),
        columns: at(1),
        autofit: at(AutoFit::None),
    }
}
/// 位置是磅：左、上、宽、高。
fn frame([x, y, width, height]: [i64; 4]) -> Option<Sourced<Frame>> {
    Some(at(Frame {
        x: x * 12700,
        y: y * 12700,
        width: width * 12700,
        height: height * 12700,
        ..Frame::default()
    }))
}
fn element(id: u32, kind: Kind, rect: [i64; 4]) -> Element {
    Element {
        id: ElementId(vec![id]),
        name: format!("元素 {id}"),
        alt: None,
        hidden: false,
        creation_id: None,
        slot: None,
        frame: frame(rect),
        own_frame: None,
        kind,
        geometry_adjustments: Default::default(),
        fill: None,
        text: None,
        link: None,
        alternate: false,
    }
}
fn text(id: u32, words: &str, size: u32, rect: [i64; 4]) -> Element {
    Element {
        text: Some(body(words, size)),
        ..element(id, Kind::TextBox, rect)
    }
}
fn shape(id: u32, geometry: &str, fill: &str, rect: [i64; 4]) -> Element {
    let geometry = at(geometry.into());
    Element {
        fill: solid(fill),
        ..element(id, Kind::Shape { geometry }, rect)
    }
}
fn picture(id: u32, rect: [i64; 4]) -> Element {
    let picture = Picture {
        part: Some("ppt/media/image1.png".into()),
        svg: None,
        external: false,
        crop: [0; 4],
    };
    element(id, Kind::Picture(picture), rect)
}
fn table(id: u32, rows: &[&[&str]], heights: i64, rect: [i64; 4]) -> Element {
    let columns = rows[0].len();
    let cell = |words: &&str| Cell {
        text: body(words, 18),
        col_span: 1,
        row_span: 1,
        covered: false,
        fill: None,
        insets: [7, 3, 7, 3].map(|v| at(v * 12700)),
        anchor: at("t".into()),
    };
    let table = Table {
        columns: vec![rect[2] * 12700 / columns as i64; columns],
        column_ids: vec![None; columns],
        rows: rows
            .iter()
            .map(|r| Row {
                height: heights * 12700,
                id: None,
                cells: r.iter().map(cell).collect(),
            })
            .collect(),
        style_id: None,
        style_known: true,
    };
    element(id, Kind::Table(table), rect)
}
fn slot(kind: SlotKind, mut element: Element) -> Element {
    element.slot = Some(Slot {
        kind,
        idx: 1,
        layout_name: None,
        levels: vec![],
    });
    element
}

/// 960×540 磅、白底，每组元素一页；母版、版式上什么都没画。
fn deck(pages: Vec<Vec<Element>>) -> Deck {
    let doc = Document::open(samples::report(), &Open::default()).unwrap();
    let mut deck = doc.deck().clone();
    deck.size = Size {
        width: 960 * 12700,
        height: 540 * 12700,
    };
    for master in &mut deck.masters {
        master.elements.clear();
        master.layouts.iter_mut().for_each(|l| l.elements.clear());
    }
    let blank = deck.pages[0].clone();
    deck.pages = pages
        .into_iter()
        .enumerate()
        .map(|(i, elements)| Page {
            number: i + 1,
            background: solid("FFFFFF"),
            elements,
            ..blank.clone()
        })
        .collect();
    deck
}
fn all(deck: &Deck) -> Vec<Finding> {
    check(deck, None, &Cancel::new()).unwrap()
}
/// 一页里查出来的：哪个元素、哪一种。
fn kinds(elements: Vec<Element>) -> Vec<(String, FindingKind)> {
    all(&deck(vec![elements]))
        .into_iter()
        .map(|f| (f.id, f.kind))
        .collect()
}
fn one(elements: Vec<Element>, kind: FindingKind) -> Finding {
    let found = all(&deck(vec![elements]));
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_eq!(found[0].kind, kind, "{found:#?}");
    found.into_iter().next().unwrap()
}
fn clean(elements: Vec<Element>) {
    let found = all(&deck(vec![elements]));
    assert!(found.is_empty(), "{found:#?}");
}
fn zh(n: usize) -> String {
    "字".repeat(n)
}

#[test]
fn collapsed_shape_text_rectangle() {
    for (geometry, adjustment, value) in
        [("rightArrow", "adj1", 0), ("parallelogram", "adj", 100_000)]
    {
        let mut e = shape(2, geometry, "FFFFFF", [50, 50, 100, 100]);
        e.geometry_adjustments.insert(adjustment.into(), value);
        e.text = Some(body("字", 20));
        let findings = all(&deck(vec![vec![e.clone()]]));
        let found = findings
            .iter()
            .find(|f| f.kind == FindingKind::Overflow)
            .unwrap();
        assert!(found.detail.contains("调整值"), "{found:?}");
        for words in ["", "  \n "] {
            e.text = Some(body(words, 20));
            assert!(
                !kinds(vec![e.clone()])
                    .iter()
                    .any(|(_, kind)| *kind == FindingKind::Overflow)
            );
        }
        // 框随字长高也救不回来：写字区按形状尺寸的比例算，调整值压成零的那一维长多大都还是零。
        let mut grow = body("字", 20);
        grow.autofit = at(AutoFit::Grow);
        e.text = Some(grow);
        assert!(
            kinds(vec![e])
                .iter()
                .any(|(_, kind)| *kind == FindingKind::Overflow)
        );
        // 框本身只有半磅高、会随字长高的文本框，PowerPoint 打开会撑开，不报。
        let mut tiny = text(3, "字", 20, [50, 50, 100, 1]);
        tiny.frame.as_mut().unwrap().value.height = 6350;
        let mut grow = body("字", 20);
        grow.autofit = at(AutoFit::Grow);
        tiny.text = Some(grow);
        clean(vec![tiny.clone()]);
        tiny.text.as_mut().unwrap().autofit = at(AutoFit::None);
        assert!(
            one(vec![tiny], FindingKind::Overflow)
                .detail
                .contains("框不到 1 磅")
        );
    }
}

#[test]
fn overflow() {
    // 20 磅的字一行放 10 个，一行高 24。
    let full = |n: usize, height| text(2, &zh(n), 20, [50, 50, 200, height]);
    clean(vec![full(40, 96)]);
    // 超出不到 8% 不说。
    clean(vec![full(40, 90)]);
    let found = one(vec![full(80, 96)], FindingKind::Overflow);
    assert!(
        found.detail.contains("2.0 倍")
            && found.detail.contains("8 行")
            && found.detail.contains("4 行"),
        "{}",
        found.detail
    );
    assert!(!found.detail.contains("PowerPoint"), "{}", found.detail);

    let mut shrink = full(80, 96);
    shrink.text.as_mut().unwrap().autofit = at(AutoFit::Shrink {
        scale: 100_000,
        line_cut: 0,
    });
    let found = one(vec![shrink], FindingKind::Overflow);
    assert!(
        found.detail.contains("PowerPoint 会把字缩到约"),
        "{}",
        found.detail
    );

    // 只挤掉了内边距、字还在框里的不说；会缩字的照说，PowerPoint 真的会缩。
    let mut tight = full(10, 26);
    tight.text.as_mut().unwrap().insets = [0, 4, 0, 4].map(|v| at(v * 12700));
    clean(vec![tight.clone()]);
    tight.text.as_mut().unwrap().autofit = at(AutoFit::Shrink {
        scale: 100_000,
        line_cut: 0,
    });
    let found = one(vec![tight], FindingKind::Overflow);
    assert!(found.detail.contains("只有一行"), "{}", found.detail);

    // 会长高的框不报装不下；长到页面外面才报。
    let grow = |y| {
        let mut e = text(2, &zh(80), 20, [50, y, 200, 24]);
        e.text.as_mut().unwrap().autofit = at(AutoFit::Grow);
        e
    };
    clean(vec![grow(50)]);
    let found = one(vec![grow(450)], FindingKind::OutOfPage);
    assert!(found.detail.contains("长高"), "{}", found.detail);

    // 不折行的看宽。
    let mut wide = text(2, &zh(20), 20, [50, 50, 200, 30]);
    wide.text.as_mut().unwrap().wrap = at(false);
    let found = one(vec![wide.clone()], FindingKind::Overflow);
    assert!(found.detail.contains("不折行"), "{}", found.detail);
    wide.frame = frame([50, 50, 400, 30]);
    clean(vec![wide]);

    // 竖排的排不了，不猜。
    let mut vertical = full(80, 96);
    vertical.text.as_mut().unwrap().vertical = at("eaVert".into());
    clean(vec![vertical]);
}

#[test]
fn tables() {
    let long = zh(60);
    clean(vec![table(
        2,
        &[&["甲", "乙"], &["丙", "丁"]],
        40,
        [50, 50, 400, 80],
    )]);
    let grown = |y| table(2, &[&["甲", "乙"], &["丙", &long]], 40, [50, y, 400, 80]);
    let found = one(vec![grown(50)], FindingKind::Overflow);
    assert!(found.detail.contains("第 2 行"), "{}", found.detail);
    assert!(!found.detail.contains("页面外"), "{}", found.detail);
    let found = one(vec![grown(400)], FindingKind::Overflow);
    assert!(found.detail.contains("页面外"), "{}", found.detail);
}

#[test]
fn out_of_page() {
    let rect = |r| vec![shape(2, "rect", "2455C3", r)];
    clean(rect([0, 0, 960, 540]));
    // 不到页宽的 0.5% 不说。
    clean(rect([-4, 0, 968, 544]));
    let found = one(rect([900, 100, 156, 100]), FindingKind::OutOfPage);
    assert!(
        found.detail.contains("右边") && found.detail.contains("10%"),
        "{}",
        found.detail
    );
    let found = one(rect([1000, 100, 100, 100]), FindingKind::OutOfPage);
    assert!(found.detail.contains("整个在页面外面"), "{}", found.detail);

    // 转了 90° 的按转过以后的看：躺着放得下，立起来就出去了。
    let mut turned = rect([300, 10, 500, 40]);
    turned[0].frame.as_mut().unwrap().value.rotation = 90 * 60_000;
    one(turned, FindingKind::OutOfPage);

    // 组合当一个东西说。
    let mut group = element(
        2,
        Kind::Group(rect([900, 100, 156, 100])),
        [900, 100, 156, 100],
    );
    one(vec![group.clone()], FindingKind::OutOfPage);
    group.hidden = true;
    clean(vec![group]);
}

#[test]
fn overlap() {
    use FindingKind::Overlap;
    let under = || text(2, &zh(40), 20, [50, 50, 200, 96]);
    let over = |r| text(3, &zh(10), 20, r);
    let found = one(vec![under(), over([60, 70, 200, 24])], Overlap);
    assert_eq!(found.id, "3");
    assert!(found.detail.contains("编号 2"), "{}", found.detail);
    clean(vec![under(), over([50, 150, 200, 24])]);

    // 空着的大框不算：字只占最上面一行。
    let tall = || text(2, "标题", 20, [50, 50, 400, 300]);
    clean(vec![tall(), over([60, 200, 200, 24])]);
    // 字短的那一侧放着图也不算。
    clean(vec![tall(), picture(3, [200, 50, 200, 100])]);
    let found = one(vec![under(), picture(3, [60, 60, 100, 60])], Overlap);
    assert!(found.detail.contains("图片"), "{}", found.detail);

    // 字写在没字的形状上、组合里面彼此之间，不算。
    clean(vec![
        shape(2, "rect", "FFFFFF", [40, 40, 300, 200]),
        over([60, 70, 200, 24]),
    ]);
    let group = Kind::Group(vec![under(), over([60, 70, 200, 24])]);
    clean(vec![element(9, group, [50, 50, 210, 96])]);

    // 填了色的框盖住下面的字，自己的字不在那儿也算。
    let mut card = text(3, "卡片", 20, [50, 80, 300, 200]);
    card.fill = solid("FFFFFF");
    card.text.as_mut().unwrap().anchor = at("b".into());
    one(vec![under(), card], Overlap);

    // 表格压着字。
    let table = table(3, &[&["甲", "乙"]], 40, [50, 80, 300, 40]);
    one(vec![under(), table], Overlap);
}

#[test]
fn empty_placeholder() {
    let empty = |kind| slot(kind, text(2, "", 20, [50, 50, 200, 100]));
    let found = one(vec![empty(SlotKind::Chart)], FindingKind::EmptyPlaceholder);
    assert!(found.detail.contains("ppt_chart"), "{}", found.detail);
    let found = one(vec![empty(SlotKind::Body)], FindingKind::EmptyPlaceholder);
    assert!(!found.detail.contains("ppt_chart"), "{}", found.detail);
    for kind in [SlotKind::Footer, SlotKind::Number, SlotKind::Date] {
        clean(vec![empty(kind)]);
    }
    clean(vec![slot(
        SlotKind::Body,
        text(2, "正文", 20, [50, 50, 200, 100]),
    )]);
    clean(vec![slot(
        SlotKind::Picture,
        picture(2, [50, 50, 200, 100]),
    )]);
    // 不是占位符的空框不管。
    clean(vec![text(2, "", 20, [50, 50, 200, 100])]);
}

#[test]
fn contrast() {
    use FindingKind::{CannotTell, LowContrast};
    let words = |color: &str| {
        let mut e = text(5, "看得清吗", 20, [100, 100, 200, 30]);
        e.text.as_mut().unwrap().paras[0].spans[0].props.color = at(Some(rgb(color)));
        e
    };
    clean(vec![words("767676")]);
    let found = one(vec![words("F2A33A")], LowContrast);
    assert!(
        found.detail.contains("#F2A33A") && found.detail.contains("2.1:1"),
        "{}",
        found.detail
    );

    // 底是下面盖住它的那个形状，最上面的算；形状没盖住它的中心就不算。
    let dark = || shape(2, "rect", "101A30", [50, 50, 400, 200]);
    clean(vec![dark(), words("FFFFFF")]);
    one(vec![dark(), words("222222")], LowContrast);
    let pale = shape(3, "ellipse", "F0F0F0", [60, 60, 300, 120]);
    one(vec![dark(), pale, words("FFFFFF")], LowContrast);
    let aside = shape(3, "ellipse", "F0F0F0", [60, 60, 50, 120]);
    clean(vec![dark(), aside, words("FFFFFF")]);
    // 自己填的色优先。
    let mut own = words("FFFFFF");
    own.fill = solid("101A30");
    clean(vec![own]);

    // 渐变、半透明的说不准，不报；图片上的写判断不了，一页一条。
    let mut gradient = dark();
    gradient.fill = Some(at(Fill::Gradient(vec![(0, rgb("FFFFFF"))])));
    clean(vec![gradient, words("FFFFFF")]);
    let mut glass = dark();
    glass.fill = Some(at(Fill::Solid(Color {
        alpha: 50_000,
        ..rgb("FFFFFF")
    })));
    clean(vec![glass, words("FFFFFF")]);
    let mut second = words("FFFFFF");
    second.frame = frame([100, 200, 200, 30]);
    let found = one(
        vec![picture(2, [50, 50, 400, 300]), words("FFFFFF"), second],
        CannotTell,
    );
    assert!(found.detail.contains("2 个"), "{}", found.detail);

    // 表格逐格看，一张表一条。
    let mut pale = table(2, &[&["甲", "乙"], &["丙", "丁"]], 40, [50, 50, 400, 80]);
    let Kind::Table(t) = &mut pale.kind else {
        unreachable!()
    };
    for cell in &mut t.rows[1].cells {
        cell.fill = solid("202020");
    }
    let found = one(vec![pale], LowContrast);
    assert!(found.detail.starts_with("A2 格"), "{}", found.detail);
}

/// 模板带着的背景图全稿说一次，不一页一条。
#[test]
fn backdrop() {
    let mut deck = deck(vec![vec![text(2, "正文", 20, [50, 50, 200, 30])]; 5]);
    for page in &mut deck.pages {
        page.background = Some(Sourced {
            value: Fill::Picture(None),
            from: Layer::Master,
        });
    }
    let found = all(&deck);
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_eq!(found[0].kind, FindingKind::CannotTell);
    assert!(found[0].detail.contains("5 页"), "{}", found[0].detail);
}

/// 同一个字体全稿一条，落在第一次出现的地方；没用到的不算。
#[cfg(target_os = "macos")]
#[test]
fn fonts() {
    let set = |words: &str, latin: &str, ea: &str| {
        let mut e = text(2, words, 20, [50, 50, 400, 30]);
        let props = &mut e.text.as_mut().unwrap().paras[0].spans[0].props;
        props.latin.value.name = latin.into();
        props.ea.value.name = ea.into();
        vec![e]
    };
    let found = all(&deck(vec![
        set("都是中文", "没用到的字体", "宋体-简"),
        set("苹方", "Arial", "苹方-简"),
        set("again 又一次", "arial", "苹方-简"),
        set("空的", "", ""),
    ]));
    assert_eq!(found.len(), 1, "{found:#?}");
    assert_eq!(found[0].kind, FindingKind::FontMissing);
    assert_eq!((found[0].page, found[0].id.as_str()), (2, "2"));
    assert!(
        found[0].detail.contains("微软雅黑") && found[0].detail.contains("2 处"),
        "{}",
        found[0].detail
    );
}

#[test]
fn pages_and_limits() {
    let outside = |id| shape(id, "rect", "2455C3", [1000, 0, 10, 10]);
    let many: Vec<_> = (2..52).map(outside).collect();
    let deck = deck(vec![many; 12]);
    let found = check(&deck, Some(&[2, 2, 99]), &Cancel::new()).unwrap();
    assert_eq!(found.len(), 40);
    assert!(found.iter().all(|f| f.page == 2));
    assert!(found[39].detail.contains("11 条"), "{}", found[39].detail);
    let found = all(&deck);
    assert_eq!(found.len(), 400);
    assert!(
        found[399].detail.contains("全稿还有约 210 条"),
        "{}",
        found[399].detail
    );

    let cancel = Cancel::new();
    cancel.cancel();
    assert!(check(&deck, None, &cancel).is_err());
}

#[test]
fn extremes() {
    // 没有位置的、框高框宽是 0 的：不猜。
    let mut nowhere = text(2, &zh(50), 20, [0; 4]);
    nowhere.frame = None;
    clean(vec![nowhere]);
    clean(vec![text(2, &zh(50), 20, [50, 50, 0, 0])]);
    clean(vec![text(2, &zh(50), 20, [50, 50, 200, 0])]);

    // 超长的一个词、上万段、页尺寸和位置极端：不崩、不慢。
    let word = text(2, &"m".repeat(300_000), 20, [50, 50, 200, 100]);
    assert_eq!(kinds(vec![word]), [("2".to_owned(), FindingKind::Overflow)]);
    let quotes = text(2, &"“".repeat(100_000), 20, [50, 50, 200, 100]);
    assert_eq!(
        kinds(vec![quotes]),
        [("2".to_owned(), FindingKind::Overflow)]
    );
    let paras = text(2, &vec!["段"; 20_000].join("\n"), 20, [50, 50, 200, 100]);
    assert_eq!(
        kinds(vec![paras]),
        [("2".to_owned(), FindingKind::Overflow)]
    );
    let mut far = text(2, "远", 20, [0, 0, 100, 100]);
    far.frame = Some(at(Frame {
        x: i64::MAX,
        y: i64::MIN,
        width: i64::MAX,
        height: i64::MAX,
        rotation: i64::MAX,
        ..Frame::default()
    }));
    for size in [0, -1, 1, i64::MAX] {
        let mut deck = deck(vec![vec![far.clone(), table(3, &[&["甲"]], 0, [0; 4])]]);
        deck.size = Size {
            width: size,
            height: size,
        };
        all(&deck);
    }
    // 元素太多：只查一部分，说出来。
    let crowd = (2..5002).map(|id| text(id, "挤", 20, [50, 50, 100, 30]));
    let found = all(&deck(vec![crowd.collect()]));
    assert_eq!(found.len(), 40);
}

fn show(name: &str, found: &[Finding]) {
    println!("{name}：{} 条", found.len());
    for f in found {
        let Finding {
            page,
            id,
            name,
            kind,
            detail,
        } = f;
        println!("  第 {page} 页 {id}「{name}」{kind:?} {detail}");
    }
}

#[test]
fn samples_are_stable() {
    for (name, bytes) in samples::all() {
        let doc = Document::open(bytes, &Open::default()).unwrap();
        let found = all(doc.deck());
        assert_eq!(found, all(doc.deck()), "{name}");
        show(name, &found);
    }
}

/// `cargo test --release -p engine-ppt --features samples --test check -- --ignored --nocapture`
#[test]
#[ignore]
fn speed() {
    let page = || {
        let mut elements = vec![text(2, "这一页的标题", 30, [50, 30, 800, 50])];
        elements.extend((0..8i64).map(|i| {
            let words = format!("第 {i} 段，{}with some English words.", zh(120));
            text(
                3 + i as u32,
                &words,
                14,
                [50 + i % 2 * 430, 90 + i / 2 * 100, 400, 90],
            )
        }));
        elements.push(table(
            20,
            &[&["甲", "乙", "丙"] as &[&str]; 8],
            12,
            [50, 490, 800, 40],
        ));
        elements
    };
    let deck = deck((0..200).map(|_| page()).collect());
    let start = std::time::Instant::now();
    let found = all(&deck);
    println!("200 页 {:?}，{} 条", start.elapsed(), found.len());
    assert!(start.elapsed().as_millis() < 1000);
}

/// 真实文稿逐条看：`cargo test -p engine-ppt --features samples --test check real -- --ignored --nocapture`
#[test]
#[ignore]
fn real() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../local");
    for dir in [
        "ppt/masters",
        "tmp/default",
        "ppt/samples/poi",
        "ppt/samples/own",
        "ppt/samples/lo",
    ] {
        let Ok(files) = std::fs::read_dir(root.join(dir)) else {
            continue;
        };
        let mut files: Vec<_> = files.map(|f| f.unwrap().path()).collect();
        files.sort();
        for path in files.into_iter().filter(|p| p.is_file()) {
            let Ok(doc) = Document::open(std::fs::read(&path).unwrap(), &Open::default()) else {
                continue;
            };
            show(&path.display().to_string(), &all(doc.deck()));
        }
    }
}

#[test]
fn vertical_merge_grows_last_row() {
    let long = "甲\n乙\n丙\n丁\n戊\n己\n庚\n辛\n壬\n癸";
    let mut e = table(2, &[&[long], &[""]], 15, [50, 50, 400, 30]);
    let Kind::Table(t) = &mut e.kind else {
        panic!()
    };
    t.rows[0].cells[0].row_span = 2;
    t.rows[1].cells[0].covered = true;
    let found = one(vec![e], FindingKind::Overflow);
    assert!(found.detail.contains("第 2 行"), "{}", found.detail);
}

#[test]
fn preset_shape_text_rectangle() {
    clean(vec![text(2, &zh(40), 20, [50, 50, 200, 100])]);
    for geometry in [
        "ellipse",
        "triangle",
        "diamond",
        "rightArrow",
        "leftArrow",
        "hexagon",
        "parallelogram",
    ] {
        let mut e = shape(2, geometry, "FFFFFF", [50, 50, 200, 100]);
        e.text = Some(body(&zh(40), 20));
        let found = all(&deck(vec![vec![e.clone()]]));
        assert!(
            found.iter().any(|f| f.kind == FindingKind::Overflow),
            "{geometry}: {found:?}"
        );
        e.text = Some(body("字", 20));
        clean(vec![e]);
    }
    let mut e = shape(2, "roundRect", "FFFFFF", [50, 50, 200, 100]);
    e.text = Some(body(&zh(40), 20));
    let found = all(&deck(vec![vec![e]]));
    assert!(
        found.iter().any(|f| f.kind == FindingKind::Overflow),
        "{found:?}"
    );
    let mut e = shape(2, "ellipse", "FFFFFF", [50, 50, 200, 100]);
    let mut b = body(&zh(9), 20);
    b.wrap = at(false);
    e.text = Some(b);
    let found = one(vec![e], FindingKind::Overflow);
    assert!(found.detail.contains("不折行"));
    let mut e = shape(2, "star5", "FFFFFF", [50, 50, 200, 100]);
    e.text = Some(body("字", 20));
    let found = all(&deck(vec![vec![e]]));
    assert!(
        found
            .iter()
            .any(|f| f.kind == FindingKind::CannotTell && f.detail.contains("矩形")),
        "{found:?}"
    );
}

/// 四行 20 磅正好 96 磅：Avenir Next 自然行高 1.37，PowerPoint 照样按 1.2 排，放得下；
/// Zapfino（3.4）用自己的，放不下。
#[cfg(target_os = "macos")]
#[test]
fn line_height_ignores_the_font_unless_it_is_huge() {
    for (font, overflow) in [("Avenir Next", false), ("Zapfino", true)] {
        let mut e = text(2, "abcd\nefgh\nijkl\nmnop", 20, [50, 50, 200, 96]);
        for para in &mut e.text.as_mut().unwrap().paras {
            para.spans[0].props.latin.value.name = font.into();
        }
        let found = all(&deck(vec![vec![e]]));
        assert_eq!(
            found.iter().any(|f| f.kind == FindingKind::Overflow),
            overflow,
            "{font} {found:?}"
        );
    }
}

fn run(
    bytes: &[u8],
    edits: serde_json::Value,
) -> Result<engine_ppt::edit::Edited, engine_ppt::edit::Refused> {
    let spec = serde_json::from_value(json!({"edits": edits})).unwrap();
    engine_ppt::edit::change(
        bytes,
        &spec,
        &|_| Err("没有图".into()),
        engine_ppt::Limits::default(),
        &Cancel::new(),
    )
}
fn report() -> Vec<u8> {
    samples::report()
}
fn read(bytes: Vec<u8>) -> Document {
    Document::open(bytes, &Open::default()).unwrap()
}
fn rewrite(bytes: &[u8], path: &str, change: impl FnOnce(String) -> String) -> Vec<u8> {
    use std::io::{Cursor, Read, Write};
    let mut input = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut output = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let mut change = Some(change);
    for i in 0..input.len() {
        let mut entry = input.by_index(i).unwrap();
        let name = entry.name().unwrap().into_owned();
        if name == path {
            let mut xml = String::new();
            entry.read_to_string(&mut xml).unwrap();
            output
                .start_file(name, zip::write::SimpleFileOptions::default())
                .unwrap();
            output
                .write_all(change.take().unwrap()(xml).as_bytes())
                .unwrap();
        } else {
            output.raw_copy_file(entry).unwrap();
        }
    }
    assert!(change.is_none());
    output.finish().unwrap().into_inner()
}

#[test]
fn hidden_master_artwork_does_not_affect_check() {
    let made = run(&report(), json!([{"action":"add","page":4,"object":{"name":"体检文字","text":"黑字","box":[10,10,20,10],"color":"#000000"}}])).unwrap();
    let bytes = rewrite(&made.bytes, "ppt/slideMasters/slideMaster1.xml", |s| {
        s.replace("</p:spTree>", r#"<p:sp><p:nvSpPr><p:cNvPr id="99" name="黑底"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="30000000" cy="30000000"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom><a:solidFill><a:srgbClr val="000000"/></a:solidFill></p:spPr></p:sp></p:spTree>"#)
    });
    let check = |bytes| {
        let doc = read(bytes);
        assert_eq!(
            doc.deck().page_layout(&doc.deck().pages[3]).unwrap().part,
            "ppt/slideLayouts/slideLayout3.xml"
        );
        engine_ppt::check::check(doc.deck(), Some(&[4]), &Cancel::new())
            .unwrap()
            .iter()
            .any(|f| f.name == "体检文字" && f.kind == engine_ppt::check::FindingKind::LowContrast)
    };
    assert!(check(bytes.clone()));
    let wrong = [
        ("ppt/slides/slide4.xml", "<p:sld "),
        ("ppt/slideLayouts/slideLayout3.xml", "<p:sldLayout "),
    ]
    .map(|(part, tag)| {
        let hidden = rewrite(&bytes, part, |s| {
            s.replacen(tag, &format!("{tag}showMasterSp=\"0\" "), 1)
        });
        check(hidden)
    });
    assert_eq!(wrong, [false, false]);
}

#[test]
fn round_rect_adjustment_affects_text_rectangle() {
    let source = run(&report(), json!([{"action":"add","page":4,"object":{"name":"圆角写字框","shape":"round_rect","text":"一二三四五六七八九十","box":[10,35,22,5],"font_size":20}}])).unwrap().bytes;
    let changed = rewrite(&source, "ppt/slides/slide4.xml", |s| {
        s.replace(r#"<a:prstGeom prst="roundRect"><a:avLst/></a:prstGeom>"#, r#"<a:prstGeom prst="roundRect"><a:avLst><a:gd name="adj" fmla="val 50000"/></a:avLst></a:prstGeom>"#)
    });
    let invalid = rewrite(&source, "ppt/slides/slide4.xml", |s| {
        s.replace(r#"<a:prstGeom prst="roundRect"><a:avLst/></a:prstGeom>"#, r#"<a:prstGeom prst="roundRect"><a:avLst><a:gd name="adj" fmla="*/ 2 3 4"/></a:avLst></a:prstGeom>"#)
    });
    let a = read(source);
    let b = read(changed);
    let invalid = read(invalid);
    let read_adjustments = |doc: &Document| {
        serde_json::to_value(
            doc.deck().pages[3]
                .walk()
                .find(|e| e.name == "圆角写字框")
                .unwrap(),
        )
        .unwrap()["geometry_adjustments"]
            .clone()
    };
    assert_eq!(read_adjustments(&a), serde_json::Value::Null);
    assert_eq!(
        read_adjustments(&b),
        json!({"adj": 50000}),
        "形状的调整值没有进入体检模型"
    );
    assert_eq!(read_adjustments(&invalid), serde_json::Value::Null);
    let options = engine_ppt::read::ReadOptions {
        scope: engine_ppt::read::Scope {
            pages: Some("4".into()),
            ..Default::default()
        },
        ..Default::default()
    };
    let a_read = a.read(&options).unwrap();
    let b_read = b.read(&options).unwrap();
    assert_eq!(a_read.text, b_read.text);
    assert_eq!(
        serde_json::to_value(a_read.pages).unwrap(),
        serde_json::to_value(b_read.pages).unwrap()
    );
    let change = engine_ppt::readback::run(&a, &b, &Cancel::new()).unwrap();
    assert!(!change.same_content);
    assert!(!change.uncovered);
    assert_eq!(change.sections["objects"].len(), 1, "{:?}", change.counts);
    assert_eq!(all(a.deck()), all(invalid.deck()));
}

#[test]
fn page_and_layout_background_visibility() {
    let items = vec![
        text(2, "母版", 20, [50, 50, 100, 40]),
        text(3, "版式", 20, [350, 50, 100, 40]),
    ];
    let mut deck = deck(vec![items.clone(), items.clone(), items]);
    let at = deck.pages[0].layout;
    deck.masters[at.master]
        .elements
        .push(shape(90, "rect", "000000", [0, 0, 250, 200]));
    deck.masters[at.master].layouts[at.layout]
        .elements
        .push(shape(91, "rect", "000000", [300, 0, 250, 200]));
    deck.pages[0].show_master_shapes = false;
    deck.pages[1].show_master_shapes = true;
    deck.pages[2].show_master_shapes = false;
    let contrast = |deck: &Deck| {
        all(deck)
            .into_iter()
            .filter(|f| f.kind == FindingKind::LowContrast)
            .map(|f| (f.page, f.id))
            .collect::<Vec<_>>()
    };
    assert_eq!(contrast(&deck), [(2, "2".into()), (2, "3".into())]);
    deck.masters[at.master].layouts[at.layout].show_master_shapes = false;
    assert_eq!(contrast(&deck), [(2, "3".into())]);
}

#[test]
fn column_gap_and_tab_stop() {
    let mut e = text(2, &zh(40), 20, [50, 50, 200, 96]);
    let t = e.text.as_mut().unwrap();
    t.columns = at(2);
    t.column_gap = at(70 * 12700);
    one(vec![e], FindingKind::Overflow);
    let mut e = text(2, "A\tB", 16, [50, 50, 85, 60]);
    let t = e.text.as_mut().unwrap();

    t.paras[0].tabs = vec![(90 * 12700, "l".into())];
    t.wrap = at(false);
    assert!(
        kinds(vec![e])
            .iter()
            .any(|(_, k)| *k == FindingKind::Overflow)
    );
}

#[test]
#[ignore]
fn local_collection() {
    let mut paths = vec![std::path::PathBuf::from("../../local/ppt")];
    let mut count = 0;
    let mut skipped = 0;
    let mut kinds = std::collections::BTreeMap::new();
    while let Some(path) = paths.pop() {
        if path.is_dir() {
            paths.extend(std::fs::read_dir(&path).unwrap().map(|e| e.unwrap().path()));
            continue;
        }
        if !path.extension().and_then(|s| s.to_str()).is_some_and(|s| {
            matches!(
                s.to_ascii_lowercase().as_str(),
                "pptx" | "pptm" | "potx" | "potm" | "ppsx" | "ppsm"
            )
        }) {
            continue;
        }
        let Ok(doc) = Document::open(std::fs::read(&path).unwrap(), &Open::default()) else {
            skipped += 1;
            continue;
        };
        count += 1;
        for finding in all(doc.deck()) {
            *kinds.entry(format!("{:?}", finding.kind)).or_insert(0usize) += 1;
            if finding.kind == FindingKind::Overflow {
                println!("{count}/{} {}", finding.page, finding.detail);
            }
        }
    }
    println!("文稿 {count}，打不开 {skipped}，{kinds:?}");
    assert!(count > 0);
}
