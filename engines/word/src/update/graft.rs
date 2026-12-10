//! 只搬结果回原件（`docs/decisions.md`「借本机 Word 和 Pages」）：原件和 Word 存的那份按部件、按「第几个顶层域」配对（归一化后的域代码一样才配），
//! 目录（TOC 域，跨段的域）整段换成 Word 写的段，别的域只换结果那几个 run；对不上、写法少见的不搬，列进 `skipped`。
//! 目录指向的书签原件里没有的：在原件对应的标题段里找一个现成的 `_Toc` 书签换名字，找不到就在那一段加一个。
//! 原件没有的样式（目录 1、超链接）照 Word 的补进原件的 styles.xml。别的部件、段落、run 逐字节不动。

use std::collections::{BTreeSet, HashMap, HashSet};

use serde::Serialize;

use super::check::{Expect, PartExpect};
use super::frag::{Cleaner, Styles};
use super::scan::{self, Field, Kind, MarkKind, Scan, norm, word_of};
use crate::document::Document;
use crate::patch::{Ids, Patch, Rels, splice};
use crate::{Error, NS_W, Result};

/// Word 不更新、也不搬的域（会弹框、会读别的文件或联网、引文插件的；超链接的结果就是链接的字，不用更新）
pub(crate) const NEVER: [&str; 18] = [
    "ASK",
    "HYPERLINK",
    "FILLIN",
    "ADDIN",
    "INCLUDETEXT",
    "INCLUDEPICTURE",
    "INCLUDE",
    "LINK",
    "DDE",
    "DDEAUTO",
    "DATABASE",
    "IMPORT",
    "AUTOTEXT",
    "AUTOTEXTLIST",
    "MACROBUTTON",
    "GOTOBUTTON",
    "PRINT",
    "EMBED",
];

/// 页眉页脚里每页不同的域：Word 存的只是某一页的样子，不搬（Word 显示时自己算）
pub(crate) const PER_PAGE: [&str; 5] = ["PAGE", "NUMPAGES", "SECTIONPAGES", "SECTION", "STYLEREF"];

/// 默认不搬的（一更新就变成今天的）
pub const VOLATILE: [&str; 6] = [
    "DATE",
    "TIME",
    "PRINTDATE",
    "SAVEDATE",
    "CREATEDATE",
    "EDITTIME",
];

/// 换掉的一个目录
#[derive(Clone, Debug, Serialize)]
pub struct TocChange {
    pub part: String,
    /// 原件里目录第一段的编号（正文；和 `word_read` 一样）
    pub para: Option<usize>,
    pub code: String,
    /// 换之前、之后各几段
    pub paras_before: usize,
    pub paras_after: usize,
    /// 换之后每一条（最多 60 条）
    pub entries: Vec<String>,
}

/// 搬了结果的一个域
#[derive(Clone, Debug, Serialize)]
pub struct FieldChange {
    pub part: String,
    pub para: Option<usize>,
    pub code: String,
    pub before: String,
    pub after: String,
}

/// 没搬的一处
#[derive(Clone, Debug, Serialize)]
pub struct Skipped {
    pub part: String,
    pub para: Option<usize>,
    pub code: String,
    pub why: String,
}

/// 搬的选项
#[derive(Clone, Debug)]
pub(crate) struct Opts {
    pub toc: bool,
    pub fields: bool,
    /// 不搬的域种类（大写）
    pub skip: Vec<String>,
}

