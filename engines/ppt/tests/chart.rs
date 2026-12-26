#![cfg(feature = "samples")]

use engine_core::Cancel;
use engine_ppt::{
    Document, Limits, Open,
    edit::{ChartEdits, EditSpec, Edited, ObjectEdits, Refused, change, chart, edit},
    model::{Chart, Element, Kind},
};
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    io::{Cursor, Read, Write},
};

fn run(bytes: &[u8], edits: Value) -> Result<Edited, Refused> {
    let spec: ChartEdits = serde_json::from_value(json!({"edits": edits})).unwrap();
    chart(bytes, &spec, Limits::default(), &Cancel::new())
}

fn read(bytes: &[u8]) -> Document {
    Document::open(bytes.to_vec(), &Open::default()).unwrap()
}

fn graph(d: &Document, page: usize) -> (&Element, &Chart) {
    d.deck().pages[page - 1]
        .walk()
        .find_map(|e| match &e.kind {
            Kind::Chart(c) => Some((e, c)),
            _ => None,
        })
        .unwrap()
}

fn unpack(bytes: &[u8]) -> BTreeMap<String, Vec<u8>> {
    let mut z = zip::ZipArchive::new(Cursor::new(bytes)).unwrap();
    (0..z.len())
        .map(|i| {
            let mut f = z.by_index(i).unwrap();
            let mut b = vec![];
            f.read_to_end(&mut b).unwrap();
            (f.name().unwrap().into_owned(), b)
        })
        .collect()
}

fn pack(parts: &BTreeMap<String, Vec<u8>>) -> Vec<u8> {
    let mut z = zip::ZipWriter::new(Cursor::new(vec![]));
    for (n, b) in parts {
        z.start_file(n, zip::write::SimpleFileOptions::default())
            .unwrap();
        z.write_all(b).unwrap();
    }
    z.finish().unwrap().into_inner()
}

fn verified(bytes: &[u8], c: &Chart) {
    let p = unpack(bytes);
    engine_excel::verify::chart_part(
        std::str::from_utf8(&p[c.part.as_ref().unwrap()]).unwrap(),
        Some(&p[c.workbook.as_ref().unwrap()]),
    )
    .unwrap();
}

fn add(kind: &str, page: usize) -> Value {
    json!({"action":"add","page":page,"box":[10,20,70,65],"chart":{"type":kind,"data":[["","甲"],["1","2"],["3",""],["4","5"]]}})
}

#[test]
fn six_native_types_and_missing_values() {
    let bytes = engine_ppt::samples::report();
    for kind in ["column", "bar", "line", "area", "pie", "scatter"] {
        let made = run(&bytes, json!([add(kind, 4)])).unwrap();
        let d = read(&made.bytes);
        let (e, c) = graph(&d, 4);
        assert_eq!(e.name, "图表 1");
        assert_eq!(c.types, [kind]);
        assert_eq!(
            c.series[0].values,
            [Some("2".into()), None, Some("5".into())]
        );
        let parts = unpack(&made.bytes);
        let chart_part = c.part.as_ref().unwrap();
        let (dir, file) = chart_part.rsplit_once('/').unwrap();
        let rel = std::str::from_utf8(&parts[&format!("{dir}/_rels/{file}.rels")]).unwrap();
        assert!(rel.contains("embeddings/Microsoft_Excel_Sheet"));
        let xml = std::str::from_utf8(&parts[chart_part]).unwrap();
        let cd = roxmltree::Document::parse(xml).unwrap();
        assert!(
            cd.descendants()
                .filter(|n| matches!(n.tag_name().name(), "axId" | "crossAx"))
                .all(|n| n
                    .attribute("val")
                    .and_then(|v| v.parse::<i32>().ok())
                    .is_some_and(|v| v > 0))
        );
        assert!(xml.contains("autoUpdate val=\"0\""));
        verified(&made.bytes, c);
        assert_eq!(
            made.bytes,
            run(&bytes, json!([add(kind, 4)])).unwrap().bytes
        );
        assert_eq!(
            unpack(&bytes)["ppt/slides/slide5.xml"],
            unpack(&made.bytes)["ppt/slides/slide5.xml"]
        );
    }
}

