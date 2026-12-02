//! 测试共用：三处旧生成的输入（`tests/fixtures/baseline/v0.3/gen/`）换成中性文档。
//!
//! 两个转换函数（Pith 报告、见字如面）是接入时 App 照抄的样子：App 里各写一份，把自己的数据换成
//! `neutral::Doc`，交 `create::docx`。Pomelo 的回复直接用 `neutral::from_markdown`。

#![allow(dead_code)]

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use engine_word::create::{self, Created, Options};
use engine_word::neutral::{
    self, Align, Block, Colors, Doc, Font, Fonts, Inline, ListItem, Look, Margins, Meta, Page,
    Paper, Row,
};
use serde_json::Value;

pub fn dir() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/baseline/v0.3/gen")
}

pub fn json(path: &Path) -> Value {
    serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap()
}

fn t(s: &str) -> Inline {
    Inline::text(s)
}

fn styled(s: &str, f: impl FnOnce(&mut Inline)) -> Inline {
    let mut i = Inline::text(s);
    f(&mut i);
    i
}

fn para(inlines: Vec<Inline>) -> Block {
    Block::Para {
        inlines,
        align: None,
        bookmark: None,
    }
}

fn heading(level: u8, s: &str) -> Block {
    Block::Heading {
        level,
        inlines: vec![t(s)],
        bookmark: None,
    }
}

fn s(v: &Value) -> &str {
    v.as_str().unwrap_or_default()
}

// ---------- Pith 的报告 ----------

/// Pith 报告的行内（`render::Inline`）→ 中性文档的行内：
/// `Strong` 加粗；`Ref` 是加粗的文档内跳转（结论里的数字点回事实表那一行）；`Flag` 是红字黄底加粗，后面小一号写原因；
/// `Tag` 写成「〔标签〕」，深黄。
fn pith_inlines(list: &Value) -> Vec<Inline> {
    let mut out = Vec::new();
    for i in list.as_array().unwrap() {
        if let Some(x) = i.get("text") {
            out.push(t(s(x)));
        } else if let Some(x) = i.get("strong") {
            out.push(Inline::bold(s(x)));
        } else if let Some(r) = i.get("ref") {
            out.push(Inline::Ref {
                to: s(&r["target"]).into(),
                inlines: vec![Inline::bold(s(&r["text"]))],
            });
        } else if let Some(l) = i.get("link") {
            out.push(Inline::Link {
                url: s(&l["url"]).into(),
                inlines: vec![t(s(&l["text"]))],
            });
        } else if let Some(f) = i.get("flag") {
            out.push(styled(s(&f["text"]), |i| {
                if let Inline::Text {
                    bold,
                    color,
                    highlight,
                    ..
                } = i
                {
                    *bold = true;
                    *color = Some("#C00000".into());
                    *highlight = Some("yellow".into());
                }
            }));
            out.push(styled(&format!("（{}）", s(&f["why"])), |i| {
                if let Inline::Text { color, .. } = i {
                    *color = Some("#C00000".into());
                }
            }));
        } else if let Some(x) = i.get("tag") {
            out.push(styled(&format!("〔{}〕", s(x)), |i| {
                if let Inline::Text { color, .. } = i {
                    *color = Some("#7F6000".into());
                }
            }));
        }
    }
    out
}

fn pith_blocks(list: &Value, out: &mut Vec<Block>) {
    for b in list.as_array().unwrap() {
        if let Some(x) = b.get("para") {
            out.push(para(pith_inlines(x)));
        } else if let Some(x) = b.get("sub") {
            out.push(heading(3, s(x)));
        } else if let Some(x) = b.get("quote") {
            out.push(Block::Quote {
                inlines: vec![t(s(x))],
                label: None,
                tint: None,
            });
        } else if let Some(items) = b.get("bullets").or_else(|| b.get("numbered")) {
            out.push(Block::List {
                ordered: b.get("numbered").is_some(),
                start: None,
                items: items
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|i| ListItem {
                        level: 0,
                        inlines: pith_inlines(i),
                        ordered: None,
                        done: None,
                    })
                    .collect(),
            });
        } else if let Some(tb) = b.get("table") {
            out.push(Block::Table {
                head: Some(
                    tb["head"]
                        .as_array()
                        .unwrap()
                        .iter()
                        .map(|h| vec![t(s(h))])
                        .collect(),
                ),
                rows: tb["rows"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|r| Row {
                        cells: r["cells"]
                            .as_array()
                            .unwrap()
                            .iter()
                            .map(pith_inlines)
                            .collect(),
                        bookmark: r["anchor"].as_str().map(str::to_string),
                    })
                    .collect(),
            });
        }
    }
}