#[derive(Debug, Default)]
pub(crate) struct Grafted {
    /// 新文件；什么都没搬是原件的字节
    pub bytes: Vec<u8>,
    pub tocs: Vec<TocChange>,
    pub fields: Vec<FieldChange>,
    pub skipped: Vec<Skipped>,
    /// 前后一样、不用搬的
    pub same: usize,
    /// 按 skip 没搬的
    pub kept: usize,
    /// 页眉页脚里每页不同、没搬的
    pub per_page: usize,
    /// 加进标题段的书签
    pub bookmarks: Vec<String>,
    /// 补进原件的样式（原件里的 id）
    pub styles: Vec<String>,
    pub expect: Expect,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Role {
    Main,
    Notes,
    HeaderFooter,
}

/// 原件和 Word 存的那份的部件一一对上：正文、脚注、尾注按关系，页眉页脚按「第几节、哪一种」
fn pairs(o: &Document, w: &Document) -> Vec<(String, String, Role)> {
    let mut out = vec![(
        o.main_part().to_string(),
        w.main_part().to_string(),
        Role::Main,
    )];
    let (ro, rw) = (Rels::of(o, o.main_part()), Rels::of(w, w.main_part()));
    for ty in ["footnotes", "endnotes"] {
        if let (Some(a), Some(b)) = (ro.by_type(ty), rw.by_type(ty)) {
            out.push((a.to_string(), b.to_string(), Role::Notes));
        }
    }
    let (ho, hw) = (head_foot(o, &ro), head_foot(w, &rw));
    for (key, a) in &ho {
        if let Some((_, b)) = hw.iter().find(|(k, _)| k == key) {
            out.push((a.clone(), b.clone(), Role::HeaderFooter));
        }
    }
    out
}

/// 每节的页眉页脚：((第几节, header/footer, 类型), 部件名)
fn head_foot(doc: &Document, rels: &Rels) -> Vec<((usize, String, String), String)> {
    let Some(src) = doc.package().get(doc.main_part()) else {
        return Vec::new();
    };
    let Ok(src) = std::str::from_utf8(src) else {
        return Vec::new();
    };
    let Ok(tree) = roxmltree::Document::parse(src) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for (i, s) in tree
        .descendants()
        .filter(|n| n.has_tag_name((NS_W, "sectPr")))
        .enumerate()
    {
        for r in s.children().filter(|c| c.is_element()) {
            let kind = r.tag_name().name();
            let kind = match kind {
                "headerReference" => "header",
                "footerReference" => "footer",
                _ => continue,
            };
            let ty = r.attribute((NS_W, "type")).unwrap_or("default").to_string();
            let id = r
                .attribute((crate::NS_R, "id"))
                .unwrap_or_default()
                .to_string();
            if let Some(part) = rels.by_id(&id)
                && seen.insert(part.to_string())
            {
                out.push(((i, kind.to_string(), ty), part.to_string()));
            }
        }
    }
    out
}

/// 顶层的域（不套在别的域里）
fn tops(s: &Scan) -> Vec<usize> {
    (0..s.fields.len())
        .filter(|&i| s.fields[i].parent.is_none())
        .collect()
}

/// 按归一化的域代码配对（最长公共子序列）
fn pair_fields(o: &[String], w: &[String]) -> Vec<(usize, usize)> {
    if o == w {
        return (0..o.len()).map(|i| (i, i)).collect();
    }
    lcs(o, w)
}

/// 两串的最长公共子序列（先去掉相同的头尾；中间太大就只配头尾）
fn lcs<T: PartialEq>(a: &[T], b: &[T]) -> Vec<(usize, usize)> {
    let mut head = 0;
    while head < a.len() && head < b.len() && a[head] == b[head] {
        head += 1;
    }
    let mut tail = 0;
    while tail < a.len() - head
        && tail < b.len() - head
        && a[a.len() - 1 - tail] == b[b.len() - 1 - tail]
    {
        tail += 1;
    }
    let mut out: Vec<(usize, usize)> = (0..head).map(|i| (i, i)).collect();
    let (ma, mb) = (&a[head..a.len() - tail], &b[head..b.len() - tail]);
    if !ma.is_empty() && !mb.is_empty() && ma.len().saturating_mul(mb.len()) <= 16_000_000 {
        let (n, m) = (ma.len(), mb.len());
        let mut dp = vec![0u32; (n + 1) * (m + 1)];
        for i in (0..n).rev() {
            for j in (0..m).rev() {
                dp[i * (m + 1) + j] = if ma[i] == mb[j] {
                    dp[(i + 1) * (m + 1) + j + 1] + 1
                } else {
                    dp[(i + 1) * (m + 1) + j].max(dp[i * (m + 1) + j + 1])
                };
            }
        }
        let (mut i, mut j) = (0, 0);
        while i < n && j < m {
            if ma[i] == mb[j] {
                out.push((head + i, head + j));
                i += 1;
                j += 1;
            } else if dp[(i + 1) * (m + 1) + j] >= dp[i * (m + 1) + j + 1] {
                i += 1;
            } else {
                j += 1;
            }
        }
    }
    out.extend((0..tail).map(|k| (a.len() - tail + k, b.len() - tail + k)));
    out
}

/// 跨段的域（目录这类）占的段：[第一段, 最后一段]
/// 一截 XML 里的分节属性（整个 `w:sectPr` 元素，按先后）
fn sects_in(src: &str, w: &str) -> Vec<String> {
    let open = format!("<{w}:sectPr");
    let close = format!("</{w}:sectPr>");
    let mut out = Vec::new();
    let mut at = 0;
    while let Some(i) = src[at..].find(&open).map(|i| at + i) {
        let after = src[i + open.len()..].chars().next();
        if !matches!(after, Some(' ' | '>' | '/' | '\t' | '\n' | '\r')) {
            at = i + open.len();
            continue;
        }
        let gt = i + src[i..].find('>').unwrap_or(src.len() - i);
        let end = if src[..gt].ends_with('/') {
            gt + 1
        } else {
            match src[gt..].find(&close) {
                Some(j) => gt + j + close.len(),
                None => break,
            }
        };
        out.push(src[i..end].to_string());
        at = end;
    }
    out
}

fn block_of(f: &Field) -> Option<(usize, usize)> {
    Some((f.begin_para()?, f.end_para()?))
}

fn is_block(f: &Field) -> bool {
    word_of(&f.code) == "TOC" || block_of(f).is_some_and(|(a, b)| a != b)
}

/// 段落编号（和 `word_read` 一样）：正文部件里所有 `w:p` 的先序，从 1 起
fn para_no(role: Role, p: Option<usize>) -> Option<usize> {
    (role == Role::Main).then_some(p.map(|p| p + 1)).flatten()
}

/// 做的事
struct Cx<'a> {
    opts: &'a Opts,
    styles: Styles,
    out: Grafted,
    /// 原件里全部书签名（小写）
    o_names: HashSet<String>,
    ids: Ids,
}

