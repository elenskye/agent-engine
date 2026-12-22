//! `excel_image`：插入（三种格式、默认大小、只给宽或高、两个都给、列行数、名字取号、替代文字、新建 drawing、接在
//! 图表后面）、替换（`box`、`ratio`、共用数据的一张、组合里的、带 SVG 和裁剪的、链接的）、删（共用数据、都删、
//! 组合里的、删光）、图片文件的毛病、增删行列时图跟着挪、列出，和核对查得出写坏的（`docs/decisions.md`「图片」）。
#![cfg(feature = "samples")]

use engine_core::Cancel;
use engine_core::call::{Ctx, Files, LocalHost, Prices, ToolError};
use engine_excel::edit::{AddRows, DeleteCols, Edit, EditResult, edit};
use engine_excel::image::{ImageInfo, ImageRequest, image, list};
use engine_excel::{Open, samples, verify};
use serde_json::json;
use std::collections::HashMap;
use std::io::Read;

const SVG_EXT: &str = "{96DAC541-7B7A-43D3-8B79-37D633B846F1}";

fn open() -> Open<'static> {
    Open::new("表.xlsx")
}

fn files() -> HashMap<String, Result<Vec<u8>, String>> {
    let mut m: HashMap<String, Result<Vec<u8>, String>> = HashMap::new();
    m.insert("img/logo.png".into(), Ok(samples::logo_png()));
    m.insert("img/square.png".into(), Ok(samples::square_png()));
    m.insert("img/photo.jpeg".into(), Ok(samples::photo_jpeg()));
    m.insert("img/dot.gif".into(), Ok(samples::dot_gif()));
    m.insert("img/turned.jpeg".into(), Ok(samples::turned_jpeg(6, false)));
    m.insert("img/upright.jpeg".into(), Ok(samples::turned_jpeg(1, true)));
    for (name, b) in samples::other_images() {
        m.insert(name.replace("images/", "img/"), Ok(b));
    }
    m.insert("img/missing.png".into(), Err(String::new()));
    let mut flat = samples::logo_png();
    flat[16..20].copy_from_slice(&0u32.to_be_bytes());
    m.insert("img/flat.png".into(), Ok(flat));
    let mut big = samples::logo_png();
    big.resize(20 * 1024 * 1024 + 1, 0);
    m.insert("img/big.png".into(), Ok(big));
    let mut emf = vec![1, 0, 0, 0];
    emf.resize(40, 0);
    emf.extend(b" EMF");
    m.insert("img/chart.emf".into(), Ok(emf));
    m.insert("img/page.png".into(), Ok(b"%PDF-1.7\n".to_vec()));
    m
}

fn req(v: serde_json::Value) -> ImageRequest {
    let mut r: ImageRequest = serde_json::from_value(v).unwrap();
    r.files = files();
    r
}

fn ok(source: &[u8], r: &ImageRequest) -> (Vec<u8>, EditResult) {
    let mut result = image(source, &open(), r).unwrap();
    assert!(result.rejected.is_empty(), "{:?}", result.rejected);
    (result.bytes.take().unwrap(), result)
}

fn rejected(source: &[u8], r: &ImageRequest) -> String {
    let result = image(source, &open(), r).unwrap();
    assert!(result.bytes.is_none());
    assert!(!result.rejected.is_empty());
    result.rejected.join("\n")
}

fn images(bytes: &[u8], sheet: &str) -> Vec<ImageInfo> {
    list(bytes, &open(), sheet).unwrap()
}

fn raw(bytes: &[u8], name: &str) -> Option<Vec<u8>> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut f = zip.by_name(name).ok()?;
    let mut b = vec![];
    f.read_to_end(&mut b).unwrap();
    Some(b)
}

fn part(bytes: &[u8], name: &str) -> Option<String> {
    raw(bytes, name).map(|b| String::from_utf8(b).unwrap())
}

fn names(bytes: &[u8]) -> Vec<String> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    (0..zip.len())
        .map(|i| zip.by_index_raw(i).unwrap().name().unwrap().to_string())
        .collect()
}