/// Pith 报告（`research-engine::render::Doc`，加上 `write_with` 的两个一级标题）→ 中性文档，样子用素净。
/// 标题、署名（副标题），「短答」/「概要」一级标题和开头的块；有「全过程」时各节是二级标题，没有时是一级。
pub fn from_pith_report(v: &Value) -> Doc {
    let mut blocks = vec![heading(1, s(&v["lead_heading"]))];
    pith_blocks(&v["lead"], &mut blocks);
    let rest = v["rest_heading"].as_str();
    if let Some(r) = rest {
        blocks.push(heading(1, r));
    }
    for sec in v["sections"].as_array().unwrap() {
        blocks.push(heading(
            if rest.is_some() { 2 } else { 1 },
            s(&sec["title"]),
        ));
        pith_blocks(&sec["blocks"], &mut blocks);
    }
    Doc {
        title: s(&v["title"]).into(),
        meta: Meta {
            subtitle: Some(s(&v["byline"]).into()).filter(|x: &String| !x.is_empty()),
            ..Meta::default()
        },
        blocks,
        look: Look {
            page: Page {
                margins_cm: Margins {
                    top: 2.54,
                    right: 2.12,
                    bottom: 2.54,
                    left: 2.12,
                },
                ..Page::default()
            },
            ..Look::default()
        },
    }
}

// ---------- 见字如面 ----------

fn color(v: &Value) -> Option<String> {
    v.as_str().map(|c| {
        if c.starts_with('#') {
            c.to_string()
        } else {
            format!("#{c}")
        }
    })
}

/// 见字如面的 run → 行内：粗斜下划删除、代码、上标、高亮色（主题里的名字）、链接、行内图（`pic` 是第几张图）
fn article_runs(runs: &Value, pics: &[String], done: Option<&str>) -> Vec<Inline> {
    let mut out = Vec::new();
    for r in runs.as_array().unwrap() {
        if let Some(n) = r["pic"].as_u64() {
            out.push(Inline::Picture {
                src: pics[n as usize].clone(),
                width_pt: r["w"].as_f64().unwrap_or(0.0),
                height_pt: r["h"].as_f64().unwrap_or(0.0),
            });
            continue;
        }
        let text = s(&r["t"]);
        if text.is_empty() {
            continue;
        }
        let on = |k: &str| r[k].as_bool().unwrap_or(false);
        let mut i = Inline::text(text);
        if let Inline::Text {
            bold,
            italic,
            underline,
            strike,
            code,
            sup,
            highlight,
            color: c,
            ..
        } = &mut i
        {
            *bold = on("b");
            *italic = on("i");
            *underline = on("u");
            *strike = on("s") || done.is_some();
            *code = on("code");
            *sup = on("sup");
            *highlight = r["hl"].as_str().map(str::to_string);
            if let Some(soft) = done {
                *c = Some(soft.to_string());
            }
        }
        match r["href"].as_str() {
            Some(u) => out.push(Inline::Link {
                url: u.into(),
                inlines: vec![i],
            }),
            None => out.push(i),
        }
    }
    out
}

