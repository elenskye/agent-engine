//! 改文字文件（`txt_edit`；`docs/design.md` §8，`docs/decisions.md`「txt_edit」）。
//!
//! 每处把原文里原样的一段 `old` 换成 `new`，在范围里要正好一处（或 `all`）；整批一起过，有一处不行就一处都不改。
//! 写回在 `write.rs`（按行重新编码，别的行原字节照搬），核对在 `verify.rs`（另一种办法，不用 `write.rs` 的东西）。

mod verify;
mod write;

use std::ops::Range;

use engine_core::encoding::{Encoding, Newline};
use engine_core::find::{Finder, Match, Query};
use serde::{Deserialize, Serialize};

use crate::error::clip;
use crate::markdown::Plain;
use crate::subtitles::{CueRows, cue_rows};
use crate::{Cancel, Document, Error, Format, Loc, Options, Span};

/// 能改的文件最大多少字节：50 MB（读是 200 MB；改要同时放原字节、解出的字、单元、新字节和核对的那份）。
pub const EDIT_MAX: u64 = 50 * 1024 * 1024;
/// 一批最多几处。
const MAX_EDITS: usize = 200;
/// `all` 一条最多换几处。
const MAX_ALL: usize = 1000;
/// 整批合计最多改几处。
const MAX_TOTAL: usize = 5000;
/// `old`、`new` 最多多少字。
const MAX_TEXT: usize = 100_000;
/// 结果里每处前后各留多少字。
const CONTEXT: usize = 20;

/// 一批改动（和 `txt_edit` 的参数同一个样子，能直接从参数反序列化）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct EditRequest {
    pub edits: Vec<TextEdit>,
    /// 只预览：照样生成、核对，不交字节。
    #[serde(default)]
    pub check_only: bool,
}

/// 一处改动：把原文里的 `old` 换成 `new`。范围 `lines`、`section`、`cues`、`time` 最多给一种（写法同 `txt_read`），
/// 另可以加 `key`（段落的稳定编号）；两样都写时要对得上（有重叠），只在重叠处找。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct TextEdit {
    pub old: String,
    pub new: String,
    /// `old` 出现几处就换几处；不写时要正好一处。
    #[serde(default)]
    pub all: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub lines: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub section: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cues: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
}

/// 起止行（从 1 起，含）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct LineSpan {
    pub first: u32,
    pub last: u32,
}

/// 改了的一处。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Changed {
    /// 第几处改动（从 1 起，请求里的顺序；`all` 换出来的几处同一个号）。
    pub edit: usize,
    /// 命中处在原文件里的位置。
    pub loc: Loc,
    /// 给模型的写法（`loc.label()`）。
    pub label: String,
    /// 原文件里的起止行。
    pub lines: LineSpan,
    /// 新文件里的起止行。
    pub new_lines: LineSpan,
    pub old: String,
    pub new: String,
    /// 原文里前后各 20 字。
    pub before: String,
    pub after: String,
}

/// 不行的原因。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize)]
#[serde(rename_all = "snake_case")]
#[non_exhaustive]
pub enum RejectKind {
    /// 原文里没有 `old`。
    NotFound,
    /// 不止一处，又没写 `all`。
    Ambiguous,
    /// 和别的一处重叠。
    Overlap,
    /// 新字在原编码里写不出。
    Unencodable,
    /// 要改的行原来的字编不回原样的字节。
    Unwritable,
    /// 范围不对。
    BadRange,
    /// `old` 空、太长，或有 NUL。
    BadText,
    /// 换的处数太多。
    TooMany,
}

/// 不行的一处。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Rejected {
    /// 第几处改动（从 1 起）。
    pub edit: usize,
    pub kind: RejectKind,
    /// 能定位的给位置。
    #[serde(skip_serializing_if = "Option::is_none")]
    pub loc: Option<Loc>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub label: Option<String>,
    /// 一句中文：在哪、为什么、下一步。
    pub why: String,
}

/// 改的结果。有 `rejected` 时一处都没改，`changes` 是空的、没有 `bytes`。
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Edited {
    /// 新文件的字节：整批通过、有改动、不是预览时才有。
    #[serde(skip)]
    pub bytes: Option<Vec<u8>>,
    pub format: Format,
    /// 写回用的编码（就是原来的）。
    pub encoding: Encoding,
    /// 原文的换行。
    pub newline: Option<Newline>,
    /// 每处一条，按原文顺序。
    pub changes: Vec<Changed>,
    pub rejected: Vec<Rejected>,
    pub warnings: Vec<String>,
}

