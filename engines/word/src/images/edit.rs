//! 改图片：换（`replace`）、插（`insert`）、删（`delete`）。`word_image` 的实现，规矩见 `docs/decisions.md`「表格、图片、题注」。
//!
//! - **定位**：图片用 `index`（`word_outline` 列的全文第几张），插图用段落编号 + 开头几个字；都按改之前的文档算。
//! - **新图**：经 `incoming::prepare` 转成 PNG、JPEG、GIF（已转正）；是 SVG 的再加一个矢量部件，两条关系。
//! - **写法**：照原文改几处字节（`patch::Batch`）：换图只动框的大小、`a:blip`（新关系、新部件）、裁剪、替代文字；插图在
//!   那一段后面加一段（嵌入式、居中、首行不缩进、单倍行距，样式用文档里的「图」，没有就正文），图题用 `caption::build`；
//!   删图去掉那个 run，段里只剩它就删整段，紧跟的图题一起删。没改的部件、字节原样。
//! - **新东西**：媒体部件名不撞（`word/media/imageN.ext`），关系 id 不撞，`docPr id` 和包里所有 `docPr`、`cNvPr` 不撞；
//!   换下来的旧部件（位图、矢量都算）没人用了就删（`patch::prune_media`），共用的只换这一处。
//! - **核对**：`patch::verify_change`（段、部件、元素个数），再走 `check`（读回列表、媒体字节、关系、内容类型）。

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;
use std::rc::Rc;

use engine_core::Cancel;
use engine_image::office::Prepared;
use engine_image::sniff::Format;
use roxmltree::Node;
use serde::{Deserialize, Serialize};

use super::{
    EMU_PER_CM, Image, NS_MC, NS_PIC, NS_WP, Spot, blip_of, caption_text, frame_of, incoming,
    is_el, list_with, svg_rid,
};
use crate::document::Document;
use crate::dom::qname;
use crate::edit::In;
use crate::focus::{self, ContainerShift, place_of};
use crate::outline;
use crate::patch::{self, Batch, Expect, Refused, Shift};
use crate::place::Place;
use crate::read::{Container, HeaderKind, Para, Reading};
use crate::verify;
use crate::xml::escape_attr;
use crate::{Error, NS_A, NS_M, NS_R, NS_V, NS_W, Result};

/// 一次最多几处
pub const MAX_OPS: usize = 100;
/// 新图最大多少字节
pub const MAX_SRC: usize = 50 * 1024 * 1024;
/// 替代文字、图题最长几个字
pub const MAX_ALT: usize = 1000;
pub const MAX_CAPTION: usize = 300;

/// 1 twip 是多少 EMU
const EMU_PER_TWIP: f64 = 635.0;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum OpKind {
    Replace,
    Insert,
    Delete,
}

impl OpKind {
    pub fn name(self) -> &'static str {
        match self {
            OpKind::Replace => "replace",
            OpKind::Insert => "insert",
            OpKind::Delete => "delete",
        }
    }
}

/// 换图时新图怎么放
#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Fit {
    /// 放进原来的框里，保持新图的比例
    #[default]
    Box,
    /// 宽照 `width_cm`，高按比例
    Width,
    /// 按新图的 DPI 原大，宽过版心缩到版心宽
    Original,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Float {
    pub wrap: String,
    pub x_from: String,
    pub x_cm: f64,
    pub y_from: String,
    pub y_cm: f64,
}

/// `word_image` 的一处改动
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ImageOp {
    pub op: Option<OpKind>,
    /// replace、delete：`word_outline` 列的「图片 N」的 N（参数名 `image`）
    #[serde(default, rename = "image")]
    pub index: Option<usize>,
    /// replace、delete：这张图的图题开头几个字（没有图题的写图片的替代文字开头），对不上不改
    #[serde(default)]
    pub was: Option<String>,
    /// replace、insert：新图（App 交来的文件；`apply` 的 `media` 里按它取字节）
    #[serde(default)]
    pub src: Option<String>,
    #[serde(default)]
    pub fit: Option<Fit>,
    #[serde(default)]
    pub width_cm: Option<f64>,
    #[serde(default)]
    pub alt: Option<String>,
    /// insert：在哪个容器（`word_edit` 的那几个）；文本框里的段照所在容器的编号
    #[serde(default, rename = "in")]
    pub place: In,
    #[serde(default)]
    pub note: Option<usize>,
    #[serde(default)]
    pub id: Option<i64>,
    #[serde(default)]
    pub section: Option<usize>,
    #[serde(default)]
    pub kind: Option<HeaderKind>,
    /// insert：插在第几段后面
    #[serde(default)]
    pub para: Option<usize>,
    #[serde(default)]
    pub starts_with: Option<String>,
    /// insert：图题（放图下面）
    #[serde(default)]
    pub caption: Option<String>,
    #[serde(default)]
    pub caption_style: Option<String>,
    pub float: Option<Float>,
    /// delete：紧跟的图题一起删（默认是）
    #[serde(default)]
    pub with_caption: Option<bool>,
}

/// 照做了的一处
#[derive(Clone, Debug, PartialEq, Serialize)]
pub struct ImageDone {
    /// 第几处改动（`ops` 里的下标，从 0 起）
    pub op: usize,
    pub what: &'static str,
    /// replace、insert：新文件里是「图片几」；delete：改之前的「图片几」
    pub index: usize,
    /// 做了什么，给人看
    pub label: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub width_cm: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub height_cm: Option<f64>,
    /// insert：写进去的图题（读出来的字）
    #[serde(skip_serializing_if = "Option::is_none")]
    pub caption: Option<String>,
}

/// `word_image` 的结果
#[derive(Clone, Debug, Serialize)]
pub struct ImageApplied {
    /// 新文件；一处都没做时是空的
    #[serde(skip)]
    pub bytes: Vec<u8>,
    pub changed: Vec<ImageDone>,
    pub rejected: Vec<Refused>,
    /// 段落编号的变化（按改之前的编号）
    pub shifts: Vec<Shift>,
    /// 脚注、页眉页脚里段号的变化
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub container_shifts: Vec<ContainerShift>,
    pub warnings: Vec<String>,
    /// 改了、加了、删了的部件
    pub parts: Vec<String>,
    /// 加删了带域的图题以后引擎重算、改了的域结果（`fields::refresh`）
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub fields: Vec<crate::fields::Change>,
    /// 加删了题注，等一批做完再重算
    #[serde(skip)]
    pub(crate) renumber: bool,
}

/// XML 写不进去的字（`xml::bad_char`），或回车（换行只认 `\n`）
fn bad_char(s: &str) -> bool {
    crate::xml::bad_char(s).is_some() || s.contains('\r')
}

/// 参数自查（不看文档）：不过的交一句中文，报 `bad_args`
pub fn check(ops: &[ImageOp]) -> std::result::Result<(), String> {
    if ops.is_empty() {
        return Err("ops 是空的：至少要一处改动".into());
    }
    if ops.len() > MAX_OPS {
        return Err(format!("一次最多改 {MAX_OPS} 处，这次 {} 处", ops.len()));
    }
    for (k, o) in ops.iter().enumerate() {
        let at = format!("第 {} 处", k + 1);
        let Some(kind) = o.op else {
            return Err(format!("{at}没写 op（replace、insert、delete）"));
        };
        let need = |v: bool, what: &str| {
            if v {
                Ok(())
            } else {
                Err(format!("{at}（{}）要写 {what}", kind.name()))
            }
        };
        match kind {
            OpKind::Replace | OpKind::Delete => need(o.index.is_some_and(|i| i > 0), "image")?,
            OpKind::Insert => {
                need(o.para.is_some_and(|p| p > 0), "para")?;
                need(o.starts_with.is_some(), "starts_with")?;
            }
        }
        if kind != OpKind::Delete {
            need(
                o.src.as_deref().is_some_and(|s| !s.trim().is_empty()),
                "src",
            )?;
        }
        if o.fit == Some(Fit::Width) {
            need(o.width_cm.is_some(), "width_cm（fit 是 width）")?;
        }
        if let Some(w) = o.width_cm
            && !(w.is_finite() && w > 0.0 && w <= 100.0)
        {
            return Err(format!("{at}的 width_cm 要在 0 到 100 之间"));
        }
        if let Some(a) = &o.alt
            && (a.chars().count() > MAX_ALT || bad_char(a))
        {
            return Err(format!("{at}的 alt 太长（最多 {MAX_ALT} 字）或有控制字符"));
        }
        if let Some(c) = &o.caption
            && (c.trim().is_empty()
                || c.chars().count() > MAX_CAPTION
                || c.contains('\n')
                || bad_char(c))
        {
            return Err(format!(
                "{at}的 caption 要是一行字（最多 {MAX_CAPTION} 字，不能空）"
            ));
        }
        if let Some(s) = &o.caption_style
            && (s.trim().is_empty() || s.chars().count() > 100 || bad_char(s))
        {
            return Err(format!("{at}的 caption_style 写得不对"));
        }
        if let Some(f) = &o.float {
            if kind != OpKind::Insert || o.caption.is_some() || o.caption_style.is_some() {
                return Err(format!("{at}：float 只用于插图，浮动图不能同时插图题"));
            }
            if !matches!(
                f.wrap.as_str(),
                "square" | "top_bottom" | "behind" | "front"
            ) || !matches!(f.x_from.as_str(), "page" | "margin" | "column")
                || !matches!(f.y_from.as_str(), "page" | "margin" | "paragraph")
                || [f.x_cm, f.y_cm]
                    .iter()
                    .any(|v| !v.is_finite() || v.abs() * 360000. > i32::MAX as f64)
            {
                return Err(format!("{at}：float 的环绕、基准或偏移不对"));
            }
        }
        let extra = match kind {
            OpKind::Replace => o.para.is_some() || o.caption.is_some(),
            // 清单的默认值（fit: box）会填进每一处，不算多写
            OpKind::Insert => {
                o.index.is_some() || o.was.is_some() || o.fit.is_some_and(|f| f != Fit::Box)
            }
            OpKind::Delete => o.src.is_some() || o.para.is_some(),
        };
        if extra {
            return Err(format!(
                "{at}（{}）多写了别的改动才用的字段：replace 写 image、src（可加 was、fit、width_cm、alt）；insert 写 para、starts_with、src（可加 width_cm、alt、caption、caption_style）；delete 写 image（可加 was、with_caption）",
                kind.name()
            ));
        }
    }
    Ok(())
}

