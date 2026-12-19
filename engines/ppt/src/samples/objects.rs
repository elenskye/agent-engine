use super::base::*;

pub(super) fn frame(id: u32, name: &str, rect: Rect, uri: &str, inner: &str) -> String {
    format!(
        r#"<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="{id}" name="{name}"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr>{}<a:graphic><a:graphicData uri="{uri}">{inner}</a:graphicData></a:graphic></p:graphicFrame>"#,
        transform("p:xfrm", rect)
    )
}

pub(super) fn table(id: u32, rows: &[Vec<String>], merge: bool) -> String {
    let cols = rows[0].len();
    let row_height = 460 / rows.len() as i32;
    let col_width = 1100 / cols as i32;
    let grid = format!(r#"<a:gridCol w="{}"/>"#, col_width * 9525).repeat(cols);
    let mut data = String::new();
    for (r, row) in rows.iter().enumerate() {
        data.push_str(&format!(r#"<a:tr h="{}">"#, row_height * 9525));
        for (c, s) in row.iter().enumerate() {
            let attrs = match (merge, r, c) {
                (true, 0, 0) => r#" gridSpan="2""#,
                (true, 0, 1) => r#" hMerge="1""#,
                _ => "",
            };
            data.push_str(&format!(
                r#"<a:tc{attrs}><a:txBody><a:bodyPr/><a:lstStyle/>{}</a:txBody><a:tcPr/></a:tc>"#,
                para(s, 0)
            ));
        }
        data.push_str("</a:tr>");
    }
    frame(
        id,
        "沉积物记录",
        [
            90,
            150,
            col_width * cols as i32,
            row_height * rows.len() as i32,
        ],
        "http://schemas.openxmlformats.org/drawingml/2006/table",
        &format!(
            r#"<a:tbl><a:tblPr firstRow="1" bandRow="1"><a:tableStyleId>{TABLE_STYLE}</a:tableStyleId></a:tblPr><a:tblGrid>{grid}</a:tblGrid>{data}</a:tbl>"#
        ),
    )
}

pub(super) fn rectangle(id: u32, name: &str, rect: Rect, text: &str) -> String {
    format!(
        r#"<p:sp><p:nvSpPr><p:cNvPr id="{id}" name="{name}"/><p:cNvSpPr/><p:nvPr/></p:nvSpPr><p:spPr>{}{GEOM}<a:solidFill><a:schemeClr val="accent1"/></a:solidFill></p:spPr>{}</p:sp>"#,
        transform("a:xfrm", rect),
        body(&para(text, 0))
    )
}

pub(super) fn connector() -> String {
    format!(
        r#"<p:cxnSp><p:nvCxnSpPr><p:cNvPr id="5" name="采样连线"/><p:cNvCxnSpPr><a:stCxn id="3" idx="3"/><a:endCxn id="4" idx="1"/></p:cNvCxnSpPr><p:nvPr/></p:nvCxnSpPr><p:spPr>{}<a:prstGeom prst="straightConnector1"><a:avLst/></a:prstGeom><a:ln w="25400"><a:solidFill><a:schemeClr val="accent2"/></a:solidFill><a:tailEnd type="triangle"/></a:ln></p:spPr></p:cxnSp>"#,
        transform("a:xfrm", [370, 270, 300, 0])
    )
}

// 小型 RGB PNG：逐行画出潮水和泥沙条带，使用 zlib 的无压缩块。
pub(super) fn png() -> Vec<u8> {
    let mut raw = Vec::new();
    for y in 0..32 {
        raw.push(0);
        for x in 0..64 {
            raw.extend(if y < 13 + x / 12 {
                [48, 145, 158]
            } else if y < 24 {
                [193, 163, 113]
            } else {
                [91, 79, 61]
            });
        }
    }
    let mut zlib = vec![0x78, 0x01, 0x01];
    let len = raw.len() as u16;
    zlib.extend(len.to_le_bytes());
    zlib.extend((!len).to_le_bytes());
    zlib.extend(&raw);
    let (mut a, mut b) = (1u32, 0u32);
    for byte in raw {
        a = (a + u32::from(byte)) % 65521;
        b = (b + a) % 65521;
    }
    zlib.extend(((b << 16) | a).to_be_bytes());
    let mut out = b"\x89PNG\r\n\x1a\n".to_vec();
    let mut header = Vec::new();
    header.extend(64u32.to_be_bytes());
    header.extend(32u32.to_be_bytes());
    header.extend([8, 2, 0, 0, 0]);
    for (kind, data) in [
        (b"IHDR", header.as_slice()),
        (b"IDAT", zlib.as_slice()),
        (b"IEND", &[][..]),
    ] {
        out.extend((data.len() as u32).to_be_bytes());
        out.extend(kind);
        out.extend(data);
        let mut crc = !0u32;
        for byte in kind.iter().chain(data) {
            crc ^= u32::from(*byte);
            for _ in 0..8 {
                crc = (crc >> 1) ^ (0xedb88320 & 0u32.wrapping_sub(crc & 1));
            }
        }
        out.extend((!crc).to_be_bytes());
    }
    out
}

pub(super) fn picture(id: u32, rid: &str, rect: Rect) -> String {
    format!(
        r#"<p:pic><p:nvPicPr><p:cNvPr id="{id}" name="潮滩剖面图" descr="蓝色潮水覆盖棕色沉积层"/><p:cNvPicPr><a:picLocks noChangeAspect="1"/></p:cNvPicPr><p:nvPr/></p:nvPicPr><p:blipFill><a:blip r:embed="{rid}"/><a:stretch><a:fillRect/></a:stretch></p:blipFill><p:spPr>{}{GEOM}</p:spPr></p:pic>"#,
        transform("a:xfrm", rect)
    )
}

pub(super) fn workbook(rows: &[Vec<&str>]) -> Vec<u8> {
    let mut pkg = Package::default();
    let x = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
    let mut data = String::new();
    for (i, row) in rows.iter().enumerate() {
        let r = i + 1;
        data.push_str(&format!(r#"<row r="{r}">"#));
        for (j, value) in row.iter().enumerate() {
            let col = char::from(b'A' + j as u8);
            if i > 0 && j > 0 {
                data.push_str(&format!(r#"<c r="{col}{r}"><v>{value}</v></c>"#));
            } else {
                data.push_str(&format!(
                    r#"<c r="{col}{r}" t="inlineStr"><is><t>{}</t></is></c>"#,
                    esc(value)
                ));
            }
        }
        data.push_str("</row>");
    }
    pkg.xml("xl/workbook.xml",&format!("{CT}.spreadsheetml.sheet.main+xml"),format!(r#"<workbook xmlns="{x}" xmlns:r="{R}"><sheets><sheet name="Sheet1" sheetId="1" r:id="rId1"/></sheets></workbook>"#));
    pkg.xml(
        "xl/worksheets/sheet1.xml",
        &format!("{CT}.spreadsheetml.worksheet+xml"),
        format!(r#"<worksheet xmlns="{x}"><sheetData>{data}</sheetData></worksheet>"#),
    );
    pkg.rel("", "rId1", "officeDocument", "xl/workbook.xml");
    pkg.rel(
        "xl/workbook.xml",
        "rId1",
        "worksheet",
        "worksheets/sheet1.xml",
    );
    pkg.finish(false)
}

fn series(rows: &[Vec<&str>], i: usize) -> String {
    let col = char::from(b'A' + i as u8);
    let n = rows.len() - 1;
    let cats: String = rows[1..]
        .iter()
        .enumerate()
        .map(|(k, r)| format!(r#"<c:pt idx="{k}"><c:v>{}</c:v></c:pt>"#, esc(r[0])))
        .collect();
    let vals: String = rows[1..]
        .iter()
        .enumerate()
        .map(|(k, r)| format!(r#"<c:pt idx="{k}"><c:v>{}</c:v></c:pt>"#, r[i]))
        .collect();
    let index = i - 1;
    format!(
        r#"<c:ser><c:idx val="{index}"/><c:order val="{index}"/><c:tx><c:strRef><c:f>Sheet1!${col}$1</c:f><c:strCache><c:ptCount val="1"/><c:pt idx="0"><c:v>{}</c:v></c:pt></c:strCache></c:strRef></c:tx><c:cat><c:strRef><c:f>Sheet1!$A$2:$A${}</c:f><c:strCache><c:ptCount val="{n}"/>{cats}</c:strCache></c:strRef></c:cat><c:val><c:numRef><c:f>Sheet1!${col}$2:${col}${}</c:f><c:numCache><c:formatCode>General</c:formatCode><c:ptCount val="{n}"/>{vals}</c:numCache></c:numRef></c:val></c:ser>"#,
        esc(rows[0][i]),
        n + 1,
        n + 1
    )
}

fn axis(id: u32, cross: u32, cat: bool, position: &str, hidden: bool) -> String {
    let tag = if cat { "catAx" } else { "valAx" };
    let tail = if cat {
        r#"<c:auto val="1"/><c:lblAlgn val="ctr"/><c:lblOffset val="100"/>"#
    } else {
        r#"<c:crossBetween val="between"/>"#
    };
    format!(
        r#"<c:{tag}><c:axId val="{id}"/><c:scaling><c:orientation val="minMax"/></c:scaling><c:delete val="{}"/><c:axPos val="{position}"/><c:tickLblPos val="nextTo"/><c:crossAx val="{cross}"/><c:crosses val="{}"/>{tail}</c:{tag}>"#,
        u8::from(hidden),
        if position == "r" { "max" } else { "autoZero" }
    )
}

pub(super) fn chart(pkg: &mut Package, slide: &str, number: usize, pie: bool) -> String {
    let rows = if pie {
        vec![
            vec!["粒径", "占比"],
            vec!["砂", "42"],
            vec!["粉砂", "35"],
            vec!["黏土", "23"],
        ]
    } else {
        vec![
            vec!["样点", "含水率", "盐度"],
            vec!["高潮位", "24", "11"],
            vec!["中潮位", "38", "18"],
            vec!["低潮位", "51", "27"],
        ]
    };
    let first = series(&rows, 1);
    let plot = if pie {
        format!(
            r#"<c:pieChart><c:varyColors val="1"/>{first}<c:firstSliceAng val="0"/></c:pieChart>"#
        )
    } else {
        let second = series(&rows, 2);
        format!(
            r#"<c:barChart><c:barDir val="col"/><c:grouping val="clustered"/>{first}<c:axId val="101"/><c:axId val="102"/></c:barChart><c:lineChart><c:grouping val="standard"/>{second}<c:axId val="103"/><c:axId val="104"/></c:lineChart>{}{}{}{}"#,
            axis(101, 102, true, "b", false),
            axis(102, 101, false, "l", false),
            axis(103, 104, true, "t", true),
            axis(104, 103, false, "r", false)
        )
    };
    let path = format!("ppt/charts/chart{number}.xml");
    let c = "http://schemas.openxmlformats.org/drawingml/2006/chart";
    pkg.xml(&path,&format!("{CT}.drawingml.chart+xml"),format!(r#"<c:chartSpace xmlns:c="{c}" xmlns:a="{A}" xmlns:r="{R}"><c:chart><c:autoTitleDeleted val="1"/><c:plotArea><c:layout/>{plot}</c:plotArea><c:legend><c:legendPos val="b"/></c:legend><c:plotVisOnly val="1"/></c:chart><c:externalData r:id="rId1"><c:autoUpdate val="0"/></c:externalData></c:chartSpace>"#));
    let book = format!("book{number}.xlsx");
    pkg.binary(
        &format!("ppt/embeddings/{book}"),
        &format!("{CT}.spreadsheetml.sheet"),
        workbook(&rows),
    );
    pkg.rel(&path, "rId1", "package", &format!("../embeddings/{book}"));
    pkg.rel(
        slide,
        "rId2",
        "chart",
        &format!("../charts/chart{number}.xml"),
    );
    frame(
        3,
        "统计图",
        [90, 150, 1100, 470],
        c,
        &format!(r#"<c:chart xmlns:c="{c}" r:id="rId2"/>"#),
    )
}