/// 找到的一处：解出的文字里的字节区间和新字（换行已统一成 `\n`）。写和核对都用它。
#[derive(Debug, Clone)]
pub(crate) struct Hit {
    pub edit: usize,
    pub range: Range<usize>,
    pub new: String,
}

/// 解出的文字的行：每行开头的字节位置。
pub(crate) struct LineIndex {
    starts: Vec<usize>,
    len: usize,
}

impl LineIndex {
    pub(crate) fn new(text: &str) -> Self {
        let starts = std::iter::once(0)
            .chain(text.match_indices('\n').map(|(i, _)| i + 1))
            .collect();
        Self {
            starts,
            len: text.len(),
        }
    }

    /// 一共几段 `split('\n')`（文末有换行时最后一段是空的）。
    pub(crate) fn count(&self) -> usize {
        self.starts.len()
    }

    /// 字节位置在第几行（从 0 起）。
    pub(crate) fn line_of(&self, pos: usize) -> usize {
        self.starts.partition_point(|&s| s <= pos) - 1
    }

    pub(crate) fn start(&self, line: usize) -> usize {
        self.starts[line]
    }

    /// 这一行内容的末尾（不含换行）。
    pub(crate) fn end(&self, line: usize) -> usize {
        self.starts.get(line + 1).map_or(self.len, |s| s - 1)
    }
}

/// 改一份文件：`bytes` 是原文件，`name` 用来认格式，`opts.encoding` 同读。
///
/// 整批通过时 `Edited::bytes` 是新文件；有一处不行就交回 `rejected`、不交字节。文件本身改不了（EPUB、RTF、HZ 编码、
/// 别的引擎的格式、太大、二进制）报 `Err`。
pub fn edit(
    bytes: &[u8],
    name: Option<&str>,
    req: &EditRequest,
    opts: &Options,
) -> Result<Edited, Error> {
    let limit = EDIT_MAX.min(opts.max_bytes);
    if bytes.len() as u64 > limit {
        return Err(Error::TooLarge { limit });
    }
    if req.edits.len() > MAX_EDITS {
        return Err(Error::BadQuery(format!(
            "一批最多改 {MAX_EDITS} 处，这次有 {} 处，分几批交。",
            req.edits.len()
        )));
    }
    let format = crate::detect(name, bytes)?;
    if matches!(format, Format::Epub | Format::Rtf) {
        return Err(Error::ReadOnlyFormat(format));
    }
    opts.cancel.check()?;
    let decoded = crate::decode(bytes, opts.encoding.as_deref())?;
    let codec = write::Codec::new(&decoded.encoding, bytes)?;
    let doc = crate::from_bytes(bytes, name, opts)?;
    let text = decoded.text.as_str();
    let index = LineIndex::new(text);
    let cues = if format == Format::Subtitles {
        cue_rows(text)
    } else {
        vec![]
    };
    let mut warnings = vec![];
    if decoded.encoding.guessed() {
        warnings.push(format!(
            "编码 {} 是猜的，读出来不是乱码才对。",
            decoded.encoding.name
        ));
    }
    let mut out = Edited {
        bytes: None,
        format,
        encoding: decoded.encoding.clone(),
        newline: decoded.newline,
        changes: vec![],
        rejected: vec![],
        warnings: vec![],
    };
    let ctx = Ctx {
        doc: &doc,
        text,
        index: &index,
        cues: &cues,
        cancel: &opts.cancel,
    };
    let mut hits = vec![];
    for (k, e) in req.edits.iter().enumerate() {
        opts.cancel.check()?;
        match ctx.resolve(k + 1, e, &mut warnings)? {
            Ok(found) => hits.extend(found),
            Err(r) => out.rejected.push(r),
        }
    }
    if hits.len() > MAX_TOTAL {
        out.rejected.push(Rejected {
            edit: hits[MAX_TOTAL].edit,
            kind: RejectKind::TooMany,
            loc: None,
            label: None,
            why: format!(
                "整批一共要改 {} 处，最多 {MAX_TOTAL} 处；分几批交",
                hits.len()
            ),
        });
    }
    hits.sort_by_key(|h| (h.range.start, h.range.end));
    ctx.overlaps(&hits, &mut out.rejected);
    if !out.rejected.is_empty() {
        // 写不出的字也一起报，省得改好一处又被下一处拦
        for p in write::unencodable(&codec, text, &hits) {
            out.rejected.push(ctx.rejected(p));
        }
    } else if !hits.is_empty() {
        match write::splice(bytes, text, &index, &codec, &hits, &opts.cancel)? {
            Ok(new) => {
                verify::check_front(&doc, text, &req.edits, &hits)?;
                warnings.extend(verify::check(bytes, &new, &decoded, &hits, name, opts)?);
                out.changes = ctx.changes(&hits);
                if !req.check_only {
                    out.bytes = Some(new);
                }
            }
            Err(problems) => {
                for p in problems {
                    out.rejected.push(ctx.rejected(p));
                }
            }
        }
    }
    out.rejected.sort_by_key(|r| r.edit);
    out.rejected
        .dedup_by(|a, b| a.edit == b.edit && a.kind == b.kind && a.why == b.why);
    out.warnings = warnings;
    Ok(out)
}