#[test]
fn combo_edit_data_replace_and_copy() {
    let bytes = engine_ppt::samples::report();
    let edits = json!([
      {"action":"add","page":4,"grid":[1,1,1,1],"chart":{"type":"column","data":[["","销量","占比"],["一月","50","0.5"],["二月","80","0.8"]],"title":"销售情况","series":[{"name":"占比","type":"line","secondary":true,"color":"accent3"}],"axes":[{"axis":"secondary","title":"占比","number_format":"0%"}],"labels":[{"show":["value"]}]}}
    ]);
    let made = run(&bytes, edits).unwrap();
    let d = read(&made.bytes);
    let (e, c) = graph(&d, 4);
    verified(&made.bytes, c);
    assert_eq!(c.types, ["column", "line"]);
    assert!(c.series[1].secondary);
    assert_eq!(c.series[1].color.as_deref(), Some("accent3"));
    let id = e.id.to_string();
    let name = e.name.clone();
    let old_parts = unpack(&made.bytes);
    let revised=run(&made.bytes,json!([
       {"action":"edit","page":4,"id":id,"expect":name,"chart":{"title":"新标题","legend":"top"}},
       {"action":"set_data","page":4,"id":id,"expect":name,"chart":{"data":[["","销量","占比"],["一月","55","0.5"],["二月","80","0.8"],["三月","70","0.7"]]}}
    ])).unwrap();
    let d = read(&revised.bytes);
    let (_, c) = graph(&d, 4);
    verified(&revised.bytes, c);
    assert_eq!(c.title.as_deref(), Some("新标题"));
    assert_eq!(c.legend.as_deref(), Some("top"));
    assert_eq!(c.series[1].color.as_deref(), Some("accent3"));
    assert_eq!(
        old_parts["ppt/slides/slide4.xml"],
        unpack(&revised.bytes)["ppt/slides/slide4.xml"]
    );
    let spec: EditSpec =
        serde_json::from_value(json!({"edits":[{"action":"copy_page","page":4}]})).unwrap();
    let copied = edit(&revised.bytes, &spec, Limits::default(), &Cancel::new()).unwrap();
    let d = read(&copied.bytes);
    let (_, original) = graph(&d, 4);
    let (copy, c) = graph(&d, 5);
    assert_ne!(original.workbook, c.workbook);
    let parts = unpack(&copied.bytes);
    let changed=run(&copied.bytes,json!([{"action":"set_data","page":5,"id":copy.id.to_string(),"expect":copy.name,"chart":{"data":[["","销量","占比"],["一月","56","0.5"],["二月","81","0.8"]]}}])).unwrap();
    let after = unpack(&changed.bytes);
    for p in [
        original.part.as_ref().unwrap(),
        original.workbook.as_ref().unwrap(),
    ] {
        assert_eq!(parts[p], after[p]);
    }
    verified(&changed.bytes, graph(&read(&changed.bytes), 5).1);
    let replaced=run(&changed.bytes,json!([{"action":"replace","page":5,"id":copy.id.to_string(),"expect":copy.name,"chart":{"type":"pie","data":[["","销量"],["一月","30"],["二月","70"]]}}])).unwrap();
    let out = unpack(&replaced.bytes);
    for part in [
        original.part.as_ref().unwrap(),
        original.workbook.as_ref().unwrap(),
    ] {
        assert_eq!(out[part], parts[part]);
    }
    assert!(!out.contains_key(c.part.as_ref().unwrap()));
    assert!(!out.contains_key(c.workbook.as_ref().unwrap()));
    let d = read(&replaced.bytes);
    let (after, c) = graph(&d, 5);
    assert_eq!(
        after.frame.as_ref().unwrap().value,
        copy.frame.as_ref().unwrap().value
    );
    assert_eq!(after.id, copy.id);
    assert_eq!(after.name, copy.name);
    verified(&replaced.bytes, c);
    let spec:ObjectEdits=serde_json::from_value(json!({"edits":[{"action":"edit","page":5,"id":after.id.to_string(),"expect":after.name,"object":{"box":[5,10,45,45]}},{"action":"delete","page":4,"id":id,"expect":name}]})).unwrap();
    let moved = change(
        &replaced.bytes,
        &spec,
        &|_| unreachable!(),
        Limits::default(),
        &Cancel::new(),
    )
    .unwrap();
    let out = unpack(&moved.bytes);
    assert!(!out.contains_key(original.part.as_ref().unwrap()));
    assert!(!out.contains_key(original.workbook.as_ref().unwrap()));
    verified(&moved.bytes, graph(&read(&moved.bytes), 5).1);
}