/// 见字如面（印刷页交来的块、主题色和导出选项）→ 中性文档。两种样子：「柚儿园」（纸色、苹方正文、手写体标题）、
/// 「印刷」（白纸、宋体正文、苹方标题）。目录、页眉（从第二页起写标题）、页码照选项。
/// 列表项原来把 `mark`（•、1.、☑）写成字，换成真的编号；☑ / ☐ 换成任务项，做完的照旧加删除线、浅色。
pub fn from_article(v: &Value) -> Doc {
    let doc = &v["doc"];
    let o = &v["options"];
    let print = o["style"] == "print";
    let on = |k: &str| o[k].as_bool().unwrap_or(false);
    let pics: Vec<String> = v["pictures"]
        .as_array()
        .map(|a| a.iter().map(|p| s(p).to_string()).collect())
        .unwrap_or_default();
    let theme = &doc["theme"];
    let soft = color(&theme["soft"]);
    let mut blocks: Vec<Block> = Vec::new();
    // 目录的标题：印刷写「目　录」，柚儿园写「目录」（引擎默认）
    if on("toc") && print {
        blocks.push(Block::Toc {
            title: Some("目　录".into()),
        });
    }
    let list = doc["blocks"].as_array().unwrap();
    let mut i = 0;
    while i < list.len() {
        let b = &list[i];
        match s(&b["k"]) {
            "h" => blocks.push(Block::Heading {
                level: b["level"].as_u64().unwrap_or(1).clamp(1, 6) as u8,
                inlines: article_runs(&b["runs"], &pics, None),
                bookmark: None,
            }),
            "p" => blocks.push(para(article_runs(&b["runs"], &pics, None))),
            "li" => {
                // 连着的列表项合成一个列表
                let mut items = Vec::new();
                let mut first_ordered = None;
                let mut start = None;
                while i < list.len() && list[i]["k"] == "li" {
                    let li = &list[i];
                    let mark = s(&li["mark"]).trim();
                    let task = matches!(mark, "☑" | "☐");
                    let done = li["done"].as_bool().unwrap_or(false) || mark == "☑";
                    let digits: String = mark.chars().take_while(char::is_ascii_digit).collect();
                    let ordered = !digits.is_empty();
                    if first_ordered.is_none() && !task {
                        first_ordered = Some(ordered);
                        start = digits.parse::<u32>().ok().filter(|n| *n != 1);
                    }
                    items.push(ListItem {
                        level: li["level"].as_u64().unwrap_or(0).min(8) as u8,
                        inlines: article_runs(
                            &li["runs"],
                            &pics,
                            (task && done).then_some(soft.as_deref().unwrap_or("#808080")),
                        ),
                        ordered: (!task).then_some(ordered),
                        done: task.then_some(done),
                    });
                    i += 1;
                }
                blocks.push(Block::List {
                    ordered: first_ordered.unwrap_or(false),
                    start,
                    items,
                });
                continue;
            }
            "quote" => blocks.push(Block::Quote {
                inlines: article_runs(&b["runs"], &pics, None),
                label: b["label"].as_str().map(str::to_string),
                tint: b["tint"].as_str().map(str::to_string),
            }),
            "code" => blocks.push(Block::Code {
                lines: b["lines"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|l| s(l).to_string())
                    .collect(),
                lang: None,
            }),
            "table" => {
                let mut rows: Vec<Vec<Vec<Inline>>> = b["rows"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|r| {
                        r.as_array()
                            .unwrap()
                            .iter()
                            .map(|c| article_runs(c, &pics, None))
                            .collect()
                    })
                    .collect();
                let head = (!rows.is_empty()).then(|| rows.remove(0));
                blocks.push(Block::Table {
                    head,
                    rows: rows
                        .into_iter()
                        .map(|cells| Row {
                            cells,
                            bookmark: None,
                        })
                        .collect(),
                });
            }
            "hr" => blocks.push(Block::Rule),
            "pic" => match b["pic"].as_u64().and_then(|n| pics.get(n as usize)) {
                Some(src) => blocks.push(Block::Picture {
                    src: src.clone(),
                    width_pt: b["w"].as_f64().unwrap_or(0.0),
                    height_pt: b["h"].as_f64().unwrap_or(0.0),
                    caption: None,
                    alt: None,
                }),
                None => blocks.push(Block::Para {
                    inlines: vec![t("[图]")],
                    align: Some(Align::Center),
                    bookmark: None,
                }),
            },
            "note" => blocks.push(Block::Note {
                inlines: article_runs(&b["runs"], &pics, None),
            }),
            _ => {}
        }
        i += 1;
    }
    let map = |m: &Value| -> BTreeMap<String, String> {
        m.as_object()
            .map(|o| {
                o.iter()
                    .filter_map(|(k, v)| color(v).map(|c| (k.clone(), c)))
                    .collect()
            })
            .unwrap_or_default()
    };
    let font = |f: &str| Font {
        latin: f.into(),
        east_asia: f.into(),
    };
    // 标签和日期写在标题下面一行，和原来一样：印刷用「 · 」隔开，柚儿园用全角空格
    let mut meta: Vec<String> = doc["date"]
        .as_str()
        .map(str::to_string)
        .into_iter()
        .collect();
    meta.extend(
        doc["tags"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|t| format!("#{}", s(t))),
    );
    let tw = |twips: f64| (twips / 567.0 * 100.0).round() / 100.0;
    let title = s(&doc["title"]).to_string();
    Doc {
        title: title.clone(),
        meta: Meta {
            byline: (!meta.is_empty()).then(|| meta.join(if print { " · " } else { "　" })),
            ..Meta::default()
        },
        blocks,
        look: Look {
            fonts: if print {
                Fonts {
                    body: font("Songti SC"),
                    heading: font("PingFang SC"),
                    title: None,
                    code: "Menlo".into(),
                }
            } else {
                Fonts {
                    body: font("PingFang SC"),
                    heading: font("Hannotate SC"),
                    title: None,
                    code: "Menlo".into(),
                }
            },
            colors: Colors {
                ink: color(&theme["ink"]),
                soft: soft.clone(),
                link: color(&theme["link"]),
                accent: color(&theme["pen"]),
                line: color(&theme["line"]),
                code: color(&theme["code"]),
                paper: if print { None } else { color(&theme["paper"]) },
                highlights: map(&theme["hl"]),
                tints: map(&theme["tint"]),
            },
            size_pt: 11.0,
            line: if print { 1.74 } else { 1.7 },
            title_align: Align::Left,
            page: if print {
                Page {
                    paper: Paper::A4,
                    landscape: false,
                    margins_cm: Margins {
                        top: tw(1520.0),
                        right: tw(1440.0),
                        bottom: tw(1520.0),
                        left: tw(1520.0),
                    },
                }
            } else {
                Page {
                    paper: Paper::A4,
                    landscape: false,
                    margins_cm: Margins {
                        top: tw(1280.0),
                        right: tw(1240.0),
                        bottom: tw(1280.0),
                        left: tw(1320.0),
                    },
                }
            },
            header: on("header").then(|| format!("{title}　见字如面")),
            header_on_first_page: false,
            page_numbers: on("header"),
            toc: on("toc") && !print,
        },
    }
}

