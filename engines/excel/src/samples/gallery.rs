//! 图表补全、图片的样本（feature `samples`，`docs/decisions/0016`）：照 Excel 存的样子手写，不经过本引擎的写入器。
//! 图片的字节也在这里现拼（PNG、JPEG、GIF 各写一个最小的编码器），不下载、不进 Git。
//!
//! `gallery.xlsx`：
//! - 「月度」A1:D13（月份、销量、收入、利润率（百分比））。drawing 里四个东西：组合图（柱形「收入」+ 次坐标轴上的
//!   折线「利润率」，「销量」藏着）；一个组合（柱形图「销量」、面积图「收入走势」、图片「照片」）；图片「logo」
//!   （随格子移动、不随格子缩放，A15:C17）；图片「logo 副本」（`oneCellAnchor`，和 logo 共用一条关系）。
//! - 「散点」A1:B11（温度、销量），一张散点图。

const DECL: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n";
const MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const PKG: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const XDR: &str = "http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing";
const A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";
const C: &str = "http://schemas.openxmlformats.org/drawingml/2006/chart";
const C15: &str = "http://schemas.microsoft.com/office/drawing/2012/chart";
const CT: &str = "application/vnd.openxmlformats-officedocument";

// ---------- 图片 ----------

fn crc32(data: &[u8]) -> u32 {
    let mut c = 0xFFFF_FFFFu32;
    for &b in data {
        c ^= u32::from(b);
        for _ in 0..8 {
            c = if c & 1 == 1 {
                0xEDB8_8320 ^ (c >> 1)
            } else {
                c >> 1
            };
        }
    }
    !c
}

fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for &x in data {
        a = (a + u32::from(x)) % 65521;
        b = (b + a) % 65521;
    }
    (b << 16) | a
}

/// zlib 包着的不压缩 deflate 块。
fn zlib_stored(data: &[u8]) -> Vec<u8> {
    let mut out = vec![0x78, 0x01];
    let chunks: Vec<&[u8]> = data.chunks(65535).collect();
    for (i, c) in chunks.iter().enumerate() {
        out.push(u8::from(i + 1 == chunks.len()));
        let len = c.len() as u16;
        out.extend(len.to_le_bytes());
        out.extend((!len).to_le_bytes());
        out.extend_from_slice(c);
    }
    out.extend(adler32(data).to_be_bytes());
    out
}

/// RGB 的 PNG：`pixel(x, y)` 给颜色。
fn png(w: u32, h: u32, pixel: impl Fn(u32, u32) -> [u8; 3]) -> Vec<u8> {
    let chunk = |out: &mut Vec<u8>, kind: &[u8], data: &[u8]| {
        out.extend((data.len() as u32).to_be_bytes());
        let mut body = kind.to_vec();
        body.extend_from_slice(data);
        out.extend_from_slice(&body);
        out.extend(crc32(&body).to_be_bytes());
    };
    let mut out = vec![0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];
    let mut ihdr = vec![];
    ihdr.extend(w.to_be_bytes());
    ihdr.extend(h.to_be_bytes());
    ihdr.extend([8, 2, 0, 0, 0]);
    chunk(&mut out, b"IHDR", &ihdr);
    let mut raw = vec![];
    for y in 0..h {
        raw.push(0);
        for x in 0..w {
            raw.extend(pixel(x, y));
        }
    }
    chunk(&mut out, b"IDAT", &zlib_stored(&raw));
    chunk(&mut out, b"IEND", &[]);
    out
}

