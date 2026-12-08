//! `word_fill` 写出前的独立核对：只用 roxmltree 读改之前和新文件，不用填的那一路的树。
//!
//! - 部件：说好改的以外逐字节一样，不多不少；改了的每个都解析得了。
//! - 标记：改了的部件里每段的字不剩 `{{…}}`，除了没填的 key 和值里本来就带的。
//! - 值：每个写进去的值，新文件里出现的次数不少于写的次数。
//! - 内容控件：每个填了的，新文件里按 tag（或标题）找得到，字对、复选框的勾对、重复区的项数对，没有「占位文字」状态。
//! - 模板以外的段：改之前不带标记、不在区块里（按文档顺序数开头结尾）、不在填了的内容控件里的段，新文件里按先后都在，
//!   一字不差。

use std::collections::{BTreeMap, BTreeSet};

use roxmltree::{Document as Tree, Node};

use super::tokens::tokens_in;
use super::values::{ControlFill, NS_W14, NS_W15};
use crate::NS_W;
use crate::document::Document;

fn is(n: &Node, local: &str) -> bool {
    n.is_element() && n.tag_name().namespace() == Some(NS_W) && n.tag_name().name() == local
}

fn wval<'a>(n: Node<'a, '_>) -> Option<&'a str> {
    n.attribute((NS_W, "val"))
}

/// 一段自己的字（套着的文本框不算；删掉的、域代码不算）
pub(crate) fn para_text(p: Node) -> String {
    let mut out = String::new();
    walk(p, &mut out, true);
    out
}

fn walk(n: Node, out: &mut String, top: bool) {
    for c in n.children().filter(|c| c.is_element()) {
        if c.tag_name().namespace() == Some(NS_W) {
            match c.tag_name().name() {
                "t" => out.push_str(c.text().unwrap_or("")),
                "tab" => out.push('\t'),
                "br" | "cr" => out.push('\n'),
                "noBreakHyphen" => out.push('-'),
                "txbxContent" | "del" | "moveFrom" | "instrText" | "delText" => {}
                "p" if !top => {}
                _ => walk(c, out, false),
            }
        } else if c.tag_name().name() != "Fallback" {
            walk(c, out, false);
        }
    }
}

fn paras<'a, 'i>(tree: &'a Tree<'i>) -> Vec<Node<'a, 'i>> {
    tree.descendants().filter(|n| is(n, "p")).collect()
}

/// 内容控件的 tag 和标题
fn sdt_names<'a>(sdt: Node<'a, '_>) -> (Option<&'a str>, Option<&'a str>) {
    let pr = sdt.children().find(|c| is(c, "sdtPr"));
    let get = |k: &str| {
        pr.and_then(|p| p.children().find(|c| is(c, k)))
            .and_then(wval)
    };
    (get("tag"), get("alias"))
}