/// 换掉或加上几个部件（`None` 去掉），别的照抄。
fn with_parts(bytes: &[u8], changes: &[(&str, Option<Vec<u8>>)]) -> Vec<u8> {
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).unwrap();
    let mut parts: Vec<(String, Vec<u8>)> = vec![];
    for i in 0..zip.len() {
        let mut f = zip.by_index(i).unwrap();
        let mut b = vec![];
        f.read_to_end(&mut b).unwrap();
        let n = f.name().unwrap().to_string();
        match changes.iter().find(|(c, _)| *c == n) {
            Some((_, Some(new))) => parts.push((n, new.clone())),
            Some((_, None)) => {}
            None => parts.push((n, b)),
        }
    }
    for (n, b) in changes {
        if let Some(b) = b
            && !parts.iter().any(|(p, _)| p == n)
        {
            parts.push((n.to_string(), b.clone()));
        }
    }
    let refs: Vec<(&str, &[u8])> = parts
        .iter()
        .map(|(n, b)| (n.as_str(), b.as_slice()))
        .collect();
    samples::zipped(&refs)
}

fn with_text(bytes: &[u8], name: &str, from: &str, to: &str) -> Vec<u8> {
    let xml = part(bytes, name).unwrap();
    assert!(xml.contains(from), "{name} 里没有 {from}");
    with_parts(
        bytes,
        &[(name, Some(xml.replacen(from, to, 1).into_bytes()))],
    )
}

fn gallery() -> Vec<u8> {
    samples::gallery_xlsx()
}

const D1: &str = "xl/drawings/drawing1.xml";
const D1_RELS: &str = "xl/drawings/_rels/drawing1.xml.rels";
const LOGO_BLIP: &str = "<a:blip xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" r:embed=\"rId4\"/>";

#[test]
fn gallery_lists_three_images() {
    let all = images(&gallery(), "");
    assert_eq!(all.len(), 3);
    let lines: Vec<String> = all.iter().map(ImageInfo::line).collect();
    assert_eq!(
        lines,
        [
            "图片 1.「照片」JPEG 64×32，在 F18:M33（在组合里）",
            "图片 2.「logo」PNG 120×40，在 A15:C17",
            "图片 3.「logo 副本」PNG 120×40，从 H35 起，显示 60×20",
        ]
    );
    assert_eq!(all[1].shown_width, Some(120));
    assert!(all[0].grouped && !all[1].grouped);
    let v = serde_json::to_value(&all[2]).unwrap();
    assert_eq!(v["at"], json!("H35"));
    assert!(v.get("grouped").is_none() && v.get("linked").is_none());
    assert!(images(&gallery(), "散点").is_empty());
}

#[test]
fn photos_with_an_orientation_are_turned() {
    let source = samples::budget_xlsx();
    let r = req(json!({ "add": [
        { "sheet": "预算 表", "path": "img/turned.jpeg", "at": "G1" },
        { "sheet": "预算 表", "path": "img/upright.jpeg", "at": "G9" },
    ] }));
    let (out, result) = ok(&source, &r);
    assert_eq!(
        result.warnings,
        ["turned.jpeg 是 JPEG 32×64，重新编码后插入：转正"]
    );
    // 宽高照转正后的，方向正的那张原字节照插
    assert!(
        result.preview[0].contains("JPEG 32×64 像素") && result.preview[0].contains("显示 32×64"),
        "{:?}",
        result.preview
    );
    let all = images(&out, "预算 表");
    assert_eq!((all[0].width, all[0].height), (Some(32), Some(64)));
    assert_eq!((all[1].width, all[1].height), (Some(64), Some(32)));
    assert_eq!(
        raw(&out, "xl/media/image2.jpeg").unwrap(),
        samples::turned_jpeg(1, true)
    );
    // 换成带方向的：框 64×32，新图 32×64，被拉伸
    let r =
        req(json!({ "replace": [{ "sheet": "预算 表", "image": 2, "path": "img/turned.jpeg" }] }));
    let (_, result) = ok(&out, &r);
    for want in ["重新编码后插入：转正", "新图比例 1:2、框 2:1"] {
        assert!(
            result.warnings.iter().any(|w| w.contains(want)),
            "{:?}",
            result.warnings
        );
    }
}