/// 改之前的文档：几个部件的原文和树
struct Cx<'d> {
    doc: &'d Document,
    reading: &'d Reading,
    images: Vec<Image>,
    spots: Vec<Spot>,
    main: String,
    main_src: String,
}

/// 一处想好的改动
struct Planned {
    op: usize,
    kind: OpKind,
    /// （部件, 字节范围, 新字）；新字里的 `RID`、`SVG_RID` 占位在分好关系 id 以后换掉
    pieces: Vec<(String, (usize, usize), String)>,
    /// 要加的图：（写在哪个部件的关系里, 图）
    media: Option<(String, Rc<Prepared>)>,
    /// 删掉的正文段（改之前的编号）
    deleted: Vec<usize>,
    /// 插在第几段后面、加的几段的纯文字
    added: Option<(usize, Vec<String>)>,
    shifts: Vec<Shift>,
    /// 加删了题注（写好以后重算编号和引用）；手写编号的新图题另记
    caption: CaptionMove,
    warnings: Vec<String>,
    done: ImageDone,
    want: super::check::Want,
}

/// 这一处加删的题注
#[derive(Clone, Copy, PartialEq, Eq)]
enum CaptionMove {
    None,
    /// 带 SEQ 域的（删的不论写法都重算一遍）
    Field,
    /// 手写编号的新图题
    Plain,
}

const RID: &str = "\u{1}RID\u{1}";
/// 矢量部件的关系 id
const SVG_RID: &str = "\u{1}SVG\u{1}";

/// 交来的图和处理好的（同一张用几处只处理一次；处理不了的记原因）
struct Sources<'a> {
    media: &'a BTreeMap<String, Vec<u8>>,
    cancel: &'a Cancel,
    ready: BTreeMap<String, std::result::Result<Rc<Prepared>, Reject>>,
}

fn refused(op: usize, kind: OpKind, k: &'static str, why: impl Into<String>) -> Refused {
    Refused {
        op,
        what: kind.name(),
        kind: k,
        why: why.into(),
    }
}