/// 搬：`base` 是原件（或转格式时 Word 没更新就存的那份），`word` 是 Word 更新后存的
pub(crate) fn graft(base: &Document, word: &Document, opts: &Opts) -> Result<Grafted> {
    let styles_o = Rels::of(base, base.main_part())
        .by_type("styles")
        .map(str::to_string);
    let styles_w = Rels::of(word, word.main_part())
        .by_type("styles")
        .map(str::to_string);
    let get = |d: &Document, n: &Option<String>| {
        n.as_ref()
            .and_then(|n| d.package().get(n))
            .and_then(|b| std::str::from_utf8(b).ok())
            .map(str::to_string)
    };
    let (so, sw) = (get(base, &styles_o), get(word, &styles_w));
    let mut cx = Cx {
        opts,
        styles: Styles::new(so.as_deref(), sw.as_deref()),
        out: Grafted::default(),
        o_names: HashSet::new(),
        ids: Ids::of(base.package()),
    };
    let parts = pairs(base, word);
    let mut scans: Vec<(Scan, Scan)> = Vec::new();
    for (a, b, _) in &parts {
        let src_o = base.package().get_str(a)?;
        let src_w = word.package().get_str(b)?;
        let so = scan::scan(&src_o).map_err(|e| e.in_part(a))?;
        let sw = scan::scan(&src_w).map_err(|e| e.in_part(b))?;
        for m in &so.marks {
            if m.kind == MarkKind::BookStart {
                cx.o_names.insert(m.name.to_lowercase());
            }
        }
        scans.push((so, sw));
    }
    let mut pkg = base.package().clone();
    for ((a, b, role), (so, sw)) in parts.iter().zip(&scans) {
        let src_o = base.package().get_str(a)?;
        let src_w = word.package().get_str(b)?;
        let patches = cx.part(*role, a, &src_o, so, &src_w, sw)?;
        if !patches.is_empty() {
            pkg.set(a, splice(&src_o, patches).into_bytes());
            cx.out.expect.changed.insert(a.clone());
        }
    }
    // 补样式：原件 styles.xml 的 </w:styles> 前面加上
    if !cx.styles.todo.is_empty()
        && let (Some(name), Some(src)) = (&styles_o, &so)
    {
        let (o_scan, w_scan) = (scan::scan(src)?, scan::scan(sw.as_deref().unwrap_or(""))?);
        let mut added = String::new();
        let mut done = 0;
        while done < cx.styles.todo.len() {
            let (wid, oid) = cx.styles.todo[done].clone();
            done += 1;
            let raw = cx.styles.raw(&wid).unwrap_or_default().to_string();
            let renames = HashMap::new();
            let mut cl = Cleaner {
                o: &o_scan,
                w: &w_scan,
                styles: &mut cx.styles,
                renames: &renames,
                sects: Vec::new(),
            };
            let x = cl
                .clean(&raw)
                .map_err(|why| Error::VerifyFailed(format!("补样式 {wid} → {oid}：{why}")))?;
            added.push_str(&x);
            cx.out.styles.push(oid);
        }
        let close = format!("</{}:styles>", o_scan.w);
        let at = src
            .rfind(&close)
            .ok_or_else(|| Error::damaged("styles.xml 没有结尾").in_part(name))?;
        let mut new = src.clone();
        new.insert_str(at, &added);
        pkg.set(name, new.into_bytes());
        cx.out.expect.styles = Some((name.clone(), at, added.len()));
    }
    cx.out.bytes = if cx.out.expect.changed.is_empty() && cx.out.expect.styles.is_none() {
        base.package().write()?
    } else {
        pkg.write()?
    };
    Ok(cx.out)
}