#[test]
fn pixel_sized_images_go_in_one_cell_anchors() {
    let source = samples::budget_xlsx();
    let r = req(json!({ "add": [
        { "sheet": "预算 表", "path": "img/logo.png", "at": "G1" },
        { "sheet": "预算 表", "path": "img/photo.jpeg", "at": "G5", "width": 32 },
        { "sheet": "预算 表", "path": "img/dot.gif", "at": "G8", "height": 8 },
        { "sheet": "预算 表", "path": "img/logo.png", "at": "J1", "width": 60, "height": 60, "name": "标志", "alt": "公司标志" },
        { "sheet": "预算 表", "path": "img/logo.png", "at": "J5", "width": 2400 },
    ] }));
    let (out, result) = ok(&source, &r);
    assert_eq!(
        result.preview[..4],
        [
            "表「预算 表」插入图片「图片 1」：PNG 120×40 像素，从 G1 起，显示 120×40 像素",
            "表「预算 表」插入图片「图片 2」：JPEG 64×32 像素，从 G5 起，显示 32×16 像素",
            "表「预算 表」插入图片「图片 3」：GIF 16×16 像素，从 G8 起，显示 8×8 像素",
            "表「预算 表」插入图片「标志」：PNG 120×40 像素，从 J1 起，显示 60×60 像素",
        ]
    );
    assert!(
        result
            .warnings
            .iter()
            .any(|w| w == "表「预算 表」图片「标志」被拉伸（原图 3:1，显示 1:1）"),
        "{:?}",
        result.warnings
    );
    assert!(
        result
            .warnings
            .iter()
            .any(|w| w.contains("很大（显示 2400×800 像素）：要小一点写 width")),
        "{:?}",
        result.warnings
    );
    let all = images(&out, "预算 表");
    type Row<'a> = (&'a str, &'a str, Option<u32>, Option<u32>, Option<&'a str>);
    let got: Vec<Row<'_>> = all
        .iter()
        .map(|i| {
            (
                i.name.as_str(),
                i.format.as_str(),
                i.shown_width,
                i.shown_height,
                i.at.as_deref(),
            )
        })
        .collect();
    assert_eq!(
        got,
        [
            ("图片 1", "png", Some(120), Some(40), Some("G1")),
            ("图片 2", "jpeg", Some(32), Some(16), Some("G5")),
            ("图片 3", "gif", Some(8), Some(8), Some("G8")),
            ("标志", "png", Some(60), Some(60), Some("J1")),
            ("图片 4", "png", Some(2400), Some(800), Some("J5")),
        ]
    );
    assert_eq!(all[3].alt.as_deref(), Some("公司标志"));
    // 同一个文件只放一份数据、共用一条关系
    let media: Vec<String> = names(&out)
        .into_iter()
        .filter(|n| n.starts_with("xl/media/"))
        .collect();
    assert_eq!(
        media,
        [
            "xl/media/image1.png",
            "xl/media/image2.jpeg",
            "xl/media/image3.gif"
        ]
    );
    assert_eq!(
        raw(&out, "xl/media/image1.png").unwrap(),
        samples::logo_png()
    );
    let rels = part(&out, D1_RELS).unwrap();
    assert_eq!(rels.matches("relationships/image").count(), 3);
    let types = part(&out, "[Content_Types].xml").unwrap();
    for (ext, ct) in [
        ("png", "image/png"),
        ("jpeg", "image/jpeg"),
        ("gif", "image/gif"),
    ] {
        assert!(types.contains(&format!(
            "<Default Extension=\"{ext}\" ContentType=\"{ct}\"/>"
        )));
    }
    let d = part(&out, D1).unwrap();
    assert_eq!(d.matches("<xdr:oneCellAnchor").count(), 5);
    assert!(d.contains("<xdr:ext cx=\"1143000\" cy=\"381000\"/>"));
    assert!(d.contains("descr=\"公司标志\""));
    assert!(
        part(&out, "xl/worksheets/sheet1.xml")
            .unwrap()
            .contains("<drawing")
    );
}

#[test]
fn sized_images_span_cells_and_follow_charts_ids() {
    let source = samples::charts_xlsx();
    let before = part(&source, D1).unwrap();
    let r = req(json!({ "add": [
        { "sheet": "销售", "path": "img/photo.jpeg", "at": "E2", "size": { "cols": 3, "rows": 4 } },
    ] }));
    let (out, result) = ok(&source, &r);
    assert_eq!(
        result.preview,
        ["表「销售」插入图片「图片 1」：JPEG 64×32 像素，占 E2:G5（3 列 × 4 行）"]
    );
    let d = part(&out, D1).unwrap();
    assert!(d.starts_with(&before[..before.rfind("</xdr:wsDr>").unwrap()]));
    assert!(d.contains("<xdr:twoCellAnchor editAs=\"oneCell\""));
    assert!(d.contains("<a:ext cx=\"1828800\" cy=\"762000\"/>"));
    // 图表、形状用过的 cNvPr id 不撞
    let ids: Vec<&str> = d
        .split("cNvPr id=\"")
        .skip(1)
        .map(|s| &s[..s.find('"').unwrap()])
        .collect();
    let mut seen = ids.clone();
    seen.sort_unstable();
    seen.dedup();
    assert_eq!(seen.len(), ids.len(), "{ids:?}");
    let info = images(&out, "销售").pop().unwrap();
    assert_eq!(info.at.as_deref(), Some("E2:G5"));
    assert_eq!(info.line(), "图片 1.「图片 1」JPEG 64×32，在 E2:G5");
}