/// JPEG 标准亮度表（附录 K.3）的 DC、AC 码长和值。
const DC_BITS: [u8; 16] = [0, 1, 5, 1, 1, 1, 1, 1, 1, 0, 0, 0, 0, 0, 0, 0];
const AC_BITS: [u8; 16] = [0, 2, 1, 3, 3, 2, 4, 3, 5, 5, 4, 4, 0, 0, 1, 0x7D];
const AC_VALS: [u8; 162] = [
    0x01, 0x02, 0x03, 0x00, 0x04, 0x11, 0x05, 0x12, 0x21, 0x31, 0x41, 0x06, 0x13, 0x51, 0x61, 0x07,
    0x22, 0x71, 0x14, 0x32, 0x81, 0x91, 0xa1, 0x08, 0x23, 0x42, 0xb1, 0xc1, 0x15, 0x52, 0xd1, 0xf0,
    0x24, 0x33, 0x62, 0x72, 0x82, 0x09, 0x0a, 0x16, 0x17, 0x18, 0x19, 0x1a, 0x25, 0x26, 0x27, 0x28,
    0x29, 0x2a, 0x34, 0x35, 0x36, 0x37, 0x38, 0x39, 0x3a, 0x43, 0x44, 0x45, 0x46, 0x47, 0x48, 0x49,
    0x4a, 0x53, 0x54, 0x55, 0x56, 0x57, 0x58, 0x59, 0x5a, 0x63, 0x64, 0x65, 0x66, 0x67, 0x68, 0x69,
    0x6a, 0x73, 0x74, 0x75, 0x76, 0x77, 0x78, 0x79, 0x7a, 0x83, 0x84, 0x85, 0x86, 0x87, 0x88, 0x89,
    0x8a, 0x92, 0x93, 0x94, 0x95, 0x96, 0x97, 0x98, 0x99, 0x9a, 0xa2, 0xa3, 0xa4, 0xa5, 0xa6, 0xa7,
    0xa8, 0xa9, 0xaa, 0xb2, 0xb3, 0xb4, 0xb5, 0xb6, 0xb7, 0xb8, 0xb9, 0xba, 0xc2, 0xc3, 0xc4, 0xc5,
    0xc6, 0xc7, 0xc8, 0xc9, 0xca, 0xd2, 0xd3, 0xd4, 0xd5, 0xd6, 0xd7, 0xd8, 0xd9, 0xda, 0xe1, 0xe2,
    0xe3, 0xe4, 0xe5, 0xe6, 0xe7, 0xe8, 0xe9, 0xea, 0xf1, 0xf2, 0xf3, 0xf4, 0xf5, 0xf6, 0xf7, 0xf8,
    0xf9, 0xfa,
];

/// 整块中灰的灰度 JPEG（宽高取 8 的倍数）：每块 DC 差 0（码 `00`）、AC 只有 EOB（码 `1010`）。
fn jpeg_gray(w: u16, h: u16) -> Vec<u8> {
    let seg = |out: &mut Vec<u8>, marker: u8, body: &[u8]| {
        out.extend([0xFF, marker]);
        out.extend(((body.len() + 2) as u16).to_be_bytes());
        out.extend_from_slice(body);
    };
    let mut out = vec![0xFF, 0xD8];
    let mut dqt = vec![0u8];
    dqt.extend([1u8; 64]);
    seg(&mut out, 0xDB, &dqt);
    let mut sof = vec![8];
    sof.extend(h.to_be_bytes());
    sof.extend(w.to_be_bytes());
    sof.extend([1, 1, 0x11, 0]);
    seg(&mut out, 0xC0, &sof);
    let mut dht = vec![0x00];
    dht.extend(DC_BITS);
    dht.extend(0u8..12);
    dht.push(0x10);
    dht.extend(AC_BITS);
    dht.extend(AC_VALS);
    seg(&mut out, 0xC4, &dht);
    seg(&mut out, 0xDA, &[1, 1, 0x00, 0x00, 0x3F, 0x00]);
    let blocks = (u32::from(w) / 8) * (u32::from(h) / 8);
    let mut bits: Vec<bool> = vec![];
    for _ in 0..blocks {
        bits.extend([false, false, true, false, true, false]);
    }
    while !bits.len().is_multiple_of(8) {
        bits.push(true);
    }
    for byte in bits.chunks(8) {
        let b = byte.iter().fold(0u8, |acc, &x| (acc << 1) | u8::from(x));
        out.push(b);
        if b == 0xFF {
            out.push(0);
        }
    }
    out.extend([0xFF, 0xD9]);
    out
}

/// 一色的 GIF（2 色的全局色表）。像素数据每个码前都发一次清除码，码长一直是 3 位。
fn gif(w: u16, h: u16, rgb: [u8; 3]) -> Vec<u8> {
    let mut out = b"GIF89a".to_vec();
    out.extend(w.to_le_bytes());
    out.extend(h.to_le_bytes());
    out.extend([0x80, 0, 0]);
    out.extend(rgb);
    out.extend([0xFF, 0xFF, 0xFF]);
    out.push(0x2C);
    out.extend([0, 0, 0, 0]);
    out.extend(w.to_le_bytes());
    out.extend(h.to_le_bytes());
    out.push(0);
    out.push(2);
    let mut codes: Vec<u16> = vec![];
    for _ in 0..u32::from(w) * u32::from(h) {
        codes.extend([4, 0]);
    }
    codes.push(5);
    let mut data = vec![];
    let (mut acc, mut n) = (0u32, 0u32);
    for c in codes {
        acc |= u32::from(c) << n;
        n += 3;
        while n >= 8 {
            data.push((acc & 0xFF) as u8);
            acc >>= 8;
            n -= 8;
        }
    }
    if n > 0 {
        data.push(acc as u8);
    }
    for c in data.chunks(255) {
        out.push(c.len() as u8);
        out.extend_from_slice(c);
    }
    out.extend([0, 0x3B]);
    out
}

