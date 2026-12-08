//! 写域和书签的零件：复杂域的 run 序列、段内某处插一个域、一段字外面包书签、书签名字、列出书签。
//! `caption`（题注）、`word_ref` 用；插好以后调 [`super::refresh`] 填结果。

use roxmltree::Node;
use serde::Serialize;

use super::scan::{self, OBJ, PARA};
use crate::document::Document;
use crate::patch::{self, Analyzed, Piece, Side, Slot};
use crate::read::{Container, Parts, ReadOptions, View};
use crate::{NS_W, Result};

/// 带前缀的标签名（默认命名空间时不带）
pub(crate) fn tag(w: &str, name: &str) -> String {
    if w.is_empty() {
        name.to_string()
    } else {
        format!("{w}:{name}")
    }
}

/// 结果的字写成 `w:t`、`w:tab`、`w:br`、`w:noBreakHyphen`（不包 run）
pub(crate) fn text_xml(w: &str, text: &str) -> String {
    let mut out = String::new();
    let mut t = String::new();
    let tt = tag(w, "t");
    let flush = |out: &mut String, t: &mut String| {
        if !t.is_empty() {
            out.push_str(&format!(
                r#"<{tt} xml:space="preserve">{}</{tt}>"#,
                patch::esc(t)
            ));
            t.clear();
        }
    };
    for c in text.chars() {
        let el = match c {
            '\t' => "tab",
            '\n' => "br",
            scan::NBH => "noBreakHyphen",
            c => {
                t.push(c);
                continue;
            }
        };
        flush(&mut out, &mut t);
        out.push_str(&format!("<{}/>", tag(w, el)));
    }
    flush(&mut out, &mut t);
    out
}

/// 一个复杂域：开始、代码、分开、结果、结束，每样一个 run（Word 的写法），格式都是 `rpr`（`w:rPr` 原文，可空）。
/// `result` 空时结果那一段什么都不写，等 [`super::refresh`] 填
pub fn field_xml(w: &str, rpr: &str, instr: &str, result: &str) -> String {
    let r = tag(w, "r");
    let fc = tag(w, "fldChar");
    let ty = tag(w, "fldCharType");
    let it = tag(w, "instrText");
    let res = if result.is_empty() {
        String::new()
    } else {
        format!("<{r}>{rpr}{}</{r}>", text_xml(w, result))
    };
    format!(
        r#"<{r}>{rpr}<{fc} {ty}="begin"/></{r}><{r}>{rpr}<{it} xml:space="preserve">{}</{it}></{r}><{r}>{rpr}<{fc} {ty}="separate"/></{r}>{res}<{r}>{rpr}<{fc} {ty}="end"/></{r}>"#,
        patch::esc(instr)
    )
}

/// `REF` 取编号的方式
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NumberMode {
    /// `\n`：编号，不带上级（编号本来写着上级的照写）
    NoContext,
    /// `\r`：相对的编号（只算编号写着全部上级的，就是整个编号）
    Relative,
    /// `\w`：完整的编号
    Full,
}

/// `REF` 域代码：` REF 书签 [\n|\r|\w] [\p] \h `（`hyperlink` 加 `\h`，点了跳过去）
pub fn ref_code(
    bookmark: &str,
    number: Option<NumberMode>,
    above_below: bool,
    hyperlink: bool,
) -> String {
    let mut s = format!(" REF {bookmark}");
    match number {
        Some(NumberMode::NoContext) => s.push_str(" \\n"),
        Some(NumberMode::Relative) => s.push_str(" \\r"),
        Some(NumberMode::Full) => s.push_str(" \\w"),
        None => {}
    }
    if above_below {
        s.push_str(" \\p");
    }
    if hyperlink {
        s.push_str(" \\h");
    }
    s.push(' ');
    s
}