#[test]
fn bad_requests_and_files_are_refused() {
    let budget = samples::budget_xlsx();
    let add = |extra: serde_json::Value| {
        let mut a = json!({ "sheet": "预算 表", "path": "img/logo.png", "at": "G2" });
        a.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        req(json!({ "add": [a] }))
    };
    for (extra, want) in [
        (
            json!({ "size": { "cols": 2, "rows": 2 }, "width": 10 }),
            "size 和 width、height 只能写一种",
        ),
        (json!({ "at": "G" }), "at 要写一个格子"),
        (
            json!({ "path": "img/chart.emf" }),
            "图片 img/chart.emf 是 EMF，插不了：请先转成 PNG 再插入",
        ),
        (json!({ "path": "img/page.png" }), "是 PDF，插不了"),
        (
            json!({ "path": "img/scan.tiff" }),
            "图片 img/scan.tiff 插不了：图片无法解码",
        ),
        (
            json!({ "path": "img/fake.png" }),
            "图片 img/fake.png 不是能插的图片（PNG、JPEG、GIF、HEIC、",
        ),
        (
            json!({ "path": "img/missing.png" }),
            "图片 img/missing.png 读不了：文件读不了。",
        ),
        (json!({ "path": "img/nowhere.png" }), "读不了"),
        (json!({ "path": "img/flat.png" }), "宽或高是 0"),
        (
            json!({ "path": "img/big.png" }),
            "有 20.0 MB，一张最大 20 MB",
        ),
        (json!({ "sheet": "没有" }), "没有叫「没有」的表"),
    ] {
        let why = rejected(&budget, &add(extra.clone()));
        assert!(why.contains(want), "{extra}: {why}");
    }
    let why = rejected(
        &samples::chartsheet_xlsx(),
        &req(json!({ "add": [{ "sheet": "图表1", "path": "img/dot.gif", "at": "A1" }] })),
    );
    assert!(why.contains("「图表1」是图表页，不能插图片"), "{why}");
    let why = rejected(
        &samples::structure_xlsx(),
        &req(json!({ "add": [{ "sheet": "锁定", "path": "img/dot.gif", "at": "A1" }] })),
    );
    assert!(why.contains("表「锁定」设了保护，不能改图片"), "{why}");
    let g = gallery();
    let why = rejected(
        &g,
        &req(json!({ "delete": [{ "sheet": "月度", "image": 4 }] })),
    );
    assert!(why.contains("表「月度」只有 3 张图片"), "{why}");
    let why = rejected(
        &g,
        &req(json!({
            "delete": [{ "sheet": "月度", "image": 2 }],
            "replace": [{ "sheet": "月度", "image": 2, "path": "img/square.png" }]
        })),
    );
    assert!(why.contains("图片 2「logo」在一批里出现了两次"), "{why}");
    let why = rejected(
        &g,
        &req(
            json!({ "replace": [{ "sheet": "月度", "image": 1, "path": "img/square.png", "fit": "ratio" }] }),
        ),
    );
    assert!(
        why.contains("在组合里，按新图比例改大小会挪动组合：用 fit=box"),
        "{why}"
    );
    // CSV 进 rejected；只读格式报错
    let csv = image(
        b"a,b\n1,2\n",
        &Open::new("t.csv"),
        &req(json!({ "add": [{ "path": "img/logo.png", "at": "A1" }] })),
    )
    .unwrap();
    assert!(csv.rejected[0].contains("存不了图片"));
}

#[test]
fn delete_with_no_sheet_works_when_only_one_sheet_has_images() {
    let (out, _) = ok(&gallery(), &req(json!({ "delete": [{ "image": 3 }] })));
    assert_eq!(images(&out, "月度").len(), 2);
}

/// 不在允许读的范围里的图片：读不了的原因照调用方给的那句。
struct Fence(Vec<u8>);