/// 120×40 的 PNG：左半蓝、右半橙（拉伸看得出）。
pub fn logo_png() -> Vec<u8> {
    png(120, 40, |x, _| {
        if x < 60 {
            [0x44, 0x72, 0xC4]
        } else {
            [0xED, 0x7D, 0x31]
        }
    })
}

/// 40×40 的一色 PNG。
pub fn square_png() -> Vec<u8> {
    png(40, 40, |_, _| [0x70, 0xAD, 0x47])
}

/// 64×32 的灰度 JPEG。
pub fn photo_jpeg() -> Vec<u8> {
    jpeg_gray(64, 32)
}

/// 带拍摄方向的 64×32 灰色 JPEG：SOI 后插一段 APP1 `Exif`，IFD0 里只有 Orientation（`big` 是大端的 TIFF）。
pub fn turned_jpeg(orientation: u16, big: bool) -> Vec<u8> {
    let w16 = |x: u16| {
        if big {
            x.to_be_bytes()
        } else {
            x.to_le_bytes()
        }
    };
    let w32 = |x: u32| {
        if big {
            x.to_be_bytes()
        } else {
            x.to_le_bytes()
        }
    };
    let mut tiff: Vec<u8> = if big {
        b"MM\0*".to_vec()
    } else {
        b"II*\0".to_vec()
    };
    tiff.extend(w32(8));
    tiff.extend(w16(1));
    tiff.extend(w16(0x0112));
    tiff.extend(w16(3));
    tiff.extend(w32(1));
    tiff.extend(w16(orientation));
    tiff.extend([0, 0]);
    tiff.extend(w32(0));
    let mut seg = b"Exif\0\0".to_vec();
    seg.extend(tiff);
    let plain = photo_jpeg();
    let mut out = plain[..2].to_vec();
    out.extend([0xFF, 0xE1]);
    out.extend(((seg.len() + 2) as u16).to_be_bytes());
    out.extend(seg);
    out.extend(&plain[2..]);
    out
}

/// 16×16 的一色 GIF。
pub fn dot_gif() -> Vec<u8> {
    gif(16, 16, [0xC0, 0x00, 0x00])
}

/// 认得出、不收的几种和认不出的。
pub fn other_images() -> Vec<(&'static str, Vec<u8>)> {
    let mut tiff = b"II*\0".to_vec();
    tiff.extend(8u32.to_le_bytes());
    tiff.extend(0u16.to_le_bytes());
    tiff.extend(0u32.to_le_bytes());
    vec![
        (
            "images/vector.svg",
            b"<svg xmlns=\"http://www.w3.org/2000/svg\" width=\"10\" height=\"10\"><rect width=\"10\" height=\"10\" fill=\"#4472C4\"/></svg>"
                .to_vec(),
        ),
        ("images/scan.tiff", tiff),
        ("images/fake.png", b"not an image".to_vec()),
    ]
}

// ---------- 工作簿 ----------

fn rels(items: &[(&str, &str, &str)]) -> String {
    let mut out = format!("{DECL}<Relationships xmlns=\"{PKG}\">");
    for (id, kind, target) in items {
        out.push_str(&format!(
            "<Relationship Id=\"{id}\" Type=\"{REL}/{kind}\" Target=\"{target}\"/>"
        ));
    }
    out + "</Relationships>"
}

fn t(at: &str, s: &str) -> String {
    format!("<c r=\"{at}\" t=\"inlineStr\"><is><t>{s}</t></is></c>")
}

fn n(at: &str, v: f64, style: u32) -> String {
    let s = if style > 0 {
        format!(" s=\"{style}\"")
    } else {
        String::new()
    };
    format!("<c r=\"{at}\"{s}><v>{v}</v></c>")
}

fn str_cache(pts: &[String]) -> String {
    let mut out = format!("<c:strCache><c:ptCount val=\"{}\"/>", pts.len());
    for (i, p) in pts.iter().enumerate() {
        out.push_str(&format!("<c:pt idx=\"{i}\"><c:v>{p}</c:v></c:pt>"));
    }
    out + "</c:strCache>"
}

fn num_ref(f: &str, fmt: &str, pts: &[f64]) -> String {
    let mut out = format!(
        "<c:numRef><c:f>{f}</c:f><c:numCache><c:formatCode>{fmt}</c:formatCode><c:ptCount val=\"{}\"/>",
        pts.len()
    );
    for (i, p) in pts.iter().enumerate() {
        out.push_str(&format!("<c:pt idx=\"{i}\"><c:v>{p}</c:v></c:pt>"));
    }
    out + "</c:numCache></c:numRef>"
}