/// `NOTEREF` 域代码：` NOTEREF 书签 [\p] [\f] \h `（`\f` 照脚注引用的格式，上标）
pub fn noteref_code(
    bookmark: &str,
    above_below: bool,
    note_style: bool,
    hyperlink: bool,
) -> String {
    let mut s = format!(" NOTEREF {bookmark}");
    if above_below {
        s.push_str(" \\p");
    }
    if note_style {
        s.push_str(" \\f");
    }
    if hyperlink {
        s.push_str(" \\h");
    }
    s.push(' ');
    s
}

/// 段内第 `at` 个字所在 run 的格式（`at` 是字数时取最后一个字的；空段取段落标记的）
fn rpr_at(a: &Analyzed, at: usize) -> String {
    let k = if at < a.plain.len() {
        Some(at)
    } else {
        at.checked_sub(1).filter(|k| *k < a.plain.len())
    };
    if let Some(k) = k {
        let run = match a.slots[k] {
            Slot::Text(n, _) => a.nodes[n].run,
            Slot::Fixed { run, .. } => run,
        };
        if let Some(r) = a.runs.get(run) {
            return r.rpr_src.clone();
        }
    }
    String::new()
}

/// 在一段（`a` 是 `Analyzed::of` 拆开的）第 `at` 个字前面（`at` 等于字数是段末）插一个域，结果空着。
/// `rpr` 不给就照那里的字的格式。交回放进 `patch::Batch` 的替换；落在引文、域、内容控件中间这类交原因
pub(crate) fn put_field(
    a: &Analyzed,
    src: &str,
    w: &str,
    at: usize,
    instr: &str,
    rpr: Option<&str>,
) -> std::result::Result<Vec<Piece>, String> {
    let rpr = rpr.map_or_else(|| rpr_at(a, at), str::to_string);
    a.put_at(src, w, at, Side::Before, &field_xml(w, &rpr, instr, ""))
}

