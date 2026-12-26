//! 域（`docs/decisions.md`「脚注和域」）：引擎重算题注编号、交叉引用的结果，Word 打开就是对的、不用 F9。
//!
//! **重算**（[`refresh`]）：按文档顺序（正文顺序；脚注、尾注里的按引用它的位置；兼容副本照正本）算出
//! `SEQ`（题注编号）、题注里的 `STYLEREF`（章号）、`REF`（交叉引用：书签里的字、所在段的编号、上方下方）、
//! `NOTEREF`（脚注尾注的显示号），只换结果那一段 run 的字（格式照结果第一个 run），域代码不动，结果没变的不碰
//! （逐字节一样）。`PAGEREF`、`PAGE`、`NUMPAGES`、`TOC` 这类要排版才知道的不算，记进 `pending`（借 Word 的 `word_update` 更新）。
//! 写出前用另一条路核对（`check`）：除了域的结果每段一字不差、域代码一个不少，算了的 `SEQ` 等于自己数的号，
//! 只取字的 `REF` 等于书签里的字。不过报 `verify_failed`。规矩的细则在 `calc` 开头。
//!
//! **给写工具的零件**（`word_ref` 插交叉引用、书签用；插好以后调 [`refresh`] 填结果）：
//!
//! ```ignore
//! // 段内第 at 个字前面插一个域（结果空着）：交回放进 patch::Batch 的替换
//! write::put_field(&a /* patch::Analyzed */, &src, w, at, &fields::ref_code("_Ref123456789", None, false, true), None)?;
//! write::put_field(&a, &src, w, at, &fields::noteref_code("_Ref1", false, true, true), None)?;
//! // 第 from 到第 to 个字（不含 to）外面包书签：id 用 patch::Ids::bookmark()，名字先 check_name
//! fields::check_name(name, false)?;                       // 字母开头、≤ 40 字、只有字母数字下划线
//! let name = fields::ref_name(&taken, seed);              // 隐藏书签 _Ref + 9 位数字，和 taken 不重
//! fields::wrap_bookmark(&a, &src, w, from, to, ids.bookmark(), &name)?;
//! fields::bookmarks(&doc)?;                               // 列出：名字、所在段、包着的字、隐藏不隐藏、跨段
//! fields::field_xml(w, rpr, instr, result);               // 一个复杂域的 run 序列（Word 的写法）
//! let r = fields::refresh(&new_doc)?;                     // r.bytes 空 = 没有要改的；r.changes、r.pending、r.warnings
//! ```

mod calc;
mod check;
mod scan;
mod write;

use std::collections::{BTreeMap, HashMap};

use engine_core::Cancel;
use serde::Serialize;

use crate::document::Document;
use crate::package::Package;
use crate::read::{Parts, ReadOptions, View};
use crate::{Error, Result};

use calc::{Calc, Inputs};
pub(crate) use calc::{cjk, tokens};
use scan::StoryKind;

pub use write::{
    Bookmark, Insert, Inserted, NumberMode, bookmarks, check_name, field_xml, insert, noteref_code,
    ref_code, ref_name,
};
pub(crate) use write::{codes_in, field_with_cache, seq_name, wrap_bookmark};

/// 改了的一处
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Change {
    pub part: String,
    /// 正文的段落编号（和 `word_read` 一样）；脚注、页眉页脚里的是 None
    pub para: Option<usize>,
    /// 给人看的位置
    pub label: String,
    /// 域代码（去掉两头空白）
    pub code: String,
    pub before: String,
    pub after: String,
}

/// 没算的一处
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Pending {
    pub part: String,
    pub para: Option<usize>,
    pub label: String,
    pub code: String,
    /// `layout`：要排版才知道（页码、目录，用 `word_update` 借 Word 更新）；`skipped`：认得，可这一处没算
    pub kind: &'static str,
    pub why: String,
}

/// 重算的结果
#[derive(Clone, Debug, Default, Serialize)]
pub struct Refreshed {
    /// 新文件；没有要改的是空的（原文件不用动）
    #[serde(skip)]
    pub bytes: Vec<u8>,
    /// 改了的（兼容副本里的不列）
    pub changes: Vec<Change>,
    /// 算了、结果本来就对的个数
    pub same: usize,
    pub pending: Vec<Pending>,
    pub warnings: Vec<String>,
}