impl Cx<'_> {
    fn part(
        &mut self,
        role: Role,
        name: &str,
        src_o: &str,
        so: &Scan,
        src_w: &str,
        sw: &Scan,
    ) -> Result<Vec<Patch>> {
        let (to, tw) = (tops(so), tops(sw));
        let codes_o: Vec<String> = to.iter().map(|&i| norm(&so.fields[i].code)).collect();
        let codes_w: Vec<String> = tw.iter().map(|&i| norm(&sw.fields[i].code)).collect();
        let pairs = pair_fields(&codes_o, &codes_w);
        let mut paired: HashMap<usize, usize> = HashMap::new();
        for &(a, b) in &pairs {
            paired.insert(a, b);
        }
        // 段落对照（只有正文要：目录指向的标题）
        let blocks_o: Vec<(usize, usize)> = to
            .iter()
            .filter(|&&i| is_block(&so.fields[i]))
            .filter_map(|&i| block_of(&so.fields[i]))
            .collect();
        let blocks_w: Vec<(usize, usize)> = tw
            .iter()
            .filter(|&&i| is_block(&sw.fields[i]))
            .filter_map(|&i| block_of(&sw.fields[i]))
            .collect();
        let map = if role == Role::Main {
            map_paras(so, sw, &blocks_o, &blocks_w)
        } else {
            Vec::new()
        };
        let mut pe = PartExpect::default();
        let mut patches: Vec<Patch> = Vec::new();
        let mut covered: Vec<(usize, usize)> = Vec::new();
        let mut inserts: Vec<(usize, String)> = Vec::new();
        for (k, &oi) in to.iter().enumerate() {
            let f = &so.fields[oi];
            let word = word_of(&f.code);
            let code = norm(&f.code);
            let para = para_no(role, f.begin_para());
            if covered
                .iter()
                .any(|&(a, b)| f.begin_para().is_some_and(|p| a <= p && p <= b))
            {
                continue;
            }
            let toc = word == "TOC";
            if (toc && !self.opts.toc)
                || (!toc && !self.opts.fields)
                || NEVER.contains(&word.as_str())
            {
                continue;
            }
            if !toc && self.opts.skip.contains(&word) {
                self.out.kept += 1;
                continue;
            }
            if role == Role::HeaderFooter && PER_PAGE.contains(&word.as_str()) {
                self.out.per_page += 1;
                continue;
            }
            let skip = |why: &str| Skipped {
                part: name.to_string(),
                para,
                code: code.clone(),
                why: why.to_string(),
            };
            let Some(&wk) = paired.get(&k) else {
                self.out
                    .skipped
                    .push(skip("Word 存的文件里没对上这个域（域代码变了或没有了）"));
                continue;
            };
            let g = &sw.fields[tw[wk]];
            if is_block(f) || is_block(g) {
                match self.block(role, so, src_o, f, sw, src_w, g, &map, &mut inserts) {
                    Ok(None) => self.out.same += 1,
                    Ok(Some((patch, change, range))) => {
                        covered.push(range);
                        pe.blocks.push(k);
                        patches.push(patch);
                        if !f.copy {
                            self.out.tocs.push(TocChange {
                                part: name.to_string(),
                                para,
                                ..change
                            });
                        }
                    }
                    Err(why) => self.out.skipped.push(skip(&why)),
                }
                continue;
            }
            let (before, after) = (so.shown(f), sw.shown(g));
            if before == after {
                self.out.same += 1;
                continue;
            }
            match self.runs(so, src_o, f, sw, src_w, g) {
                Ok(patch) => {
                    patches.push(patch);
                    pe.results.push((k, after.clone()));
                    if !f.copy {
                        self.out.fields.push(FieldChange {
                            part: name.to_string(),
                            para,
                            code: code.clone(),
                            before,
                            after,
                        });
                    }
                }
                Err(why) => self.out.skipped.push(skip(&why)),
            }
        }
        // 标题段里补书签
        let mut seen = HashSet::new();
        for (p, bm) in inserts {
            if !seen.insert(bm.clone()) {
                continue;
            }
            let para = &so.paras[p];
            let id = self.ids.bookmark();
            let w = &so.w;
            let at_end = if para.close > para.start {
                para.close
            } else {
                para.end
            };
            patches.push(Patch {
                range: (para.content, para.content),
                text: format!(
                    "<{w}:bookmarkStart {w}:id=\"{id}\" {w}:name=\"{}\"/>",
                    crate::xml::escape_attr(&bm)
                ),
                seq: usize::MAX - 1,
            });
            patches.push(Patch {
                range: (at_end, at_end),
                text: format!("<{w}:bookmarkEnd {w}:id=\"{id}\"/>"),
                seq: usize::MAX,
            });
            self.out.bookmarks.push(bm.clone());
            pe.bookmarks.push(bm);
        }
        if !patches.is_empty() {
            self.out.expect.parts.insert(name.to_string(), pe);
        }
        Ok(patches)
    }

    /// 一个跨段的域（目录）：整段换成 Word 写的。前后一样交 None
    #[allow(clippy::too_many_arguments, clippy::type_complexity)]
    fn block(
        &mut self,
        role: Role,
        so: &Scan,
        src_o: &str,
        f: &Field,
        sw: &Scan,
        src_w: &str,
        g: &Field,
        map: &[Option<usize>],
        inserts: &mut Vec<(usize, String)>,
    ) -> std::result::Result<Option<(Patch, TocChange, (usize, usize))>, String> {
        let (Some((a, b)), Some((c, d))) = (block_of(f), block_of(g)) else {
            return Err("目录的开头或结尾不完整".into());
        };
        let (pa, pb, pc, pd) = (&so.paras[a], &so.paras[b], &sw.paras[c], &sw.paras[d]);
        if pa.parent != pb.parent || pc.parent != pd.parent || pa.nested || pc.nested {
            return Err("目录的段不在同一层（套在表格、文本框里）".into());
        }
        if f.end.is_none() || g.end.is_none() {
            return Err("目录没有结尾".into());
        }
        let (fe, ge) = (f.end.as_ref().unwrap(), g.end.as_ref().unwrap());
        // 目录前后、同一段里的字两边要一样
        let outside = |s: &Scan, p0: &scan::Para, p1: &scan::Para, begin: usize, end: usize| {
            (s.text_in(p0.start, begin), s.text_in(end, p1.end))
        };
        if outside(so, pa, pb, f.begin.at.0, fe.at.1) != outside(sw, pc, pd, g.begin.at.0, ge.at.1)
        {
            return Err("目录所在的段里，目录以外的字两边不一样".into());
        }
        // 原件的目录里夹着图片、文本框（多是模板的批注框）：Word 更新目录时会删掉，不搬
        let o_block = &src_o[pa.start..pb.end];
        if ["drawing", "pict", "object", "txbxContent"]
            .iter()
            .any(|t| o_block.contains(&format!("<{}:{t}", so.w)))
        {
            return Err("目录里夹着图片或文本框（Word 更新目录时会删掉）".into());
        }
        let old_text = so.text_in(pa.start, pb.end);
        let new_text = sw.text_in(pc.start, pd.end);
        if old_text == new_text {
            return Ok(None);
        }
        // 原件这一块里的书签这类标记：在第一个字前面的放回开头，最后一个字后面的放回结尾，夹在中间的不搬
        let (lead, tail) = marks_around(so, src_o, pa.start, pb.end)?;
        // Word 的目录指向的书签
        let mut renames: HashMap<String, String> = HashMap::new();
        let old_refs = refs_in(so, src_o, pa.start, pb.end);
        for r in refs_in(sw, src_w, pc.start, pd.end) {
            if self.o_names.contains(&r.to_lowercase()) || renames.contains_key(&r) {
                continue;
            }
            if role != Role::Main {
                return Err(format!("目录指向的书签「{r}」原件里没有"));
            }
            let Some(m) = sw
                .marks
                .iter()
                .find(|m| m.kind == MarkKind::BookStart && m.name == r)
            else {
                return Err(format!("目录指向的书签「{r}」两边都没有"));
            };
            let Some(po) = m.para.and_then(|p| map.get(p).copied().flatten()) else {
                return Err("目录指向的标题在原件里对不上".into());
            };
            // 原件那一段里现成的 _Toc 书签（先挑旧目录指着的）
            let here: Vec<&scan::Mark> = so
                .marks
                .iter()
                .filter(|m| m.kind == MarkKind::BookStart && m.para == Some(po))
                .filter(|m| m.name.starts_with("_Toc"))
                .collect();
            let pick = here
                .iter()
                .find(|m| old_refs.contains(&m.name))
                .or_else(|| here.first());
            match pick {
                Some(m) => {
                    renames.insert(r.clone(), m.name.clone());
                }
                None => {
                    inserts.push((po, r.clone()));
                    self.o_names.insert(r.to_lowercase());
                }
            }
        }
        let raw = &src_w[pc.start..pd.end];
        let mut cl = Cleaner {
            o: so,
            w: sw,
            styles: &mut self.styles,
            renames: &renames,
            sects: sects_in(&src_o[pa.start..pb.end], &so.w),
        };
        let mut x = cl.clean(raw)?;
        if !cl.sects.is_empty() {
            return Err("分节符两边对不上".into());
        }
        if !lead.is_empty() || !tail.is_empty() {
            x = put_marks(&x, so, &lead, &tail)?;
        }
        let entries: Vec<String> = (c..=d)
            .map(|p| {
                sw.text_in(sw.paras[p].start, sw.paras[p].end)
                    .replace('\t', " ")
            })
            .filter(|t| !t.trim().is_empty())
            .take(60)
            .collect();
        Ok(Some((
            Patch {
                range: (pa.start, pb.end),
                text: x,
                seq: f.begin.at.0,
            },
            TocChange {
                part: String::new(),
                para: None,
                code: norm(&f.code),
                paras_before: b - a + 1,
                paras_after: d - c + 1,
                entries,
            },
            (a, b),
        )))
    }

    /// 一段里的域：只换结果那几个 run
    fn runs(
        &mut self,
        so: &Scan,
        src_o: &str,
        f: &Field,
        sw: &Scan,
        src_w: &str,
        g: &Field,
    ) -> std::result::Result<Patch, String> {
        let ro = region(f)?;
        let rw = region(g)?;
        let (a, b) = match ro {
            Region::Range(a, b) => (a, b),
            Region::Closed(a, _) => (a, a),
        };
        if so.revs.iter().any(|&(s, e)| s < b && a < e) {
            return Err("原件里这个域的结果有修订".into());
        }
        // 结果里套着的域：两边的代码要一样
        let inner = |s: &Scan, a: usize, b: usize| -> Vec<String> {
            s.fields
                .iter()
                .filter(|x| a <= x.begin.at.0 && x.begin.at.0 < b)
                .map(|x| norm(&x.code))
                .collect()
        };
        let (wa, wb) = match rw {
            Region::Range(a, b) => (a, b),
            Region::Closed(a, _) => (a, a),
        };
        if inner(so, a, b) != inner(sw, wa, wb) {
            return Err("结果里套着的域两边不一样".into());
        }
        let (lead, tail) = marks_around(so, src_o, a, b)?;
        let renames = HashMap::new();
        let mut cl = Cleaner {
            o: so,
            w: sw,
            styles: &mut self.styles,
            renames: &renames,
            sects: Vec::new(),
        };
        let x = cl.clean(&src_w[wa..wb])?;
        let body = format!("{}{x}{}", lead.concat(), tail.concat());
        Ok(match ro {
            Region::Range(a, b) => Patch {
                range: (a, b),
                text: body,
                seq: a,
            },
            Region::Closed(s, e) => {
                let tag = src_o[s..e].trim_end_matches("/>").trim_end();
                Patch {
                    range: (s, e),
                    text: format!("{tag}>{body}</{}:fldSimple>", so.w),
                    seq: s,
                }
            }
        })
    }
}