/// 一段里第 `from` 到第 `to` 个字（含头不含尾）外面包一个书签：`id` 用 `patch::Ids::bookmark` 取，`name` 先过
/// [`check_name`]。交回放进 `patch::Batch` 的替换
pub(crate) fn wrap_bookmark(
    a: &Analyzed,
    src: &str,
    w: &str,
    from: usize,
    to: usize,
    id: i64,
    name: &str,
) -> std::result::Result<Vec<Piece>, String> {
    if from > to {
        return Err(format!("书签的范围不对：第 {from} 到第 {to} 个字"));
    }
    let start = format!(
        r#"<{} {}="{id}" {}="{}"/>"#,
        tag(w, "bookmarkStart"),
        tag(w, "id"),
        tag(w, "name"),
        patch::esc(name)
    );
    let end = format!(r#"<{} {}="{id}"/>"#, tag(w, "bookmarkEnd"), tag(w, "id"));
    let mut out = a.put_at(src, w, from, Side::Before, &start)?;
    out.extend(a.put_at(src, w, to, Side::After, &end)?);
    Ok(out)
}

/// 书签名字合不合 Word 的规矩：字母（中文也算）开头，只有字母、数字、下划线，最多 40 个字；`_` 开头的是隐藏书签，
/// 只给引擎生成的用（`allow_hidden`）
pub fn check_name(name: &str, allow_hidden: bool) -> std::result::Result<(), String> {
    let n = name.chars().count();
    if n == 0 {
        return Err("书签名字是空的".into());
    }
    if n > 40 {
        return Err(format!("书签名字「{name}」超过 40 个字"));
    }
    let first = name.chars().next().unwrap_or(' ');
    if !(first.is_alphabetic() || (allow_hidden && first == '_')) {
        return Err(format!("书签名字「{name}」要以字母开头"));
    }
    if let Some(c) = name.chars().find(|c| !(c.is_alphanumeric() || *c == '_')) {
        return Err(format!(
            "书签名字「{name}」里有「{c}」：只能有字母、数字、下划线，不能有空格"
        ));
    }
    Ok(())
}

/// 新的隐藏书签名：`_Ref` 加 9 位数字（Word 的写法），和 `taken` 不重（不分大小写）。`seed` 一样给的一样
pub fn ref_name(taken: &[String], seed: u64) -> String {
    let mut state = seed ^ 0x005E_EDF1_E1D5;
    loop {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        let n = 100_000_000 + (state >> 33) % 900_000_000;
        let name = format!("_Ref{n}");
        if !taken.iter().any(|t| t.eq_ignore_ascii_case(&name)) {
            return name;
        }
    }
}

/// 正文里插的一处（[`insert`]）；段落编号、段内字位置都按改之前的文档（和 `word_read` 一样）
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Insert {
    /// 第 `para` 段第 `at` 个字前面（`at` 等于字数是段末）插一个域，代码是 `instr`（用 [`ref_code`]、[`noteref_code`] 写）
    Field {
        para: usize,
        at: usize,
        instr: String,
    },
    /// 第 `para` 段第 `from` 到第 `to` 个字（不含 `to`）外面包书签；`name` 不给用隐藏的 `_Ref` + 9 位数字
    Bookmark {
        para: usize,
        from: usize,
        to: usize,
        name: Option<String>,
    },
}

/// [`insert`] 的结果
#[derive(Clone, Debug)]
pub struct Inserted {
    /// 插好、重算好的新文件
    pub bytes: Vec<u8>,
    /// 每个 `Bookmark` 用的名字（按给的先后）
    pub names: Vec<String>,
    /// 插好以后重算的结果（新插的域在 `changes` 里）
    pub refreshed: super::Refreshed,
}

/// 在正文里插域、包书签，再 [`super::refresh`] 填结果（`word_ref` 的底子，也是这几个零件的用法示范）。
/// 段落编号不对、落在不能切的地方、书签名不合规矩、重名的报 `BadRange`；核对不过报 `VerifyFailed`
pub fn insert(doc: &Document, list: &[Insert]) -> Result<Inserted> {
    use crate::Error;
    let reading = patch::read_all(doc)?;
    let main = doc.main_part().to_string();
    let src = doc.package().get_str(&main)?;
    let tree = crate::outline::parse(&src).map_err(|e| e.in_part(&main))?;
    let w = tree
        .root_element()
        .lookup_prefix(NS_W)
        .unwrap_or("w")
        .to_string();
    let ps = patch::body_paras(&tree);
    let mut ids = patch::Ids::of(doc.package());
    let mut taken = super::bookmark_names(doc)?;
    let mut batch = patch::Batch::default();
    let mut ex = patch::Expect::default();
    ex.part(&main);
    ex.fields = true;
    ex.ids.insert("书签".into());
    let mut names = Vec::new();
    let mut cache: std::collections::HashMap<usize, Analyzed> = Default::default();
    for (k, item) in list.iter().enumerate() {
        let para = match item {
            Insert::Field { para, .. } | Insert::Bookmark { para, .. } => *para,
        };
        let info = patch::locate(&reading, para, "").map_err(|(_, why)| Error::BadRange(why))?;
        if !matches!(info.container, Container::Body | Container::Table { .. }) {
            return Err(Error::BadRange(format!("{}在文本框里，不插", info.label)));
        }
        let a = cache
            .entry(para)
            .or_insert_with(|| Analyzed::of(&src, ps[para - 1]));
        let bad = |why: String| Error::BadRange(format!("{}：{why}", info.label));
        match item {
            Insert::Field { at, instr, .. } => {
                let pieces = put_field(a, &src, &w, *at, instr, None).map_err(bad)?;
                batch.extend(&main, k, pieces);
                ex.count(&main, "复杂域", 1);
            }
            Insert::Bookmark { from, to, name, .. } => {
                let name = match name {
                    Some(n) => {
                        check_name(n, false).map_err(Error::BadRange)?;
                        if taken.iter().any(|t| t.eq_ignore_ascii_case(n)) {
                            return Err(Error::BadRange(format!("已经有叫「{n}」的书签了")));
                        }
                        n.clone()
                    }
                    None => ref_name(&taken, k as u64 + taken.len() as u64),
                };
                let id = ids.bookmark();
                let pieces = wrap_bookmark(a, &src, &w, *from, *to, id, &name).map_err(bad)?;
                batch.extend(&main, k, pieces);
                ex.count(&main, "书签", 1);
                taken.push(name.clone());
                names.push(name);
            }
        }
    }
    if let Some((a, b)) = batch.clash() {
        return Err(Error::BadRange(format!(
            "第 {} 处和第 {} 处改到了同一处，分两次插",
            a + 1,
            b + 1
        )));
    }
    let mut pkg = doc.package().clone();
    for (part, xml) in batch.write(doc.package())? {
        pkg.set(&part, xml.into_bytes());
    }
    let bytes = pkg.write()?;
    patch::verify_change(doc, &reading, &bytes, &ex).map_err(Error::VerifyFailed)?;
    let new = Document::open(&bytes)?;
    let refreshed = super::refresh(&new)?;
    let bytes = if refreshed.bytes.is_empty() {
        bytes
    } else {
        refreshed.bytes.clone()
    };
    Ok(Inserted {
        bytes,
        names,
        refreshed,
    })
}

/// 文档里的一个书签
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct Bookmark {
    pub name: String,
    pub id: String,
    /// 在哪个部件
    pub part: String,
    /// 正文的段落编号（和 `word_read` 一样）；脚注、页眉页脚里的是 None
    pub para: Option<usize>,
    /// 给人看的位置（「第 37 段」「表格 2 第 1 行第 1 格（第 52 段）」「脚注 3」「页眉页脚」）
    pub label: String,
    /// 包着的字（域照现在的结果；跨段的段之间是换行；公式、图片不在里面）
    pub text: String,
    /// `_` 开头的隐藏书签（Word 的交叉引用、目录用的）
    pub hidden: bool,
    /// 跨段
    pub spans: bool,
}

/// 列出全文的书签（正文、表格、文本框、脚注尾注、页眉页脚），按文档顺序；没有结尾的不列
pub fn bookmarks(doc: &Document) -> Result<Vec<Bookmark>> {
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
    let heads: Vec<u8> = reading.paras.iter().map(|p| p.heading).collect();
    let (stories, settings) = scan::stories(doc);
    let m = scan::scan(stories, settings.as_deref(), &heads)?;
    let mut out = Vec::new();
    for b in &m.bookmarks {
        let Some(end) = b.end else { continue };
        let story = &m.stories[b.story];
        let raw: String = m.chars[b.story][b.start..end.max(b.start)]
            .iter()
            .filter(|c| **c != OBJ)
            .map(|c| if *c == PARA { '\n' } else { *c })
            .collect();
        let text = super::calc::shown(raw.trim_end_matches('\n'));
        let (para, label) = match story.kind {
            scan::StoryKind::Body => (
                Some(b.para),
                reading
                    .paras
                    .get(b.para.wrapping_sub(1))
                    .map_or_else(|| format!("第 {} 段", b.para), |p| p.label.clone()),
            ),
            scan::StoryKind::Footnotes | scan::StoryKind::Endnotes => {
                (None, note_label(&reading.notes, story.kind, b.note))
            }
            scan::StoryKind::HeaderFooter => (None, "页眉页脚".to_string()),
        };
        out.push(Bookmark {
            name: b.name.clone(),
            id: b.id.clone(),
            part: story.name.clone(),
            para,
            label,
            text,
            hidden: b.name.starts_with('_'),
            spans: b.end_para != b.para,
        });
    }
    Ok(out)
}

/// 脚注、尾注的位置名（「读」的写法）
pub(crate) fn note_label(
    notes: &[crate::read::Para],
    kind: scan::StoryKind,
    id: Option<i64>,
) -> String {
    let what = if kind == scan::StoryKind::Footnotes {
        "脚注"
    } else {
        "尾注"
    };
    let Some(id) = id else {
        return what.to_string();
    };
    notes
        .iter()
        .find(|p| match p.container {
            Container::Footnote { id: x } => kind == scan::StoryKind::Footnotes && x == id,
            Container::Endnote { id: x } => kind == scan::StoryKind::Endnotes && x == id,
            _ => false,
        })
        .map_or_else(|| what.to_string(), |p| p.label.clone())
}

// ---------- 从 `caption` 挪来的：读一段里的域代码 ----------

/// 段里最外层的域（简单域、复杂域）的代码，按先后
pub(crate) fn codes_in(p: Node) -> Vec<String> {
    let mut out = Vec::new();
    // 复杂域：(代码, 到了 separate 没有)；只收最外层的
    let mut stack: Vec<(String, bool)> = Vec::new();
    for n in p.descendants().filter(|n| n.is_element()) {
        if n.tag_name().namespace() != Some(NS_W) {
            continue;
        }
        match n.tag_name().name() {
            "fldSimple" if stack.is_empty() => {
                out.push(n.attribute((NS_W, "instr")).unwrap_or("").to_string());
            }
            "fldChar" => match n.attribute((NS_W, "fldCharType")) {
                Some("begin") => stack.push((String::new(), false)),
                Some("separate") => {
                    if let Some(top) = stack.last_mut() {
                        top.1 = true;
                    }
                }
                Some("end") => {
                    if let Some((instr, _)) = stack.pop()
                        && stack.is_empty()
                    {
                        out.push(instr);
                    }
                }
                _ => {}
            },
            "instrText" => {
                if let [top] = stack.as_mut_slice()
                    && !top.1
                {
                    top.0.push_str(n.text().unwrap_or(""));
                }
            }
            _ => {}
        }
    }
    out
}

/// `SEQ` 域的名字（`SEQ 表 \* ARABIC` 的「表」）
pub(crate) fn seq_name(instr: &str) -> Option<&str> {
    let mut it = instr.split_whitespace();
    (it.next()?.eq_ignore_ascii_case("SEQ"))
        .then(|| it.next())
        .flatten()
        .filter(|n| !n.starts_with('\\'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_follow_word() {
        assert!(check_name("图表一", false).is_ok());
        assert!(check_name("fig_1", false).is_ok());
        assert!(check_name("_Ref123456789", false).is_err());
        assert!(check_name("_Ref123456789", true).is_ok());
        assert!(check_name("1abc", false).is_err());
        assert!(check_name("a b", false).is_err());
        assert!(check_name(&"a".repeat(41), false).is_err());
        let taken = vec!["_Ref100000000".to_string()];
        let a = ref_name(&taken, 7);
        assert_eq!(a, ref_name(&taken, 7));
        assert!(a.starts_with("_Ref") && a.len() == 13, "{a}");
        assert!(a[4..].chars().all(|c| c.is_ascii_digit()));
        assert!(!taken.contains(&a));
    }

    #[test]
    fn codes() {
        assert_eq!(ref_code("_Ref1", None, false, true), " REF _Ref1 \\h ");
        assert_eq!(
            ref_code("x", Some(NumberMode::Relative), true, true),
            " REF x \\r \\p \\h "
        );
        assert_eq!(noteref_code("n", false, true, true), " NOTEREF n \\f \\h ");
        assert_eq!(seq_name(" SEQ 表 \\* ARABIC \\s 1 "), Some("表"));
        let x = field_xml("w", "", " REF a ", "");
        assert_eq!(x.matches("<w:fldChar ").count(), 3);
        assert!(!x.contains("<w:t"));
        let y = field_xml("w", "<w:rPr><w:b/></w:rPr>", " SEQ 图 ", "1\u{E011}2");
        assert!(y.contains("<w:noBreakHyphen/>"), "{y}");
    }
}