/// 写的时候发现的问题：哪一处、哪一段（解出的文字里）、什么种类、为什么。
pub(crate) struct Problem {
    pub edit: usize,
    pub range: Range<usize>,
    pub kind: RejectKind,
    pub why: String,
}

struct Ctx<'a> {
    doc: &'a Document,
    text: &'a str,
    index: &'a LineIndex,
    cues: &'a [CueRows],
    cancel: &'a Cancel,
}

impl Ctx<'_> {
    /// 一处改动 → 找到的几处；不行的交 `Rejected`。
    fn resolve(
        &self,
        edit: usize,
        e: &TextEdit,
        warnings: &mut Vec<String>,
    ) -> Result<Result<Vec<Hit>, Rejected>, Error> {
        let reject = |kind, why: String| {
            Ok(Err(Rejected {
                edit,
                kind,
                loc: None,
                label: None,
                why,
            }))
        };
        let old = unify(&e.old);
        let new = unify(&e.new);
        if old.is_empty() {
            return reject(
                RejectKind::BadText,
                "old 是空的；要加字，把旁边的几个字一起写进 old 和 new".into(),
            );
        }
        if old.contains('\0') || new.contains('\0') {
            return reject(
                RejectKind::BadText,
                "old 或 new 里有 NUL 字符，文字文件里不能有".into(),
            );
        }
        if new.contains('\u{FFFD}') {
            return reject(
                RejectKind::BadText,
                "new 里有替换符「\u{FFFD}」（U+FFFD）：它是读不出的字节显示成的记号，写不回原来的字节；换成要写的字".into(),
            );
        }
        if old.chars().count() > MAX_TEXT || new.chars().count() > MAX_TEXT {
            return reject(
                RejectKind::BadText,
                format!("old、new 各最多 {MAX_TEXT} 字；拆成几处改"),
            );
        }
        let scope = match self.scope(e).and_then(|s| self.keyed(e, s)) {
            Ok(s) => s,
            Err(why) => return reject(RejectKind::BadRange, why),
        };
        if old == new {
            warnings.push(format!("第 {edit} 处新旧一样，没改。"));
            return Ok(Ok(vec![]));
        }
        let whole = 0..self.text.len();
        let ranges: &[Range<usize>] = scope.as_deref().unwrap_or(std::slice::from_ref(&whole));
        let mut found = vec![];
        for r in ranges {
            for (at, _) in self.text[r.clone()].match_indices(old.as_str()) {
                if found.len() % 256 == 0 {
                    self.cancel.check()?;
                }
                let start = r.start + at;
                found.push(start..start + old.len());
            }
        }
        match found.len() {
            0 => reject(RejectKind::NotFound, self.not_found(&old, e)?),
            n if n > 1 && !e.all => {
                let mut lines: Vec<u32> = found
                    .iter()
                    .map(|r| self.index.line_of(r.start) as u32 + 1)
                    .collect();
                lines.dedup();
                let shown: Vec<String> = lines.iter().take(10).map(u32::to_string).collect();
                let more = if lines.len() > 10 { "……" } else { "" };
                reject(
                    RejectKind::Ambiguous,
                    format!(
                        "原文里有 {n} 处（第 {}{more} 行）；加 lines 缩小范围、多带几个字，或写 all: true",
                        shown.join("、")
                    ),
                )
            }
            n if n > MAX_ALL => reject(
                RejectKind::TooMany,
                format!("要换 {n} 处，all 一次最多 {MAX_ALL} 处；用 lines 分几批"),
            ),
            _ => Ok(Ok(found
                .into_iter()
                .map(|range| Hit {
                    edit,
                    range,
                    new: new.clone(),
                })
                .collect())),
        }
    }

    /// `key` 指的那一段：单元（front matter 另算一段）和它在解出的文字里的区间。
    fn unit_of(&self, key: &str) -> Option<(Option<usize>, Range<usize>)> {
        let lines = |first: u32, last: u32| {
            let last = (last as usize).min(self.index.count());
            let end = if last < self.index.count() {
                self.index.start(last)
            } else {
                self.text.len()
            };
            self.index.start(first as usize - 1)..end
        };
        if let Some(front) = crate::markdown::front_unit(self.doc)
            && front.key == key
            && let Loc::Lines { first, last } = front.loc
        {
            return Some((None, lines(first, last)));
        }
        let i = self.doc.units.iter().position(|u| u.key == key)?;
        let unit = &self.doc.units[i];
        let first = match unit.loc {
            Loc::Cue { index, .. } => {
                let c = self.cues.iter().find(|c| c.index == index)?;
                return Some((Some(i), lines(c.first, c.last)));
            }
            Loc::Lines { first, .. } | Loc::Section { first, .. } => first,
            Loc::Epub { .. } => return None,
        };
        // 一行切成几块的：从这一行里前面几块后头找起
        let on_line = |u: &crate::Unit| matches!(u.loc, Loc::Lines { first: f, .. } | Loc::Section { first: f, .. } if f == first);
        let mut from = self.index.start(first as usize - 1);
        for before in self.doc.units[..i]
            .iter()
            .rev()
            .take_while(|u| on_line(u))
            .collect::<Vec<_>>()
            .into_iter()
            .rev()
        {
            from += self.text[from..].find(&before.text)? + before.text.len();
        }
        let start = from + self.text[from..].find(&unit.text)?;
        let end = start + unit.text.len();
        // 这一段的末行连着行尾，删整段时写得出
        Some((
            Some(i),
            start..end + usize::from(self.text[end..].starts_with('\n')),
        ))
    }

    /// 写了 `key` 时把范围收到那一段里；和别的范围没有重叠报对不上。
    fn keyed(
        &self,
        e: &TextEdit,
        scope: Option<Vec<Range<usize>>>,
    ) -> Result<Option<Vec<Range<usize>>>, String> {
        let Some(key) = given_key(e) else {
            return Ok(scope);
        };
        let Some((_, unit)) = self.unit_of(key) else {
            return Err(format!(
                "没有 key 是「{}」的段：文件改过、那一段自己的字变了编号就变；用 txt_find 或 txt_read 重新取，或改用 lines",
                clip(key, 24)
            ));
        };
        let Some(scope) = scope else {
            return Ok(Some(vec![unit]));
        };
        let both: Vec<Range<usize>> = scope
            .iter()
            .map(|r| r.start.max(unit.start)..r.end.min(unit.end))
            .filter(|r| r.start < r.end)
            .collect();
        if both.is_empty() {
            let (a, b) = self.lines_of(&unit);
            return Err(format!(
                "key 指的段在{}，和另给的范围对不上；去掉一个，或改成一致",
                crate::loc::lines(a, b)
            ));
        }
        Ok(Some(both))
    }

    /// 范围 → 解出的文字里的几段字节区间；`None` 是整份。
    fn scope(&self, e: &TextEdit) -> Result<Option<Vec<Range<usize>>>, String> {
        let given: Vec<(&str, &str)> = [
            ("lines", &e.lines),
            ("section", &e.section),
            ("cues", &e.cues),
            ("time", &e.time),
        ]
        .into_iter()
        .filter_map(|(k, v)| {
            v.as_deref()
                .map(str::trim)
                .filter(|v| !v.is_empty())
                .map(|v| (k, v))
        })
        .collect();
        if given.len() > 1 {
            return Err("范围只能给一种：lines、section、cues、time 选一个".into());
        }
        let Some(&(key, value)) = given.first() else {
            return Ok(None);
        };
        let why = |e: Error| match e {
            Error::BadRange(s) => s,
            other => other.to_string(),
        };
        let span = match key {
            "lines" => Span::lines(value),
            "section" => Ok(Span::section(value)),
            "cues" => Span::cues(value),
            _ => Span::time(value),
        }
        .map_err(why)?;
        // 按行的范围自己核对行号（全是空行也能指）；字幕、行号超出的照读的说明报
        let units = match &span {
            Span::Lines { first, .. }
                if self.doc.format != Format::Subtitles && *first <= self.doc.meta.lines =>
            {
                0..0
            }
            _ => self.doc.select_span(&span).map_err(why)?,
        };
        // 这几行连着各自的行尾（最后一行有行尾也算进去），删一整行、改空行都指得到
        let lines = |first: u32, last: u32| {
            let last = (last as usize).min(self.index.count());
            let end = if last < self.index.count() {
                self.index.start(last)
            } else {
                self.text.len()
            };
            self.index.start(first as usize - 1)..end
        };
        Ok(Some(match &span {
            Span::Lines { first, last } => vec![lines(*first, *last)],
            Span::Cues { first, last } => self
                .cues
                .iter()
                .filter(|c| c.index >= *first && c.index <= *last)
                .map(|c| lines(c.first, c.last))
                .collect(),
            Span::Time { start_ms, end_ms } => self
                .cues
                .iter()
                .filter(|c| crate::subtitles::overlaps(c.start_ms, c.end_ms, *start_ms, *end_ms))
                .map(|c| lines(c.first, c.last))
                .collect(),
            _ => {
                let span_of = |i: usize| match &self.doc.units[i].loc {
                    Loc::Lines { first, last } | Loc::Section { first, last, .. } => {
                        Some((*first, *last))
                    }
                    _ => None,
                };
                let first = units.clone().find_map(span_of);
                let last = units.clone().rev().find_map(span_of);
                match first.zip(last) {
                    Some(((a, _), (_, b))) => vec![lines(a, b)],
                    None => return Err("这一节没有行号，用 lines".into()),
                }
            }
        }))
    }

    /// 没找到时的说明：按归一化找一遍，找到了把那里的原文附上。
    fn not_found(&self, old: &str, e: &TextEdit) -> Result<String, Error> {
        let span = match (&e.lines, &e.section, &e.cues, &e.time) {
            (Some(v), ..) => Span::lines(v).ok(),
            (_, Some(v), ..) => Some(Span::section(v)),
            (_, _, Some(v), _) => Span::cues(v).ok(),
            (_, _, _, Some(v)) => Span::time(v).ok(),
            _ => None,
        };
        // 写了 key 的只在那一段里找相近的写法
        let units = match given_key(e) {
            Some(key) => match self.unit_of(key) {
                Some((Some(i), _)) => vec![(i, self.doc.units[i].text.as_str(), 0)],
                _ => vec![],
            },
            None => self.doc.scoped(span.as_ref()).unwrap_or_default(),
        };
        let mut finder: Finder<(usize, Range<usize>)> = Finder::new(&Query::new(old));
        for (n, (i, text, offset)) in units.into_iter().enumerate() {
            if n % 256 == 0 {
                self.cancel.check()?;
            }
            let unit = &self.doc.units[i];
            if self.doc.format == Format::Markdown && offset == 0 && text.len() == unit.text.len() {
                let plain = Plain::of(unit);
                finder.scan(&plain.text, unit.source, |r| (i, plain.raw(r, text)));
            } else {
                finder.scan(text, unit.source, |r| (i, r.start + offset..r.end + offset));
            }
        }
        let found = finder.finish();
        let near = found
            .hits
            .iter()
            .find(|h| h.how == Match::Phrase)
            .map(|h| &h.location);
        Ok(match near {
            Some((i, _)) if self.doc.format == Format::Subtitles => format!(
                "原文里没有这段字；{} 去掉格式标记后有，原文那里夹着 <i> 这类标记：old 要照原文带上标记，或缩短到不含标记的一段",
                self.doc.units[*i].loc.label()
            ),
            Some((i, r)) => {
                let unit = &self.doc.units[*i];
                let r = if self.doc.format == Format::Markdown {
                    widen(&unit.text, r.clone())
                } else {
                    r.clone()
                };
                format!(
                    "原文里没有这段字；{}有写法不同的「{}」（记号、简繁、全半角或空白不同），照它原样抄进 old",
                    unit.locate(r.clone()).label(),
                    clip(&unit.text[r], 200)
                )
            }
            None => "原文里没有这段字；先用 txt_find 找到在哪，再照 txt_read 读出的原文原样抄（标点、空格、全半角都要一样）".into(),
        })
    }

    fn rejected(&self, p: Problem) -> Rejected {
        let loc = self.loc_of(&p.range);
        Rejected {
            edit: p.edit,
            kind: p.kind,
            label: Some(loc.label()),
            loc: Some(loc),
            why: p.why,
        }
    }

    /// 两两重叠的几处都拒绝（挨着不算）。`hits` 已按起点排好。
    fn overlaps(&self, hits: &[Hit], rejected: &mut Vec<Rejected>) {
        let mut widest: Option<&Hit> = None;
        for h in hits {
            if let Some(w) = widest
                && h.range.start < w.range.end
            {
                let loc = self.loc_of(&h.range);
                for (a, b) in [(h, w), (w, h)] {
                    rejected.push(Rejected {
                        edit: a.edit,
                        kind: RejectKind::Overlap,
                        label: Some(loc.label()),
                        loc: Some(loc.clone()),
                        why: if a.edit == b.edit {
                            "换出来的几处互相重叠".into()
                        } else {
                            format!(
                                "和第 {} 处重叠（{}）；合成一处改，或让 old 不重叠",
                                b.edit,
                                loc.label()
                            )
                        },
                    });
                }
            }
            if widest.is_none_or(|w| h.range.end > w.range.end) {
                widest = Some(h);
            }
        }
    }

    /// 解出的文字里一段在原文件里的位置：照所在的行找单元（字幕找那一条），落在单元之外的用行号。
    fn loc_of(&self, range: &Range<usize>) -> Loc {
        let (a, b) = self.lines_of(range);
        if self.doc.format == Format::Subtitles {
            return self
                .cues
                .iter()
                .find(|c| c.first <= a && a <= c.last)
                .map_or(Loc::Lines { first: a, last: b }, |c| Loc::Cue {
                    index: c.index,
                    start_ms: c.start_ms,
                    end_ms: c.end_ms,
                });
        }
        let span_of = |u: &crate::Unit| match &u.loc {
            Loc::Lines { first, last } | Loc::Section { first, last, .. } => Some((*first, *last)),
            _ => None,
        };
        let on: Vec<&crate::Unit> = self
            .doc
            .units
            .iter()
            .filter(|u| span_of(u).is_some_and(|(f, l)| f <= a && a <= l))
            .collect();
        // 一行切成几块的（长行）：按这一行里的字节位置挑
        let column = range.start - self.index.start(a as usize - 1);
        let mut at = 0;
        let unit = on
            .iter()
            .find(|u| {
                at += u.text.len();
                span_of(u) != Some((a, a)) || column < at
            })
            .or(on.last());
        match unit.map(|u| &u.loc) {
            Some(Loc::Section {
                path, paragraph, ..
            }) => Loc::Section {
                path: path.clone(),
                paragraph: *paragraph,
                first: a,
                last: b,
            },
            _ => Loc::Lines { first: a, last: b },
        }
    }

    /// 一段的起止行（从 1 起）：以换行结尾的不算下一行。
    fn lines_of(&self, range: &Range<usize>) -> (u32, u32) {
        let a = self.index.line_of(range.start);
        let b = if range.end > range.start {
            self.index.line_of(range.end - 1)
        } else {
            a
        };
        (a as u32 + 1, b as u32 + 1)
    }

    /// 结果里的每一处：原文、新文件的行，前后文。`hits` 已按起点排好。
    fn changes(&self, hits: &[Hit]) -> Vec<Changed> {
        let mut delta: i64 = 0;
        hits.iter()
            .map(|h| {
                let (a, b) = self.lines_of(&h.range);
                let old = &self.text[h.range.clone()];
                let first = (a as i64 + delta) as u32;
                let body = h.new.strip_suffix('\n').unwrap_or(&h.new);
                let last = first + body.matches('\n').count() as u32;
                delta += h.new.matches('\n').count() as i64 - old.matches('\n').count() as i64;
                let loc = self.loc_of(&h.range);
                Changed {
                    edit: h.edit,
                    label: loc.label(),
                    loc,
                    lines: LineSpan { first: a, last: b },
                    new_lines: LineSpan { first, last },
                    old: old.to_string(),
                    new: h.new.clone(),
                    before: tail(&self.text[..h.range.start], CONTEXT),
                    after: self.text[h.range.end..].chars().take(CONTEXT).collect(),
                }
            })
            .collect()
    }
}

