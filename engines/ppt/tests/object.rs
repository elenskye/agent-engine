#![cfg(feature = "samples")]

use engine_core::Cancel;
use engine_ppt::{
    Document, Limits, Open,
    edit::{Edited, ObjectEdits, Refused, change},
    model::{ElementId, Kind},
};
use serde_json::{Value, json};

fn run(bytes: &[u8], edits: Value) -> Result<Edited, Refused> {
    let spec: ObjectEdits = serde_json::from_value(json!({"edits":edits})).unwrap();
    let picture = read(report()).media("ppt/media/tidal.png").unwrap();
    change(
        bytes,
        &spec,
        &|name| {
            if name == "same" {
                Ok(picture.clone())
            } else if name == "new" {
                let samples = engine_image::samples::generate();
                Ok(samples
                    .into_iter()
                    .find(|(n, _)| n == "photo.png")
                    .unwrap()
                    .1)
            } else {
                Err("没有图".into())
            }
        },
        Limits::default(),
        &Cancel::new(),
    )
}
fn report() -> Vec<u8> {
    engine_ppt::samples::report()
}
fn read(bytes: Vec<u8>) -> Document {
    Document::open(bytes, &Open::default()).unwrap()
}

#[test]
fn add_edit_replace_and_delete() {
    let bytes = report();
    let edits = json!([
        {"action":"add","page":9,"object":{"name":"新框","box":[20,60,25,15],"shape":"rect","text":"新字","layer":"back"}},
        {"action":"add","page":9,"object":{"name":"新线","shape":"arrow","link":["采样","新框"]}},
        {"action":"edit","page":9,"id":"3","expect":"采样","object":{"name":"新采样","font_size":26,"fill":"#112233","outline":"#445566"}},
        {"action":"edit","page":9,"id":"3","expect":"采样","object":{"align":"center","color":"#FFFFFF","shape":"ellipse"}}
    ]);
    let made = run(&bytes, edits.clone()).unwrap();
    assert_eq!(made.bytes, run(&bytes, edits).unwrap().bytes);
    let doc = read(made.bytes.clone());
    let page = &doc.deck().pages[8];
    assert_eq!(page.elements[0].name, "新框");
    assert_eq!(page.find(&ElementId(vec![3])).unwrap().name, "新采样");
    let made = run(
        &made.bytes,
        json!([
            {"action":"replace","page":9,"id":"3","expect":"新采样","object":{"text":"换字"}},
            {"action":"delete","page":9,"id":"4","expect":"分析"}
        ]),
    )
    .unwrap();
    let doc = read(made.bytes);
    let page = &doc.deck().pages[8];
    assert_eq!(
        page.find(&ElementId(vec![3]))
            .unwrap()
            .text
            .as_ref()
            .unwrap()
            .plain(),
        "换字"
    );
    assert!(page.find(&ElementId(vec![4])).is_none());
    assert!(matches!(
        page.find(&ElementId(vec![5])).unwrap().kind,
        Kind::Connector { end: None, .. }
    ));
}

#[test]
fn formatting_and_position() {
    let bytes = report();
    let made=run(&bytes,json!([
        {"action":"edit","page":4,"id":"3","expect":"内容","object":{"font_size":22,"align":"right","color":"#112233","box":[15,20,50,40],"rotate":15}},
        {"action":"edit","page":5,"id":"3","expect":"统计图","object":{"box":[10,20,60,60],"picture":{"alt":"新图表"}}},
        {"action":"edit","page":9,"id":"3","expect":"采样","object":{"box":[10,15,20,15]}}
    ])).unwrap();
    let doc = read(made.bytes.clone());
    let p = &doc.deck().pages[3];
    assert_eq!(p.elements[1].frame.as_ref().unwrap().value.rotation, 900000);
    assert!(made.warnings.iter().any(|w| w.contains("连线")));
    let made=run(&made.bytes,json!([{"action":"edit","page":4,"id":"3","expect":"内容","object":{"area":"#1","font_size":0,"color":""}}])).unwrap();
    let doc = read(made.bytes);
    assert_eq!(
        doc.deck().pages[3].elements[1].frame.as_ref().unwrap().from,
        engine_ppt::model::Layer::Layout
    );
}