pub(crate) fn values(
    old: &Document,
    bytes: &[u8],
    changed: &[String],
    allowed: &BTreeSet<String>,
    written: &BTreeMap<String, usize>,
    controls: &[ControlFill],
) -> Result<(), String> {
    let new = Document::open(bytes).map_err(|e| format!("新文件打不开：{e}"))?;
    let (op, np) = (old.package(), new.package());
    for e in &op.entries {
        match np.get(&e.name) {
            None => return Err(format!("部件 {} 不见了", e.name)),
            Some(b) if !changed.contains(&e.name) && b != e.data.as_slice() => {
                return Err(format!("部件 {} 不该变", e.name));
            }
            _ => {}
        }
    }
    for e in &np.entries {
        if op.get(&e.name).is_none() {
            return Err(format!("多了部件 {}", e.name));
        }
    }
    let values_text: Vec<&String> = written.keys().collect();
    let mut all_text = String::new();
    for name in changed {
        let a_src = op.get_str(name).map_err(|e| e.to_string())?;
        let b_src = np.get_str(name).map_err(|e| e.to_string())?;
        let b = Tree::parse_with_options(
            &b_src,
            roxmltree::ParsingOptions {
                allow_dtd: false,
                ..Default::default()
            },
        )
        .map_err(|e| format!("{name} 解析不了：{e}"))?;
        let a = Tree::parse(&a_src).map_err(|e| format!("{name} 原来就解析不了：{e}"))?;
        // 剩下的标记
        let new_paras = paras(&b);
        let new_texts: Vec<String> = new_paras.iter().map(|p| para_text(*p)).collect();
        for t in &new_texts {
            for (key, _) in tokens_in(t) {
                let from_value = values_text
                    .iter()
                    .any(|v| v.contains("{{") && v.contains(key.as_str()));
                if !allowed.contains(&key) && !from_value {
                    return Err(format!("{name}：还剩下标记 {{{{…{key}}}}}"));
                }
            }
            all_text.push_str(t);
            all_text.push('\u{1}');
        }
        // 模板以外的段
        let old_paras = paras(&a);
        let filled_sdts: Vec<&ControlFill> = controls.iter().filter(|c| &c.part == name).collect();
        let mut depth = 0i64;
        let mut keep: Vec<String> = Vec::new();
        for p in &old_paras {
            let text = para_text(*p);
            let toks = tokens_in(&text);
            let in_filled = p.ancestors().chain(p.descendants()).any(|x| {
                is(&x, "sdt") && {
                    let (tag, alias) = sdt_names(x);
                    filled_sdts
                        .iter()
                        .any(|c| Some(c.name.as_str()) == if c.by_tag { tag } else { alias })
                }
            });
            let touched = !toks.is_empty() || in_filled || depth > 0;
            for (_, sigil) in &toks {
                match sigil {
                    '#' | '^' => depth += 1,
                    '/' => depth -= 1,
                    _ => {}
                }
            }
            if !touched && depth == 0 {
                keep.push(text);
            }
        }
        let mut it = new_texts.iter();
        for want in &keep {
            if !it.any(|t| t == want) {
                return Err(format!(
                    "{name}：模板以外的一段「{}」不见了或变了",
                    crate::outline::snippet(want, 30)
                ));
            }
        }
        // 内容控件
        for c in &filled_sdts {
            let hits: Vec<Node> = b
                .descendants()
                .filter(|n| is(n, "sdt"))
                .filter(|n| {
                    let (tag, alias) = sdt_names(*n);
                    Some(c.name.as_str()) == if c.by_tag { tag } else { alias }
                })
                .collect();
            let ok = hits.iter().any(|n| control_ok(*n, c));
            if !ok {
                return Err(format!("{name}：内容控件「{}」读回来不对", c.name));
            }
        }
    }
    for (v, n) in written {
        let seen = all_text.matches(v.as_str()).count();
        if seen < *n {
            return Err(format!(
                "「{}」写了 {n} 处，读回来只有 {seen} 处",
                crate::outline::snippet(v, 20)
            ));
        }
    }
    Ok(())
}

fn control_ok(sdt: Node, c: &ControlFill) -> bool {
    let pr = sdt.children().find(|x| is(x, "sdtPr"));
    if pr.is_some_and(|p| p.children().any(|x| is(&x, "showingPlcHdr"))) {
        return false;
    }
    let content = sdt.children().find(|x| is(x, "sdtContent"));
    if let Some(n) = c.items {
        let items = content.map_or(0, |ct| {
            ct.children()
                .filter(|x| {
                    is(x, "sdt")
                        && x.children().find(|y| is(y, "sdtPr")).is_some_and(|p| {
                            p.children().any(|y| {
                                y.tag_name().namespace() == Some(NS_W15)
                                    && y.tag_name().name() == "repeatingSectionItem"
                            })
                        })
                })
                .count()
        });
        return items == n;
    }
    if let Some(on) = c.checked {
        let state = pr
            .and_then(|p| {
                p.descendants().find(|x| {
                    x.tag_name().namespace() == Some(NS_W14) && x.tag_name().name() == "checked"
                })
            })
            .and_then(|x| x.attribute((NS_W14, "val")));
        if matches!(state, Some("1" | "true")) != on {
            return false;
        }
    }
    let Some(want) = &c.text else { return true };
    let got: String = match content {
        Some(ct) => {
            let mut s = String::new();
            let ps: Vec<Node> = ct.descendants().filter(|x| is(x, "p")).collect();
            if ps.is_empty() {
                walk(ct, &mut s, false);
            } else {
                let texts: Vec<String> = ps.iter().map(|p| para_text(*p)).collect();
                s = texts.join("\n");
            }
            s
        }
        None => String::new(),
    };
    got == *want || got.replace('\n', " ") == want.replace('\n', " ")
}

#[cfg(all(test, feature = "samples"))]
mod tests {
    use serde_json::json;

    use super::super::{FillArgs, TAMPER, apply};
    use crate::package::Package;
    use crate::{Cancel, Document, Error, samples};

    fn edit(pkg: &mut Package, part: &str, from: &str, to: &str) {
        let s = pkg.get_str(part).unwrap();
        assert!(s.contains(from), "{part} 里没有 {from}");
        pkg.set(part, s.replacen(from, to, 1).into_bytes());
    }