impl Refreshed {
    /// 给模型看的一句：「后面的编号和引用都已改好（题注编号 3 处、交叉引用 2 处）」；没改是 None
    pub fn summary(&self) -> Option<String> {
        if self.changes.is_empty() {
            return None;
        }
        let mut by: BTreeMap<&str, usize> = BTreeMap::new();
        for c in &self.changes {
            *by.entry(kind_name(&c.code)).or_default() += 1;
        }
        let parts: Vec<String> = by.iter().map(|(k, n)| format!("{k} {n} 处")).collect();
        Some(format!("后面的编号和引用都已改好（{}）", parts.join("、")))
    }

    /// 要排版才知道的域：「页码、目录这类域 4 处要排版才知道，没重算：用 word_update 借 Word 更新（没装 Word 时在 Word 里全选按 F9）」；没有是 None
    pub fn layout_note(&self) -> Option<String> {
        let n = self.pending.iter().filter(|p| p.kind == "layout").count();
        (n > 0).then(|| {
            format!("页码、目录这类域 {n} 处要排版才知道，没重算：用 word_update 借 Word 更新（没装 Word 时在 Word 里全选按 F9）")
        })
    }
}

fn kind_name(code: &str) -> &'static str {
    match calc::word_of(code).as_str() {
        "SEQ" => "题注编号",
        "STYLEREF" => "章号",
        "REF" => "交叉引用",
        "NOTEREF" => "脚注引用",
        _ => "域",
    }
}

/// 重算全文的 `SEQ`、`STYLEREF`、`REF`、`NOTEREF`（见模块开头）。没有要改的交回空的 `bytes`
pub fn refresh(doc: &Document) -> Result<Refreshed> {
    refresh_inner(doc, &Cancel::new(), |_| {})
}

/// 同 [`refresh`]，逐个域查 `cancel`：取消了报 `Cancelled`，不交文件
pub fn refresh_cancellable(doc: &Document, cancel: &Cancel) -> Result<Refreshed> {
    refresh_inner(doc, cancel, |_| {})
}

/// `tamper` 在写出之前动一下新的包（测试核对用，不是给调用方的）
#[doc(hidden)]
pub fn refresh_tampered(doc: &Document, tamper: impl Fn(&mut Package)) -> Result<Refreshed> {
    refresh_inner(doc, &Cancel::new(), tamper)
}