impl Files for Fence {
    fn read(&self, path: &str) -> Result<Vec<u8>, ToolError> {
        match path {
            "book.xlsx" => Ok(self.0.clone()),
            "ok/logo.png" => Ok(samples::logo_png()),
            _ => Err(ToolError::new(
                "file",
                "这份文件不在调用方允许读的范围里。",
                "只用调用方给的文件。",
                false,
            )),
        }
    }
}

#[test]
fn image_paths_go_through_the_callers_files() {
    let host = LocalHost { yes: false };
    let fence = Fence(samples::budget_xlsx());
    let cancel = Cancel::new();
    static PRICES: Prices = Prices::new();
    let ctx = Ctx {
        cancel: &cancel,
        keys: &host,
        files: &fence,
        approve: &host,
        prices: &PRICES,
        progress: &|_| {},
    };
    let toolkit = engine_excel::tools::toolkit();
    let out = toolkit
        .call(
            "excel_image",
            &json!({
                "file": "book.xlsx",
                "ops": [
                    { "action": "add", "sheet": "预算 表", "path": "ok/logo.png", "at": "A8" },
                    { "action": "add", "sheet": "预算 表", "path": "/secret/x.png", "at": "A9" }
                ]
            }),
            &ctx,
        )
        .unwrap();
    assert_eq!(
        out.data["rejected"],
        json!(["图片 /secret/x.png 读不了：这份文件不在调用方允许读的范围里。"])
    );
    assert!(out.attachments.is_empty());
    let out = toolkit
        .call(
            "excel_image",
            &json!({ "file": "book.xlsx", "ops": [{ "action": "add", "sheet": "预算 表", "path": "ok/logo.png", "at": "A8" }] }),
            &ctx,
        )
        .unwrap();
    assert_eq!(out.attachments.len(), 1);
    let err = toolkit
        .call("excel_image", &json!({ "file": "book.xlsx" }), &ctx)
        .unwrap_err();
    assert_eq!(err.kind, "bad_args");
    assert!(err.hint.contains("ops"));
}

#[test]
fn replacing_keeps_the_box_or_follows_the_new_ratio() {
    let source = gallery();
    // box：框不变，比例不同提醒；共用数据的另一张还指着旧数据
    let (out, result) = ok(
        &source,
        &req(json!({ "replace": [{ "sheet": "月度", "image": 2, "path": "img/square.png" }] })),
    );
    assert_eq!(
        result.preview,
        ["表「月度」图片 2「logo」换成 square.png（PNG 40×40 像素），位置和框不变"]
    );
    assert!(
        result
            .warnings
            .iter()
            .any(|w| w.contains("新图比例 1:1、框 3:1，被拉伸：要按新图比例写 fit=ratio")),
        "{:?}",
        result.warnings
    );
    assert!(
        result.warnings.iter().any(|w| w.contains("只换了图片 2")),
        "{:?}",
        result.warnings
    );
    let all = images(&out, "月度");
    assert_eq!((all[1].width, all[1].height), (Some(40), Some(40)));
    assert_eq!(all[1].at.as_deref(), Some("A15:C17"));
    assert_eq!((all[2].width, all[2].height), (Some(120), Some(40)));
    assert_eq!(
        raw(&out, "xl/media/image1.png").unwrap(),
        samples::logo_png()
    );
    assert_eq!(
        raw(&out, "xl/media/image3.png").unwrap(),
        samples::square_png()
    );

    // ratio，twoCellAnchor：宽 120 像素不变，高 120 像素 = 6 行（15 磅一行）
    let (out, result) = ok(
        &source,
        &req(
            json!({ "replace": [{ "sheet": "月度", "image": 2, "path": "img/square.png", "fit": "ratio" }] }),
        ),
    );
    assert!(
        result.preview[0].ends_with("，按新图比例：宽不变，显示 120×120 像素"),
        "{:?}",
        result.preview
    );
    let info = &images(&out, "月度")[1];
    assert_eq!(info.at.as_deref(), Some("A15:C20"));
    assert_eq!(
        (info.shown_width, info.shown_height),
        (Some(120), Some(120))
    );
    // ratio，oneCellAnchor：改 ext
    let (out, result) = ok(
        &source,
        &req(
            json!({ "replace": [{ "sheet": "月度", "image": 3, "path": "img/square.png", "fit": "ratio" }] }),
        ),
    );
    assert!(
        result.preview[0].ends_with("显示 60×60 像素"),
        "{:?}",
        result.preview
    );
    let info = &images(&out, "月度")[2];
    assert_eq!((info.shown_width, info.shown_height), (Some(60), Some(60)));
    assert!(
        part(&out, D1)
            .unwrap()
            .contains("<xdr:ext cx=\"571500\" cy=\"571500\"/>")
    );

    // 两张共用的都换成同一个文件：旧数据没人用了去掉，新数据一份、一条关系
    let (out, _) = ok(
        &source,
        &req(json!({ "replace": [
            { "sheet": "月度", "image": 2, "path": "img/photo.jpeg" },
            { "sheet": "月度", "image": 3, "path": "img/photo.jpeg" }
        ] })),
    );
    assert!(raw(&out, "xl/media/image1.png").is_none());
    let rels = part(&out, D1_RELS).unwrap();
    assert!(!rels.contains("\"rId4\""));
    assert_eq!(rels.matches("relationships/image").count(), 2);
    let all = images(&out, "月度");
    assert_eq!(all[1].format, "jpeg");
    assert_eq!(all[2].format, "jpeg");
    // 组合里的照 box 换
    let (out, _) = ok(
        &source,
        &req(json!({ "replace": [{ "sheet": "月度", "image": 1, "path": "img/dot.gif" }] })),
    );
    assert_eq!(images(&out, "月度")[0].format, "gif");
    assert!(raw(&out, "xl/media/image2.jpeg").is_none());
}