enum Region {
    /// 结果那一截
    Range(usize, usize),
    /// 自闭合的 fldSimple（整个标签）
    Closed(usize, usize),
}

/// 一个域的结果在哪：复杂域要 separate、end 各自单独一个 run、在同一段同一层
fn region(f: &Field) -> std::result::Result<Region, String> {
    match &f.kind {
        Kind::Simple { open, close: None } => Ok(Region::Closed(open.0, open.1)),
        Kind::Simple {
            open,
            close: Some(c),
        } => Ok(Region::Range(open.1, c.0)),
        Kind::Complex => {
            let (Some(s), Some(e)) = (&f.sep, &f.end) else {
                return Err("域没有结果或没有结尾".into());
            };
            if !s.alone || !e.alone {
                return Err("域的结果写法少见（分隔符和字在同一个 run 里）".into());
            }
            if s.para != e.para || s.parent != e.parent || s.run.1 > e.run.0 {
                return Err("域的结果跨段或不在同一层".into());
            }
            Ok(Region::Range(s.run.1, e.run.0))
        }
    }
}

/// 一截里书签、批注范围这类标记：第一个字前面的、最后一个字后面的，夹在中间的报错
fn marks_around(
    s: &Scan,
    src: &str,
    from: usize,
    to: usize,
) -> std::result::Result<(Vec<String>, Vec<String>), String> {
    let first = s.first_text_at(from, to);
    let last = s.last_text_end(from, to);
    let (mut lead, mut tail) = (Vec::new(), Vec::new());
    let inside = |m: &&scan::Mark| from <= m.range.0 && m.range.1 <= to;
    // 书签的另一头
    let partner = |m: &scan::Mark| {
        let want = match m.kind {
            MarkKind::BookStart => MarkKind::BookEnd,
            MarkKind::BookEnd => MarkKind::BookStart,
            MarkKind::Other => return None,
        };
        s.marks.iter().find(|x| x.kind == want && x.id == m.id)
    };
    for m in s.marks.iter().filter(inside) {
        let raw = src[m.range.0..m.range.1].to_string();
        match (first, last) {
            (Some(f), _) if m.range.1 <= f => lead.push(raw),
            (_, Some(l)) if m.range.0 > l => tail.push(raw),
            (None, None) => lead.push(raw),
            _ => {
                // 夹在中间的书签：另一头在目录外面的，挪到靠那一头的边上；两头都在里面、中间没字的（空书签）放回开头
                let other = (m.kind != MarkKind::Other).then(|| partner(m)).flatten();
                match (m.kind, other) {
                    (MarkKind::BookStart, Some(o)) if o.range.0 >= to => tail.push(raw),
                    (MarkKind::BookEnd, Some(o)) if o.range.1 <= from => lead.push(raw),
                    (MarkKind::BookStart, Some(o))
                        if o.range.0 >= m.range.1 && s.text_in(m.range.1, o.range.0).is_empty() =>
                    {
                        lead.push(raw)
                    }
                    (MarkKind::BookEnd, Some(o))
                        if o.range.1 <= m.range.0 && s.text_in(o.range.1, m.range.0).is_empty() =>
                    {
                        lead.push(raw)
                    }
                    _ => {
                        return Err(match m.kind {
                            MarkKind::Other => "结果中间有批注范围或权限标记".into(),
                            _ => {
                                let name = other.map_or(m.name.as_str(), |o| o.name.as_str());
                                let name = if m.name.is_empty() { name } else { &m.name };
                                format!("目录那几段里有书签「{name}」跨在目录的字中间")
                            }
                        });
                    }
                }
            }
        }
    }
    Ok((lead, tail))
}