#[test]
fn area_batch_and_refusals() {
    let bytes = engine_ppt::samples::report();
    let spec: EditSpec = serde_json::from_value(
        json!({"edits":[{"action":"add_page","layout":"标题和内容","to":4}]}),
    )
    .unwrap();
    let blank = edit(&bytes, &spec, Limits::default(), &Cancel::new()).unwrap();
    let mut a = add("column", 5);
    a.as_object_mut().unwrap().remove("box");
    a["area"] = json!("#1");
    let made = run(&blank.bytes, json!([a.clone()])).unwrap();
    let d = read(&made.bytes);
    let e = d.deck().pages[4]
        .walk()
        .filter(|e| matches!(e.kind, Kind::Chart(_)))
        .last()
        .unwrap();
    assert_eq!(e.slot.as_ref().unwrap().idx, 1);
    assert!(run(&made.bytes, json!([a.clone()])).is_err());
    a["page"] = json!(4);
    assert!(run(&bytes, json!([a])).is_err());
    let mut bad = add("pie", 4);
    bad["chart"]["data"] = json!([["", "a", "b"], ["x", "2", "3"]]);
    let err=run(&bytes,json!([bad,{"action":"edit","page":99,"id":"3","expect":"统计图","chart":{"title":"a"}},{"action":"edit","page":5,"id":"3","expect":"错误","chart":{"title":"a"}}])).unwrap_err();
    assert_eq!(err.reasons.len(), 3);
    for e in [
        json!({"action":"edit","page":5,"id":"3","expect":"统计图","chart":{"data":[["","a"],["x","1"]]}}),
        json!({"action":"set_data","page":5,"id":"3","expect":"统计图","chart":{"data":[["","a"],["x","1"]],"title":"a"}}),
        json!({"action":"replace","page":5,"id":"3","expect":"统计图","chart":{"type":"pie"}}),
        json!({"action":"add","page":4,"chart":{"type":"column","data":[["","a"],["x","1"]]}}),
    ] {
        assert_eq!(run(&bytes, json!([e])).unwrap_err().kind, "bad_args");
    }
}