/// Markdown 里命中处两头紧挨着的行内标记（`*`、`_`、`` ` ``、`~`）一起带上，照抄时不会只抄半个记号。
fn widen(text: &str, mut r: Range<usize>) -> Range<usize> {
    let mark = |c: char| matches!(c, '*' | '_' | '`' | '~');
    while let Some(c) = text[r.end..].chars().next().filter(|c| mark(*c)) {
        r.end += c.len_utf8();
    }
    while let Some(c) = text[..r.start].chars().next_back().filter(|c| mark(*c)) {
        r.start -= c.len_utf8();
    }
    r
}

fn given_key(e: &TextEdit) -> Option<&str> {
    e.key.as_deref().map(str::trim).filter(|k| !k.is_empty())
}

/// 换行统一成 `\n`（和解出的文字一样）。
fn unify(s: &str) -> String {
    s.replace("\r\n", "\n").replace('\r', "\n")
}

/// 末尾 `n` 个字。
fn tail(s: &str, n: usize) -> String {
    let start = s
        .char_indices()
        .rev()
        .nth(n.saturating_sub(1))
        .map_or(0, |(i, _)| i);
    if n == 0 {
        String::new()
    } else {
        s[start..].to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(name: &str, bytes: &[u8], edits: Vec<TextEdit>) -> Edited {
        edit(
            bytes,
            Some(name),
            &EditRequest {
                edits,
                check_only: false,
            },
            &Options::default(),
        )
        .unwrap()
    }

    fn change(old: &str, new: &str) -> TextEdit {
        TextEdit {
            old: old.into(),
            new: new.into(),
            ..TextEdit::default()
        }
    }

    #[test]
    fn line_index() {
        let i = LineIndex::new("ab\ncd\n");
        assert_eq!(i.count(), 3);
        assert_eq!(
            (i.line_of(0), i.line_of(2), i.line_of(3), i.line_of(6)),
            (0, 0, 1, 2)
        );
        assert_eq!((i.start(1), i.end(1), i.end(2)), (3, 5, 6));
    }

    #[test]
    fn tail_takes_chars() {
        assert_eq!(tail("一二三四", 2), "三四");
        assert_eq!(tail("一", 5), "一");
        assert_eq!(tail("abc", 0), "");
    }

    #[test]
    fn utf8_changes_one_line_only() {
        let r = run(
            "a.txt",
            "一\n二三\n四\n".as_bytes(),
            vec![change("二", "贰")],
        );
        assert_eq!(r.bytes.unwrap(), "一\n贰三\n四\n".as_bytes());
        assert_eq!(r.changes[0].label, "第 2 行");
        assert_eq!(
            (r.changes[0].before.as_str(), r.changes[0].after.as_str()),
            ("一\n", "三\n四\n")
        );
    }

    #[test]
    fn empty_old_and_same_text() {
        let r = run("a.txt", b"abc", vec![change("", "x")]);
        assert_eq!(r.rejected[0].kind, RejectKind::BadText);
        let r = run("a.txt", b"abc", vec![change("b", "b")]);
        assert!(r.rejected.is_empty() && r.changes.is_empty() && r.bytes.is_none());
        assert!(r.warnings[0].contains("新旧一样"));
    }

    #[test]
    fn new_lines_follow_earlier_changes() {
        let r = run(
            "a.txt",
            b"a\nb\nc\nd\n",
            vec![change("a", "a1\na2\na3"), change("c\nd", "cd")],
        );
        let spans: Vec<(u32, u32, u32, u32)> = r
            .changes
            .iter()
            .map(|c| {
                (
                    c.lines.first,
                    c.lines.last,
                    c.new_lines.first,
                    c.new_lines.last,
                )
            })
            .collect();
        assert_eq!(spans, [(1, 1, 1, 3), (3, 4, 5, 5)]);
        assert_eq!(r.bytes.unwrap(), b"a1\na2\na3\nb\ncd\n");
    }
}