fn tx(cell: &str, name: &str) -> String {
    format!(
        "<c:tx><c:strRef><c:f>{cell}</c:f>{}</c:strRef></c:tx>",
        str_cache(&[name.to_string()])
    )
}

fn fill(rgb: &str) -> String {
    format!("<c:spPr><a:solidFill><a:srgbClr val=\"{rgb}\"/></a:solidFill></c:spPr>")
}

fn months() -> Vec<String> {
    (1..=12).map(|m| format!("{m}月")).collect()
}

const SOLD: [f64; 12] = [
    12.0, 15.0, 11.0, 18.0, 20.0, 26.0, 31.0, 29.0, 22.0, 19.0, 24.0, 35.0,
];
const INCOME: [f64; 12] = [
    120.0, 150.0, 110.0, 180.0, 200.0, 260.0, 310.0, 290.0, 220.0, 190.0, 240.0, 350.0,
];
const MARGIN: [f64; 12] = [
    0.12, 0.15, 0.1, 0.18, 0.2, 0.22, 0.25, 0.24, 0.19, 0.16, 0.2, 0.28,
];

/// 一个「月度」上的系列（分类是月份）。
fn month_ser(idx: u32, col: char, name: &str, vals: &[f64], fmt: &str, extra: &str) -> String {
    format!(
        "<c:ser><c:idx val=\"{idx}\"/><c:order val=\"{idx}\"/>{}{extra}<c:cat><c:strRef><c:f>'月度'!$A$2:$A$13</c:f>{}</c:strRef></c:cat><c:val>{}</c:val></c:ser>",
        tx(&format!("'月度'!${col}$1"), name),
        str_cache(&months()),
        num_ref(&format!("'月度'!${col}$2:${col}$13"), fmt, vals)
    )
}

/// 分类轴 + 数值轴（主坐标轴，Excel 的写法）。
fn axes(cat: u32, val: u32, between: &str) -> String {
    format!(
        "<c:catAx><c:axId val=\"{cat}\"/><c:scaling><c:orientation val=\"minMax\"/></c:scaling><c:delete val=\"0\"/><c:axPos val=\"b\"/><c:numFmt formatCode=\"General\" sourceLinked=\"1\"/><c:majorTickMark val=\"out\"/><c:minorTickMark val=\"none\"/><c:tickLblPos val=\"nextTo\"/><c:crossAx val=\"{val}\"/><c:crosses val=\"autoZero\"/><c:auto val=\"1\"/><c:lblAlgn val=\"ctr\"/><c:lblOffset val=\"100\"/><c:noMultiLvlLbl val=\"0\"/></c:catAx><c:valAx><c:axId val=\"{val}\"/><c:scaling><c:orientation val=\"minMax\"/></c:scaling><c:delete val=\"0\"/><c:axPos val=\"l\"/><c:majorGridlines/><c:numFmt formatCode=\"General\" sourceLinked=\"1\"/><c:majorTickMark val=\"out\"/><c:minorTickMark val=\"none\"/><c:tickLblPos val=\"nextTo\"/><c:crossAx val=\"{cat}\"/><c:crosses val=\"autoZero\"/><c:crossBetween val=\"{between}\"/></c:valAx>"
    )
}

fn chart(title: &str, plots: &str, legend: &str) -> String {
    let legend = if legend.is_empty() {
        String::new()
    } else {
        format!("<c:legend><c:legendPos val=\"{legend}\"/><c:overlay val=\"0\"/></c:legend>")
    };
    format!(
        "{DECL}<c:chartSpace xmlns:c=\"{C}\" xmlns:a=\"{A}\" xmlns:r=\"{REL}\"><c:date1904 val=\"0\"/><c:lang val=\"zh-CN\"/><c:roundedCorners val=\"0\"/><c:chart><c:title><c:tx><c:rich><a:bodyPr/><a:lstStyle/><a:p><a:pPr><a:defRPr/></a:pPr><a:r><a:rPr lang=\"zh-CN\"/><a:t>{title}</a:t></a:r></a:p></c:rich></c:tx><c:overlay val=\"0\"/></c:title><c:autoTitleDeleted val=\"0\"/><c:plotArea><c:layout/>{plots}</c:plotArea>{legend}<c:plotVisOnly val=\"1\"/><c:dispBlanksAs val=\"gap\"/></c:chart><c:printSettings><c:headerFooter/><c:pageMargins b=\"0.75\" l=\"0.7\" r=\"0.7\" t=\"0.75\" header=\"0.3\" footer=\"0.3\"/><c:pageSetup/></c:printSettings></c:chartSpace>"
    )
}