fn refresh_inner(
    doc: &Document,
    cancel: &Cancel,
    tamper: impl Fn(&mut Package),
) -> Result<Refreshed> {
    cancel.check()?;
    let reading = doc.read(&ReadOptions {
        from: 1,
        limit: usize::MAX,
        max_chars: usize::MAX,
        parts: Parts {
            notes: true,
            ..Parts::BODY
        },
        view: View::Plain,
    })?;
    let body: Vec<(u8, String, String)> = reading
        .paras
        .iter()
        .map(|p| (p.heading, p.style.clone(), p.plain.clone()))
        .collect();
    let heads: Vec<u8> = body.iter().map(|b| b.0).collect();
    let numbers = crate::wordcount::numbers(doc.package()).unwrap_or_default();
    let (stories, settings) = scan::stories(doc);
    let m = scan::scan(stories, settings.as_deref(), &heads)?;
    let calcs = calc::run(&Inputs {
        model: &m,
        numbers: &numbers,
        paras: &body,
    });
    let rank = m.rank();

    let mut out = Refreshed::default();
    let mut patches: BTreeMap<usize, Vec<crate::patch::Patch>> = BTreeMap::new();
    let mut ex = check::Expect {
        heads: heads.clone(),
        ..Default::default()
    };
    let mut odd = 0usize;
    for (fid, c) in calcs.iter().enumerate() {
        cancel.check()?;
        let f = &m.fields[fid];
        let story = &m.stories[f.story];
        let (para, label) = match story.kind {
            StoryKind::Body => (
                Some(f.para),
                reading
                    .paras
                    .get(f.para.wrapping_sub(1))
                    .map_or_else(|| format!("第 {} 段", f.para), |p| p.label.clone()),
            ),
            StoryKind::Footnotes | StoryKind::Endnotes => {
                (None, write::note_label(&reading.notes, story.kind, f.note))
            }
            StoryKind::HeaderFooter => (None, "页眉页脚".to_string()),
        };
        let code = f.instr.trim().to_string();
        let pending = |kind: &'static str, why: String| Pending {
            part: story.name.clone(),
            para,
            label: label.clone(),
            code: code.clone(),
            kind,
            why,
        };
        let (value, warn) = match c {
            Calc::Ignore => continue,
            Calc::Layout => {
                if !f.copy {
                    out.pending
                        .push(pending("layout", "要排版才知道".to_string()));
                }
                continue;
            }
            Calc::Pending(why) => {
                if !f.copy {
                    out.pending.push(pending("skipped", why.clone()));
                }
                continue;
            }
            Calc::Value(v, w) => (v, w),
        };
        if let Some(w) = warn
            && !f.copy
        {
            out.warnings.push(format!("{label}：{w}"));
        }
        let old: String = m.chars[f.story][f.res.0..f.res.1].iter().collect();
        let (old_shown, new_shown) = (calc::shown(&old), calc::shown(value));
        let word = calc::word_of(&f.instr);
        let mut final_ok = old_shown == new_shown;
        if !final_ok {
            match &f.region {
                Ok(r) => {
                    let math_ref = word == "REF"
                        && plain_ref(&f.instr)
                        && f.instr.split_whitespace().nth(1).is_some_and(|name| {
                            m.bookmarks
                                .iter()
                                .any(|b| b.math && b.name.eq_ignore_ascii_case(name))
                        });
                    let xml = if math_ref {
                        format!("{}{}{}", r.before, math_result(&story.w, value), r.after)
                    } else {
                        result_xml(&story.w, r, value)
                    };
                    patches
                        .entry(f.story)
                        .or_default()
                        .push(crate::patch::Patch {
                            range: r.range,
                            text: xml,
                            seq: fid,
                        });
                    ex.parts.insert(story.name.clone());
                    ex.changed.insert(
                        (story.name.clone(), rank[fid]),
                        (old_shown.clone(), new_shown.clone()),
                    );
                    if !f.copy {
                        out.changes.push(Change {
                            part: story.name.clone(),
                            para,
                            label: label.clone(),
                            code: code.clone(),
                            before: old_shown,
                            after: new_shown,
                        });
                    }
                    final_ok = true;
                }
                Err(why) => {
                    if !f.copy {
                        odd += 1;
                        out.pending.push(pending(
                            "skipped",
                            format!("应该是「{new_shown}」，可{why}，没改"),
                        ));
                    }
                }
            }
        } else if !f.copy {
            out.same += 1;
        }
        // 核对：算了、最后存的就是算的
        if final_ok && !f.copy {
            if word == "SEQ" && story.kind == StoryKind::Body {
                ex.seq.insert(rank[fid]);
            }
            if word == "REF" && plain_ref(&f.instr) && warn.is_none() {
                ex.refs.insert((story.name.clone(), rank[fid]));
            }
        }
    }
    if odd > 0 {
        out.warnings.push(format!(
            "{odd} 处域的结果写法少见（套着别的域、跨段、有修订……），没改：用 word_update 借 Word 更新（没装 Word 时在 Word 里全选按 F9）"
        ));
    }
    if patches.is_empty() {
        return Ok(out);
    }
    let mut pkg = doc.package().clone();
    for (s, list) in patches {
        let story = &m.stories[s];
        let xml = crate::patch::splice(&story.src, list);
        pkg.set(&story.name, xml.into_bytes());
    }
    tamper(&mut pkg);
    cancel.check()?;
    let bytes = pkg.write()?;
    let parts: Vec<String> = m.stories.iter().map(|s| s.name.clone()).collect();
    check::verify(doc, &bytes, &parts, doc.main_part(), &ex).map_err(Error::VerifyFailed)?;
    out.bytes = bytes;
    Ok(out)
}

/// 只取书签里的字的 REF（没有取编号、上方下方、改大小写的开关）：核对拿书签的字比
fn plain_ref(instr: &str) -> bool {
    let toks = calc::tokens(instr);
    let mut i = 1;
    let mut ok = true;
    while i < toks.len() {
        let t = &toks[i];
        if t.switch {
            match t.text.to_lowercase().as_str() {
                "\\h" => {}
                "\\*" => {
                    i += 1;
                    let f = toks
                        .get(i)
                        .map(|x| x.text.to_lowercase())
                        .unwrap_or_default();
                    ok &= f == "mergeformat" || f == "charformat";
                }
                _ => ok = false,
            }
        }
        i += 1;
    }
    ok
}

/// 结果那一段的新 XML
pub(crate) fn math_result(w: &str, value: &str) -> String {
    let value = crate::patch::esc(value);
    format!(
        r#"<m:oMath xmlns:m="{}"><m:r><m:rPr><m:sty m:val="p"/></m:rPr><{w}:rPr><{w}:rFonts {w}:ascii="Cambria Math" {w}:hAnsi="Cambria Math"/></{w}:rPr><m:t>{value}</m:t></m:r></m:oMath>"#,
        crate::NS_M
    )
}