/// gallery 里 logo 带上 SVG 和裁剪，logo 副本改成只链接外部文件。
fn decorated() -> Vec<u8> {
    let g = gallery();
    let d = part(&g, D1).unwrap();
    let svg_blip = format!(
        "<a:blip xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" r:embed=\"rId4\"><a:extLst><a:ext uri=\"{SVG_EXT}\"><asvg:svgBlip xmlns:asvg=\"http://schemas.microsoft.com/office/drawing/2016/SVG/main\" r:embed=\"rId6\"/></a:ext></a:extLst></a:blip><a:srcRect l=\"10000\"/>"
    );
    let d = d.replacen(LOGO_BLIP, &svg_blip, 1);
    let d = d.replacen(
        LOGO_BLIP,
        "<a:blip xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" r:link=\"rId7\"/>",
        1,
    );
    let rels = part(&g, D1_RELS).unwrap().replace(
        "</Relationships>",
        "<Relationship Id=\"rId6\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/image\" Target=\"../media/image3.svg\"/><Relationship Id=\"rId7\" Type=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships/image\" Target=\"file:///C:/x.png\" TargetMode=\"External\"/></Relationships>",
    );
    let types = part(&g, "[Content_Types].xml").unwrap().replace(
        "<Default Extension=\"png\"",
        "<Default Extension=\"svg\" ContentType=\"image/svg+xml\"/><Default Extension=\"png\"",
    );
    let svg = samples::other_images()[0].1.clone();
    with_parts(
        &g,
        &[
            (D1, Some(d.into_bytes())),
            (D1_RELS, Some(rels.into_bytes())),
            ("[Content_Types].xml", Some(types.into_bytes())),
            ("xl/media/image3.svg", Some(svg)),
        ],
    )
}

#[test]
fn svg_and_crops_go_and_linked_images_can_only_be_deleted() {
    let source = decorated();
    let all = images(&source, "月度");
    assert_eq!(all[1].format, "svg");
    assert!(all[2].linked);
    assert_eq!(
        all[2].line(),
        "图片 3.「logo 副本」，从 H35 起，显示 60×20（链接到外部文件，只能删）"
    );
    let (out, result) = ok(
        &source,
        &req(json!({ "replace": [{ "sheet": "月度", "image": 2, "path": "img/logo.png" }] })),
    );
    assert!(
        result.warnings.iter().any(|w| w.contains("SVG 去掉了")),
        "{:?}",
        result.warnings
    );
    assert!(
        result.warnings.iter().any(|w| w.contains("裁剪去掉了")),
        "{:?}",
        result.warnings
    );
    let d = part(&out, D1).unwrap();
    assert!(!d.contains("svgBlip") && !d.contains("srcRect") && !d.contains("extLst"));
    assert!(raw(&out, "xl/media/image3.svg").is_none());
    // logo 原来的 png 没人用了（副本是链接的），去掉
    assert!(raw(&out, "xl/media/image1.png").is_none());
    let rels = part(&out, D1_RELS).unwrap();
    assert!(!rels.contains("\"rId6\"") && !rels.contains("\"rId4\"") && rels.contains("\"rId7\""));

    let why = rejected(
        &source,
        &req(json!({ "replace": [{ "sheet": "月度", "image": 3, "path": "img/logo.png" }] })),
    );
    assert!(
        why.contains("链接到外部文件（不在文件里），只能删、不能替换"),
        "{why}"
    );
    let (out, _) = ok(
        &source,
        &req(json!({ "delete": [{ "sheet": "月度", "image": 3 }] })),
    );
    assert!(!part(&out, D1_RELS).unwrap().contains("\"rId7\""));
    assert_eq!(images(&out, "月度").len(), 2);
}