// ---------- 跑一遍 ----------

/// 一份对照：名字、引擎写出的、旧代码写出的
pub struct Pair {
    pub name: String,
    pub new: Created,
    pub old: Vec<u8>,
}

pub fn pairs() -> Vec<Pair> {
    let gen_dir = dir();
    let mut names: Vec<String> = std::fs::read_dir(&gen_dir)
        .unwrap()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension().is_some_and(|x| x == "docx"))
        .map(|p| p.file_stem().unwrap().to_string_lossy().to_string())
        .collect();
    names.sort();
    let png = std::fs::read(gen_dir.join("pic.png")).unwrap();
    names
        .into_iter()
        .map(|name| {
            let v = json(&gen_dir.join(format!("{name}.json")));
            let mut opts = Options::default();
            let doc = if name.starts_with("pith-report") {
                from_pith_report(&v)
            } else if name.starts_with("pomelo-reply") {
                let sources: Vec<String> = v["sources"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|x| s(x).to_string())
                    .collect();
                neutral::from_markdown(s(&v["markdown"]), &sources)
            } else {
                opts.media.insert("pic.png".into(), png.clone());
                from_article(&v)
            };
            let new = create::docx(&doc, &opts).unwrap_or_else(|e| panic!("{name}：{e}"));
            let old = std::fs::read(gen_dir.join(format!("{name}.docx"))).unwrap();
            Pair { name, new, old }
        })
        .collect()
}