/// 组合图：柱形「收入」（「销量」藏着）+ 次坐标轴上的折线「利润率」。
fn combo_chart() -> String {
    let bar = "<c:invertIfNegative val=\"0\"/>";
    let hidden = month_ser(
        0,
        'B',
        "销量",
        &SOLD,
        "General",
        &format!("{}{bar}", fill("A5A5A5")),
    )
    .replacen("<c:ser>", "<c15:ser>", 1)
    .replace("</c:ser>", "</c15:ser>");
    let plots = format!(
        "<c:barChart><c:barDir val=\"col\"/><c:grouping val=\"clustered\"/><c:varyColors val=\"0\"/>{}<c:gapWidth val=\"150\"/><c:axId val=\"10\"/><c:axId val=\"20\"/><c:extLst><c:ext uri=\"{{02D57815-91ED-43cb-92C2-25804820EDAC}}\" xmlns:c15=\"{C15}\"><c15:filteredBarSeries>{hidden}</c15:filteredBarSeries></c:ext></c:extLst></c:barChart><c:lineChart><c:grouping val=\"standard\"/><c:varyColors val=\"0\"/>{}<c:marker val=\"1\"/><c:axId val=\"30\"/><c:axId val=\"40\"/></c:lineChart>{}<c:valAx><c:axId val=\"40\"/><c:scaling><c:orientation val=\"minMax\"/></c:scaling><c:delete val=\"0\"/><c:axPos val=\"r\"/><c:numFmt formatCode=\"0%\" sourceLinked=\"1\"/><c:majorTickMark val=\"out\"/><c:minorTickMark val=\"none\"/><c:tickLblPos val=\"nextTo\"/><c:crossAx val=\"30\"/><c:crosses val=\"max\"/><c:crossBetween val=\"between\"/></c:valAx><c:catAx><c:axId val=\"30\"/><c:scaling><c:orientation val=\"minMax\"/></c:scaling><c:delete val=\"1\"/><c:axPos val=\"b\"/><c:majorTickMark val=\"out\"/><c:minorTickMark val=\"none\"/><c:tickLblPos val=\"nextTo\"/><c:crossAx val=\"40\"/><c:crosses val=\"autoZero\"/><c:auto val=\"1\"/><c:lblAlgn val=\"ctr\"/><c:lblOffset val=\"100\"/><c:noMultiLvlLbl val=\"0\"/></c:catAx>",
        month_ser(
            1,
            'C',
            "收入",
            &INCOME,
            "General",
            &format!("{}{bar}", fill("4472C4"))
        ),
        month_ser(
            2,
            'D',
            "利润率",
            &MARGIN,
            "0%",
            "<c:spPr><a:ln w=\"28575\" cap=\"rnd\"><a:solidFill><a:srgbClr val=\"ED7D31\"/></a:solidFill><a:round/></a:ln></c:spPr><c:marker><c:symbol val=\"none\"/></c:marker>"
        ) + "",
        axes(10, 20, "between")
    );
    // 折线系列的 smooth 在 val 后面。
    let plots = plots.replace(
        "</c:val></c:ser><c:marker val=\"1\"/>",
        "</c:val><c:smooth val=\"0\"/></c:ser><c:marker val=\"1\"/>",
    );
    chart("收入和利润率", &plots, "b")
}

fn column_chart() -> String {
    let plots = format!(
        "<c:barChart><c:barDir val=\"col\"/><c:grouping val=\"clustered\"/><c:varyColors val=\"0\"/>{}<c:gapWidth val=\"150\"/><c:axId val=\"10\"/><c:axId val=\"20\"/></c:barChart>{}",
        month_ser(
            0,
            'B',
            "销量",
            &SOLD,
            "General",
            &format!("{}<c:invertIfNegative val=\"0\"/>", fill("A5A5A5"))
        ),
        axes(10, 20, "between")
    );
    chart("销量", &plots, "")
}

fn area_chart() -> String {
    let plots = format!(
        "<c:areaChart><c:grouping val=\"standard\"/><c:varyColors val=\"0\"/>{}<c:axId val=\"10\"/><c:axId val=\"20\"/></c:areaChart>{}",
        month_ser(0, 'C', "收入", &INCOME, "General", &fill("4472C4")),
        axes(10, 20, "midCat")
    );
    chart("收入走势", &plots, "")
}

const TEMPS: [f64; 10] = [12.0, 15.5, 18.0, 21.0, 23.5, 26.0, 28.0, 30.5, 32.0, 35.0];
const SALES: [f64; 10] = [20.0, 26.0, 31.0, 40.0, 44.0, 52.0, 61.0, 66.0, 70.0, 82.0];