#[test]
fn deleting_keeps_shared_data_until_nobody_uses_it() {
    let source = gallery();
    let (out, result) = ok(
        &source,
        &req(json!({ "delete": [{ "sheet": "月度", "image": 3 }] })),
    );
    assert_eq!(result.preview, ["表「月度」删图片 3「logo 副本」"]);
    assert_eq!(
        result.warnings,
        ["表「月度」图片 3 的图片数据还给图片 2 用着，留着"]
    );
    assert!(raw(&out, "xl/media/image1.png").is_some());
    assert!(part(&out, D1_RELS).unwrap().contains("\"rId4\""));

    let (out, _) = ok(
        &source,
        &req(
            json!({ "delete": [{ "sheet": "月度", "image": 2 }, { "sheet": "月度", "image": 3 }] }),
        ),
    );
    assert!(raw(&out, "xl/media/image1.png").is_none());
    assert!(!part(&out, D1_RELS).unwrap().contains("\"rId4\""));
    let types = part(&out, "[Content_Types].xml").unwrap();
    assert!(types.contains("Extension=\"png\""), "Default 留着");

    // 组合里的照片：组合和里面的两张图留着
    let (out, result) = ok(
        &source,
        &req(json!({ "delete": [{ "sheet": "月度", "image": 1 }] })),
    );
    assert_eq!(result.preview, ["表「月度」删图片 1「照片」（在组合里）"]);
    let d = part(&out, D1).unwrap();
    assert!(d.contains("<xdr:grpSp>") && d.contains("name=\"图表 3\"") && !d.contains("照片"));
    assert!(raw(&out, "xl/media/image2.jpeg").is_none());
    assert_eq!(
        engine_excel::chart::list(&out, &open(), "月度")
            .unwrap()
            .len(),
        3
    );

    // 删光：整个 drawing 去掉，表 XML 回到原样
    let budget = samples::budget_xlsx();
    let (with, _) = ok(
        &budget,
        &req(json!({ "add": [{ "sheet": "预算 表", "path": "img/dot.gif", "at": "A8" }] })),
    );
    let (out, _) = ok(&with, &req(json!({ "delete": [{ "image": 1 }] })));
    assert!(
        !names(&out)
            .iter()
            .any(|n| n.contains("drawing") || n.contains("media"))
    );
    assert_eq!(
        part(&out, "xl/worksheets/sheet1.xml"),
        part(&budget, "xl/worksheets/sheet1.xml")
    );
    // 删光又插：drawing 留着，只剩新图
    let (out, _) = ok(
        &with,
        &req(json!({
            "delete": [{ "image": 1 }],
            "add": [{ "sheet": "预算 表", "path": "img/logo.png", "at": "C9" }]
        })),
    );
    let all = images(&out, "预算 表");
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].format, "png");
    assert_eq!(all[0].name, "图片 2");
}

#[test]
fn images_move_with_rows_and_columns() {
    let source = samples::budget_xlsx();
    let (with, _) = ok(
        &source,
        &req(json!({ "add": [
            { "sheet": "预算 表", "path": "img/logo.png", "at": "G5" },
            { "sheet": "预算 表", "path": "img/dot.gif", "at": "G8", "size": { "cols": 2, "rows": 2 } }
        ] })),
    );
    let mut result = edit(
        &with,
        &open(),
        &Edit {
            add_rows: vec![AddRows {
                sheet: "预算 表".into(),
                after: 2,
                rows: vec![vec!["新".into()]],
            }],
            ..Edit::default()
        },
    )
    .unwrap();
    assert!(result.rejected.is_empty(), "{:?}", result.rejected);
    let moved = result.bytes.take().unwrap();
    let at: Vec<Option<String>> = images(&moved, "预算 表")
        .into_iter()
        .map(|i| i.at)
        .collect();
    assert_eq!(at, [Some("G6".to_string()), Some("G9:H10".to_string())]);
    let mut result = edit(
        &moved,
        &open(),
        &Edit {
            delete_cols: vec![DeleteCols {
                sheet: "预算 表".into(),
                cols: vec!["F".into()],
            }],
            ..Edit::default()
        },
    )
    .unwrap();
    assert!(result.rejected.is_empty(), "{:?}", result.rejected);
    let moved = result.bytes.take().unwrap();
    let all = images(&moved, "预算 表");
    let at: Vec<Option<&str>> = all.iter().map(|i| i.at.as_deref()).collect();
    assert_eq!(at, [Some("F6"), Some("F9:G10")]);
    assert_eq!(
        (all[0].shown_width, all[0].shown_height),
        (Some(120), Some(40))
    );
}