/// 一截里指向的书签：超链接的 anchor、PAGEREF / REF / HYPERLINK \l 的书签名
fn refs_in(s: &Scan, src: &str, from: usize, to: usize) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    let slice = &src[from..to];
    let needle = format!("{}:anchor=\"", s.w);
    let mut rest = slice;
    while let Some(i) = rest.find(&needle) {
        rest = &rest[i + needle.len()..];
        if let Some(e) = rest.find('"') {
            out.insert(crate::xml::unescape(&rest[..e]));
        }
    }
    for f in s
        .fields
        .iter()
        .filter(|f| from <= f.begin.at.0 && f.begin.at.0 < to)
    {
        let toks: Vec<&str> = f.code.split_whitespace().collect();
        match word_of(&f.code).as_str() {
            "PAGEREF" | "REF" | "NOTEREF" => {
                if let Some(t) = toks.get(1) {
                    out.insert(t.trim_matches('"').to_string());
                }
            }
            "HYPERLINK" => {
                if let Some(i) = toks.iter().position(|t| t.eq_ignore_ascii_case("\\l"))
                    && let Some(t) = toks.get(i + 1)
                {
                    out.insert(t.trim_matches('"').to_string());
                }
            }
            _ => {}
        }
    }
    out
}

/// 把原件的标记放进清理过的目录段：开头的放第一段内容最前面，结尾的放最后一段末尾
fn put_marks(
    x: &str,
    o: &Scan,
    lead: &[String],
    tail: &[String],
) -> std::result::Result<String, String> {
    let decls: String =
        o.ns.iter()
            .map(|(p, u)| {
                if p.is_empty() {
                    format!(" xmlns=\"{}\"", crate::xml::escape_attr(u))
                } else {
                    format!(" xmlns:{p}=\"{}\"", crate::xml::escape_attr(u))
                }
            })
            .collect();
    let head = format!("<x{decls}>");
    let wrapped = format!("{head}{x}</x>");
    let s = scan::scan(&wrapped).map_err(|_| "目录段读不出来".to_string())?;
    let top: Vec<&scan::Para> = s.paras.iter().filter(|p| !p.nested).collect();
    let (Some(first), Some(last)) = (top.first(), top.last()) else {
        return Err("目录段里没有段落".into());
    };
    let n = head.len();
    let mut out = x.to_string();
    let at_end = last.close.max(last.content) - n;
    out.insert_str(at_end, &tail.concat());
    out.insert_str(first.content - n, &lead.concat());
    Ok(out)
}