fn result_xml(w: &str, r: &scan::Region, text: &str) -> String {
    if let Some(m) = &r.math {
        return format!(
            r#"{}<{m}:r><{m}:rPr><{m}:sty {m}:val="p"/></{m}:rPr>{}<{m}:t>{}</{m}:t></{m}:r>{}"#,
            r.before,
            r.rpr,
            crate::patch::esc(text),
            r.after
        );
    }
    let inner = write::text_xml(w, text);
    if r.inside {
        return inner;
    }
    let run = if text.is_empty() {
        String::new()
    } else {
        let t = write::tag(w, "r");
        format!("<{t}>{}{inner}</{t}>", r.rpr)
    };
    let body = format!("{}{run}{}", r.before, r.after);
    match &r.open {
        Some(open) => format!("{open}{body}</{}>", write::tag(w, "fldSimple")),
        None => body,
    }
}

/// 写工具加删了题注、编号公式以后调：重算 `bytes`，交回最后的字节和改了的几处。提醒（改好的一句、算不了的、
/// 页码目录要 `word_update`）加进 `warnings`，重算动到的部件加进 `parts`。重算出错（核对不过）不挡这次改动：交回原来的
/// 字节，提醒用 `word_update` 更新（`word_table`、`word_image`、`word_math_edit` 共用）
pub(crate) fn after_edit(
    bytes: Vec<u8>,
    parts: &mut Vec<String>,
    warnings: &mut Vec<String>,
    cancel: &Cancel,
) -> Result<(Vec<u8>, Vec<Change>)> {
    let doc = Document::open(&bytes)?;
    let r = match refresh_cancellable(&doc, cancel) {
        Ok(r) => r,
        Err(Error::VerifyFailed(_)) => {
            warnings.push("后面的编号和引用没能自动改好：用 word_update 借 Word 更新（没装 Word 时在 Word 里全选按 F9）".into());
            return Ok((bytes, Vec::new()));
        }
        Err(e) => return Err(e),
    };
    let mut push = |w: String| {
        if !warnings.contains(&w) {
            warnings.push(w);
        }
    };
    if let Some(s) = r.summary() {
        push(s);
    }
    for w in r.warnings.iter().take(5) {
        push(w.clone());
    }
    if r.warnings.len() > 5 {
        push(format!("域的提醒还有 {} 条没列", r.warnings.len() - 5));
    }
    if let Some(n) = r.layout_note() {
        push(n);
    }
    if r.bytes.is_empty() {
        return Ok((bytes, Vec::new()));
    }
    for c in &r.changes {
        if !parts.contains(&c.part) {
            parts.push(c.part.clone());
        }
    }
    Ok((r.bytes, r.changes))
}

/// 写工具的文字结果里加的一节：重算改了的域（最多列 10 处）和怎么核对的；没改是 None
pub(crate) fn report(changes: &[Change]) -> Option<String> {
    if changes.is_empty() {
        return None;
    }
    let mut s = format!("\n重算了 {} 处域的结果：", changes.len());
    for c in changes.iter().take(10) {
        s.push_str(&format!(
            "\n- {}「{}」：{} → {}",
            c.label, c.code, c.before, c.after
        ));
    }
    if changes.len() > 10 {
        s.push_str(&format!("\n- ……还有 {} 处", changes.len() - 10));
    }
    s.push_str("\n域另核对过：除了这些结果每段一字不差、域代码一个不少，题注编号等于重新数的号。");
    Some(s)
}

/// 正文部件里 `SEQ` 域的个数（公式编辑用它看加删了没有：变了才重算）
pub(crate) fn seq_count(doc: &Document) -> Result<usize> {
    let main = doc.main_part().to_string();
    let src = doc.package().get_str(&main)?;
    let tree = crate::outline::parse(&src).map_err(|e| e.in_part(&main))?;
    Ok(crate::patch::body_paras(&tree)
        .into_iter()
        .flat_map(write::codes_in)
        .filter(|c| write::seq_name(c).is_some())
        .count())
}

/// 这份文档里每个书签名（核对新名字不重用）
pub fn bookmark_names(doc: &Document) -> Result<Vec<String>> {
    let mut seen: HashMap<String, ()> = HashMap::new();
    let mut out = Vec::new();
    for b in bookmarks(doc)? {
        if seen.insert(b.name.to_lowercase(), ()).is_none() {
            out.push(b.name);
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn plain_refs() {
        assert!(plain_ref(" REF _Ref1 \\h "));
        assert!(plain_ref(" REF _Ref1 \\h \\* MERGEFORMAT "));
        assert!(!plain_ref(" REF _Ref1 \\r \\h "));
        assert!(!plain_ref(" REF _Ref1 \\p "));
    }
}