#[test]
fn verify_catches_broken_images() {
    let budget = samples::budget_xlsx();
    let r = req(json!({ "add": [
        { "sheet": "预算 表", "path": "img/logo.png", "at": "G1" },
        { "sheet": "预算 表", "path": "img/photo.jpeg", "at": "G5", "size": { "cols": 2, "rows": 2 } }
    ] }));
    let (out, _) = ok(&budget, &r);
    assert!(verify::images(&budget, &out, &r, &open()).is_ok());
    let d = part(&out, D1).unwrap();
    let types = part(&out, "[Content_Types].xml").unwrap();
    let broken: Vec<(&str, Vec<u8>)> = vec![
        (
            "图片字节不对",
            with_parts(
                &out,
                &[("xl/media/image1.png", Some(samples::square_png()))],
            ),
        ),
        (
            "ext 不对",
            with_parts(
                &out,
                &[(
                    D1,
                    Some(d.replacen("cy=\"381000\"", "cy=\"381001\"", 1).into_bytes()),
                )],
            ),
        ),
        (
            "cNvPr id 重复",
            with_parts(
                &out,
                &[(D1, Some(d.replacen("id=\"3\"", "id=\"2\"", 1).into_bytes()))],
            ),
        ),
        (
            "少 Default",
            with_parts(
                &out,
                &[(
                    "[Content_Types].xml",
                    Some(
                        types
                            .replace("<Default Extension=\"png\" ContentType=\"image/png\"/>", "")
                            .into_bytes(),
                    ),
                )],
            ),
        ),
        (
            "名字不对",
            with_parts(
                &out,
                &[(D1, Some(d.replacen("图片 1", "图片 9", 1).into_bytes()))],
            ),
        ),
        (
            "列行数的锚点不对",
            with_parts(
                &out,
                &[(
                    D1,
                    Some(d.replacen("editAs=\"oneCell\"", "", 1).into_bytes()),
                )],
            ),
        ),
    ];
    for (what, bad) in broken {
        assert!(
            verify::images(&budget, &bad, &r, &open()).is_err(),
            "{what}"
        );
    }

    let g = gallery();
    let both = req(
        json!({ "delete": [{ "sheet": "月度", "image": 2 }, { "sheet": "月度", "image": 3 }] }),
    );
    let (out, _) = ok(&g, &both);
    assert!(verify::images(&g, &out, &both, &open()).is_ok());
    let stale = with_parts(&out, &[("xl/media/image1.png", Some(samples::logo_png()))]);
    assert!(
        verify::images(&g, &stale, &both, &open()).is_err(),
        "旧部件没删"
    );
    let one = req(json!({ "delete": [{ "sheet": "月度", "image": 3 }] }));
    let (out, _) = ok(&g, &one);
    let lost = with_parts(&out, &[("xl/media/image1.png", None)]);
    assert!(
        verify::images(&g, &lost, &one, &open()).is_err(),
        "共用的被删"
    );
    let swap = req(
        json!({ "replace": [{ "sheet": "月度", "image": 2, "path": "img/square.png", "fit": "ratio" }] }),
    );
    let (out, _) = ok(&g, &swap);
    assert!(verify::images(&g, &out, &swap, &open()).is_ok());
    let d = part(&out, D1).unwrap();
    let off = with_text(&out, D1, "<xdr:row>20</xdr:row>", "<xdr:row>19</xdr:row>");
    assert!(d.contains("<xdr:row>20</xdr:row>"));
    assert!(
        verify::images(&g, &off, &swap, &open()).is_err(),
        "ratio 的 to 不对"
    );
    let other = with_text(&out, D1, "r:embed=\"rId4\"", "r:embed=\"rId5\"");
    assert!(
        verify::images(&g, &other, &swap, &open()).is_err(),
        "没换的图指错了"
    );
}