    /// 没改坏时要过；改坏了要报 verify_failed，交回原因
    fn caught(sample: fn() -> Package, args: serde_json::Value, f: fn(&mut Package)) -> String {
        let doc = Document::open(&sample().write().unwrap()).unwrap();
        let args: FillArgs = serde_json::from_value(args).unwrap();
        assert!(apply(&doc, &args, &Cancel::new()).is_ok(), "没改坏时要过");
        TAMPER.with(|t| t.set(Some(f)));
        let r = apply(&doc, &args, &Cancel::new());
        TAMPER.with(|t| t.set(None));
        match r {
            Err(Error::VerifyFailed(why)) => why,
            Err(e) => panic!("预期 verify_failed，实际 {e:?}"),
            Ok(_) => panic!("改坏了没拦住"),
        }
    }

    fn resume() -> serde_json::Value {
        json!({"values": {
            "name": "林小柚", "phone": "138", "email": "a@example.com", "school": "示例大学",
            "jobs": [{"company": "柚子科技", "period": "2023", "points": ["写引擎"]}],
            "skills": [], "langs": [], "awards": [], "wechat": false
        }})
    }

    #[test]
    fn catches_changed_text_outside_the_template() {
        let why = caught(samples::build_fill_resume, resume(), |p| {
            edit(p, "word/document.xml", "结尾不动的一段。", "结尾改了。")
        });
        assert!(why.contains("模板以外的一段"), "{why}");
    }

    #[test]
    fn catches_leftover_tokens_and_missing_values() {
        let why = caught(samples::build_fill_resume, resume(), |p| {
            edit(p, "word/footer1.xml", ">138<", ">{{phone}}<")
        });
        assert!(why.contains("还剩下标记"), "{why}");
        let why = caught(samples::build_fill_resume, resume(), |p| {
            edit(p, "word/footnotes.xml", "示例大学", "别的大学")
        });
        assert!(why.contains("读回来只有"), "{why}");
    }

    #[test]
    fn catches_untouched_parts_that_changed_and_broken_xml() {
        let why = caught(samples::build_fill_resume, resume(), |p| {
            edit(p, "word/styles.xml", "</w:styles>", "<!-- x --></w:styles>")
        });
        assert!(why.contains("不该变"), "{why}");
        let why = caught(samples::build_fill_resume, resume(), |p| {
            edit(p, "word/header1.xml", "</w:hdr>", "")
        });
        assert!(why.contains("解析不了") || why.contains("打不开"), "{why}");
    }

    #[test]
    fn catches_controls_that_read_back_wrong() {
        let args = json!({"values": {"party_a": "柚子", "urgent": true,
            "items": [{"item": "a", "qty": 1}, {"item": "b", "qty": 2}]}});
        let why = caught(samples::build_fill_contract, args.clone(), |p| {
            edit(
                p,
                "word/document.xml",
                r#"<w14:checked w14:val="1"/>"#,
                r#"<w14:checked w14:val="0"/>"#,
            )
        });
        assert!(why.contains("内容控件「urgent」"), "{why}");
        let why = caught(samples::build_fill_contract, args.clone(), |p| {
            edit(
                p,
                "word/document.xml",
                r#"<w:tag w:val="party_a"/>"#,
                r#"<w:tag w:val="party_a"/><w:showingPlcHdr/>"#,
            )
        });
        assert!(why.contains("内容控件「party_a」"), "{why}");
        let why = caught(samples::build_fill_contract, args, |p| {
            // 重复区少一项
            let s = p.get_str("word/document.xml").unwrap();
            let tail = "</w:tr></w:sdtContent></w:sdt>";
            let item = s.rfind("<w15:repeatingSectionItem/>").unwrap();
            let start = s[..item].rfind("<w:sdt>").unwrap();
            let end = item + s[item..].find(tail).unwrap() + tail.len();
            let cut = format!("{}{}", &s[..start], &s[end..]);
            p.set("word/document.xml", cut.into_bytes());
        });
        assert!(
            why.contains("内容控件「items」") || why.contains("读回来"),
            "{why}"
        );
    }

    #[test]
    fn lines_catch_changed_paragraphs_and_styles() {
        let args = json!({"lines": [{"like": 4, "text": "项目"}, {"like": 5, "text": "甲\t乙"}],
            "replace": {"from": 4, "to": 10}});
        let why = caught(samples::build_fill_sample, args.clone(), |p| {
            edit(p, "word/document.xml", "第二节", "第三节")
        });
        assert!(!why.is_empty(), "{why}");
        let why = caught(samples::build_fill_sample, args, |p| {
            let s = p.get_str("word/document.xml").unwrap();
            let at = s.find("项目").unwrap();
            let ps = s[..at].rfind("<w:pStyle").unwrap();
            let pe = ps + s[ps..].find("/>").unwrap() + 2;
            let cut = format!("{}{}", &s[..ps], &s[pe..]);
            p.set("word/document.xml", cut.into_bytes());
        });
        assert!(why.contains("段落样式"), "{why}");
    }
}