type Reject = (&'static str, String);

/// 改图片。`media`：每处的 `src` → 文件的字节（App 读好交来）
pub fn apply(
    doc: &Document,
    ops: &[ImageOp],
    media: &BTreeMap<String, Vec<u8>>,
) -> Result<ImageApplied> {
    apply_cancellable(doc, ops, media, &Cancel::new())
}

/// 同 [`apply`]，逐处查 `cancel`（工具包用）：取消了报 `Cancelled`，不交文件
pub fn apply_cancellable(
    doc: &Document,
    ops: &[ImageOp],
    media: &BTreeMap<String, Vec<u8>>,
    cancel: &Cancel,
) -> Result<ImageApplied> {
    cancel.check()?;
    check(ops).map_err(Error::BadArgs)?;
    // 换图、删图按「图片 N」在各处都直接改；插图按容器分开
    let texts = focus::Texts::of(doc);
    let st = focus::Stories::of(doc, &texts)?;
    let mut spots = Vec::new();
    let mut lost = Vec::new();
    for (k, o) in ops.iter().enumerate() {
        let (at, para) = if o.op == Some(OpKind::Insert) {
            (place_of!(o), o.para.unwrap_or(0))
        } else {
            (Place::default(), 0)
        };
        let mut spot = st.spot(&at, para)?;
        if o.caption.is_some() {
            spot = spot.and_then(focus::Spot::check_caption);
        }
        match spot {
            Ok(s) => spots.push((k, s)),
            Err((kind, why)) => lost.push(refused(k, o.op.unwrap_or(OpKind::Insert), kind, why)),
        }
    }
    if lost.is_empty() && spots.iter().all(|s| s.1.is_main()) {
        return apply_here(doc, ops, media, cancel);
    }
    let mut out = focus::run(
        &st,
        focus::group(spots),
        &[focus::What::Image],
        |k| ops[k].op.unwrap_or(OpKind::Insert).name(),
        cancel,
        |doc, g, _| {
            let mine: Vec<ImageOp> = g.ops.iter().map(|k| ops[*k].clone()).collect();
            let a = apply_here(doc, &mine, media, cancel)?;
            Ok(focus::Ran {
                bytes: a.bytes,
                changed: a.changed,
                rejected: a.rejected,
                shifts: a.shifts,
                warnings: a.warnings,
                renumber: a.renumber,
            })
        },
    )?;
    out.rejected.append(&mut lost);
    out.rejected.sort_by_key(|r| r.op);
    out.changed.sort_by_key(|c| c.op);
    if !out.fields.is_empty() {
        recaption(&out.bytes, &mut out.changed)?;
    }
    Ok(ImageApplied {
        bytes: out.bytes,
        changed: out.changed,
        rejected: out.rejected,
        shifts: out.shifts,
        container_shifts: out.container_shifts,
        warnings: out.warnings,
        parts: out.parts,
        fields: out.fields,
        renumber: false,
    })
}

impl focus::Item for ImageDone {
    fn op(&mut self) -> Option<&mut usize> {
        Some(&mut self.op)
    }

    fn rename(&mut self, names: &focus::Names) {
        self.renumber(self.index + names.new.images);
        names.prefix(&mut self.label);
    }

    fn moved(&mut self, m: &focus::Moved) {
        if self.what != OpKind::Delete.name() {
            let mut n = self.index;
            m.number(focus::What::Image, &mut n);
            self.renumber(n);
        }
    }
}

impl ImageDone {
    fn renumber(&mut self, n: usize) {
        self.label = self.label.replacen(
            &format!("插了图片 {}（", self.index),
            &format!("插了图片 {n}（"),
            1,
        );
        self.index = n;
    }
}

/// 在一份文档的正文里做（[`apply_cancellable`] 分好了容器）
fn apply_here(
    doc: &Document,
    ops: &[ImageOp],
    media: &BTreeMap<String, Vec<u8>>,
    cancel: &Cancel,
) -> Result<ImageApplied> {
    let reading = patch::read_all(doc)?;
    let (listing, spots) = list_with(doc, &reading)?;
    let main = doc.main_part().to_string();
    let main_src = doc.package().get_str(&main)?;
    let cx = Cx {
        doc,
        reading: &reading,
        images: listing.images,
        spots,
        main,
        main_src,
    };

    // 同一张图上两处改动：整次不做
    let mut by_index: BTreeMap<usize, usize> = BTreeMap::new();
    for (k, o) in ops.iter().enumerate() {
        if let Some(i) = o.index
            && let Some(first) = by_index.insert(i, k)
        {
            return Err(Error::BadRange(format!(
                "第 {} 处和第 {} 处都在改图片 {i}：同一张图一次只做一种改动",
                first + 1,
                k + 1
            )));
        }
    }

    let mut sources = Sources {
        media,
        cancel,
        ready: BTreeMap::new(),
    };
    let mut ids = patch::Ids::of(doc.package());
    let mut rejected = Vec::new();
    let mut plans: Vec<Planned> = Vec::new();
    for (k, o) in ops.iter().enumerate() {
        cancel.check()?;
        let kind = o.op.unwrap_or(OpKind::Delete);
        let r = match kind {
            OpKind::Replace => plan_replace(&cx, k, o, &mut sources),
            OpKind::Insert => plan_insert(&cx, k, o, &mut sources, &mut ids),
            OpKind::Delete => plan_delete(&cx, k, o),
        };
        // 转图片时取消的不算这一处没做成
        cancel.check()?;
        match r {
            Ok(p) => plans.push(p),
            Err((kk, why)) => rejected.push(refused(k, kind, kk, why)),
        }
    }
    // 插在要删掉的段后面：打架
    let deleted: BTreeMap<usize, usize> = plans
        .iter()
        .flat_map(|p| p.deleted.iter().map(move |d| (*d, p.op)))
        .collect();
    for p in &plans {
        if let Some((at, _)) = &p.added
            && let Some(d) = deleted.get(at)
        {
            return Err(Error::BadRange(format!(
                "第 {} 处要删第 {at} 段，第 {} 处又要在它后面插图：先删、重新读再插",
                d + 1,
                p.op + 1
            )));
        }
    }
    if plans.is_empty() {
        return Ok(ImageApplied {
            bytes: Vec::new(),
            changed: Vec::new(),
            rejected,
            shifts: Vec::new(),
            container_shifts: Vec::new(),
            warnings: Vec::new(),
            parts: Vec::new(),
            fields: Vec::new(),
            renumber: false,
        });
    }
    write(&cx, plans, rejected, media, cancel)
}

fn write(
    cx: &Cx,
    mut plans: Vec<Planned>,
    rejected: Vec<Refused>,
    media: &BTreeMap<String, Vec<u8>>,
    cancel: &Cancel,
) -> Result<ImageApplied> {
    let pkg = cx.doc.package();
    let mut out = pkg.clone();
    // 新媒体部件和关系
    let mut created: Vec<String> = Vec::new();
    let mut rel_sources: BTreeSet<String> = BTreeSet::new();
    for p in &mut plans {
        let Some((source, image)) = p.media.take() else {
            continue;
        };
        let dir = source
            .rsplit_once('/')
            .map_or("media".to_string(), |(d, _)| format!("{d}/media"));
        let mut add = |bytes: &[u8], ext: &str, mime: &str| -> Result<(String, String)> {
            let name = patch::free_name(&out, &format!("{dir}/image"), ext);
            patch::ensure_default(&mut out, ext, mime)?;
            patch::add_part(&mut out, &name, bytes.to_vec(), mime)?;
            let target = patch::relative_target(&source, &name);
            let rid = patch::add_rel(&mut out, &source, patch::REL_IMAGE, &target, false)?;
            created.push(name.clone());
            Ok((name, escape_attr(&rid)))
        };
        let r = &image.raster;
        let (name, rid) = add(&r.bytes, r.extension(), r.mime())?;
        p.want.part = Some(name);
        for piece in &mut p.pieces {
            piece.2 = piece.2.replace(RID, &rid);
        }
        if let Some(svg) = &image.svg {
            let (name, rid) = add(svg.as_bytes(), Format::Svg.name(), Format::Svg.mime())?;
            p.want.svg = Some(name);
            for piece in &mut p.pieces {
                piece.2 = piece.2.replace(SVG_RID, &rid);
            }
        }
        rel_sources.insert(source);
    }
    let mut batch = Batch::default();
    for p in &plans {
        for (part, range, text) in &p.pieces {
            batch.push(part, p.op, *range, text.clone());
        }
    }
    if let Some((a, b)) = batch.clash() {
        return Err(Error::BadRange(format!(
            "第 {} 处和第 {} 处改到了同一处（同一段、同一张图）：分两次改",
            a + 1,
            b + 1
        )));
    }
    let sources = batch.parts();
    for (part, xml) in batch.write(&out)? {
        out.set(&part, xml.into_bytes());
    }
    let pruned = patch::prune_media(&mut out, pkg, &sources)?;
    #[cfg(test)]
    if let Some(f) = TAMPER.with(std::cell::Cell::get) {
        f(&mut out);
    }
    cancel.check()?;
    let bytes = out.write()?;

    // ---------- 核对 ----------
    let mut ex = Expect::default();
    let mut may: BTreeSet<String> = sources.iter().cloned().collect();
    for s in sources.iter().chain(&rel_sources) {
        may.insert(patch::rels_path(s));
    }
    may.insert(patch::CONTENT_TYPES.to_string());
    for name in &may {
        if pkg.get(name).is_some() {
            ex.part(name);
        } else if out.get(name).is_some() {
            ex.new_parts.insert(name.clone());
        }
    }
    for c in &created {
        ex.new_parts.insert(c.clone());
    }
    for r in &pruned {
        ex.removed_parts.insert(r.clone());
    }
    for p in &plans {
        for d in &p.deleted {
            ex.text.insert(*d, None);
        }
        if let Some((at, list)) = &p.added {
            ex.added
                .entry(*at)
                .or_default()
                .extend(list.iter().cloned());
        }
    }
    // 元素个数：每处换下来的、写进去的片段各数一遍（包上部件的根元素；片段所在处的命名空间都补上，
    // 真实文件常把 `a:`、`pic:` 声明在 `a:graphic` 这类里层元素上）
    for part in &sources {
        let src = pkg.get_str(part)?;
        let tree = verify::parse(&src)?;
        let root = tree.root_element();
        let open = {
            let end = patch::start_tag_end(&src, root);
            src[root.range().start..end]
                .trim_end_matches('>')
                .to_string()
        };
        let close = format!("</{}>", qname(&src, root));
        let head_at = |at: usize| {
            let deepest = tree
                .descendants()
                .rfind(|n| n.is_element() && n.range().start <= at && at < n.range().end)
                .unwrap_or(root);
            let mut head = open.clone();
            for ns in deepest.namespaces() {
                let declared = root.namespaces().any(|r| r.name() == ns.name());
                match ns.name() {
                    Some("xml") => {}
                    _ if declared => {}
                    Some(p) => {
                        let _ = write!(head, r#" xmlns:{p}="{}""#, escape_attr(ns.uri()));
                    }
                    None => {
                        let _ = write!(head, r#" xmlns="{}""#, escape_attr(ns.uri()));
                    }
                }
            }
            head.push('>');
            head
        };
        for p in &plans {
            for (pp, range, text) in &p.pieces {
                if pp != part {
                    continue;
                }
                let head = head_at(range.0);
                let story = |inner: &str| verify::story_of(&format!("{head}{inner}{close}"));
                let (a, b) = (story(text)?, story(&src[range.0..range.1])?);
                let keys: BTreeSet<&String> = a.counts.keys().chain(b.counts.keys()).collect();
                for key in keys {
                    let d = *a.counts.get(key).unwrap_or(&0) as i64
                        - *b.counts.get(key).unwrap_or(&0) as i64;
                    ex.count(part, key, d);
                }
                for key in a.ids.keys().chain(b.ids.keys()) {
                    ex.ids.insert(key.clone());
                }
                ex.fields |= !a.field_codes.is_empty() || !b.field_codes.is_empty();
                ex.math |= !a.math.is_empty() || !b.math.is_empty();
            }
        }
    }
    patch::verify_change(cx.doc, cx.reading, &bytes, &ex).map_err(Error::VerifyFailed)?;
    let wants: Vec<(usize, &super::check::Want)> = plans.iter().map(|p| (p.op, &p.want)).collect();
    let shifts: Vec<Shift> = plans.iter().flat_map(|p| p.shifts.clone()).collect();
    let placed = super::check::verify(cx.doc, &cx.images, &bytes, &wants, &shifts, media)
        .map_err(Error::VerifyFailed)?;

    let renumber = plans.iter().any(|p| p.caption == CaptionMove::Field);
    let plain_captions = plans
        .iter()
        .filter(|p| p.caption == CaptionMove::Plain)
        .count();
    let mut changed = Vec::new();
    let mut warnings: Vec<String> = Vec::new();
    for p in plans {
        let mut done = p.done;
        if let Some(i) = placed.get(&p.op) {
            done.index = *i;
            if p.kind != OpKind::Delete {
                done.label = done.label.replace(RID, &i.to_string());
            }
        }
        changed.push(done);
        for w in p.warnings {
            if !warnings.contains(&w) {
                warnings.push(w);
            }
        }
    }
    changed.sort_by_key(|c| c.op);
    if plain_captions > 1 {
        warnings.push(
            "一次插了几个手写编号的图题，编号各按原文算的，可能重了：分几次插，或用 word_edit 改"
                .into(),
        );
    }
    let mut parts: Vec<String> = may
        .into_iter()
        .filter(|n| pkg.get(n) != out.get(n))
        .chain(created)
        .chain(pruned)
        .collect();
    parts.sort();
    parts.dedup();
    let (bytes, fields) = if renumber && cx.doc.focus().is_none() {
        crate::fields::after_edit(bytes, &mut parts, &mut warnings, cancel)?
    } else {
        (bytes, Vec::new())
    };
    if !fields.is_empty() {
        recaption(&bytes, &mut changed)?;
    }
    Ok(ImageApplied {
        bytes,
        changed,
        rejected,
        shifts,
        container_shifts: Vec::new(),
        warnings,
        parts,
        fields,
        renumber,
    })
}

/// 编号重算以后，插的图题照新文件里的字说（写进去时每处都按原文算，一次插几张会都是同一个号）
fn recaption(bytes: &[u8], changed: &mut [ImageDone]) -> Result<()> {
    let images = super::list(&Document::open(bytes)?)?.images;
    for done in changed.iter_mut().filter(|d| d.what == "insert") {
        let now = images.iter().find(|i| i.index == done.index);
        let (Some(old), Some(new)) = (&done.caption, now.and_then(|i| i.caption.as_ref())) else {
            continue;
        };
        done.label = done.label.replace(
            &format!("图题「{}」", outline::snippet(old, 30)),
            &format!("图题「{}」", outline::snippet(new, 30)),
        );
        done.caption = Some(new.clone());
    }
    Ok(())
}

// ---------- 定位、共用的小工具 ----------

/// 元素名的前缀（`a:blip` → `a`；没有前缀是空字符串）
fn prefix(src: &str, n: Node) -> String {
    qname(src, n)
        .split_once(':')
        .map(|x| x.0.to_string())
        .unwrap_or_default()
}

/// 节点所在部件里 `r:` 的前缀；没有声明交（"r"，要在元素上声明）
fn r_prefix(n: Node) -> (String, bool) {
    match n.lookup_prefix(NS_R) {
        Some(p) if !p.is_empty() => (p.to_string(), false),
        _ => ("r".to_string(), true),
    }
}

fn w_prefix(n: Node) -> String {
    n.lookup_prefix(NS_W).unwrap_or("w").to_string()
}

/// 改一个属性的值（没有这个属性就在开始标签里加上）
fn set_attr(src: &str, n: Node, name: &str, value: &str, out: &mut Vec<(usize, usize, String)>) {
    match n
        .attributes()
        .find(|a| a.name() == name && a.namespace().is_none())
    {
        Some(a) => {
            let r = a.range_value();
            out.push((r.start, r.end, escape_attr(value)));
        }
        None => {
            let at = n.range().start + 1 + qname(src, n).len();
            out.push((at, at, format!(r#" {name}="{}""#, escape_attr(value))));
        }
    }
}

/// 解析一个部件（改之前的）
fn parse_part(cx: &Cx, part: &str) -> Result<String> {
    if part == cx.main {
        Ok(cx.main_src.clone())
    } else {
        cx.doc.package().get_str(part)
    }
}

/// 图片节点（按列出时记的位置找回）
fn find_at<'a, 'i>(tree: &'a roxmltree::Document<'i>, at: usize) -> Option<Node<'a, 'i>> {
    tree.descendants()
        .find(|n| n.is_element() && n.range().start == at)
}

/// 版心宽（EMU）：段落所在分节的纸宽减左右边距和装订线；在表格格子里再不超过格子宽
fn width_limit(body: Node, p: Option<Node>) -> f64 {
    let top = p.and_then(|p| {
        p.ancestors()
            .find(|a| a.parent().is_some_and(|x| x.id() == body.id()))
    });
    let mut sect = None;
    let mut started = top.is_none();
    for c in body.children().filter(|c| c.is_element()) {
        if !started && top.is_some_and(|t| t.id() == c.id()) {
            started = true;
        }
        if !started {
            continue;
        }
        let s = if is_el(&c, NS_W, "sectPr") {
            Some(c)
        } else if is_el(&c, NS_W, "p") {
            c.children()
                .find(|x| is_el(x, NS_W, "pPr"))
                .and_then(|pp| pp.children().find(|x| is_el(x, NS_W, "sectPr")))
        } else {
            None
        };
        if s.is_some() {
            sect = s;
            break;
        }
    }
    let twips = |n: Option<Node>, k: &str, d: f64| {
        n.and_then(|n| n.attribute((NS_W, k)))
            .and_then(|v| v.trim().parse::<f64>().ok())
            .unwrap_or(d)
    };
    let pg = sect.and_then(|s| s.children().find(|c| is_el(c, NS_W, "pgSz")));
    let mar = sect.and_then(|s| s.children().find(|c| is_el(c, NS_W, "pgMar")));
    let mut w = twips(pg, "w", 11906.0)
        - twips(mar, "left", 1800.0)
        - twips(mar, "right", 1800.0)
        - twips(mar, "gutter", 0.0);
    if let Some(tc) = p.and_then(|p| p.ancestors().find(|a| is_el(a, NS_W, "tc")))
        && let Some(tcw) = tc
            .children()
            .find(|c| is_el(c, NS_W, "tcPr"))
            .and_then(|pr| pr.children().find(|c| is_el(c, NS_W, "tcW")))
        && tcw.attribute((NS_W, "type")) == Some("dxa")
        && let Some(v) = tcw
            .attribute((NS_W, "w"))
            .and_then(|v| v.trim().parse::<f64>().ok())
        && v > 400.0
    {
        w = w.min(v - 216.0);
    }
    w.max(1000.0) * EMU_PER_TWIP
}

/// 新图：处理成能写的样子（`incoming`）
fn load_src(o: &ImageOp, sources: &mut Sources) -> std::result::Result<Rc<Prepared>, Reject> {
    let src = o.src.as_deref().unwrap_or("");
    if let Some(done) = sources.ready.get(src) {
        return done.clone();
    }
    let Some(bytes) = sources.media.get(src) else {
        let name = crate::tools::file_label(src);
        return Err(("bad_args", format!("图片「{name}」没有交来")));
    };
    let done = incoming::prepare(src, bytes, MAX_SRC, sources.cancel)
        .map(Rc::new)
        .map_err(|e| match e {
            Error::BadImage(why) => ("bad_image", why),
            e => ("bad_image", e.to_string()),
        });
    sources.ready.insert(src.to_string(), done.clone());
    done
}

fn cm(emu: i64) -> f64 {
    (emu as f64 / EMU_PER_CM * 100.0).round() / 100.0
}

/// 一张能改的图（换、删用）：不能改的交原因
fn editable<'a>(
    cx: &'a Cx<'a>,
    index: usize,
) -> std::result::Result<(&'a Image, &'a Spot), Reject> {
    let total = cx.images.len();
    let (Some(img), Some(spot)) = (
        index.checked_sub(1).and_then(|i| cx.images.get(i)),
        index.checked_sub(1).and_then(|i| cx.spots.get(i)),
    ) else {
        return Err((
            "bad_range",
            if total == 0 {
                "文档里没有图片".to_string()
            } else {
                format!("没有图片 {index}：一共 {total} 张，先用 word_outline 看")
            },
        ));
    };
    let at = format!("图片 {index}（{}）", img.label);
    if img.linked {
        return Err((
            "not_editable",
            format!("{at}是链接的外部图片，不在文档里：只列不改"),
        ));
    }
    if let Some(why) = img.fixed {
        return Err(("not_editable", format!("{at}是{why}：请用户在 Word 里改")));
    }
    if img.part.is_none() || spot.rid.is_none() {
        return Err((
            "not_editable",
            format!("{at}找不到图片文件：请用户在 Word 里改"),
        ));
    }
    let revised = spot.revised || para_of(cx, img).is_some_and(|p| !p.revisions.is_empty());
    if revised {
        return Err((
            "not_editable",
            format!("{at}所在的段有修订：先用 word_revise 接受或拒绝，再改图"),
        ));
    }
    Ok((img, spot))
}

/// 图片所在段在「读」里的那一段
fn para_of<'r>(cx: &'r Cx, img: &Image) -> Option<&'r Para> {
    let r = cx.reading;
    let all = r
        .paras
        .iter()
        .chain(&r.notes)
        .chain(&r.headers)
        .chain(&r.comments);
    let body = matches!(
        img.container,
        Container::Body | Container::Table { .. } | Container::TextBox
    );
    if body {
        return r.paras.get(img.para.wrapping_sub(1));
    }
    all.into_iter()
        .find(|p| p.container == img.container && p.para == img.para && p.label == img.label)
}

/// `mc:Choice` 里的图在 `mc:Fallback` 里的那一份（文本框的兼容副本）：按两边图片的先后对上
fn twin<'a, 'i>(pic: Node<'a, 'i>) -> std::result::Result<Option<Node<'a, 'i>>, ()> {
    let Some(choice) = pic.ancestors().find(|a| is_el(a, NS_MC, "Choice")) else {
        return Ok(None);
    };
    let Some(fallback) = choice
        .parent()
        .and_then(|ac| ac.children().find(|c| is_el(c, NS_MC, "Fallback")))
    else {
        return Ok(None);
    };
    let pics = |root: Node<'a, 'i>| -> Vec<Node<'a, 'i>> {
        root.descendants()
            .filter(|n| {
                is_el(n, NS_PIC, "pic")
                    || (is_el(n, NS_V, "imagedata")
                        && !n.ancestors().any(|a| is_el(&a, NS_W, "object")))
            })
            .collect()
    };
    let (a, b) = (pics(choice), pics(fallback));
    let Some(k) = a.iter().position(|x| x.id() == pic.id()) else {
        return Ok(None);
    };
    if a.len() != b.len() {
        return Err(());
    }
    Ok(b.get(k).copied())
}

// ---------- 换 ----------

/// 换一张图（`pic:pic` 或兼容副本里的 `v:imagedata`）的几处：框大小、`a:blip`、裁剪、替代文字
fn replace_pieces(
    src: &str,
    pic: Node,
    size: (i64, i64),
    alt: Option<&str>,
    svg: bool,
    warnings: &mut Vec<String>,
) -> Vec<(usize, usize, String)> {
    let mut out = Vec::new();
    if is_el(&pic, NS_V, "imagedata") {
        // 兼容副本里的 VML：只换引用
        if let Some(a) = pic
            .attributes()
            .find(|a| a.name() == "id" && a.namespace() == Some(NS_R))
        {
            let r = a.range_value();
            out.push((r.start, r.end, RID.to_string()));
        }
        return out;
    }
    let (cx, cy) = size;
    if let Some(frame) = frame_of(pic) {
        if let Some(e) = frame.children().find(|c| is_el(c, NS_WP, "extent")) {
            set_attr(src, e, "cx", &cx.to_string(), &mut out);
            set_attr(src, e, "cy", &cy.to_string(), &mut out);
        }
        if let Some(a) = alt
            && let Some(d) = frame.children().find(|c| is_el(c, NS_WP, "docPr"))
        {
            set_attr(src, d, "descr", a, &mut out);
        }
    }
    if let Some(ext) = pic
        .children()
        .find(|c| is_el(c, NS_PIC, "spPr"))
        .and_then(|sp| sp.children().find(|c| is_el(c, NS_A, "xfrm")))
        .and_then(|x| x.children().find(|c| is_el(c, NS_A, "ext")))
    {
        set_attr(src, ext, "cx", &cx.to_string(), &mut out);
        set_attr(src, ext, "cy", &cy.to_string(), &mut out);
    }
    if let Some(blip) = blip_of(pic) {
        let ap = prefix(src, blip);
        // 看外面一层：声明写在旧 `a:blip` 自己身上的跟着它一起没了
        let (rp, declare) = r_prefix(blip.parent().unwrap_or(blip));
        let decl = if declare {
            format!(r#" xmlns:r="{NS_R}""#)
        } else {
            String::new()
        };
        if blip
            .children()
            .any(|c| c.is_element() && !is_el(&c, NS_A, "extLst"))
        {
            push_once(
                warnings,
                "原来图上的调色、透明这类效果去掉了（新图照原样显示）",
            );
        }
        if !svg && svg_rid(pic).is_some() {
            push_once(
                warnings,
                "原来的图带 SVG 版本，换了以后只有新图（SVG 版本去掉了）",
            );
        }
        let r = blip.range();
        out.push((
            r.start,
            r.end,
            incoming::blip(&ap, &rp, &decl, RID, svg.then_some(SVG_RID)),
        ));
        if let Some(crop) = blip
            .parent()
            .and_then(|bf| bf.children().find(|c| is_el(c, NS_A, "srcRect")))
        {
            let r = crop.range();
            out.push((r.start, r.end, String::new()));
            push_once(warnings, "原来的裁剪去掉了（新图整张显示）");
        }
    }
    out
}

fn push_once(list: &mut Vec<String>, s: &str) {
    if !list.iter().any(|x| x == s) {
        list.push(s.to_string());
    }
}

/// replace、delete 的 `was`：图题（没有图题的看替代文字）开头对得上才改
fn was_ok(img: &Image, index: usize, was: Option<&str>) -> std::result::Result<(), Reject> {
    let Some(w) = was.map(str::trim).filter(|w| !w.is_empty()) else {
        return Ok(());
    };
    let hit = |s: &Option<String>| s.as_deref().is_some_and(|s| s.trim_start().starts_with(w));
    if hit(&img.caption) || hit(&img.alt) {
        return Ok(());
    }
    let now = match (&img.caption, &img.alt) {
        (Some(c), _) => format!("图题是「{}」", crate::outline::snippet(c, 30)),
        (None, Some(a)) => format!("没有图题，替代文字是「{}」", crate::outline::snippet(a, 30)),
        (None, None) => "没有图题，也没有替代文字".to_string(),
    };
    Err((
        "para_mismatch",
        format!(
            "图片 {index} {now}，和 was 对不上；用户说的「图 N」是题注号，先在 word_outline 里找到对应的「图片 N」"
        ),
    ))
}

fn plan_replace(
    cx: &Cx,
    k: usize,
    o: &ImageOp,
    sources: &mut Sources,
) -> std::result::Result<Planned, Reject> {
    let index = o.index.unwrap_or(0);
    let (img, spot) = editable(cx, index)?;
    was_ok(img, index, o.was.as_deref())?;
    let image = load_src(o, sources)?;
    let nat = image.natural_emu();
    let src = parse_part(cx, &spot.part).map_err(|e| ("bad_range", e.to_string()))?;
    let tree = verify::parse(&src).map_err(|e| ("bad_range", e.to_string()))?;
    let Some(pic) = find_at(&tree, spot.at) else {
        return Err(("not_editable", format!("图片 {index} 找不到了")));
    };
    // 新的大小
    let (ow, oh) = (
        (img.width_cm * EMU_PER_CM).max(1.0),
        (img.height_cm * EMU_PER_CM).max(1.0),
    );
    let old = frame_of(pic)
        .and_then(|f| f.children().find(|c| is_el(c, NS_WP, "extent")))
        .map(|e| {
            let g = |k: &str| {
                e.attribute(k)
                    .and_then(|v| v.parse::<f64>().ok())
                    .unwrap_or(0.0)
            };
            (g("cx").max(1.0), g("cy").max(1.0))
        })
        .unwrap_or((ow, oh));
    let aspect = nat.0 / nat.1;
    // 给了 width_cm 就照它（fit 的默认值 box 会被清单填上，不拿它挡）
    let fit = if o.width_cm.is_some() {
        Fit::Width
    } else {
        o.fit.unwrap_or_default()
    };
    let (w, h) = match fit {
        Fit::Box => {
            if old.0 / old.1 > aspect {
                (old.1 * aspect, old.1)
            } else {
                (old.0, old.0 / aspect)
            }
        }
        Fit::Width => {
            let w = o.width_cm.unwrap_or(1.0) * EMU_PER_CM;
            (w, w / aspect)
        }
        Fit::Original => {
            let body_tree;
            let limit = if spot.part == cx.main {
                let body = tree
                    .descendants()
                    .find(|n| is_el(n, NS_W, "body"))
                    .ok_or(("bad_range", "正文找不到".to_string()))?;
                width_limit(body, pic.ancestors().find(|a| is_el(a, NS_W, "p")))
            } else {
                body_tree =
                    verify::parse(&cx.main_src).map_err(|e| ("bad_range", e.to_string()))?;
                match body_tree.descendants().find(|n| is_el(n, NS_W, "body")) {
                    Some(b) => width_limit(b, None),
                    None => nat.0,
                }
            };
            if nat.0 > limit {
                (limit, limit / aspect)
            } else {
                nat
            }
        }
    };
    let size = (w.round().max(1.0) as i64, h.round().max(1.0) as i64);
    let svg = image.svg.is_some();
    let mut warnings = image.notes.clone();
    let mut pieces: Vec<(String, (usize, usize), String)> = Vec::new();
    for (a, b, t) in replace_pieces(&src, pic, size, o.alt.as_deref(), svg, &mut warnings) {
        pieces.push((spot.part.clone(), (a, b), t));
    }
    match twin(pic) {
        Ok(Some(t)) => {
            for (a, b, t) in replace_pieces(&src, t, size, o.alt.as_deref(), svg, &mut Vec::new()) {
                pieces.push((spot.part.clone(), (a, b), t));
            }
        }
        Ok(None) => {}
        Err(()) => push_once(
            &mut warnings,
            "文本框的兼容副本（给旧版 Word 看的那一份）里的图没对上，没换",
        ),
    }
    let file = crate::tools::file_label(o.src.as_deref().unwrap_or("")).to_string();
    let wcm = cm(size.0);
    let hcm = cm(size.1);
    Ok(Planned {
        op: k,
        kind: OpKind::Replace,
        pieces,
        media: Some((spot.part.clone(), image)),
        deleted: Vec::new(),
        added: None,
        shifts: Vec::new(),
        warnings,
        caption: CaptionMove::None,
        done: ImageDone {
            op: k,
            what: "replace",
            index,
            label: format!(
                "图片 {index}（{}）换成了 {file}（{wcm:.1}×{hcm:.1} cm）",
                img.label
            ),
            width_cm: Some(wcm),
            height_cm: Some(hcm),
            caption: None,
        },
        want: super::check::Want {
            op: k,
            kind: OpKind::Replace,
            index,
            at: 0,
            src: o.src.clone().unwrap_or_default(),
            size,
            alt: o.alt.clone().or_else(|| img.alt.clone()),
            caption: None,
            float: None,
            part: None,
            svg: None,
        },
    })
}

// ---------- 删 ----------

/// 段里有这些就不整段删（留一个空段）
const KEEP: &[&str] = &[
    "bookmarkStart",
    "bookmarkEnd",
    "commentRangeStart",
    "commentRangeEnd",
    "commentReference",
    "footnoteReference",
    "endnoteReference",
    "fldChar",
    "fldSimple",
    "instrText",
    "sdt",
    "permStart",
    "permEnd",
    "ins",
    "del",
    "moveFrom",
    "moveTo",
    "sectPr",
    "customXml",
    "smartTag",
    "hyperlink",
];

/// 能不能整段删（结构上）：在正文或格子里，后面还有段或表格，删了不会让两个表格挨在一起
fn removable(p: Node, prev_override: Option<Node>) -> bool {
    let Some(parent) = p.parent() else {
        return false;
    };
    if !(is_el(&parent, NS_W, "body") || is_el(&parent, NS_W, "tc")) {
        return false;
    }
    let next = p.next_siblings().skip(1).find(|n| n.is_element());
    let prev = prev_override.or_else(|| p.prev_siblings().skip(1).find(|n| n.is_element()));
    let next_ok = next
        .is_some_and(|n| is_el(&n, NS_W, "p") || is_el(&n, NS_W, "tbl") || is_el(&n, NS_W, "sdt"));
    let tables = next.is_some_and(|n| is_el(&n, NS_W, "tbl"))
        && prev.is_some_and(|n| is_el(&n, NS_W, "tbl"));
    next_ok && !tables
}

/// 段里还有别的东西（书签、批注、域、分节符……）
fn keeps(p: Node) -> Option<&'static str> {
    for d in p.descendants().skip(1).filter(|d| d.is_element()) {
        if d.tag_name().namespace() == Some(NS_W)
            && let Some(k) = KEEP.iter().find(|k| **k == d.tag_name().name())
        {
            return Some(k);
        }
    }
    None
}

/// 段里的图形个数（图片、形状、对象、公式；兼容副本不算）
fn graphics(p: Node) -> usize {
    p.descendants()
        .filter(|d| {
            !super::in_fallback(*d)
                && ((is_el(d, NS_W, "drawing")
                    && !d.ancestors().skip(1).any(|a| is_el(&a, NS_W, "drawing")))
                    || is_el(d, NS_W, "pict")
                    || is_el(d, NS_W, "object")
                    || is_el(d, NS_M, "oMath"))
        })
        .count()
}

/// 去掉一张图：run 里只有它就去掉整个 run，不然只去掉 `w:drawing`（或包着它的 `mc:AlternateContent`）
fn unit_of<'a, 'i>(pic: Node<'a, 'i>) -> Option<Node<'a, 'i>> {
    let drawing = pic.ancestors().find(|a| is_el(a, NS_W, "drawing"))?;
    let unit = match drawing.parent() {
        Some(c) if is_el(&c, NS_MC, "Choice") => c.parent()?,
        _ => drawing,
    };
    let run = unit.parent()?;
    if is_el(&run, NS_W, "r")
        && run.children().filter(|c| c.is_element()).all(|c| {
            c.id() == unit.id()
                || is_el(&c, NS_W, "rPr")
                || is_el(&c, NS_W, "lastRenderedPageBreak")
        })
    {
        Some(run)
    } else {
        Some(unit)
    }
}

fn plan_delete(cx: &Cx, k: usize, o: &ImageOp) -> std::result::Result<Planned, Reject> {
    let index = o.index.unwrap_or(0);
    let (img, spot) = editable(cx, index)?;
    was_ok(img, index, o.was.as_deref())?;
    let src = parse_part(cx, &spot.part).map_err(|e| ("bad_range", e.to_string()))?;
    let tree = verify::parse(&src).map_err(|e| ("bad_range", e.to_string()))?;
    let Some(pic) = find_at(&tree, spot.at) else {
        return Err(("not_editable", format!("图片 {index} 找不到了")));
    };
    let Some(unit) = unit_of(pic) else {
        return Err((
            "not_editable",
            format!("图片 {index} 的写法认不出：请用户在 Word 里删"),
        ));
    };
    let Some(p) = pic.ancestors().find(|a| is_el(a, NS_W, "p")) else {
        return Err(("not_editable", format!("图片 {index} 不在段落里")));
    };
    let info = para_of(cx, img);
    let in_body =
        spot.part == cx.main && matches!(img.container, Container::Body | Container::Table { .. });
    let mut pieces: Vec<(String, (usize, usize), String)> = Vec::new();
    let mut deleted = Vec::new();
    let mut shifts = Vec::new();
    let mut warnings = Vec::new();
    let whole = in_body
        && img.kind == "inline"
        && info.is_some_and(|i| i.plain.trim().is_empty())
        && graphics(p) == 1
        && keeps(p).is_none()
        && removable(p, None);
    if whole {
        let r = p.range();
        pieces.push((spot.part.clone(), (r.start, r.end), String::new()));
        deleted.push(img.para);
        shifts.push(Shift {
            after: img.para,
            by: -1,
        });
    } else {
        let r = unit.range();
        pieces.push((spot.part.clone(), (r.start, r.end), String::new()));
        match twin(pic) {
            Ok(Some(t)) => {
                if let Some(u) =
                    unit_of(t).or_else(|| t.ancestors().find(|a| is_el(a, NS_W, "pict")))
                {
                    let r = u.range();
                    pieces.push((spot.part.clone(), (r.start, r.end), String::new()));
                }
            }
            Ok(None) => {}
            Err(()) => push_once(
                &mut warnings,
                "文本框的兼容副本（给旧版 Word 看的那一份）里的图没对上，没删",
            ),
        }
    }
    // 紧跟的图题
    let mut caption_gone = None;
    if o.with_caption.unwrap_or(true)
        && in_body
        && let Some(next) = cx.reading.paras.get(img.para)
        && next.container == img.container
        && let Some(text) = caption_text(next)
    {
        let ps = patch::body_paras(&tree);
        let cap = ps.get(img.para);
        let prev = if whole {
            p.prev_siblings().skip(1).find(|n| n.is_element())
        } else {
            Some(p)
        };
        let stop = cap.and_then(|c| {
            c.descendants().skip(1).find(|d| {
                d.is_element()
                    && d.tag_name().namespace() == Some(NS_W)
                    && matches!(
                        d.tag_name().name(),
                        "commentRangeStart"
                            | "commentRangeEnd"
                            | "commentReference"
                            | "footnoteReference"
                            | "endnoteReference"
                            | "sectPr"
                            | "ins"
                            | "del"
                            | "moveFrom"
                            | "moveTo"
                            | "drawing"
                            | "pict"
                            | "object"
                    )
            })
        });
        match cap {
            Some(c) if stop.is_none() && next.revisions.is_empty() && removable(*c, prev) => {
                let r = c.range();
                pieces.push((spot.part.clone(), (r.start, r.end), String::new()));
                deleted.push(img.para + 1);
                shifts.push(Shift {
                    after: img.para + 1,
                    by: -1,
                });
                if c.descendants().any(|d| is_el(&d, NS_W, "bookmarkStart")) {
                    push_once(
                        &mut warnings,
                        "图题里的书签（交叉引用指着它）一起删了：引用这张图的地方会显示「错误!未定义书签。」，记得改掉",
                    );
                }
                let seq = c.descendants().any(|d| {
                    (is_el(&d, NS_W, "instrText") && d.text().unwrap_or("").contains("SEQ"))
                        || (is_el(&d, NS_W, "fldSimple")
                            && d.attribute((NS_W, "instr")).unwrap_or("").contains("SEQ"))
                });
                // 域的写好以后重算（`fields::after_edit`）
                if !seq {
                    push_once(
                        &mut warnings,
                        "后面图题的编号是手写的，删了一张图要自己改（word_edit）",
                    );
                }
                caption_gone = Some(text);
            }
            _ => push_once(
                &mut warnings,
                "紧跟的图题没删（它带着批注、修订或分节符，或删了会破坏表格）：要删用 word_edit",
            ),
        }
    }
    let what = if whole { "，连这一段" } else { "" };
    let label = match &caption_gone {
        Some(c) => format!(
            "删了图片 {index}（{}{what}）和图题「{}」",
            img.label,
            outline::snippet(c, 30)
        ),
        None => format!("删了图片 {index}（{}{what}）", img.label),
    };
    if !whole
        && in_body
        && img.kind == "inline"
        && info.is_some_and(|i| i.plain.trim().is_empty())
        && graphics(p) == 1
    {
        push_once(
            &mut warnings,
            "有的图删了以后留下一个空段（段里还有书签、批注、域或分节符，或是格子、正文的最后一段）",
        );
    }
    Ok(Planned {
        op: k,
        kind: OpKind::Delete,
        pieces,
        media: None,
        deleted,
        added: None,
        shifts,
        warnings,
        caption: if caption_gone.is_some() {
            CaptionMove::Field
        } else {
            CaptionMove::None
        },
        done: ImageDone {
            op: k,
            what: "delete",
            index,
            label,
            width_cm: None,
            height_cm: None,
            caption: caption_gone,
        },
        want: super::check::Want {
            op: k,
            kind: OpKind::Delete,
            index,
            at: 0,
            src: String::new(),
            size: (0, 0),
            alt: None,
            caption: None,
            float: None,
            part: None,
            svg: None,
        },
    })
}

// ---------- 插 ----------

/// 文档里给图用的段落样式（名字是「图」「图片」「Figure」的）
fn figure_style(doc: &Document) -> Option<String> {
    let rels = patch::Rels::of(doc, doc.main_part());
    let part = rels.by_type("styles").unwrap_or("word/styles.xml");
    let x = doc.package().get_str(part).ok()?;
    let t = verify::parse(&x).ok()?;
    t.descendants()
        .filter(|n| is_el(n, NS_W, "style") && n.attribute((NS_W, "type")) == Some("paragraph"))
        .find(|s| {
            s.children()
                .find(|c| is_el(c, NS_W, "name"))
                .and_then(|n| n.attribute((NS_W, "val")))
                .is_some_and(|v| matches!(v.trim(), "图" | "图片" | "Figure" | "figure"))
        })
        .and_then(|s| s.attribute((NS_W, "styleId")))
        .map(str::to_string)
}

/// 一张新的嵌入式图（整个 `w:r`）
fn drawing_run(
    w: &str,
    r: (&str, bool),
    id: i64,
    size: (i64, i64),
    alt: Option<&str>,
    svg: bool,
    float: Option<&Float>,
) -> String {
    let (frame, position, wrap) = if let Some(f) = float {
        let wrap = match f.wrap.as_str() {
            "square" => r#"<wp:wrapSquare wrapText="bothSides"/>"#,
            "top_bottom" => "<wp:wrapTopAndBottom/>",
            _ => "<wp:wrapNone/>",
        };
        (
            "anchor",
            format!(
                r#" simplePos="0" relativeHeight="{}" behindDoc="{}" locked="0" layoutInCell="1" allowOverlap="1"><wp:simplePos x="0" y="0"/><wp:positionH relativeFrom="{}"><wp:posOffset>{}</wp:posOffset></wp:positionH><wp:positionV relativeFrom="{}"><wp:posOffset>{}</wp:posOffset></wp:positionV>"#,
                251658240 + id.min(1_895_825_406),
                i32::from(f.wrap == "behind"),
                f.x_from,
                (f.x_cm * 360000.).round() as i32,
                f.y_from,
                (f.y_cm * 360000.).round() as i32
            ),
            wrap,
        )
    } else {
        ("inline", ">".into(), "")
    };
    let (cx, cy) = size;
    let (rp, declare) = r;
    let decl = if declare {
        format!(r#" xmlns:r="{NS_R}""#)
    } else {
        String::new()
    };
    let descr = alt
        .map(|a| format!(r#" descr="{}""#, escape_attr(a)))
        .unwrap_or_default();
    let blip = incoming::blip("a", rp, &decl, RID, svg.then_some(SVG_RID));
    format!(
        r#"<{w}:r><{w}:drawing><wp:{frame} xmlns:wp="{NS_WP}" distT="0" distB="0" distL="0" distR="0"{position}<wp:extent cx="{cx}" cy="{cy}"/><wp:effectExtent l="0" t="0" r="0" b="0"/>{wrap}<wp:docPr id="{id}" name="图片 {id}"{descr}/><wp:cNvGraphicFramePr><a:graphicFrameLocks xmlns:a="{NS_A}" noChangeAspect="1"/></wp:cNvGraphicFramePr><a:graphic xmlns:a="{NS_A}"><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/picture"><pic:pic xmlns:pic="{NS_PIC}"><pic:nvPicPr><pic:cNvPr id="{id}" name="图片 {id}"/><pic:cNvPicPr><a:picLocks noChangeAspect="1" noChangeArrowheads="1"/></pic:cNvPicPr></pic:nvPicPr><pic:blipFill>{blip}<a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="{cx}" cy="{cy}"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></pic:spPr></pic:pic></a:graphicData></a:graphic></wp:{frame}></{w}:drawing></{w}:r>"#
    )
}

/// 段后面不能另起一段的（[`crate::read::Para::fixed`] 只说一种，这里都看）：交原因
fn shut(p: Node) -> Option<&'static str> {
    let kid = |n: Node<'_, '_>, name: &str| n.children().any(|c| is_el(&c, NS_W, name));
    let up = |name: &'static str| p.ancestors().skip(1).filter(move |a| is_el(a, NS_W, name));
    if up("sdt").next().is_some() {
        return Some("在内容控件里");
    }
    if up("tbl").count() > 1 {
        return Some("在表格里的表格里");
    }
    if up("tc").next().is_some_and(|tc| {
        tc.children()
            .find(|c| is_el(c, NS_W, "tcPr"))
            .and_then(|pr| pr.children().find(|c| is_el(c, NS_W, "vMerge")))
            .is_some_and(|v| v.attribute((NS_W, "val")) != Some("restart"))
    }) {
        return Some("在和上面合并了的格子里");
    }
    // 整行待删，接受以后图跟着没了
    if up("tr").any(|tr| {
        tr.children()
            .any(|c| is_el(&c, NS_W, "trPr") && kid(c, "del"))
    }) {
        return Some("所在的行正待删除（先用 word_revise 接受或拒绝）");
    }
    // 段落标记待删，接受以后和后面的段并成一段；待插的，拒绝以后也是
    let mark = p
        .children()
        .find(|c| is_el(c, NS_W, "pPr"))
        .and_then(|pp| pp.children().find(|c| is_el(c, NS_W, "rPr")))?;
    let runs_left = p.children().any(|c| is_el(&c, NS_W, "r"));
    if kid(mark, "del")
        || kid(mark, "moveFrom")
        || (runs_left && (kid(mark, "ins") || kid(mark, "moveTo")))
    {
        return Some("的段落标记有修订，可能和后面的段并成一段（先用 word_revise 接受或拒绝）");
    }
    None
}

fn plan_insert(
    cx: &Cx,
    k: usize,
    o: &ImageOp,
    sources: &mut Sources,
    ids: &mut patch::Ids,
) -> std::result::Result<Planned, Reject> {
    let para = o.para.unwrap_or(0);
    let info = patch::locate(cx.reading, para, o.starts_with.as_deref().unwrap_or(""))?;
    // 只是字不能改的段（只有图片、公式、文本框、修订、空段）后面照样能插；在域、内容控件、合并格子里的不插
    if let Some(why) = info.closed().filter(|f| {
        !matches!(
            *f,
            "只有图片" | "只有公式对象" | "公式" | "空段" | "文本框" | "修订"
        )
    }) {
        return Err((
            "not_editable",
            format!("{}是{why}，后面不能插图：换一段", info.label),
        ));
    }
    let image = load_src(o, sources)?;
    let nat = image.natural_emu();
    let tree = verify::parse(&cx.main_src).map_err(|e| ("bad_range", e.to_string()))?;
    let ps = patch::body_paras(&tree);
    let Some(p) = ps.get(para - 1).copied() else {
        return Err(("bad_range", format!("没有第 {para} 段")));
    };
    if let Some(why) = shut(p) {
        return Err((
            "not_editable",
            format!("{}{why}，后面不能插图：换一段", info.label),
        ));
    }
    if cx.doc.focus().is_some_and(|f| f.no_width) && o.width_cm.is_none() {
        return Err((
            "not_editable",
            "认不出这个文本框有多宽：写上 width_cm".to_string(),
        ));
    }
    // 段里套着文本框时，文本框的段编号排在它后面：新段接在最后一个的后面
    let last = para
        + p.descendants()
            .skip(1)
            .filter(|n| is_el(n, NS_W, "p"))
            .count();
    let body = tree
        .descendants()
        .find(|n| is_el(n, NS_W, "body"))
        .ok_or(("bad_range", "正文找不到".to_string()))?;
    let limit = width_limit(body, Some(p));
    let aspect = nat.0 / nat.1;
    let mut warnings = image.notes.clone();
    let (w, h) = match o.width_cm {
        Some(wc) => {
            let w = wc * EMU_PER_CM;
            if w > limit + 1.0 {
                push_once(&mut warnings, "给的宽度比版心（或格子）宽，缩到了版心宽");
                (limit, limit / aspect)
            } else {
                (w, w / aspect)
            }
        }
        None if nat.0 > limit => (limit, limit / aspect),
        None => nat,
    };
    let size = (w.round().max(1.0) as i64, h.round().max(1.0) as i64);
    let id = ids.doc_pr();
    let wp = w_prefix(p);
    let rp = r_prefix(p);
    let style = figure_style(cx.doc)
        .map(|s| format!(r#"<{}:pStyle {}:val="{}"/>"#, wp, wp, escape_attr(&s)))
        .unwrap_or_default();
    let keep_next = if o.caption.is_some() {
        format!("<{wp}:keepNext/>")
    } else {
        String::new()
    };
    let run = drawing_run(
        &wp,
        (&rp.0, rp.1),
        id,
        size,
        o.alt.as_deref(),
        image.svg.is_some(),
        o.float.as_ref(),
    );
    let mut xml = format!(
        r#"<{wp}:p><{wp}:pPr>{style}{keep_next}<{wp}:spacing {wp}:line="240" {wp}:lineRule="auto"/><{wp}:ind {wp}:firstLine="0" {wp}:firstLineChars="0"/><{wp}:jc {wp}:val="center"/></{wp}:pPr>{run}</{wp}:p>"#
    );
    let mut added = vec![String::new()];
    let mut field = false;
    let mut caption = None;
    if let Some(title) = &o.caption {
        let built = crate::caption::build(
            cx.doc,
            para,
            &crate::caption::Caption {
                label: "图".to_string(),
                title: title.trim().to_string(),
                style: o.caption_style.clone(),
            },
        )
        .map_err(|e| ("bad_range", e.to_string()))?;
        xml.push_str(&built.xml);
        added.push(built.plain.clone());
        for w in built.warnings {
            push_once(&mut warnings, &w);
        }
        field = built.field;
        caption = Some(built.plain);
    }
    let at = p.range().end;
    let n_added = added.len() as i64;
    let file = crate::tools::file_label(o.src.as_deref().unwrap_or("")).to_string();
    let (wcm, hcm) = (cm(size.0), cm(size.1));
    let mut label = format!(
        "在{}后面插了图片 {RID}（{file}，{wcm:.1}×{hcm:.1} cm）",
        info.label
    );
    if let Some(c) = &caption {
        let _ = write!(label, "，图题「{}」", outline::snippet(c, 30));
    }
    Ok(Planned {
        op: k,
        kind: OpKind::Insert,
        pieces: vec![(cx.main.clone(), (at, at), xml)],
        media: Some((cx.main.clone(), image)),
        deleted: Vec::new(),
        added: Some((last, added)),
        shifts: vec![Shift {
            after: last,
            by: n_added,
        }],
        caption: if caption.is_none() {
            CaptionMove::None
        } else if field {
            CaptionMove::Field
        } else {
            CaptionMove::Plain
        },
        warnings,
        done: ImageDone {
            op: k,
            what: "insert",
            index: 0,
            label,
            width_cm: Some(wcm),
            height_cm: Some(hcm),
            caption: caption.clone(),
        },
        want: super::check::Want {
            op: k,
            kind: OpKind::Insert,
            index: 0,
            at: last,
            src: o.src.clone().unwrap_or_default(),
            size,
            alt: o.alt.clone(),
            caption,
            float: o.float.clone(),
            part: None,
            svg: None,
        },
    })
}

// 测试用：写出之前改坏新包，看核对拦不拦得住
#[cfg(test)]
thread_local! {
    static TAMPER: std::cell::Cell<Option<fn(&mut crate::package::Package)>> = const { std::cell::Cell::new(None) };
}

#[cfg(all(test, feature = "samples"))]
mod tests {
    use super::*;
    use crate::package::Package;
    use crate::samples;

    fn media() -> BTreeMap<String, Vec<u8>> {
        samples::sample_images()
            .into_iter()
            .map(|(n, b)| (n.to_string(), b))
            .collect()
    }

    fn tampered(ops: &[ImageOp], f: fn(&mut Package)) -> String {
        let doc = Document::open(&samples::build_image_doc().write().unwrap()).unwrap();
        assert!(apply(&doc, ops, &media()).is_ok(), "没改坏时要过");
        TAMPER.with(|t| t.set(Some(f)));
        let r = apply(&doc, ops, &media());
        TAMPER.with(|t| t.set(None));
        match r {
            Err(Error::VerifyFailed(why)) => why,
            other => panic!("改坏了还过了：{other:?}"),
        }
    }

    #[test]
    fn catches_a_shifted_anchor() {
        let op = ImageOp {
            op: Some(OpKind::Insert),
            para: Some(4),
            starts_with: Some("正文里有".into()),
            src: Some("tall-300dpi.png".into()),
            float: Some(Float {
                wrap: "behind".into(),
                x_from: "column".into(),
                x_cm: -1.,
                y_from: "paragraph".into(),
                y_cm: 0.5,
            }),
            ..Default::default()
        };
        let why = tampered(&[op], |pkg| {
            edit_main(pkg, |xml| xml.replace(">-360000<", ">-36<"))
        });
        assert!(why.contains("偏移"), "{why}");
    }

    fn replace_2() -> Vec<ImageOp> {
        vec![ImageOp {
            op: Some(OpKind::Replace),
            index: Some(2),
            src: Some("wide.png".into()),
            ..ImageOp::default()
        }]
    }

    fn edit_main(pkg: &mut Package, f: impl Fn(String) -> String) {
        let xml = pkg.get_str("word/document.xml").unwrap();
        pkg.set("word/document.xml", f(xml).into_bytes());
    }

    #[test]
    fn catches_a_dangling_embed() {
        tampered(&replace_2(), |pkg| {
            // 新图的关系删掉，`r:embed` 指空
            let rels = pkg.get_str("word/_rels/document.xml.rels").unwrap();
            let Some(at) = rels.rfind("<Relationship ") else {
                return;
            };
            let end = at + rels[at..].find("/>").unwrap() + 2;
            let cut = format!("{}{}", &rels[..at], &rels[end..]);
            pkg.set("word/_rels/document.xml.rels", cut.into_bytes());
        });
    }

    #[test]
    fn catches_media_bytes_that_are_not_the_source() {
        let why = tampered(&replace_2(), |pkg| {
            let wide = samples::png_image(320, 120, None);
            let names: Vec<String> = pkg
                .names()
                .into_iter()
                .filter(|n| pkg.get(n) == Some(wide.as_slice()))
                .map(str::to_string)
                .collect();
            for n in names {
                let mut b = wide.clone();
                b.push(0);
                pkg.set(&n, b);
            }
        });
        assert!(why.contains("字节"), "{why}");
    }

    /// 第 2 张换成 SVG
    fn svg_2() -> Vec<ImageOp> {
        vec![ImageOp {
            src: Some("vector.svg".into()),
            ..replace_2().remove(0)
        }]
    }

    fn svg_part(pkg: &Package) -> String {
        pkg.names()
            .into_iter()
            .find(|n| n.ends_with(".svg"))
            .expect("有矢量部件")
            .to_string()
    }

    #[test]
    fn catches_a_vector_that_is_not_clean() {
        let why = tampered(&svg_2(), |pkg| {
            let name = svg_part(pkg);
            let x = pkg.get_str(&name).unwrap();
            let x = x.replace("</svg>", "<script>void(0)</script></svg>");
            pkg.set(&name, x.into_bytes());
        });
        assert!(why.contains("script"), "{why}");
        let why = tampered(&svg_2(), |pkg| {
            let name = svg_part(pkg);
            let x = pkg.get_str(&name).unwrap();
            let x = x.replace("#2a5aa0", "url(https://example.org/x)");
            pkg.set(&name, x.into_bytes());
        });
        assert!(why.contains("外面"), "{why}");
    }

    #[test]
    fn catches_a_vector_with_the_wrong_content_type() {
        let why = tampered(&svg_2(), |pkg| {
            let ct = pkg.get_str(patch::CONTENT_TYPES).unwrap();
            let ct = ct.replace("image/svg+xml", "image/png");
            pkg.set(patch::CONTENT_TYPES, ct.into_bytes());
        });
        assert!(why.contains("内容类型"), "{why}");
    }

    #[test]
    fn catches_a_vector_nobody_points_to() {
        // 扩展没写进去：部件和关系都多出来
        tampered(&svg_2(), |pkg| {
            edit_main(pkg, |x| {
                let (a, rest) = x.split_once("<a:extLst>").unwrap();
                let (_, b) = rest.split_once("</a:extLst>").unwrap();
                format!("{a}{b}")
            });
        });
    }

    #[test]
    fn catches_a_vector_on_a_picture_that_was_not_svg() {
        // 换的是 PNG，却给它挂了一份矢量
        tampered(&replace_2(), |pkg| {
            let name = "word/media/extra.svg";
            let svg = br#"<svg xmlns="http://www.w3.org/2000/svg" width="320" height="120" viewBox="0 0 320 120"/>"#;
            patch::add_part(pkg, name, svg.to_vec(), "image/svg+xml").unwrap();
            let main = "word/document.xml";
            let id = patch::add_rel(pkg, main, patch::REL_IMAGE, "media/extra.svg", false).unwrap();
            let rels = pkg.get_str("word/_rels/document.xml.rels").unwrap();
            let new = rels.rsplit("<Relationship ").nth(1).unwrap();
            let rid = new
                .split("Id=\"")
                .nth(1)
                .unwrap()
                .split('"')
                .next()
                .unwrap();
            let old = format!(r#"<a:blip r:embed="{rid}"/>"#);
            let with = incoming::blip("a", "r", "", rid, Some(&id));
            edit_main(pkg, |x| {
                assert!(x.contains(&old));
                x.replace(&old, &with)
            });
        });
    }

    #[test]
    fn catches_a_picture_left_on_its_side() {
        // 转正过的图换成一张还横着的
        let side = engine_image::samples::generate()
            .into_iter()
            .find(|(n, _)| n == "oriented-6.jpg")
            .unwrap()
            .1;
        let doc = Document::open(&samples::build_image_doc().write().unwrap()).unwrap();
        let media = BTreeMap::from([("side.jpg".to_string(), side)]);
        let mut op = replace_2();
        op[0].src = Some("side.jpg".into());
        assert!(apply(&doc, &op, &media).is_ok());
        TAMPER.with(|t| {
            t.set(Some(|pkg| {
                let name = pkg
                    .names()
                    .into_iter()
                    .find(|n| n.ends_with(".jpeg") && !n.ends_with("image3.jpeg"))
                    .unwrap()
                    .to_string();
                pkg.set(
                    &name,
                    include_bytes!("../../samples/media/sample.jpg").to_vec(),
                );
            }))
        });
        let r = apply(&doc, &op, &media);
        TAMPER.with(|t| t.set(None));
        assert!(
            matches!(&r, Err(Error::VerifyFailed(why)) if why.contains("宽高比")),
            "{r:?}"
        );
    }

    #[test]
    fn catches_another_paragraph_changed() {
        tampered(&replace_2(), |pkg| {
            edit_main(pkg, |x| x.replace("结尾的一段", "结尾的一句"));
        });
    }

    #[test]
    fn catches_a_wrong_size() {
        tampered(&replace_2(), |pkg| {
            // 新图套进 2.0×1.1 cm 的框：宽 720000 EMU，改成 2.5 cm（核对按 0.01 cm 比）
            edit_main(pkg, |x| x.replace(r#"cx="720000""#, r#"cx="900000""#));
        });
    }
}