#[test]
fn shared_and_missing_workbook() {
    let bytes = engine_ppt::samples::report();
    let mut parts = unpack(&bytes);
    // 两页共用 chart1，且同一关系能从一页的多个元素引用。
    let rel = "ppt/slides/_rels/slide6.xml.rels";
    parts.insert(
        rel.into(),
        String::from_utf8(parts[rel].clone())
            .unwrap()
            .replace("chart2.xml", "chart1.xml")
            .into_bytes(),
    );
    let shared = pack(&parts);
    let data = json!([
        ["", "含水率", "盐度"],
        ["高潮位", "3", "4"],
        ["低潮位", "5", "6"]
    ]);
    let made = run(
        &shared,
        json!([{"action":"set_data","page":6,"id":"3","expect":"统计图","chart":{"data":data}}]),
    )
    .unwrap();
    let out = unpack(&made.bytes);
    assert_eq!(out["ppt/charts/chart1.xml"], parts["ppt/charts/chart1.xml"]);
    assert_eq!(
        out["ppt/embeddings/book1.xlsx"],
        parts["ppt/embeddings/book1.xlsx"]
    );
    let d = read(&made.bytes);
    assert_ne!(graph(&d, 5).1.part, graph(&d, 6).1.part);
    verified(&made.bytes, graph(&d, 6).1);
    // 只改样子，工作簿也各用各的：共用一份 PowerPoint 会要求修复。
    let edit =
        json!({"action":"edit","page":6,"id":"3","expect":"统计图","chart":{"legend":"top"}});
    let d = read(&run(&shared, json!([edit])).unwrap().bytes);
    let (old, new) = (graph(&d, 5).1, graph(&d, 6).1);
    assert_ne!(old.part, new.part);
    assert!(new.workbook.is_some() && old.workbook != new.workbook);

    let mut parts = unpack(&bytes);
    let n = "ppt/charts/chart1.xml";
    let xml = String::from_utf8(parts[n].clone()).unwrap();
    let start = xml.find("<c:externalData").unwrap();
    let end = xml.find("</c:externalData>").unwrap() + "</c:externalData>".len();
    parts.insert(
        n.into(),
        format!("{}{}", &xml[..start], &xml[end..]).into_bytes(),
    );
    parts.remove("ppt/charts/_rels/chart1.xml.rels");
    let made = run(
        &pack(&parts),
        json!([{"action":"set_data","page":5,"id":"3","expect":"统计图","chart":{"data":data}}]),
    )
    .unwrap();
    verified(&made.bytes, graph(&read(&made.bytes), 5).1);
}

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
    let mut files = vec![];
    visit(std::path::Path::new("../../local/ppt"), &mut files);
    assert!(!files.is_empty());
    let counts = std::sync::Mutex::new(BTreeMap::<String, usize>::new());
    std::thread::scope(|scope| {
        for path in &files {
            let counts = &counts;
            scope.spawn(move || {
                let bytes=std::fs::read(path).unwrap();
                let Ok(doc)=Document::open(bytes.clone(),&Open::default()) else {return};
                for page in &doc.deck().pages {
                    for e in page.walk() {
                        let Kind::Chart(c)=&e.kind else {continue};
                        let edit=|action:&str, chart:Value| json!({"action":action,"page":page.number,"id":e.id.to_string(),"expect":e.name,"chart":chart});
                        let mut rows=vec![std::iter::once(String::new()).chain(c.series.iter().map(|s|s.name.clone())).collect::<Vec<_>>()];
                        let scatter=c.types.iter().any(|t|t=="scatter");
                        let n=c.series.iter().map(|s|s.values.len()).max().unwrap_or(0);
                        for k in 0..n {
                            let cat=if scatter {c.series.first().and_then(|s|s.x.get(k)).and_then(Clone::clone).unwrap_or_default()} else {c.categories.get(k).cloned().unwrap_or_default()};
                            rows.push(std::iter::once(cat).chain(c.series.iter().map(|s|s.values.get(k).and_then(Clone::clone).unwrap_or_default())).collect());
                        }
                        let mut tries=vec![
                            ("标题",edit("edit",json!({"title":"核对标题"}))),
                            ("图例",edit("edit",json!({"legend":"top"}))),
                            ("轴",edit("edit",json!({"axes":[{"axis":"value","title":"单位","number_format":"0.0"}]}))),
                            ("换型",edit("edit",json!({"type":if scatter {"scatter"} else {"line"}}))),
                            ("换",edit("replace",json!({"type":"column","data":[["","数"],["甲","1"],["乙","2"]]}))),
                            ("抄",edit("set_data",json!({"data":rows}))),
                        ];
                        if let Some(series)=c.series.first() {
                            tries.push(("色",edit("edit",json!({"series":[{"name":series.name,"color":"accent2"}]}))));
                            tries.push(("标签",edit("edit",json!({"labels":[{"series":series.name,"show":["value"],"position":"center","number_format":"0.0"}]}))));
                        }
                        let mut renamed=edit("edit",json!({}));
                        renamed["name"]=json!("核对图表名");
                        tries.push(("改名",renamed));
                        let mut moved=edit("edit",json!({}));
                        moved["box"]=json!([10,20,60,60]);
                        tries.push(("位置",moved));
                        for axis in c.axes.iter().filter(|a|a.axis!="value") {
                            tries.push(("其他轴",edit("edit",json!({"axes":[{"axis":axis.axis,"title":"核对轴","number_format":"0.0"}]}))));
                        }
                        if let Some(series)=c.series.first() {
                            if matches!(series.kind.as_str(),"column"|"line"|"area"|"bar") {
                                tries.push(("系列图型",edit("edit",json!({"series":[{"name":series.name,"type":if series.kind=="bar" {"bar"} else {"line"}}]}))));
                            }
                            tries.push(("次轴",edit("edit",json!({"series":[{"name":series.name,"secondary":series.secondary}]}))));
                        }
                        rows.push(std::iter::once(if scatter {"7".into()} else {"新分类".into()}).chain(c.series.iter().map(|_|"1".into())).collect());
                        tries.push(("加行",edit("set_data",json!({"data":rows}))));
                        let record=|what:&str, result:Result<Edited,Refused>| {
                            let key=match result {
                                Ok(_)=>format!("{what} 行"),
                                Err(why)=>{
                                    if why.kind=="verify_failed" {println!("{} 第 {} 页 [{}] {what}：{why}",path.display(),page.number,e.id);}
                                    format!("{what} {} {}",why.kind,why.reasons[0].detail.split('：').next_back().unwrap_or(""))
                                }
                            };
                            *counts.lock().unwrap().entry(key).or_default()+=1;
                        };
                        for (what,v) in tries {record(what,run(&bytes,json!([v])));}
                        let spec:EditSpec=serde_json::from_value(json!({"edits":[{"action":"copy_page","page":page.number}]})).unwrap();
                        let copied=engine_ppt::edit::edit(&bytes,&spec,Limits::default(),&Cancel::new());
                        match copied {
                            Ok(copied)=>{
                                let before=unpack(&copied.bytes);
                                let mut v=edit("set_data",json!({"data":rows}));
                                v["page"]=json!(page.number+1);
                                let result=run(&copied.bytes,json!([v]));
                                if let Ok(out)=&result {
                                    let after=unpack(&out.bytes);
                                    for part in c.part.iter().chain(c.workbook.iter()) { assert_eq!(before[part],after[part]); }
                                }
                                record("复制后改",result);
                            }
                            Err(e)=>record("复制",Err(e)),
                        }
                    }
                }
            });
        }
    });
    let counts = counts.into_inner().unwrap();
    for (word, n) in &counts {
        println!("{n:5} {word}");
    }
    assert!(counts.values().sum::<usize>() > 0);
    assert!(counts.keys().all(|k| !k.contains("_failed")));
}