fn scatter_chart() -> String {
    let ax = |id: u32, pos: &str, grid: &str, cross: u32| {
        format!(
            "<c:valAx><c:axId val=\"{id}\"/><c:scaling><c:orientation val=\"minMax\"/></c:scaling><c:delete val=\"0\"/><c:axPos val=\"{pos}\"/>{grid}<c:numFmt formatCode=\"General\" sourceLinked=\"1\"/><c:majorTickMark val=\"out\"/><c:minorTickMark val=\"none\"/><c:tickLblPos val=\"nextTo\"/><c:crossAx val=\"{cross}\"/><c:crosses val=\"autoZero\"/><c:crossBetween val=\"midCat\"/></c:valAx>"
        )
    };
    let plots = format!(
        "<c:scatterChart><c:scatterStyle val=\"lineMarker\"/><c:varyColors val=\"0\"/><c:ser><c:idx val=\"0\"/><c:order val=\"0\"/>{}<c:spPr><a:ln w=\"19050\" cap=\"rnd\"><a:noFill/><a:round/></a:ln></c:spPr><c:marker><c:symbol val=\"circle\"/><c:size val=\"5\"/></c:marker><c:xVal>{}</c:xVal><c:yVal>{}</c:yVal><c:smooth val=\"0\"/></c:ser><c:axId val=\"10\"/><c:axId val=\"20\"/></c:scatterChart>{}{}",
        tx("'散点'!$B$1", "销量"),
        num_ref("'散点'!$A$2:$A$11", "General", &TEMPS),
        num_ref("'散点'!$B$2:$B$11", "General", &SALES),
        ax(10, "b", "", 20),
        ax(20, "l", "<c:majorGridlines/>", 10)
    );
    chart("温度和销量", &plots, "")
}

fn pos(tag: &str, col: u32, row: u32) -> String {
    format!(
        "<xdr:{tag}><xdr:col>{col}</xdr:col><xdr:colOff>0</xdr:colOff><xdr:row>{row}</xdr:row><xdr:rowOff>0</xdr:rowOff></xdr:{tag}>"
    )
}

fn xfrm(tag: &str, (x, y): (i64, i64), (cx, cy): (i64, i64)) -> String {
    format!("<{tag}><a:off x=\"{x}\" y=\"{y}\"/><a:ext cx=\"{cx}\" cy=\"{cy}\"/></{tag}>")
}

fn frame(id: u32, rid: &str, at: (i64, i64), size: (i64, i64)) -> String {
    format!(
        "<xdr:graphicFrame macro=\"\"><xdr:nvGraphicFramePr><xdr:cNvPr id=\"{id}\" name=\"图表 {id}\"/><xdr:cNvGraphicFramePr/></xdr:nvGraphicFramePr>{}<a:graphic><a:graphicData uri=\"{C}\"><c:chart xmlns:c=\"{C}\" xmlns:r=\"{REL}\" r:id=\"{rid}\"/></a:graphicData></a:graphic></xdr:graphicFrame>",
        xfrm("xdr:xfrm", at, size)
    )
}

fn pic(id: u32, name: &str, rid: &str, at: (i64, i64), size: (i64, i64)) -> String {
    format!(
        "<xdr:pic><xdr:nvPicPr><xdr:cNvPr id=\"{id}\" name=\"{name}\"/><xdr:cNvPicPr><a:picLocks noChangeAspect=\"1\"/></xdr:cNvPicPr></xdr:nvPicPr><xdr:blipFill><a:blip xmlns:r=\"{REL}\" r:embed=\"{rid}\"/><a:stretch><a:fillRect/></a:stretch></xdr:blipFill><xdr:spPr>{}<a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom></xdr:spPr></xdr:pic>",
        xfrm("a:xfrm", at, size)
    )
}

fn two(edit_as: &str, from: (u32, u32), to: (u32, u32), body: &str) -> String {
    let edit_as = if edit_as.is_empty() {
        String::new()
    } else {
        format!(" editAs=\"{edit_as}\"")
    };
    format!(
        "<xdr:twoCellAnchor{edit_as}>{}{}{body}<xdr:clientData/></xdr:twoCellAnchor>",
        pos("from", from.0, from.1),
        pos("to", to.0, to.1)
    )
}