/// Word 那份的段 → 原件的段（跳过两边跨段域占的段，按去掉域结果的字对齐）
fn map_paras(
    so: &Scan,
    sw: &Scan,
    blocks_o: &[(usize, usize)],
    blocks_w: &[(usize, usize)],
) -> Vec<Option<usize>> {
    let inside = |p: usize, bs: &[(usize, usize)]| bs.iter().any(|&(a, b)| a <= p && p <= b);
    let (ko, kw) = (so.keys(), sw.keys());
    let lo: Vec<usize> = (0..so.paras.len())
        .filter(|&p| !inside(p, blocks_o))
        .collect();
    let lw: Vec<usize> = (0..sw.paras.len())
        .filter(|&p| !inside(p, blocks_w))
        .collect();
    let a: Vec<&String> = lo.iter().map(|&p| &ko[p]).collect();
    let b: Vec<&String> = lw.iter().map(|&p| &kw[p]).collect();
    let mut out = vec![None; sw.paras.len()];
    for (i, j) in lcs(&a, &b) {
        out[lw[j]] = Some(lo[i]);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lcs_pairs() {
        let a = ["a", "b", "c", "d"];
        let b = ["a", "x", "c", "d", "e"];
        assert_eq!(lcs(&a, &b), vec![(0, 0), (2, 2), (3, 3)]);
        assert_eq!(lcs::<&str>(&[], &["a"]), vec![]);
    }
}