#[test]
fn template_slots_and_preview_checks() {
    let mut template = unpack(engine_ppt::template::builtin());
    // 默认图表版式是内容占位符；再把它改成专用图表占位符试一遍。
    let layout = "ppt/slideLayouts/slideLayout8.xml";
    let xml = String::from_utf8(template[layout].clone())
        .unwrap()
        .replace("<p:ph idx=\"1\"/>", "<p:ph type=\"chart\" idx=\"1\"/>");
    template.insert(layout.into(), xml.into_bytes());
    let spec: engine_ppt::edit::Spec = serde_json::from_value(
        json!({"name":"图表页","pages":[{"layout":"图表"},{"layout":"图文"},{"layout":"图文"}]}),
    )
    .unwrap();
    let made = engine_ppt::edit::create(
        &pack(&template),
        &spec,
        &|_| unreachable!(),
        Limits::default(),
        &Cancel::new(),
    )
    .unwrap();
    assert!(
        made.warnings
            .iter()
            .any(|w| w.contains("用 ppt_chart 写 area「图表」"))
    );
    let mut first = add("column", 1);
    first.as_object_mut().unwrap().remove("box");
    first["area"] = json!("图表");
    let mut picture = first.clone();
    picture["page"] = json!(2);
    picture["area"] = json!("#1");
    let result = run(&made.bytes, json!([first, picture])).unwrap();
    let d = read(&result.bytes);
    assert_eq!(
        graph(&d, 1).0.slot.as_ref().unwrap().kind,
        engine_ppt::model::SlotKind::Chart
    );
    assert_eq!(
        graph(&d, 2).0.slot.as_ref().unwrap().kind,
        engine_ppt::model::SlotKind::Picture
    );
    assert_eq!(graph(&d, 1).0.creation_id.as_ref().unwrap().len(), 38);
    for f in &result.checks {
        if f.id == graph(&d, f.page).0.id.to_string() {
            assert!(!matches!(
                f.kind,
                engine_ppt::check::FindingKind::EmptyPlaceholder
                    | engine_ppt::check::FindingKind::Overflow
            ));
        }
    }
    let mut wrong = add("line", 3);
    wrong.as_object_mut().unwrap().remove("box");
    wrong["area"] = json!("#2");
    assert!(
        run(&made.bytes, json!([wrong]))
            .unwrap_err()
            .to_string()
            .contains("占位符")
    );

    // 页上已经有空的同 idx 形状时，占用它的编号和层次。
    let mut parts = unpack(&made.bytes);
    let slide = "ppt/slides/slide1.xml";
    let xml=String::from_utf8(parts[slide].clone()).unwrap().replace("</p:spTree>",r#"<p:sp><p:nvSpPr><p:cNvPr id="77" name="空框"/><p:cNvSpPr/><p:nvPr><p:ph type="chart" idx="1"/></p:nvPr></p:nvSpPr><p:spPr/><p:txBody><a:bodyPr/><a:lstStyle/><a:p/></p:txBody></p:sp></p:spTree>"#);
    parts.insert(slide.into(), xml.into_bytes());
    let occupied=run(&pack(&parts),json!([{"action":"add","page":1,"area":"图表","chart":{"type":"column","data":[["","A"],["甲","2"]]}}])).unwrap();
    assert_eq!(graph(&read(&occupied.bytes), 1).0.id.to_string(), "77");
}

#[test]
fn shared_book_and_animation() {
    let bytes = engine_ppt::samples::report();
    let mut parts = unpack(&bytes);
    parts.insert(
        "ppt/charts/chart2.xml".into(),
        parts["ppt/charts/chart1.xml"].clone(),
    );
    let rel = "ppt/charts/_rels/chart2.xml.rels";
    parts.insert(
        rel.into(),
        String::from_utf8(parts[rel].clone())
            .unwrap()
            .replace("book2.xlsx", "book1.xlsx")
            .into_bytes(),
    );
    let slide = "ppt/slides/slide6.xml";
    parts.insert(slide.into(),String::from_utf8(parts[slide].clone()).unwrap().replace("</p:sld>",r#"<p:timing><p:bldLst><p:bldGraphic spid="3" grpId="0"><p:bldAsOne/></p:bldGraphic></p:bldLst></p:timing></p:sld>"#).into_bytes());
    let shared = pack(&parts);
    let made=run(&shared,json!([{"action":"set_data","page":6,"id":"3","expect":"统计图","chart":{"data":[["","含水率","盐度"],["高潮位","3","4"],["低潮位","5","6"]]}}])).unwrap();
    assert!(made.warnings.iter().any(|w| w.contains("动画窗格")));
    let after = unpack(&made.bytes);
    assert_eq!(
        after["ppt/charts/chart1.xml"],
        parts["ppt/charts/chart1.xml"]
    );
    assert_eq!(
        after["ppt/embeddings/book1.xlsx"],
        parts["ppt/embeddings/book1.xlsx"]
    );
    assert_eq!(after[slide], parts[slide]);
    let d = read(&made.bytes);
    assert_ne!(graph(&d, 5).1.workbook, graph(&d, 6).1.workbook);
    verified(&made.bytes, graph(&d, 6).1);
    let spec: ObjectEdits = serde_json::from_value(
        json!({"edits":[{"action":"delete","page":6,"id":"3","expect":"统计图"}]}),
    )
    .unwrap();
    let deleted = change(
        &made.bytes,
        &spec,
        &|_| unreachable!(),
        Limits::default(),
        &Cancel::new(),
    )
    .unwrap();
    let after = unpack(&deleted.bytes);
    let xml = std::str::from_utf8(&after[slide]).unwrap();
    assert!(!xml.contains("bldLst"));
    assert!(!xml.contains("childTnLst"));
}

#[test]
fn style_edits_only_touch_chart_and_refuse_external() {
    let bytes = engine_ppt::samples::report();
    let made=run(&bytes,json!([
        {"action":"edit","page":5,"id":"3","expect":"统计图","chart":{"axes":[{"axis":"value","title":"浓度（mg/L）","number_format":"0.0"}]}},
        {"action":"edit","page":5,"id":"3","expect":"统计图","chart":{"axes":[{"axis":"secondary","title":"百分比","number_format":"0%"}]}}
    ])).unwrap();
    let before = unpack(&bytes);
    let after = unpack(&made.bytes);
    let changed = before
        .keys()
        .filter(|p| before[*p] != after[*p])
        .collect::<Vec<_>>();
    assert_eq!(changed, ["ppt/charts/chart1.xml"]);
    let d = read(&made.bytes);
    let result = d
        .read(&engine_ppt::read::ReadOptions {
            scope: engine_ppt::read::Scope {
                pages: Some("5".into()),
                ..Default::default()
            },
            ..Default::default()
        })
        .unwrap();
    assert!(result.text.contains("浓度（mg/L）"));
    assert!(result.text.contains("百分比"));
    let mut external = before;
    let rel = "ppt/charts/_rels/chart1.xml.rels";
    external.insert(
        rel.into(),
        String::from_utf8(external[rel].clone())
            .unwrap()
            .replace(
                "Target=\"../embeddings/book1.xlsx\"",
                "Target=\"https://example.invalid/book.xlsx\" TargetMode=\"External\"",
            )
            .into_bytes(),
    );
    let external = pack(&external);
    for action in ["edit", "set_data", "replace"] {
        let chart = match action {
            "edit" => json!({"title":"x"}),
            "set_data" => json!({"data":[["","a"],["x","1"]]}),
            _ => json!({"type":"line","data":[["","a"],["x","1"]]}),
        };
        assert_eq!(
            run(
                &external,
                json!([{"action":action,"page":5,"id":"3","expect":"统计图","chart":chart}])
            )
            .unwrap_err()
            .kind,
            "refused"
        );
    }
}

#[test]
fn mismatch_read_warning_and_style_cleanup() {
    let bytes = engine_ppt::samples::report();
    let mut parts = unpack(&bytes);
    let n = "ppt/charts/chart1.xml";
    parts.insert(
        n.into(),
        String::from_utf8(parts[n].clone())
            .unwrap()
            .replace("<c:v>24</c:v>", "<c:v>99</c:v>")
            .into_bytes(),
    );
    let rel = "ppt/charts/_rels/chart1.xml.rels";
    parts.insert(rel.into(),String::from_utf8(parts[rel].clone()).unwrap().replace("</Relationships>",r#"<Relationship Id="style" Type="http://schemas.microsoft.com/office/2011/relationships/chartStyle" Target="style1.xml"/></Relationships>"#).into_bytes());
    parts.insert("ppt/charts/style1.xml".into(),br#"<cs:chartStyle xmlns:cs="http://schemas.microsoft.com/office/drawing/2012/chartStyle" id="1"/>"#.to_vec());
    let n = "[Content_Types].xml";
    parts.insert(n.into(),String::from_utf8(parts[n].clone()).unwrap().replace("</Types>",r#"<Override PartName="/ppt/charts/style1.xml" ContentType="application/vnd.ms-office.chartstyle+xml"/></Types>"#).into_bytes());
    let mismatch = pack(&parts);
    let d = read(&mismatch);
    assert!(graph(&d, 5).1.data_warning.is_some());
    let result = d
        .read(&engine_ppt::read::ReadOptions {
            scope: engine_ppt::read::Scope {
                pages: Some("5".into()),
                ..Default::default()
            },
            ..Default::default()
        })
        .unwrap();
    assert!(result.text.contains("点击编辑数据后可能变样"));
    let made=run(&mismatch,json!([{"action":"replace","page":5,"id":"3","expect":"统计图","chart":{"type":"line","data":[["","a"],["x","1"],["y","2"]]}}])).unwrap();
    assert!(!unpack(&made.bytes).contains_key("ppt/charts/style1.xml"));
    verified(&made.bytes, graph(&read(&made.bytes), 5).1);
}

#[test]
fn rejects_bad_fields_and_unsupported_targets() {
    let bytes = engine_ppt::samples::report();
    for chart in [
        json!({"axes":[{"axis":"value","title":"a"},{"axis":"value","title":"b"}]}),
        json!({"series":[{"name":"不存在","color":"accent1"}]}),
        json!({"labels":[{"show":["percent"]}]}),
        json!({"labels":[{"position":"best_fit"}]}),
        json!({"type":"scatter"}),
    ] {
        assert_eq!(
            run(
                &bytes,
                json!([{"action":"edit","page":5,"id":"3","expect":"统计图","chart":chart}])
            )
            .unwrap_err()
            .kind,
            "bad_args"
        );
    }
    let err = run(
        &bytes,
        json!([
            {"action":"edit","page":5,"id":"3","expect":"统计图","chart":{"title":"a"}},
            {"action":"edit","page":5,"id":"3","expect":"统计图","chart":{"title":"b"}}
        ]),
    )
    .unwrap_err();
    assert!(err.to_string().contains("和第 1 条"));
    assert_eq!(err.to_string().matches("第 5 页").count(), 1);
    let mut v = add("column", 4);
    v["id"] = json!("3");
    assert_eq!(run(&bytes, json!([v])).unwrap_err().kind, "bad_args");
    let titled = run(
        &bytes,
        json!([{"action":"edit","page":5,"id":"3","expect":"统计图","chart":{"title":"原标题"}}]),
    )
    .unwrap();
    for expect in ["原标题的错误开头", "", "（空）"] {
        let cleared = run(
            &titled.bytes,
            json!([{"action":"edit","page":5,"id":"3","expect":expect,"chart":{"title":""}}]),
        );
        assert_eq!(cleared.unwrap_err().kind, "mismatch");
    }
    let cleared=run(&titled.bytes,json!([{"action":"edit","page":5,"id":"3","expect":"原标","chart":{"title":"","legend":"none","axes":[{"axis":"value","title":"","number_format":""}],"labels":[{"show":[]}]}}])).unwrap();
    let d = read(&cleared.bytes);
    let (_, c) = graph(&d, 5);
    assert_eq!(c.title, None);
    assert_eq!(c.legend.as_deref(), Some("none"));
    let strict = engine_ppt::samples::all()
        .into_iter()
        .find(|(n, _)| *n == "strict.pptx")
        .unwrap()
        .1;
    assert_eq!(
        run(&strict, json!([add("column", 1)])).unwrap_err().kind,
        "not_editable_format"
    );
}

#[test]
fn edits_the_chart_in_the_selected_choice() {
    let alternate = engine_ppt::samples::all()
        .into_iter()
        .find(|(n, _)| *n == "alternate.pptx")
        .unwrap()
        .1;
    let d = read(&alternate);
    let (page, e) = d
        .deck()
        .pages
        .iter()
        .find_map(|p| {
            p.walk()
                .find(|e| matches!(e.kind, Kind::Chart(_)))
                .map(|e| (p.number, e))
        })
        .unwrap();
    let edit = json!({"action":"edit","page":page,"id":e.id.to_string(),"expect":e.name,"chart":{"title":"改过的标题"}});
    let made = run(&alternate, json!([edit])).unwrap();
    let after = read(&made.bytes);
    let (_, c) = graph(&after, page);
    assert_eq!(c.title.as_deref(), Some("改过的标题"));
    let slide = &d.deck().pages[page - 1].part;
    assert_eq!(unpack(&alternate)[slide], unpack(&made.bytes)[slide]);
}

/// 坐标轴编号是负数的图（很多软件这样写）是好的：读的时候不提醒，改样子照样核对数。
#[test]
fn negative_axis_ids_are_fine() {
    let mut parts = unpack(&engine_ppt::samples::report());
    let n = "ppt/charts/chart1.xml";
    let mut xml = String::from_utf8(parts[n].clone()).unwrap();
    let doc = roxmltree::Document::parse(&xml).unwrap();
    let ids: std::collections::BTreeSet<String> = doc
        .descendants()
        .filter(|x| x.tag_name().name() == "axId")
        .map(|x| x.attribute("val").unwrap().into())
        .collect();
    drop(doc);
    for (i, id) in ids.iter().enumerate() {
        for tag in ["axId", "crossAx"] {
            let to = format!("<c:{tag} val=\"-{}\"", 2068027336 - i);
            xml = xml.replace(&format!("<c:{tag} val=\"{id}\""), &to);
        }
    }
    assert!(xml.contains("axId val=\"-"));
    parts.insert(n.into(), xml.into_bytes());
    let bytes = pack(&parts);
    assert_eq!(graph(&read(&bytes), 5).1.data_warning, None);
    let edits =
        json!([{"action":"edit","page":5,"id":"3","expect":"统计图","chart":{"title":"新标题"}}]);
    let made = run(&bytes, edits).unwrap();
    verified(&made.bytes, graph(&read(&made.bytes), 5).1);
}

#[test]
fn axes_edit_targets_primary_id_when_secondary_plot_comes_first() {
    let bytes = engine_ppt::samples::report();
    let made = run(&bytes, json!([{"action":"add","page":4,"grid":[1,1,1,1],"chart":{"type":"column","data":[["","销量","占比"],["一月","50","0.5"],["二月","80","0.8"]],"series":[{"name":"占比","type":"line","secondary":true}],"axes":[{"axis":"value","title":"主轴"},{"axis":"secondary","title":"次轴"}]}}])).unwrap();
    let d = read(&made.bytes);
    let (e, c) = graph(&d, 4);
    let mut parts = unpack(&made.bytes);
    let path = c.part.as_ref().unwrap();
    let xml = String::from_utf8(parts[path].clone()).unwrap();
    let a = xml.find("<c:barChart>").unwrap();
    let m = xml.find("<c:lineChart>").unwrap();
    let b = xml.find("</c:lineChart>").unwrap() + "</c:lineChart>".len();
    let chart_ns = "http://schemas.openxmlformats.org/drawingml/2006/chart";
    let parsed = roxmltree::Document::parse(&xml).unwrap();
    let primary = parsed
        .descendants()
        .find(|n| n.has_tag_name((chart_ns, "barChart")))
        .unwrap()
        .children()
        .filter(|n| n.has_tag_name((chart_ns, "axId")))
        .nth(1)
        .unwrap()
        .attribute("val")
        .unwrap()
        .to_string();
    let secondary = parsed
        .descendants()
        .find(|n| n.has_tag_name((chart_ns, "lineChart")))
        .unwrap()
        .children()
        .filter(|n| n.has_tag_name((chart_ns, "axId")))
        .nth(1)
        .unwrap()
        .attribute("val")
        .unwrap()
        .to_string();
    let reordered = format!("{}{}{}{}", &xml[..a], &xml[m..b], &xml[a..m], &xml[b..]);
    parts.insert(path.clone(), reordered.into_bytes());
    let out = run(&pack(&parts), json!([{"action":"edit","page":4,"id":e.id.to_string(),"expect":e.name,"chart":{"axes":[{"axis":"value","title":"收入","number_format":"0.0"}]}}])).unwrap();
    let parts = unpack(&out.bytes);
    let xml = std::str::from_utf8(&parts[path]).unwrap();
    let parsed = roxmltree::Document::parse(xml).unwrap();
    for (id, title) in [(primary, "收入"), (secondary, "次轴")] {
        let axis = parsed
            .descendants()
            .filter(|n| n.has_tag_name((chart_ns, "valAx")))
            .find(|n| {
                n.children()
                    .any(|k| k.has_tag_name((chart_ns, "axId")) && k.attribute("val") == Some(&id))
            })
            .unwrap();
        assert!(axis.descendants().any(|n| n.text() == Some(title)));
    }
}

#[test]
fn oversized_chart_data_returns_too_large() {
    let mut rows = vec![(0..64).map(|i| format!("系列{i}")).collect::<Vec<_>>()];
    for _ in 0..8 {
        let mut row = vec!["1".to_string(); 64];
        row[0] = "&".repeat(32767);
        rows.push(row);
    }
    let bytes = engine_ppt::samples::report();
    let req =
        json!([{"action":"add","page":4,"grid":[1,1,1,1],"chart":{"type":"column","data":rows}}]);
    assert_eq!(run(&bytes, req).unwrap_err().kind, "too_large");
}