#[test]
fn table_data_and_merge() {
    let bytes = report();
    let made=run(&bytes,json!([{"action":"edit","page":8,"id":"3","expect":"沉积物记录","object":{"table":{"merge":[],"widths":[2,1,1],"header":false}}}])).unwrap();
    let made=run(&made.bytes,json!([{"action":"set_data","page":8,"id":"3","expect":"沉积物记录","object":{"table":{"rows":[["A","B"],["C","D"],["E","F"],["G","H"],["I","J"]]}}}])).unwrap();
    let doc = read(made.bytes);
    let Kind::Table(t) = &doc.deck().pages[7].elements[1].kind else {
        panic!()
    };
    assert_eq!(t.rows.len(), 5);
    assert_eq!(t.columns.len(), 2);
    assert_eq!(t.rows[4].cells[1].text.plain(), "J");
}
#[test]
fn refuses_whole_batch() {
    let err = run(
        &report(),
        json!([
            {"action":"edit","page":4,"id":"2","expect":"错","object":{"font_size":22}},
            {"action":"edit","page":7,"id":"3","expect":"潮滩剖面图","object":{"font_size":22}},
            {"action":"add","page":4,"object":{"area":"#1","text":"占用"}},
            {"action":"edit","page":9,"id":"3","expect":"采样","object":{"name":"一"}},
            {"action":"edit","page":9,"id":"3","expect":"采样","object":{"name":"二"}}
        ]),
    )
    .unwrap_err();
    assert_eq!(err.reasons.len(), 4, "{err}");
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
fn pictures_and_removed_parts() {
    use std::io::Cursor;
    let bytes = report();
    let made=run(&bytes,json!([
        {"action":"add","page":7,"object":{"name":"第二张","box":[5,5,25,25],"picture":{"src":"same","alt":"相同","fit":"cover"}}},
        {"action":"edit","page":7,"id":"3","expect":"潮滩剖面图","object":{"picture":{"src":"same","alt":"改了","fit":"cover"}}}
    ])).unwrap();
    let doc = read(made.bytes.clone());
    let images: Vec<_> = doc.deck().pages[6]
        .walk()
        .filter_map(|e| {
            if let Kind::Picture(p) = &e.kind {
                p.part.as_deref()
            } else {
                None
            }
        })
        .collect();
    assert_eq!(images, ["ppt/media/tidal.png", "ppt/media/tidal.png"]);
    let made=run(&made.bytes,json!([
        {"action":"edit","page":7,"id":"3","expect":"潮滩剖面图","object":{"picture":{"src":"new","fit":"contain"}}},
        {"action":"delete","page":7,"id":"4","expect":"第二张"},
        {"action":"delete","page":5,"id":"3","expect":"统计图"}
    ])).unwrap();
    let zip = zip::ZipArchive::new(Cursor::new(&made.bytes)).unwrap();
    assert!(
        !zip.file_names()
            .flatten()
            .any(|n| n == "ppt/media/tidal.png"
                || n == "ppt/charts/chart1.xml"
                || n == "ppt/embeddings/book1.xlsx")
    );
    assert!(
        zip.file_names()
            .flatten()
            .any(|n| n == "ppt/charts/chart2.xml")
    );
}

#[test]
fn groups_and_empty_placeholder() {
    let source = engine_ppt::samples::groups();
    let source = rewrite(&source, "ppt/slides/slide2.xml", |s| {
        s.replace(" rot=\"1800000\" flipH=\"1\"", "")
    });
    let doc = read(source.clone());
    let size = doc.deck().size;
    let made = run(
        &source,
        json!([
            {"action":"edit","page":2,"id":"6/7/8","expect":"嵌套","object":{"box":[20,30,10,15]}},
            {"action":"edit","page":2,"id":"6/4","expect":"步骤","object":{"layer":"front"}}
        ]),
    )
    .unwrap();
    let doc = read(made.bytes.clone());
    let child = doc.deck().pages[1].find(&ElementId(vec![6, 7, 8])).unwrap();
    let f = child.frame.as_ref().unwrap().value;
    assert_eq!(
        (f.x, f.y, f.width, f.height),
        (
            (size.width as f64 * 0.2).round() as i64,
            (size.height as f64 * 0.3).round() as i64,
            (size.width as f64 * 0.1).round() as i64,
            (size.height as f64 * 0.15).round() as i64
        )
    );
    let made = run(
        &made.bytes,
        json!([
            {"action":"delete","page":2,"id":"6/7/8","expect":"嵌套"},
            {"action":"delete","page":2,"id":"6/4","expect":"步骤"}
        ]),
    )
    .unwrap();
    assert!(
        read(made.bytes).deck().pages[1]
            .find(&ElementId(vec![6]))
            .is_none()
    );
    let made = run(
        &engine_ppt::samples::groups(),
        json!([{"action":"edit","page":3,"id":"6/4","expect":"样品","object":{"box":[1,1,10,10]}}]),
    )
    .unwrap();
    let doc = read(made.bytes);
    let f = doc.deck().pages[2]
        .find(&ElementId(vec![6, 4]))
        .unwrap()
        .frame
        .as_ref()
        .unwrap()
        .value;
    assert!(f.x.abs_diff((size.width as f64 * 0.01).round() as i64) <= 1);
    assert!(f.y.abs_diff((size.height as f64 * 0.01).round() as i64) <= 1);
    assert_eq!(f.rotation, 2700000);
    assert!(f.flip_v);
    let made = run(
        &report(),
        json!([{"action":"add","page":11,"object":{"area":"#2","text":"新的内容"}}]),
    )
    .unwrap();
    let doc = read(made.bytes);
    assert_eq!(
        doc.deck().pages[10]
            .find(&ElementId(vec![4]))
            .unwrap()
            .text
            .as_ref()
            .unwrap()
            .plain(),
        "新的内容"
    );
}

#[test]
fn comments_and_animation() {
    let source = rewrite(&report(), "ppt/slides/slide3.xml", |s| {
        s.replace("</p:sld>",r#"<p:timing><p:tnLst><p:par><p:cTn id="1"><p:childTnLst><p:set><p:cBhvr><p:cTn id="2"/><p:tgtEl><p:spTgt spid="3"/></p:tgtEl></p:cBhvr><p:to><p:strVal val="visible"/></p:to></p:set></p:childTnLst></p:cTn></p:par></p:tnLst></p:timing></p:sld>"#)
    });
    let made = run(
        &source,
        json!([{"action":"delete","page":3,"id":"3","expect":"内容"}]),
    )
    .unwrap();
    let doc = read(made.bytes);
    let page = &doc.deck().pages[2];
    assert!(!page.animated);
    assert_eq!(page.comments.len(), 2);
    assert!(matches!(
        page.comments[1].anchor,
        engine_ppt::model::Anchor::Gone
    ));
    assert!(made.warnings.iter().any(|w| w.contains("批注")));
}

#[test]
fn prefixes_and_rejections() {
    let source = rewrite(&report(), "ppt/slides/slide9.xml", |s| {
        s.replace("xmlns:p=", "xmlns:q=")
            .replace("<p:", "<q:")
            .replace("</p:", "</q:")
            .replace("xmlns:a=", "xmlns:d=")
            .replace("<a:", "<d:")
            .replace("</a:", "</d:")
    });
    let made=run(&source,json!([
        {"action":"add","page":9,"object":{"box":[8,10,12,10],"shape":"ellipse"}},
        {"action":"edit","page":9,"id":"3","expect":"采样","object":{"outline":"#AABBCC","color":"#112233","font_size":31,"align":"right"}}
    ])).unwrap();
    assert_eq!(read(made.bytes).deck().pages[8].elements.len(), 5);
    for (source, edits, kind) in [
        (
            report(),
            json!([{"action":"edit","page":8,"id":"3","expect":"沉积物记录","object":{"fill":"none"}}]),
            "bad_args",
        ),
        (
            report(),
            json!([{"action":"set_data","page":8,"id":"3","expect":"沉积物记录","object":{"table":{"rows":[["字","被盖住","浓度"]]}}}]),
            "bad_args",
        ),
        (
            report(),
            json!([{"action":"edit","page":5,"id":"3","expect":"统计图","object":{"shape":"rect"}}]),
            "bad_args",
        ),
    ] {
        assert_eq!(run(&source, edits).unwrap_err().kind, kind);
    }
}

#[test]
fn table_footer_and_style_batch() {
    let source = rewrite(&report(), "ppt/slides/slide8.xml", |s| {
        s.replace("firstRow=\"1\"", "firstRow=\"1\" lastRow=\"1\"")
    });
    let made=run(&source,json!([
        {"action":"set_data","page":8,"id":"3","expect":"沉积物记录","object":{"table":{"rows":[["采样位置","","浓度","新增"],["潮位","有机碳","含氮量","备注"],["高潮位","3","1","甲"],["中潮位","4","2","乙"],["汇总","5","3","丙"]]}}},
        {"action":"edit","page":8,"id":"3","expect":"沉积物记录","object":{"font_size":24,"color":"#123456","align":"center","table":{"header":false}}}
    ])).unwrap();
    let doc = read(made.bytes);
    let Kind::Table(t) = &doc.deck().pages[7].elements[1].kind else {
        panic!()
    };
    assert_eq!((t.rows.len(), t.columns.len()), (5, 4));
    assert!(t.column_ids[3].is_some());
    assert!(t.rows[3].id.is_some());
    assert!(t.rows[4].id.is_none());
    assert_eq!(t.rows[4].cells[0].text.plain(), "汇总");
    assert_eq!(t.rows[4].cells[3].text.plain(), "丙");
    assert_eq!(t.rows[0].cells[0].col_span, 2);
}

#[test]
fn manual_table_footer() {
    let source = rewrite(&report(), "ppt/slides/slide8.xml", |s| {
        let doc = roxmltree::Document::parse(&s).unwrap();
        let last = doc.descendants().rfind(|n| n.has_tag_name("tr")).unwrap();
        let row = s[last.range()]
            .replace(">低潮位<", "> 合计 <")
            .replace(r#"<a:rPr lang="zh-CN"/>"#, r#"<a:rPr lang="zh-CN" b="1"/>"#)
            .replace("<a:tcPr/>", r#"<a:tcPr><a:lnT w="12700"><a:solidFill><a:srgbClr val="222222"/></a:solidFill></a:lnT></a:tcPr>"#)
            .replace("</a:tr>", r#"<a:extLst><a:ext uri="{0D108BD9-81ED-4DB2-BD59-A6C34878D82A}"><a16:rowId xmlns:a16="http://schemas.microsoft.com/office/drawing/2014/main" val="99"/></a:ext></a:extLst></a:tr>"#);
        s.replacen(&s[last.range()], &row, 1)
    });
    let cases = [
        (
            "增行",
            json!([
                ["采样位置", "", "浓度"],
                ["潮位", "有机碳", "含氮量"],
                ["高潮位", "2.6", "1.2"],
                ["中潮位", "3.1", "1.5"],
                ["合计", "5.7", "2.7"]
            ]),
            4,
        ),
        (
            "删行",
            json!([
                ["采样位置", "", "浓度"],
                ["潮位", "有机碳", "含氮量"],
                ["合计", "2.6", "1.2"]
            ]),
            2,
        ),
        (
            "末行首格不同",
            json!([
                ["采样位置", "", "浓度"],
                ["潮位", "有机碳", "含氮量"],
                ["高潮位", "2.6", "1.2"],
                ["中潮位", "3.1", "1.5"],
                ["低潮位", "4.2", "2.1"]
            ]),
            3,
        ),
    ];
    for (case, rows, footer) in cases {
        let n = rows.as_array().unwrap().len();
        let made = run(&source, json!([{"action":"set_data","page":8,"id":"3","expect":"沉积物记录","object":{"table":{"rows":rows}}}])).unwrap();
        let xml = slide_xml(&made.bytes, 8);
        let doc = roxmltree::Document::parse(&xml).unwrap();
        let got: Vec<_> = doc.descendants().filter(|n| n.has_tag_name("tr")).collect();
        assert_eq!(got.len(), n, "{case}");
        assert_eq!(
            doc.descendants()
                .find(|n| n.has_tag_name("tblPr"))
                .unwrap()
                .attribute("lastRow"),
            None
        );
        let row_id = |r: usize| {
            got[r]
                .descendants()
                .find(|n| n.has_tag_name("rowId"))
                .and_then(|n| n.attribute("val"))
        };
        assert_eq!(row_id(footer), Some("99"), "{case}");
        assert_eq!(
            got.iter()
                .filter(|r| r
                    .descendants()
                    .any(|n| n.has_tag_name("rowId") && n.attribute("val") == Some("99")))
                .count(),
            1,
            "{case}"
        );
        for (r, row) in got.iter().enumerate() {
            let styled = row.descendants().any(|n| n.has_tag_name("lnT"));
            let bold = row
                .descendants()
                .any(|n| n.has_tag_name("rPr") && n.attribute("b") == Some("1"));
            // 末行不同则保持原位置，新增行仍沿用旧末行；识别出表尾时新增行沿用正文。
            let want = r == footer || case == "末行首格不同" && r == n - 1;
            assert_eq!((styled, bold), (want, want), "{case} 第 {} 行", r + 1);
            if case != "末行首格不同" && r == footer {
                assert_eq!(
                    row.descendants()
                        .find(|n| n.has_tag_name("t"))
                        .unwrap()
                        .text()
                        .unwrap()
                        .trim(),
                    "合计"
                );
            }
        }
        if n > 4 {
            let new_row = if footer == n - 1 { n - 2 } else { n - 1 };
            assert!(row_id(new_row).is_some_and(|id| id != "99"), "{case}");
        }
    }
}

#[test]
fn group_move_and_text_styles() {
    let source = engine_ppt::samples::groups();
    let made=run(&source,json!([
        {"action":"edit","page":2,"id":"6","expect":"组合 6","object":{"box":[12,8,70,62],"rotate":15}},
        {"action":"edit","page":2,"id":"6/4","expect":"步骤","object":{"text":"步骤 3","font_size":25,"color":"accent2"}}
    ])).unwrap();
    let doc = read(made.bytes);
    let p = &doc.deck().pages[1];
    assert_eq!(
        p.find(&ElementId(vec![6, 4]))
            .unwrap()
            .text
            .as_ref()
            .unwrap()
            .plain(),
        "步骤 3"
    );
    let old = read(source);
    assert_eq!(
        p.find(&ElementId(vec![6, 7, 8])).unwrap().own_frame,
        old.deck().pages[1]
            .find(&ElementId(vec![6, 7, 8]))
            .unwrap()
            .own_frame
    );
}

#[test]
fn compatibility_and_smartart() {
    let sample = engine_ppt::samples::alternate();
    let err = run(
        &sample,
        json!([{"action":"edit","page":3,"id":"3","expect":"瀑布图","object":{"name":"改名"}}]),
    )
    .unwrap_err();
    assert_eq!(err.kind, "refused");
    let made=run(&sample,json!([{"action":"edit","page":4,"id":"3","expect":"分类图","object":{"box":[10,20,40,50],"name":"新分类","picture":{"alt":"说明"}}}])).unwrap();
    let doc = read(made.bytes);
    assert!(matches!(
        doc.deck().pages[3].elements[1].kind,
        Kind::SmartArt(_)
    ));
    assert_eq!(doc.deck().pages[3].elements[1].alt.as_deref(), Some("说明"));
    let removed = run(
        &sample,
        json!([{"action":"delete","page":4,"id":"3","expect":"分类图"}]),
    )
    .unwrap();
    let zip = zip::ZipArchive::new(std::io::Cursor::new(&removed.bytes)).unwrap();
    assert!(
        !zip.file_names()
            .flatten()
            .any(|n| n.starts_with("ppt/diagrams/"))
    );
    assert_eq!(
        run(
            &engine_ppt::samples::template(),
            json!([{"action":"add","page":1,"object":{"box":[5,5,10,10],"text":"X"}}])
        )
        .unwrap_err()
        .kind,
        "not_editable_format"
    );
}

#[test]
fn external_and_svg_picture_replacement() {
    let source = rewrite(&report(), "ppt/slides/slide7.xml", |s| {
        s.replace("r:embed=\"image\"/>",r#"r:link="image"><a:extLst><a:ext uri="{96DAC541-7B7A-43D3-8B79-37D633B846F1}"><asvg:svgBlip xmlns:asvg="http://schemas.microsoft.com/office/drawing/2016/SVG/main" r:embed="image"/></a:ext></a:extLst></a:blip>"#)
    });
    let source = rewrite(&source, "ppt/slides/_rels/slide7.xml.rels", |s| {
        s.replace(
            "Target=\"../media/tidal.png\"",
            "Target=\"https://example.org/never-fetch.png\" TargetMode=\"External\"",
        )
    });
    let made=run(&source,json!([{"action":"edit","page":7,"id":"3","expect":"潮滩剖面图","object":{"picture":{"src":"same","fit":"cover"}}}])).unwrap();
    let doc = read(made.bytes.clone());
    let Kind::Picture(p) = &doc.deck().pages[6].elements[1].kind else {
        panic!()
    };
    assert!(!p.external && p.svg.is_none());
    use std::io::{Cursor, Read};
    let mut zip = zip::ZipArchive::new(Cursor::new(&made.bytes)).unwrap();
    let mut rel = String::new();
    zip.by_name("ppt/slides/_rels/slide7.xml.rels")
        .unwrap()
        .read_to_string(&mut rel)
        .unwrap();
    assert!(!rel.contains("never-fetch"));
}

// PowerPoint 的 tmRoot/mainSeq、单击组、效果组和 set + fade 外壳，
// 每个时间节点编号不同，便于核对剪掉的外壳和剩下的引用。
fn appearance(id: u32, shape: u32, ty: &str) -> String {
    format!(
        r#"<p:par><p:cTn id="{id}" presetID="1" presetClass="entr" presetSubtype="0" fill="hold" nodeType="{ty}"><p:stCondLst><p:cond delay="0"/></p:stCondLst><p:childTnLst><p:set><p:cBhvr><p:cTn id="{}" dur="1" fill="hold"><p:stCondLst><p:cond delay="0"/></p:stCondLst></p:cTn><p:tgtEl><p:spTgt spid="{shape}"/></p:tgtEl><p:attrNameLst><p:attrName>style.visibility</p:attrName></p:attrNameLst></p:cBhvr><p:to><p:strVal val="visible"/></p:to></p:set><p:animEffect transition="in" filter="fade"><p:cBhvr><p:cTn id="{}" dur="500"/><p:tgtEl><p:spTgt spid="{shape}"/></p:tgtEl></p:cBhvr></p:animEffect></p:childTnLst></p:cTn></p:par>"#,
        id + 1,
        id + 2
    )
}

fn click(id: u32, effects: &str) -> String {
    format!(
        r#"<p:par><p:cTn id="{id}" fill="hold"><p:stCondLst><p:cond delay="indefinite"/></p:stCondLst><p:childTnLst><p:par><p:cTn id="{}" fill="hold"><p:stCondLst><p:cond delay="0"/></p:stCondLst><p:childTnLst>{effects}</p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn></p:par>"#,
        id + 1
    )
}

fn timing(clicks: &str, builds: &str) -> String {
    format!(
        r#"<p:timing><p:tnLst><p:par><p:cTn id="1" dur="indefinite" restart="never" nodeType="tmRoot"><p:childTnLst><p:seq concurrent="1" nextAc="seek"><p:cTn id="2" dur="indefinite" nodeType="mainSeq"><p:childTnLst>{clicks}</p:childTnLst></p:cTn><p:prevCondLst><p:cond evt="onPrev" delay="0"><p:tgtEl><p:sldTgt/></p:tgtEl></p:cond></p:prevCondLst><p:nextCondLst><p:cond evt="onNext" delay="0"><p:tgtEl><p:sldTgt/></p:tgtEl></p:cond></p:nextCondLst></p:seq></p:childTnLst></p:cTn></p:par></p:tnLst><p:bldLst>{builds}</p:bldLst></p:timing>"#
    )
}

fn slide_xml(bytes: &[u8], page: u32) -> String {
    use std::io::{Cursor, Read};
    let mut zip = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    let mut xml = String::new();
    zip.by_name(&format!("ppt/slides/slide{page}.xml"))
        .unwrap()
        .read_to_string(&mut xml)
        .unwrap();
    xml
}

#[test]
fn delete_powerpoint_animation_shells() {
    const SLIDE: &str = "ppt/slides/slide9.xml";
    let first = appearance(10, 3, "clickEffect");
    for ty in ["clickEffect", "withEffect", "afterEffect"] {
        let second = appearance(20, 4, ty);
        let clicks = if ty == "clickEffect" {
            click(30, &first) + &click(40, &second)
        } else {
            click(30, &(first.clone() + &second))
        };
        for build_second in [false, true] {
            let builds = if build_second {
                r#"<p:bldP spid="3" grpId="0"/><p:bldP spid="4" grpId="1"/>"#
            } else {
                r#"<p:bldP spid="3" grpId="0"/>"#
            };
            let source = rewrite(&report(), SLIDE, |s| {
                s.replace("</p:sld>", &(timing(&clicks, builds) + "</p:sld>"))
            });
            assert!(engine_ppt::verify::package(&source).unwrap().is_empty());
            let made = run(
                &source,
                json!([{"action":"delete","page":9,"id":"3","expect":"采样"}]),
            )
            .unwrap();
            assert!(engine_ppt::verify::package(&made.bytes).unwrap().is_empty());
            let xml = slide_xml(&made.bytes, 9);
            let doc = roxmltree::Document::parse(&xml).unwrap();
            assert!(
                doc.descendants()
                    .filter(|n| matches!(n.tag_name().name(), "childTnLst" | "bldLst"))
                    .all(|n| n.children().any(|c| c.is_element()))
            );
            let targets: Vec<_> = doc
                .descendants()
                .filter(|n| n.has_tag_name("spTgt"))
                .filter_map(|n| n.attribute("spid"))
                .collect();
            assert_eq!(targets, ["4", "4"]);
            assert!(xml.contains(&second), "留下来的效果必须原样保留");
            assert_eq!(xml.contains("<p:bldLst>"), build_second);
            assert!(!xml.contains(r#"spid="3""#));
            assert!(!xml.contains(r#"<p:cTn id="10""#));
            assert_eq!(xml.contains(r#"<p:cTn id="30""#), ty != "clickEffect");
            let other = run(
                &source,
                json!([{"action":"delete","page":9,"id":"4","expect":"分析"}]),
            )
            .unwrap();
            let other_xml = slide_xml(&other.bytes, 9);
            assert!(other_xml.contains(&first));
            assert!(
                engine_ppt::verify::package(&other.bytes)
                    .unwrap()
                    .is_empty()
            );
            let made = run(
                &made.bytes,
                json!([{"action":"delete","page":9,"id":"4","expect":"分析"}]),
            )
            .unwrap();
            assert!(!slide_xml(&made.bytes, 9).contains("<p:timing"));
        }
    }
    // 引用被剪掉的 click 外壳，而非 set/animEffect 自己的 cTn。
    let second = appearance(20, 4, "clickEffect").replace(
        r#"<p:cond delay="0"/>"#,
        r#"<p:cond delay="0"><p:tn val="30"/></p:cond>"#,
    );
    let clicks = click(30, &first) + &click(40, &second);
    let source = rewrite(&report(), SLIDE, |s| {
        s.replace(
            "</p:sld>",
            &(timing(&clicks, r#"<p:bldP spid="3" grpId="0"/>"#) + "</p:sld>"),
        )
    });
    let err = run(
        &source,
        json!([{"action":"delete","page":9,"id":"3","expect":"采样"}]),
    )
    .unwrap_err();
    assert!(err.to_string().contains("其他动画依赖被删效果"));
}

#[test]
fn p1_numeric_timing_reference() {
    let first = appearance(10, 3, "clickEffect");
    let second = appearance(20, 4, "clickEffect").replace(
        r#"<p:cond delay="0"/>"#,
        r#"<p:cond delay="0"><p:tn val=" 030 "/></p:cond>"#,
    );
    let clicks = click(30, &first) + &click(40, &second);
    let source = rewrite(&report(), "ppt/slides/slide9.xml", |s| {
        s.replace(
            "</p:sld>",
            &(timing(&clicks, r#"<p:bldP spid="3" grpId="0"/>"#) + "</p:sld>"),
        )
    });
    assert!(engine_ppt::verify::package(&source).unwrap().is_empty());
    let err = run(
        &source,
        json!([{"action":"delete","page":9,"id":"3","expect":"采样"}]),
    )
    .unwrap_err();
    assert!(err.to_string().contains("其他动画依赖被删效果"));
    let broken = rewrite(&source, "ppt/slides/slide9.xml", |s| {
        s.replace(" 030 ", "999")
    });
    let before = engine_ppt::verify::package(&broken).unwrap();
    assert!(!before.is_empty());
    assert!(
        before
            .iter()
            .all(|p| p.kind == engine_ppt::verify::ProblemKind::TimingReference)
    );
    let made = run(
        &broken,
        json!([{"action":"edit","page":9,"id":"3","expect":"采样","object":{"name":"新名字"}}]),
    )
    .unwrap();
    assert_eq!(engine_ppt::verify::package(&made.bytes).unwrap(), before);
}

#[test]
fn original_empty_timing_list_is_retained() {
    let source = rewrite(&report(), "ppt/slides/slide9.xml", |s| {
        s.replace("</p:sld>", r#"<p:timing><p:bldLst/></p:timing></p:sld>"#)
    });
    let before = engine_ppt::verify::package(&source).unwrap();
    assert_eq!(before.len(), 1);
    assert_eq!(before[0].kind, engine_ppt::verify::ProblemKind::TimingList);
    let made = run(
        &source,
        json!([{"action":"edit","page":9,"id":"3","expect":"采样","object":{"name":"新名字"}}]),
    )
    .unwrap();
    assert_eq!(before, engine_ppt::verify::package(&made.bytes).unwrap());
}

#[test]
fn remap_connection_sites_on_edit_and_replace() {
    for action in ["edit", "replace"] {
        for idx in 0..4 {
            let source = rewrite(&report(), "ppt/slides/slide9.xml", |s| {
                s.replace(
                    r#"<a:endCxn id="4" idx="1"/>"#,
                    &format!(r#"<a:endCxn id="4" idx="{idx}"/>"#),
                )
            });
            let made=run(&source,json!([{"action":action,"page":9,"id":"4","expect":"分析","object":{"shape":"ellipse"}}])).unwrap();
            let doc = read(made.bytes.clone());
            let p = &doc.deck().pages[8];
            let line = p.find(&ElementId(vec![5])).unwrap();
            let Kind::Connector { end: Some(end), .. } = line.kind else {
                panic!()
            };
            assert_eq!(end.site, idx * 2);
            let f = p
                .find(&ElementId(vec![4]))
                .unwrap()
                .frame
                .as_ref()
                .unwrap()
                .value;
            let l = line.frame.as_ref().unwrap().value;
            let endpoint = (
                l.x + if l.flip_h { 0 } else { l.width },
                l.y + if l.flip_v { 0 } else { l.height },
            );
            let expected = [
                (f.x + f.width / 2, f.y),
                (f.x, f.y + f.height / 2),
                (f.x + f.width / 2, f.y + f.height),
                (f.x + f.width, f.y + f.height / 2),
            ];
            assert_eq!(endpoint, expected[idx as usize]);
            assert!(!made.warnings.iter().any(|w| w.contains("不认得")));
            let made=run(&made.bytes,json!([{"action":"edit","page":9,"id":"4","expect":"分析","object":{"shape":"rect"}}])).unwrap();
            let xml = slide_xml(&made.bytes, 9);
            assert!(xml.contains(&format!(r#"<a:endCxn id="4" idx="{idx}"/>"#)));
        }
    }
    // 椭圆的四个斜接点均保号；换回矩形时按新框的实际距离选最近的方位。
    for idx in [1, 3, 5, 7] {
        let made=run(&report(),json!([{"action":"edit","page":9,"id":"4","expect":"分析","object":{"shape":"ellipse"}}])).unwrap();
        let source = rewrite(&made.bytes, "ppt/slides/slide9.xml", |s| {
            s.replace(
                r#"<a:endCxn id="4" idx="2"/>"#,
                &format!(r#"<a:endCxn id="4" idx="{idx}"/>"#),
            )
        });
        let made=run(&source,json!([{"action":"edit","page":9,"id":"4","expect":"分析","object":{"box":[45,20,30,15]}}])).unwrap();
        let doc = read(made.bytes.clone());
        let p = &doc.deck().pages[8];
        let f = p
            .find(&ElementId(vec![4]))
            .unwrap()
            .frame
            .as_ref()
            .unwrap()
            .value;
        let line = p.find(&ElementId(vec![5])).unwrap();
        let Kind::Connector { end: Some(end), .. } = line.kind else {
            panic!()
        };
        assert_eq!(end.site, idx);
        let l = line.frame.as_ref().unwrap().value;
        let x = l.x + if l.flip_h { 0 } else { l.width };
        let y = l.y + if l.flip_v { 0 } else { l.height };
        let d = std::f64::consts::FRAC_1_SQRT_2;
        let expected_x = f.x as f64 + f.width as f64 / 2. * (1. + if idx <= 3 { -d } else { d });
        let expected_y =
            f.y as f64 + f.height as f64 / 2. * (1. + if matches!(idx, 1 | 7) { -d } else { d });
        assert_eq!(
            (x, y),
            (expected_x.round() as i64, expected_y.round() as i64)
        );
        assert!(!made.warnings.iter().any(|w| w.contains("不认得")));
        let made = run(
            &made.bytes,
            json!([{"action":"edit","page":9,"id":"4","expect":"分析","object":{"shape":"rect"}}]),
        )
        .unwrap();
        let doc = read(made.bytes);
        let Kind::Connector { end: Some(end), .. } =
            doc.deck().pages[8].find(&ElementId(vec![5])).unwrap().kind
        else {
            panic!()
        };
        assert_eq!(end.site, if idx <= 3 { 1 } else { 3 });
    }
}

#[test]
fn connector_inherited_line_style() {
    let inherited = rewrite(&report(), "ppt/slides/slide9.xml", |s| {
        s.replace(r#"<a:ln w="25400"><a:solidFill><a:schemeClr val="accent2"/></a:solidFill><a:tailEnd type="triangle"/></a:ln>"#,r#"<a:effectLst/>"#)
            .replace("</p:spPr></p:cxnSp>",r#"</p:spPr><p:style><a:lnRef idx="1"><a:schemeClr val="accent2"/></a:lnRef><a:fillRef idx="0"><a:schemeClr val="accent1"/></a:fillRef><a:effectRef idx="0"><a:schemeClr val="accent1"/></a:effectRef><a:fontRef idx="minor"><a:schemeClr val="tx1"/></a:fontRef></p:style></p:cxnSp>"#)
    });
    for object in [
        json!({"shape":"line"}),
        json!({"shape":"arrow"}),
        json!({"shape":"arrow","outline":"#112233"}),
    ] {
        let made = run(
            &inherited,
            json!([{"action":"edit","page":9,"id":"5","expect":"采样连线","object":object}]),
        )
        .unwrap();
        let xml = slide_xml(&made.bytes, 9);
        let doc = roxmltree::Document::parse(&xml).unwrap();
        let connector = doc.descendants().find(|n| n.has_tag_name("cxnSp")).unwrap();
        let props = connector
            .children()
            .find(|n| n.has_tag_name("spPr"))
            .unwrap();
        let ln: Vec<_> = props.children().filter(|n| n.has_tag_name("ln")).collect();
        if object["shape"] == "line" {
            assert!(ln.is_empty());
            assert_eq!(slide_xml(&inherited, 9), xml);
        } else {
            assert_eq!(ln.len(), 1);
            assert_eq!(
                ln[0].next_sibling_element().unwrap().tag_name().name(),
                "effectLst"
            );
            let children: Vec<_> = ln[0]
                .children()
                .filter(|c| c.is_element())
                .map(|c| c.tag_name().name())
                .collect();
            if object.get("outline").is_none() {
                assert_eq!(children, ["tailEnd"]);
            } else {
                assert_eq!(children, ["solidFill", "tailEnd"]);
            }
            assert_eq!(
                ln[0]
                    .children()
                    .find(|n| n.has_tag_name("tailEnd"))
                    .unwrap()
                    .attribute("type"),
                Some("triangle")
            );
        }
        assert!(connector.children().any(|n| n.has_tag_name("style")));
    }
}

#[test]
fn connection_warnings_and_error_locations() {
    let source = rewrite(&report(), "ppt/slides/slide9.xml", |s| {
        let doc = roxmltree::Document::parse(&s).unwrap();
        let n = doc.descendants().find(|n| n.has_tag_name("cxnSp")).unwrap();
        let second = s[n.range()]
            .replace(r#"id="5" name="采样连线""#, r#"id="6" name="第二条线""#)
            .replace(r#"idx="3""#, r#"idx="99""#)
            .replace(r#"idx="1""#, r#"idx="99""#);
        s.replace("</p:spTree>", &(second + "</p:spTree>"))
    });
    let made = run(
        &source,
        json!([
            {"action":"edit","page":9,"id":"3","expect":"采样","object":{"box":[10,15,20,15]}},
            {"action":"edit","page":9,"id":"4","expect":"分析","object":{"box":[50,20,20,15]}}
        ]),
    )
    .unwrap();
    assert_eq!(
        made.warnings
            .iter()
            .filter(|w| w.contains("连线"))
            .collect::<Vec<_>>(),
        [
            "第 9 页的连线 [5]、[6] 跟着元素挪了。",
            "第 9 页的连线 [6] 的接点编号不认得，按外框比例挪。",
        ]
    );
    let made = run(
        &made.bytes,
        json!([
            {"action":"delete","page":9,"id":"3","expect":"采样"},
            {"action":"delete","page":9,"id":"4","expect":"分析"}
        ]),
    )
    .unwrap();
    assert_eq!(
        made.warnings
            .iter()
            .filter(|w| w.contains("连线"))
            .collect::<Vec<_>>(),
        ["第 9 页的连线 [5]、[6] 与被删元素的接点已断开。",]
    );
    let err=run(&report(),json!([
        {"action":"add","page":11,"object":{"name":"对比表","box":[10,10,30,30],"table":{"rows":[["a","b"]],"merge":["A1:B1"]}}},
        {"action":"add","page":11,"object":{"text":"没有位置"}},
        {"action":"delete","page":99,"id":"2","expect":"任意"}
    ])).unwrap_err();
    let report = err.to_string();
    assert!(report.contains("第 11 页「对比表」："), "{report}");
    assert!(!report.contains("第 11 页 ："), "{report}");
    for line in report.lines() {
        assert!(
            line.matches("第 11 页").count() <= 1 && line.matches("第 99 页").count() <= 1,
            "{line}"
        );
    }
}

/// 占位符只能直接放在页上。
#[test]
fn grouped_elements_stay_out_of_placeholders() {
    let bytes = engine_ppt::samples::groups();
    let d = read(bytes.clone());
    let (page, inner) = d
        .deck()
        .pages
        .iter()
        .find_map(|p| p.walk().find(|e| e.id.0.len() > 1).map(|e| (p.number, e)))
        .unwrap();
    for action in ["edit", "replace"] {
        let edit = json!({"action": action, "page": page, "id": inner.id.to_string(), "expect": inner.name,
            "object": {"area": "标题", "text": "字"}});
        let why = run(&bytes, json!([edit])).unwrap_err().to_string();
        assert!(why.contains("grid 或 box"), "{why}");
    }
}

/// 真实文稿的副本：每个元素挪一下、改名、换层叠、改替代文字、改字号，换一个、删掉，表格抄回去再加一行。
/// `cargo test --release -p engine-ppt --features samples --test object -- --ignored --nocapture real_files`
#[test]
#[ignore]
fn real_files() {
    fn visit(path: &std::path::Path, files: &mut Vec<std::path::PathBuf>) {
        for entry in std::fs::read_dir(path).into_iter().flatten().flatten() {
            let path = entry.path();
            if path.is_dir() {
                visit(&path, files);
            } else if path.extension().is_some_and(|s| s == "pptx") {
                files.push(path);
            }
        }
    }
    let mut files = Vec::new();
    visit(std::path::Path::new("../../local/ppt"), &mut files);
    let counts = std::sync::Mutex::new(std::collections::BTreeMap::<String, usize>::new());
    let one = |path: &std::path::Path| {
        let bytes = std::fs::read(path).unwrap();
        let Ok(doc) = Document::open(bytes.clone(), &Open::default()) else {
            return;
        };
        for page in doc.deck().pages.iter().take(30) {
            for e in page.walk() {
                let text = e.text.as_ref().map(|t| t.plain()).unwrap_or_default();
                let start: String = text.trim().chars().take(12).collect();
                let expect = if start.is_empty() { &e.name } else { &start };
                let edit = |action: &str, object: Value| {
                    let mut v = json!({"action": action, "page": page.number, "id": e.id.to_string(), "expect": expect});
                    if !object.is_null() {
                        v["object"] = object;
                    }
                    v
                };
                let mut tries = vec![
                    ("挪", edit("edit", json!({"box": [10, 12, 33, 21]}))),
                    (
                        "名",
                        edit(
                            "edit",
                            json!({"name": "唯一的名字", "layer": "back", "picture": {"alt": "说明"}}),
                        ),
                    ),
                    ("转", edit("edit", json!({"rotate": 30, "layer": "front"}))),
                    ("删", edit("delete", Value::Null)),
                    (
                        "换",
                        edit(
                            "replace",
                            json!({"text": "换成\n文字", "box": [5, 5, 40, 30]}),
                        ),
                    ),
                ];
                if e.text.is_some() {
                    tries.push((
                        "式",
                        edit(
                            "edit",
                            json!({"font_size": 19, "color": "accent2", "align": "right"}),
                        ),
                    ));
                }
                if matches!(e.kind, Kind::Shape { .. }) {
                    tries.push((
                        "形",
                        edit(
                            "edit",
                            json!({"shape": "ellipse", "fill": "accent1", "outline": "#112233"}),
                        ),
                    ));
                }
                if let Kind::Table(t) = &e.kind {
                    let row = |r: &engine_ppt::model::Row| -> Vec<String> {
                        r.cells
                            .iter()
                            .map(|c| c.text.plain().replace('\u{b}', "<br>"))
                            .collect()
                    };
                    let mut rows: Vec<_> = t.rows.iter().map(row).collect();
                    tries.push(("抄", edit("set_data", json!({"table": {"rows": rows}}))));
                    rows.insert(1, vec!["新".into(); t.columns.len()]);
                    tries.push(("行", edit("set_data", json!({"table": {"rows": rows}}))));
                }
                for (what, v) in tries {
                    let key = match run(&bytes, json!([v])) {
                        Ok(_) => format!("{what} 行"),
                        Err(why) => {
                            let p = &why.reasons[0];
                            if p.kind == "verify_failed" || p.kind == "write_failed" {
                                println!(
                                    "{} 第 {} 页 [{}] {what}：{}",
                                    path.display(),
                                    page.number,
                                    e.id,
                                    p.detail
                                );
                            }
                            let said: String = p
                                .detail
                                .rsplit('：')
                                .next()
                                .unwrap()
                                .chars()
                                .filter(|c| !c.is_ascii_digit())
                                .take(40)
                                .collect();
                            format!("{what} {} {said}", p.kind)
                        }
                    };
                    *counts.lock().unwrap().entry(key).or_default() += 1;
                }
            }
        }
    };
    std::thread::scope(|s| {
        for path in &files {
            s.spawn(|| one(path));
        }
    });
    let counts = counts.into_inner().unwrap();
    for (key, n) in &counts {
        println!("{n:6} {key}");
    }
    assert!(counts.keys().all(|k| !k.contains("_failed")));
}

#[test]
fn added_shape_children_follow_schema() {
    for empty in ["<p:spPr/>", "<p:spPr></p:spPr>"] {
        let source = rewrite(&report(), "ppt/slides/slide4.xml", |s| {
            s.replacen("<p:spPr/>", empty, 2)
        });
        let made = run(
            &source,
            json!([
                {"action":"edit","page":4,"id":"3","expect":"内容","object":{"outline":"#112233"}},
                {"action":"edit","page":4,"id":"3","expect":"内容","object":{"fill":"#445566"}},
                {"action":"edit","page":4,"id":"3","expect":"内容","object":{"box":[15,20,50,40]}}
            ]),
        )
        .unwrap();
        let xml = slide_xml(&made.bytes, 4);
        let doc = roxmltree::Document::parse(&xml).unwrap();
        let p = doc
            .descendants()
            .filter(|n| n.has_tag_name("spPr"))
            .nth(1)
            .unwrap();
        let names: Vec<_> = p
            .children()
            .filter(|n| n.is_element())
            .map(|n| n.tag_name().name())
            .collect();
        assert_eq!(names, ["xfrm", "solidFill", "ln"]);
    }
}

#[test]
fn no_text_requires_name() {
    for (page, id, name) in [
        (7, "3", "潮滩剖面图"),
        (5, "3", "统计图"),
        (9, "5", "采样连线"),
    ] {
        for expect in ["", "（空）"] {
            assert!(
                run(
                    &report(),
                    json!([{"action":"delete","page":page,"id":id,"expect":expect}])
                )
                .is_err()
            );
        }
        assert!(
            run(
                &report(),
                json!([{"action":"delete","page":page,"id":id,"expect":name}])
            )
            .is_ok()
        );
    }
}

#[test]
fn flipped_and_custom_connection_sites() {
    for (geometry, expected) in [
        ("", Some(1)),
        (
            r#"<a:custGeom><a:avLst/><a:gdLst><a:gd name="px" fmla="*/ w 1 4"/></a:gdLst><a:cxnLst><a:cxn ang="0"><a:pos x="px" y="vc"/></a:cxn></a:cxnLst><a:rect l="l" t="t" r="r" b="b"/><a:pathLst><a:path w="100" h="100"><a:moveTo><a:pt x="0" y="0"/></a:moveTo><a:lnTo><a:pt x="100" y="100"/></a:lnTo></a:path></a:pathLst></a:custGeom>"#,
            Some(0),
        ),
        (
            r#"<a:custGeom><a:gdLst><a:gd name="px" fmla="unknown w"/></a:gdLst><a:cxnLst><a:cxn ang="0"><a:pos x="px" y="vc"/></a:cxn></a:cxnLst><a:pathLst><a:path w="100" h="100"><a:moveTo><a:pt x="0" y="0"/></a:moveTo><a:lnTo><a:pt x="100" y="100"/></a:lnTo></a:path></a:pathLst></a:custGeom>"#,
            None,
        ),
    ] {
        let source = rewrite(&report(), "ppt/slides/slide9.xml", |s| {
            let doc = roxmltree::Document::parse(&s).unwrap();
            let shape = doc
                .descendants()
                .find(|n| n.has_tag_name("cNvPr") && n.attribute("id") == Some("3"))
                .unwrap()
                .parent()
                .unwrap()
                .parent()
                .unwrap();
            let props = shape.children().find(|n| n.has_tag_name("spPr")).unwrap();
            let old = &s[props.range()];
            let mut changed = old.replacen("<a:xfrm", "<a:xfrm flipH=\"1\"", 1);
            if !geometry.is_empty() {
                let geom = props
                    .children()
                    .find(|n| n.has_tag_name("prstGeom"))
                    .unwrap();
                changed = changed.replace(&s[geom.range()], geometry);
            }
            s.replace(old, &changed)
        });
        let made = run(&source, json!([{"action":"add","page":9,"object":{"name":"新连线","shape":"line","link":["采样","分析"]}}])).unwrap();
        assert_eq!(
            made.warnings.iter().any(|w| w.contains("连接点算不出来")),
            expected.is_none()
        );
        let doc = read(made.bytes);
        let page = &doc.deck().pages[8];
        let e = page.walk().find(|e| e.name == "新连线").unwrap();
        let Kind::Connector { start, end, .. } = e.kind else {
            panic!()
        };
        assert_eq!(start.map(|j| j.site), expected);
        assert!(end.is_some());
        let target = page
            .find(&ElementId(vec![3]))
            .unwrap()
            .frame
            .as_ref()
            .unwrap()
            .value;
        let line = e.frame.as_ref().unwrap().value;
        let x = line.x + if line.flip_h { line.width } else { 0 };
        let y = line.y + if line.flip_v { line.height } else { 0 };
        let expected_x = target.x
            + match expected {
                Some(1) => target.width,
                Some(0) => (target.width as f64 * 0.75).round() as i64,
                _ => target.width / 2,
            };
        assert!(x.abs_diff(expected_x) <= 1);
        assert!(y.abs_diff(target.y + target.height / 2) <= 1);
    }
}

#[test]
fn rotated_connector_keeps_free_end() {
    for (rot, flips, free) in [
        (5400000, "", (1500000, 1500000)),
        (5400000, " flipH=\"1\"", (1500000, 500000)),
        (16200000, "", (1500000, 500000)),
        (16200000, " flipH=\"1\"", (1500000, 1500000)),
        (5400000, " flipV=\"1\"", (2000000, 2000000)),
        (1800000, " flipH=\"1\" flipV=\"1\"", (1316987, 816987)),
    ] {
        let h = if flips.contains("flipV") { 1000000 } else { 0 };
        let source = rewrite(&report(), "ppt/slides/slide9.xml", |s| {
            let doc = roxmltree::Document::parse(&s).unwrap();
            let line = doc.descendants().find(|n| n.has_tag_name("cxnSp")).unwrap();
            let transform = line.descendants().find(|n| n.has_tag_name("xfrm")).unwrap();
            s.replace(&s[transform.range()], &format!(r#"<a:xfrm rot="{rot}"{flips}><a:off x="1000000" y="1000000"/><a:ext cx="1000000" cy="{h}"/></a:xfrm>"#))
                .replace(r#"<a:endCxn id="4" idx="1"/>"#, "")
        });
        let made = run(&source, json!([{"action":"edit","page":9,"id":"3","expect":"采样","object":{"box":[10,15,20,15]}}])).unwrap();
        let doc = read(made.bytes);
        let f = doc.deck().pages[8]
            .find(&ElementId(vec![5]))
            .unwrap()
            .frame
            .as_ref()
            .unwrap()
            .value;
        assert_eq!(
            (
                f.x + if f.flip_h { 0 } else { f.width },
                f.y + if f.flip_v { 0 } else { f.height }
            ),
            free
        );
    }
}

#[test]
fn grouped_table_local_dimensions() {
    for (angles, flips, mismatch) in [
        (vec![0], vec![""], false),
        (vec![30], vec![" flipH=\"1\""], false),
        (vec![0, 90], vec!["", " flipV=\"1\""], false),
        (
            vec![270, 30, 90],
            vec![" flipH=\"1\"", " flipV=\"1\"", " flipH=\"1\" flipV=\"1\""],
            false,
        ),
        (vec![90, 270], vec![" flipV=\"1\"", " flipH=\"1\""], true),
    ] {
        let source = rewrite(&report(), "ppt/slides/slide8.xml", |s| {
            let doc = roxmltree::Document::parse(&s).unwrap();
            let table = doc
                .descendants()
                .find(|n| n.has_tag_name("graphicFrame"))
                .unwrap();
            let mut group = s[table.range()].to_owned();
            if mismatch {
                let ext = table
                    .descendants()
                    .find(|n| n.has_tag_name("ext") && n.attribute("cx").is_some())
                    .unwrap();
                let cx = ext.attribute("cx").unwrap();
                group = group.replace(
                    &format!(r#"cx="{cx}""#),
                    &format!(r#"cx="{}""#, cx.parse::<i64>().unwrap() * 2),
                );
            }
            for (i, (&angle, flip)) in angles.iter().zip(&flips).enumerate().rev() {
                let id = 10 + i;
                group = format!(
                    r#"<p:grpSp><p:nvGrpSpPr><p:cNvPr id="{id}" name="组合 {id}"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm rot="{}"{flip}><a:off x="100000" y="200000"/><a:ext cx="8000000" cy="6000000"/><a:chOff x="50000" y="100000"/><a:chExt cx="4000000" cy="4000000"/></a:xfrm></p:grpSpPr>{group}</p:grpSp>"#,
                    angle * 60000
                );
            }
            s.replace(&s[table.range()], &group)
        });
        let id = ElementId((10..10 + angles.len() as u32).chain([3]).collect());
        let made = run(&source, json!([{"action":"edit","page":8,"id":id.to_string(),"expect":"沉积物记录","object":{"box":[10,10,50,50]}}])).unwrap();
        let doc = read(made.bytes.clone());
        let e = doc.deck().pages[7].find(&id).unwrap();
        let Kind::Table(t) = &e.kind else { panic!() };
        let f = e.own_frame.unwrap();
        // 外框和列宽原来对不上的也一样：PowerPoint 只看列宽之和。
        assert_eq!(t.columns.iter().sum::<i64>(), f.width);
        assert_eq!(t.rows.iter().map(|r| r.height).sum::<i64>(), f.height);
        let page_frame = e.frame.as_ref().unwrap().value;
        assert!(
            page_frame.width.abs_diff(doc.deck().size.width / 2) <= 8,
            "{angles:?} {page_frame:?}"
        );
        assert!(page_frame.height >= doc.deck().size.height / 2 - 8);
        let mut object = json!({"table":{"rows":[["甲","乙"],["丙","丁"]]}});
        if page_frame.height > doc.deck().size.height * 3 / 2 {
            object["box"] = json!([10, 10, 50, 50]);
        }
        let replaced = run(&made.bytes, json!([{"action":"replace","page":8,"id":id.to_string(),"expect":"沉积物记录","object":object}])).unwrap();
        let doc = read(replaced.bytes);
        let e = doc.deck().pages[7].find(&id).unwrap();
        let Kind::Table(t) = &e.kind else { panic!() };
        let f = e.own_frame.unwrap();
        assert_eq!(t.columns.iter().sum::<i64>(), f.width);
        assert_eq!(t.rows.iter().map(|r| r.height).sum::<i64>(), f.height);
    }
}

#[test]
fn merged_table_xml_overflow() {
    let source = rewrite(&report(), "ppt/slides/slide8.xml", |s| {
        let doc = roxmltree::Document::parse(&s).unwrap();
        let table = doc.descendants().find(|n| n.has_tag_name("tbl")).unwrap();
        let frame = table
            .ancestors()
            .find(|n| n.has_tag_name("graphicFrame"))
            .unwrap();
        let ext = frame
            .descendants()
            .find(|n| n.has_tag_name("ext") && n.attribute("cy").is_some())
            .unwrap();
        let text = "甲乙丙丁戊己庚辛壬癸"
            .chars()
            .map(|ch| format!(r#"<a:p><a:r><a:rPr sz="1800"/><a:t>{ch}</a:t></a:r></a:p>"#))
            .collect::<String>();
        let new = format!(
            r#"<a:tbl><a:tblPr/><a:tblGrid><a:gridCol w="3000000"/></a:tblGrid><a:tr h="190500"><a:tc rowSpan="2"><a:txBody><a:bodyPr/><a:lstStyle/>{text}</a:txBody><a:tcPr/></a:tc></a:tr><a:tr h="190500"><a:tc vMerge="1"><a:txBody><a:bodyPr/><a:lstStyle/><a:p/></a:txBody><a:tcPr/></a:tc></a:tr></a:tbl>"#
        );
        let resized = s[ext.range()].replace(
            &format!(r#"cy="{}""#, ext.attribute("cy").unwrap()),
            r#"cy="381000""#,
        );
        s.replace(&s[table.range()], &new)
            .replace(&s[ext.range()], &resized)
    });
    let doc = read(source);
    let findings = engine_ppt::check::check(doc.deck(), Some(&[8]), &Cancel::new()).unwrap();
    assert!(
        findings.iter().any(|f| f.id == "3"
            && f.kind == engine_ppt::check::FindingKind::Overflow
            && f.detail.contains("第 2 行")),
        "{findings:?}"
    );
}

/// 三层组合，中间一层斜着、每层横竖缩放都不一样：值是 PowerPoint 拆组以后报的（磅），画出来的也在那里。
#[test]
fn nested_groups_resolve_from_outside_in() {
    const GROUPS: &str = include_str!("fixtures/nested_groups.xml");
    let source = rewrite(&report(), "ppt/slides/slide3.xml", |s| {
        s.replace("</p:spTree>", &format!("{GROUPS}</p:spTree>"))
    });
    let doc = read(source.clone());
    let page = &doc.deck().pages[2];
    let mut todo: Vec<_> = page.elements.iter().collect();
    let mut seen = vec![];
    while let Some(e) = todo.pop() {
        if let Kind::Group(children) = &e.kind {
            todo.extend(children);
        }
        let want = match e.name.as_str() {
            "three-30-1" => ([-276.8587, 417.4803, 177.1654, 255.1181], 0, true),
            "three-60-0" => ([-443.3941, 500.7480, 510.2362, 88.5827], 30, false),
            _ => continue,
        };
        let f = e.frame.as_ref().unwrap().value;
        for (got, want) in [f.x, f.y, f.width, f.height].into_iter().zip(want.0) {
            assert!(
                (got as f64 / 12700. - want).abs() < 0.01,
                "{} {f:?}",
                e.name
            );
        }
        assert_eq!(
            (f.rotation, f.flip_h, f.flip_v),
            (want.1 * 60000, want.2, false)
        );
        seen.push(e.id.clone());
    }
    assert_eq!(seen.len(), 2);
    // 换到页上指定的位置，逆算回局部再读出来还在那里。
    let made = run(&source, json!([{"action":"edit","page":3,"id":seen[0].to_string(),"expect":page.find(&seen[0]).unwrap().name,"object":{"box":[20,30,10,15]}}])).unwrap();
    let doc = read(made.bytes);
    let f = doc.deck().pages[2]
        .find(&seen[0])
        .unwrap()
        .frame
        .as_ref()
        .unwrap()
        .value;
    let size = doc.deck().size;
    for (got, want) in [
        (f.x, size.width / 5),
        (f.y, size.height * 3 / 10),
        (f.width, size.width / 10),
    ] {
        assert!(got.abs_diff(want) <= 8, "{f:?}");
    }
}

#[test]
fn round3_zero_table_height_resize() {
    use std::io::{Cursor, Read, Write};
    let bytes = report();
    let mut input = zip::ZipArchive::new(Cursor::new(&bytes)).unwrap();
    let mut output = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for i in 0..input.len() {
        let mut part = input.by_index(i).unwrap();
        if part.name().unwrap().as_ref() == "ppt/slides/slide8.xml" {
            let mut s = String::new();
            part.read_to_string(&mut s).unwrap();
            let tree = roxmltree::Document::parse(&s).unwrap();
            let heights: Vec<_> = tree
                .descendants()
                .filter(|n| n.has_tag_name("tr"))
                .map(|n| n.attribute("h").unwrap().to_string())
                .collect();
            for height in heights {
                s = s.replace(&format!("h=\"{height}\""), "h=\"0\"");
            }
            output
                .start_file(
                    "ppt/slides/slide8.xml",
                    zip::write::SimpleFileOptions::default(),
                )
                .unwrap();
            output.write_all(s.as_bytes()).unwrap();
        } else {
            output.raw_copy_file(part).unwrap();
        }
    }
    let bytes = output.finish().unwrap().into_inner();
    let made=run(&bytes,json!([{"action":"edit","page":8,"id":"3","expect":"沉积物记录","object":{"box":[10,10,50,50]}}])).unwrap();
    let d = read(made.bytes);
    let Kind::Table(t) = &d.deck().pages[7].elements[1].kind else {
        panic!()
    };
    assert_eq!(
        t.rows.iter().map(|r| r.height).sum::<i64>(),
        d.deck().size.height / 2
    );
}

#[test]
fn replacement_keeps_local_frame_under_extreme_group_scaling() {
    for (page, tag, id, label, object) in [
        (
            8,
            "graphicFrame",
            3,
            "沉积物记录",
            json!({"table":{"rows":[["甲","乙"],["丙","丁"]]}}),
        ),
        (9, "sp", 3, "采样", json!({"shape":"rect","text":"新字"})),
        (
            7,
            "pic",
            3,
            "潮滩剖面图",
            json!({"picture":{"src":"same","alt":"新图","fit":"cover"}}),
        ),
    ] {
        for (depth, ext, ch_ext) in [(2, 8_000_000, 1_000_000), (3, 100_000, 8_000_000)] {
            let path = format!("ppt/slides/slide{page}.xml");
            let source = rewrite(&report(), &path, |s| {
                let doc = roxmltree::Document::parse(&s).unwrap();
                let original = doc
                    .descendants()
                    .find(|n| {
                        n.has_tag_name(tag)
                            && n.descendants()
                                .any(|n| n.has_tag_name("cNvPr") && n.attribute("id") == Some("3"))
                    })
                    .unwrap();
                let mut group = s[original.range()].to_owned();
                for i in (10..10 + depth).rev() {
                    group = format!(
                        r#"<p:grpSp><p:nvGrpSpPr><p:cNvPr id="{i}" name="组合 {i}"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr><a:xfrm><a:off x="100000" y="200000"/><a:ext cx="{ext}" cy="{ext}"/><a:chOff x="50000" y="100000"/><a:chExt cx="{ch_ext}" cy="{ch_ext}"/></a:xfrm></p:grpSpPr>{group}</p:grpSp>"#
                    );
                }
                s.replace(&s[original.range()], &group)
            });
            let id = ElementId((10..10 + depth).chain([id]).collect());
            let old = read(source.clone());
            let element = old.deck().pages[page - 1].find(&id).unwrap();
            let frame = element.own_frame.unwrap();
            let made = run(&source, json!([{"action":"replace","page":page,"id":id.to_string(),"expect": label,"object":object}])).unwrap();
            let doc = read(made.bytes);
            let e = doc.deck().pages[page - 1].find(&id).unwrap();
            assert_eq!(e.own_frame, Some(frame), "{page} {depth}");
            if let Kind::Table(t) = &e.kind {
                assert_eq!(t.columns.iter().sum::<i64>(), frame.width);
                assert_eq!(t.rows.iter().map(|r| r.height).sum::<i64>(), frame.height);
            }
        }
    }
}

#[test]
fn unrelated_edit_warns_about_existing_package_problem() {
    let source = rewrite(&report(), "ppt/slides/slide9.xml", |s| {
        s.replace(
            r#"<a:endCxn id="4" idx="1"/>"#,
            r#"<a:endCxn id="999" idx="1"/>"#,
        )
    });
    let problems = engine_ppt::verify::package(&source).unwrap();
    assert_eq!(problems.len(), 1, "{problems:?}");
    let made = run(
        &source,
        json!([{"action":"edit","page":4,"id":"3","expect":"内容","object":{"name":"新正文"}}]),
    )
    .unwrap();
    assert_eq!(engine_ppt::verify::package(&made.bytes).unwrap(), problems);
    assert!(
        made.warnings
            .iter()
            .any(|w| w.contains("原文件") && w.contains(&problems[0].detail)),
        "{:?}",
        made.warnings
    );
}

#[test]
fn strict_add() {
    let made = run(
        &engine_ppt::samples::strict(),
        json!([{"action":"add","page":1,"object":{"box":[5,5,10,10],"text":"X"}}]),
    )
    .unwrap();
    assert!(read(made.bytes).deck().strict);
}

#[test]
fn strict_existing_shape() {
    let changed=run(&engine_ppt::samples::strict(),json!([{"action":"edit","page":1,"id":"3","expect":"沉积物观测","object":{"shape":"ellipse","fill":"accent1","outline":"#112233"}}])).unwrap();
    assert!(read(changed.bytes).deck().strict);
}