/// 见文件开头。
pub fn gallery_xlsx() -> Vec<u8> {
    let mut rows = format!(
        "<row r=\"1\">{}{}{}{}</row>",
        t("A1", "月份"),
        t("B1", "销量"),
        t("C1", "收入"),
        t("D1", "利润率")
    );
    for (i, m) in months().iter().enumerate() {
        let r = i + 2;
        rows.push_str(&format!(
            "<row r=\"{r}\">{}{}{}{}</row>",
            t(&format!("A{r}"), m),
            n(&format!("B{r}"), SOLD[i], 0),
            n(&format!("C{r}"), INCOME[i], 0),
            n(&format!("D{r}"), MARGIN[i], 1)
        ));
    }
    let monthly = format!(
        "{DECL}<worksheet xmlns=\"{MAIN}\" xmlns:r=\"{REL}\"><dimension ref=\"A1:D13\"/><sheetViews><sheetView workbookViewId=\"0\"/></sheetViews><sheetFormatPr defaultRowHeight=\"15\"/><sheetData>{rows}</sheetData><pageMargins left=\"0.7\" right=\"0.7\" top=\"0.75\" bottom=\"0.75\" header=\"0.3\" footer=\"0.3\"/><drawing r:id=\"rId1\"/></worksheet>"
    );
    let mut rows = format!("<row r=\"1\">{}{}</row>", t("A1", "温度"), t("B1", "销量"));
    for i in 0..10 {
        let r = i + 2;
        rows.push_str(&format!(
            "<row r=\"{r}\">{}{}</row>",
            n(&format!("A{r}"), TEMPS[i], 0),
            n(&format!("B{r}"), SALES[i], 0)
        ));
    }
    let scatter = format!(
        "{DECL}<worksheet xmlns=\"{MAIN}\" xmlns:r=\"{REL}\"><dimension ref=\"A1:B11\"/><sheetViews><sheetView workbookViewId=\"0\"/></sheetViews><sheetFormatPr defaultRowHeight=\"15\"/><sheetData>{rows}</sheetData><pageMargins left=\"0.7\" right=\"0.7\" top=\"0.75\" bottom=\"0.75\" header=\"0.3\" footer=\"0.3\"/><drawing r:id=\"rId1\"/></worksheet>"
    );
    let group = format!(
        "<xdr:grpSp><xdr:nvGrpSpPr><xdr:cNvPr id=\"5\" name=\"组合 5\"/><xdr:cNvGrpSpPr/></xdr:nvGrpSpPr><xdr:grpSpPr><a:xfrm><a:off x=\"3048000\" y=\"3238500\"/><a:ext cx=\"4876800\" cy=\"2857500\"/><a:chOff x=\"3048000\" y=\"3238500\"/><a:chExt cx=\"4876800\" cy=\"2857500\"/></a:xfrm></xdr:grpSpPr>{}{}{}</xdr:grpSp>",
        frame(3, "rId2", (3048000, 3238500), (2438400, 1428750)),
        frame(4, "rId3", (5486400, 3238500), (2438400, 1428750)),
        pic(6, "照片", "rId5", (3048000, 4667250), (609600, 304800))
    );
    let drawing1 = format!(
        "{DECL}<xdr:wsDr xmlns:xdr=\"{XDR}\" xmlns:a=\"{A}\">{}{}{}<xdr:oneCellAnchor>{}<xdr:ext cx=\"571500\" cy=\"190500\"/>{}<xdr:clientData/></xdr:oneCellAnchor></xdr:wsDr>",
        two("", (5, 0), (13, 16), &frame(2, "rId1", (0, 0), (0, 0))),
        two("", (5, 17), (13, 33), &group),
        two(
            "oneCell",
            (0, 14),
            (3, 17),
            &pic(7, "logo", "rId4", (0, 2667000), (1143000, 381000))
        ),
        pos("from", 7, 34),
        pic(8, "logo 副本", "rId4", (4267200, 6477000), (571500, 190500))
    );
    let drawing2 = format!(
        "{DECL}<xdr:wsDr xmlns:xdr=\"{XDR}\" xmlns:a=\"{A}\">{}</xdr:wsDr>",
        two("", (3, 1), (11, 16), &frame(2, "rId1", (0, 0), (0, 0)))
    );
    let workbook = format!(
        "{DECL}<workbook xmlns=\"{MAIN}\" xmlns:r=\"{REL}\"><bookViews><workbookView/></bookViews><sheets><sheet name=\"月度\" sheetId=\"1\" r:id=\"rId1\"/><sheet name=\"散点\" sheetId=\"2\" r:id=\"rId2\"/></sheets><calcPr calcId=\"191029\"/></workbook>"
    );
    let styles = format!(
        "{DECL}<styleSheet xmlns=\"{MAIN}\"><fonts count=\"1\"><font><sz val=\"11\"/><name val=\"Calibri\"/></font></fonts><fills count=\"2\"><fill><patternFill patternType=\"none\"/></fill><fill><patternFill patternType=\"gray125\"/></fill></fills><borders count=\"1\"><border><left/><right/><top/><bottom/><diagonal/></border></borders><cellStyleXfs count=\"1\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\"/></cellStyleXfs><cellXfs count=\"2\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\"/><xf numFmtId=\"9\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\" applyNumberFormat=\"1\"/></cellXfs><cellStyles count=\"1\"><cellStyle name=\"Normal\" xfId=\"0\" builtinId=\"0\"/></cellStyles></styleSheet>"
    );
    let over = |part: &str, ct: &str| {
        format!("<Override PartName=\"/{part}\" ContentType=\"{CT}.{ct}\"/>")
    };
    let types = format!(
        "{DECL}<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Default Extension=\"png\" ContentType=\"image/png\"/><Default Extension=\"jpeg\" ContentType=\"image/jpeg\"/>{}{}{}{}{}{}{}{}{}{}</Types>",
        over("xl/workbook.xml", "spreadsheetml.sheet.main+xml"),
        over("xl/worksheets/sheet1.xml", "spreadsheetml.worksheet+xml"),
        over("xl/worksheets/sheet2.xml", "spreadsheetml.worksheet+xml"),
        over("xl/styles.xml", "spreadsheetml.styles+xml"),
        over("xl/drawings/drawing1.xml", "drawing+xml"),
        over("xl/drawings/drawing2.xml", "drawing+xml"),
        over("xl/charts/chart1.xml", "drawingml.chart+xml"),
        over("xl/charts/chart2.xml", "drawingml.chart+xml"),
        over("xl/charts/chart3.xml", "drawingml.chart+xml"),
        over("xl/charts/chart4.xml", "drawingml.chart+xml"),
    );
    let text: Vec<(&str, String)> = vec![
        ("[Content_Types].xml", types),
        (
            "_rels/.rels",
            rels(&[("rId1", "officeDocument", "xl/workbook.xml")]),
        ),
        ("xl/workbook.xml", workbook),
        (
            "xl/_rels/workbook.xml.rels",
            rels(&[
                ("rId1", "worksheet", "worksheets/sheet1.xml"),
                ("rId2", "worksheet", "worksheets/sheet2.xml"),
                ("rId3", "styles", "styles.xml"),
            ]),
        ),
        ("xl/styles.xml", styles),
        ("xl/worksheets/sheet1.xml", monthly),
        ("xl/worksheets/sheet2.xml", scatter),
        (
            "xl/worksheets/_rels/sheet1.xml.rels",
            rels(&[("rId1", "drawing", "../drawings/drawing1.xml")]),
        ),
        (
            "xl/worksheets/_rels/sheet2.xml.rels",
            rels(&[("rId1", "drawing", "../drawings/drawing2.xml")]),
        ),
        ("xl/drawings/drawing1.xml", drawing1),
        ("xl/drawings/drawing2.xml", drawing2),
        (
            "xl/drawings/_rels/drawing1.xml.rels",
            rels(&[
                ("rId1", "chart", "../charts/chart1.xml"),
                ("rId2", "chart", "../charts/chart2.xml"),
                ("rId3", "chart", "../charts/chart3.xml"),
                ("rId4", "image", "../media/image1.png"),
                ("rId5", "image", "../media/image2.jpeg"),
            ]),
        ),
        (
            "xl/drawings/_rels/drawing2.xml.rels",
            rels(&[("rId1", "chart", "../charts/chart4.xml")]),
        ),
        ("xl/charts/chart1.xml", combo_chart()),
        ("xl/charts/chart2.xml", column_chart()),
        ("xl/charts/chart3.xml", area_chart()),
        ("xl/charts/chart4.xml", scatter_chart()),
    ];
    let (logo, photo) = (logo_png(), photo_jpeg());
    let mut parts: Vec<(&str, &[u8])> = text.iter().map(|(n, x)| (*n, x.as_bytes())).collect();
    parts.push(("xl/media/image1.png", &logo));
    parts.push(("xl/media/image2.jpeg", &photo));
    super::zipped(&parts)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checksums_match_the_known_values() {
        assert_eq!(crc32(b"IEND"), 0xAE42_6082);
        assert_eq!(adler32(b"Wikipedia"), 0x11E6_0398);
    }

    #[test]
    fn images_carry_their_sizes_in_the_headers() {
        let p = logo_png();
        assert_eq!(&p[12..16], b"IHDR");
        assert_eq!(u32::from_be_bytes(p[16..20].try_into().unwrap()), 120);
        assert_eq!(u32::from_be_bytes(p[20..24].try_into().unwrap()), 40);
        let j = photo_jpeg();
        assert_eq!(&j[..2], &[0xFF, 0xD8]);
        assert_eq!(&j[j.len() - 2..], &[0xFF, 0xD9]);
        let g = dot_gif();
        assert_eq!(&g[..6], b"GIF89a");
        assert_eq!(u16::from_le_bytes([g[6], g[7]]), 16);
        assert_eq!(*g.last().unwrap(), 0x3B);
    }
}
