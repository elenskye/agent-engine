//! 清稿的独立核对（`docs/decisions.md`「对比和清稿」）：`word_clean` 写出前核对用，不调写入的代码。
//!
//! 修订那一步 `revise` 自己核对过（`verify::revisions` 的两种看法），这里核对后一步：拿修订那一步以后的文件（`mid`）
//! 和新文件比。
//! - **部件**：说好要改的以外逐字节一样，说好删的没了，没多出部件；每条关系都指得到部件。
//! - **每段的字**：每个故事部件「全部接受」「全部拒绝」两种看法（`verify::revisions::view_with`）跳过隐藏文字以后，
//!   新文件每段的字、域、公式、图、脚注引用的个数和 `mid` 一样（`mid` 里删掉的段不算，它们本来就只有隐藏的字）。
//! - **清干净了**：修订元素的个数不变（全部做完时是 0）；不剩批注起止和引用、批注部件和关系、内容类型；
//!   隐藏的 run、段落标记只剩说好留下的那几个；属性部件里那几项是空的；书签一个不少。
//!
//! 隐藏的判断在这里另写一份（直接的 `vanish` 优先，没写看字符样式链，再没写看段落样式链；带 `specVanish` 的不算）。

use std::collections::{BTreeMap, BTreeSet, HashMap};

use roxmltree::Node;

use crate::clean::{NS_CP, NS_DC, NS_EP, Options, REL_APP, REL_CORE, REL_CUSTOM};
use crate::document::Document;
use crate::package::{Package, relationships};
use crate::verify::revisions as vr;
use crate::{NS_W, patch, revisions, verify};

/// 一个故事部件说好的
#[derive(Clone, Debug, Default)]
pub(crate) struct StoryExpect {
    /// 删掉的段（`mid` 原文里的开头）
    pub(crate) dropped: BTreeSet<usize>,
    /// 留下的有字的隐藏 run
    pub(crate) kept_runs: usize,
    /// 留下的隐藏段落标记
    pub(crate) kept_marks: usize,
}

/// 说好的
#[derive(Clone, Debug, Default)]
pub(crate) struct Expect {
    pub(crate) opts: Options,
    pub(crate) stories: BTreeMap<String, StoryExpect>,
    /// 可以变的部件
    pub(crate) changed: BTreeSet<String>,
    /// 删掉的部件
    pub(crate) removed: BTreeSet<String>,
    /// 修订全做完了（新文件里不该剩修订元素）
    pub(crate) revisions_cleared: bool,
    /// settings.xml 加了「存盘时去掉个人信息」
    pub(crate) personal: bool,
}

fn w(n: &Node, name: &str) -> bool {
    n.is_element() && n.tag_name().namespace() == Some(NS_W) && n.tag_name().name() == name
}

fn on(n: &Node) -> bool {
    !matches!(
        n.attribute((NS_W, "val")),
        Some("0") | Some("false") | Some("off")
    )
}

/// 字符样式链、段落样式链上的隐藏
struct Hide {
    styles: HashMap<String, (Option<bool>, Option<String>)>,
    /// 默认段落样式
    normal: Option<String>,
}

impl Hide {
    fn of(pkg: &Package, main: &str) -> Hide {
        let path = relationships(pkg, &patch::rels_path(main))
            .into_iter()
            .find(|r| r.1.ends_with("/styles"))
            .map(|r| patch::resolve_target(main, &r.2))
            .unwrap_or_else(|| "word/styles.xml".into());
        let mut styles = HashMap::new();
        let mut normal = None;
        if let Ok(src) = pkg.get_str(&path)
            && let Ok(t) = verify::parse(&src)
        {
            for s in t.descendants().filter(|n| w(n, "style")) {
                let ty = s.attribute((NS_W, "type")).unwrap_or("");
                if ty != "character" && ty != "paragraph" {
                    continue;
                }
                let id = s.attribute((NS_W, "styleId")).unwrap_or("").to_string();
                if ty == "paragraph"
                    && normal.is_none()
                    && verify::flagged(s.attribute((NS_W, "default")))
                {
                    normal = Some(id.clone());
                }
                let mut vanish = None;
                let mut based = None;
                for c in s.children() {
                    if w(&c, "basedOn") {
                        based = c.attribute((NS_W, "val")).map(str::to_string);
                    }
                    if w(&c, "rPr") {
                        vanish = c.children().find(|x| w(x, "vanish")).map(|x| on(&x));
                    }
                }
                styles.insert(id, (vanish, based));
            }
        }
        Hide { styles, normal }
    }

    fn chain(&self, start: Option<&str>) -> Option<bool> {
        let mut seen = 0;
        let mut at = start;
        while let Some(id) = at {
            seen += 1;
            if seen > 20 {
                return None;
            }
            match self.styles.get(id) {
                Some((Some(v), _)) => return Some(*v),
                Some((None, b)) => at = b.as_deref(),
                None => return None,
            }
        }
        None
    }

    /// 段的段落样式链（没写用默认段落样式）
    fn para(&self, p: Node) -> Option<bool> {
        let style = p
            .children()
            .filter(|c| w(c, "pPr"))
            .flat_map(|pp| pp.children().filter(|c| w(c, "pStyle")))
            .find_map(|c| c.attribute((NS_W, "val")))
            .or(self.normal.as_deref());
        self.chain(style)
    }

    fn run(&self, r: Node) -> bool {
        let mut vanish = None;
        let mut style = None;
        if let Some(rpr) = r.children().find(|c| w(c, "rPr")) {
            for c in rpr.children() {
                if w(&c, "specVanish") && on(&c) {
                    return false;
                }
                if w(&c, "vanish") {
                    vanish = Some(on(&c));
                }
                if w(&c, "rStyle") {
                    style = c.attribute((NS_W, "val"));
                }
            }
        }
        if let Some(v) = vanish {
            return v;
        }
        // 开关属性：字符样式和段落样式按异或算
        let para = r
            .ancestors()
            .skip(1)
            .find(|a| w(a, "p"))
            .and_then(|p| self.para(p));
        self.chain(style).unwrap_or(false) ^ para.unwrap_or(false)
    }

    /// 这个东西在隐藏的 run 里（往上先碰到 run 而不是段）
    fn node(&self, n: Node) -> bool {
        for a in n.ancestors().skip(1) {
            if w(&a, "p") {
                return false;
            }
            if w(&a, "r") {
                return self.run(a);
            }
        }
        false
    }

    /// 有字的隐藏 run 的个数（兼容副本里的不算）
    fn runs(&self, t: &roxmltree::Document) -> usize {
        t.descendants()
            .filter(|n| w(n, "r") && !vr::in_fallback(*n) && self.run(*n))
            .filter(|r| {
                r.children()
                    .any(|c| w(&c, "t") && !c.text().unwrap_or("").is_empty())
            })
            .count()
    }
}

/// 隐藏的段落标记的个数（兼容副本里的不算）：段落标记上直接写的 `vanish`，没写看段落样式链
fn marks(t: &roxmltree::Document, hide: &Hide) -> usize {
    t.descendants()
        .filter(|n| w(n, "p") && !vr::in_fallback(*n))
        .filter(|p| {
            let rpr = p
                .children()
                .filter(|c| w(c, "pPr"))
                .flat_map(|pp| pp.children().filter(|c| w(c, "rPr")))
                .next();
            match rpr {
                Some(r) if r.children().any(|c| w(&c, "specVanish") && on(&c)) => false,
                Some(r) if r.children().any(|c| w(&c, "vanish")) => {
                    r.children().any(|c| w(&c, "vanish") && on(&c))
                }
                _ => hide.para(*p).unwrap_or(false),
            }
        })
        .count()
}

pub(crate) fn verify(mid: &Document, bytes: &[u8], ex: &Expect) -> Result<(), String> {
    let new = Document::open(bytes).map_err(|e| format!("新文件打不开：{e}"))?;
    patch::read_all(&new).map_err(|e| format!("新文件读不了：{e}"))?;
    let (mp, np) = (mid.package(), new.package());
    let main = mid.main_part();

    // 部件
    for e in &mp.entries {
        let gone = ex.removed.contains(&e.name);
        match np.get(&e.name) {
            None if gone => {}
            None => return Err(format!("部件 {} 不见了", e.name)),
            Some(_) if gone => return Err(format!("部件 {} 应该删掉", e.name)),
            Some(b) if !ex.changed.contains(&e.name) && b != e.data.as_slice() => {
                return Err(format!("部件 {} 不该变", e.name));
            }
            _ => {}
        }
    }
    if let Some(e) = np.entries.iter().find(|e| mp.get(&e.name).is_none()) {
        return Err(format!("多了部件 {}", e.name));
    }
    for path in np.names().into_iter().filter(|n| n.ends_with(".rels")) {
        let Some((dir, name)) = path.rsplit_once("_rels/") else {
            continue;
        };
        let source = format!("{dir}{}", name.strip_suffix(".rels").unwrap_or(name));
        for (_, _, target, mode) in relationships(np, path) {
            let to = patch::resolve_target(&source, &target);
            if mode != "External" && np.get(&to).is_none() && mp.get(&to).is_some() {
                return Err(format!("{path} 里的关系指着删掉的部件 {to}"));
            }
        }
    }

    // 故事部件
    let hide = Hide::of(np, main);
    let hidden_on = ex.opts.hidden;
    for part in revisions::story_order(mp, main) {
        let (Ok(a), Ok(b)) = (mp.get_str(&part), np.get_str(&part)) else {
            continue;
        };
        let se = ex.stories.get(&part).cloned().unwrap_or_default();
        let ta = verify::parse(&a).map_err(|e| format!("{part}：{e}"))?;
        let tb = verify::parse(&b).map_err(|e| format!("{part}：{e}"))?;
        let (ra, rb) = (vr::count(&a)?, vr::count(&b)?);
        if ra != rb {
            return Err(format!("{part}：修订元素从 {ra} 个变成了 {rb} 个"));
        }
        if ex.revisions_cleared && rb != 0 {
            return Err(format!("{part}：修订都做完了，可还剩 {rb} 个修订元素"));
        }
        if ex.opts.comments
            && let Some(n) = tb.descendants().find(|n| {
                w(n, "commentRangeStart") || w(n, "commentRangeEnd") || w(n, "commentReference")
            })
        {
            return Err(format!("{part}：还剩批注的 {}", n.tag_name().name()));
        }
        if hidden_on {
            let left = hide.runs(&tb);
            if left != se.kept_runs {
                return Err(format!(
                    "{part}：应该留下 {} 处隐藏的字（域、公式、文本框、修订里的），实际 {left} 处",
                    se.kept_runs
                ));
            }
            let left = marks(&tb, &hide);
            if left != se.kept_marks {
                return Err(format!(
                    "{part}：应该留下 {} 个隐藏的段落标记，实际 {left} 个",
                    se.kept_marks
                ));
            }
        }
        // 删掉的段：本来只有隐藏的字，没有图、域、公式、书签这些
        for at in &se.dropped {
            let Some(p) = ta
                .descendants()
                .find(|n| w(n, "p") && n.range().start == *at)
            else {
                return Err(format!("{part}：删掉的段对不上"));
            };
            for d in p.descendants().skip(1) {
                if w(&d, "t") && !d.text().unwrap_or("").is_empty() && !hide.node(d) {
                    return Err(format!(
                        "{part}：删掉的段里有看得见的字「{}」",
                        d.text().unwrap_or("")
                    ));
                }
                let name = d.tag_name().name();
                if d.is_element()
                    && matches!(
                        name,
                        "drawing"
                            | "pict"
                            | "object"
                            | "oMath"
                            | "fldChar"
                            | "fldSimple"
                            | "footnoteReference"
                            | "endnoteReference"
                            | "bookmarkStart"
                            | "bookmarkEnd"
                            | "sectPr"
                    )
                {
                    return Err(format!("{part}：删掉的段里有 {name}"));
                }
            }
        }
        let skip_a = |n: Node| {
            if w(&n, "p") {
                return se.dropped.contains(&n.range().start);
            }
            hidden_on && hide.node(n)
        };
        let skip_b = |n: Node| !w(&n, "p") && hidden_on && hide.node(n);
        for (accept, label) in [(true, "全部接受"), (false, "全部拒绝")] {
            let va = vr::view_with(&a, &|_| accept, &skip_a)?;
            let vb = vr::view_with(&b, &|_| accept, &skip_b)?;
            if va.paras.len() != vb.paras.len() {
                return Err(format!(
                    "{part}：{label}的看法应该 {} 段，新文件 {} 段",
                    va.paras.len(),
                    vb.paras.len()
                ));
            }
            if let Some(i) = (0..va.paras.len()).find(|i| va.paras[*i] != vb.paras[*i]) {
                return Err(format!(
                    "{part}：{label}的看法第 {} 段应该是「{}」，新文件是「{}」",
                    i + 1,
                    crate::outline::snippet(&va.paras[i], 40),
                    crate::outline::snippet(&vb.paras[i], 40)
                ));
            }
            if va != vb {
                return Err(format!(
                    "{part}：{label}的看法里域、公式、图片或脚注引用的个数变了"
                ));
            }
        }
        let (sa, sb) = (
            verify::story_of(&a).map_err(|e| e.to_string())?,
            verify::story_of(&b).map_err(|e| e.to_string())?,
        );
        if sa.ids.get("书签") != sb.ids.get("书签") {
            return Err(format!("{part}：书签变了"));
        }
    }

    // 批注部件
    if ex.opts.comments {
        let rels = relationships(np, &patch::rels_path(main));
        let ct = np
            .get_str(patch::CONTENT_TYPES)
            .map_err(|e| e.to_string())?;
        for (ty, default, ctype, _) in &crate::comments::KINDS[..4] {
            if np.get(default).is_some() {
                return Err(format!("还有批注部件 {default}"));
            }
            if rels.iter().any(|r| r.1.rsplit('/').next() == Some(*ty)) {
                return Err(format!("还有 {ty} 的关系"));
            }
            if ct.contains(&format!("\"{ctype}\"")) {
                return Err(format!("内容类型里还有 {ty}"));
            }
        }
    }

    // 属性
    let root_rels = relationships(np, "_rels/.rels");
    let part_of = |ty: &str| {
        root_rels
            .iter()
            .find(|r| r.3 != "External" && r.1.rsplit('/').next() == Some(ty))
            .map(|r| patch::resolve_target("", &r.2))
    };
    let filled = |src: &str, ns: &str, name: &str| -> Option<String> {
        let t = verify::parse(src).ok()?;
        t.root_element()
            .children()
            .find(|n| {
                n.is_element()
                    && n.tag_name().namespace() == Some(ns)
                    && n.tag_name().name() == name
            })
            .map(|n| {
                n.descendants()
                    .filter(|d| d.is_text())
                    .map(|d| d.text().unwrap_or(""))
                    .collect::<String>()
                    .trim()
                    .to_string()
            })
            .filter(|s| !s.is_empty())
    };
    if let Some(core) = part_of(REL_CORE)
        && let Ok(src) = np.get_str(&core)
    {
        let mut empty: Vec<(&str, &str)> = Vec::new();
        if ex.opts.properties {
            empty.extend([
                (NS_DC, "creator"),
                (NS_CP, "lastModifiedBy"),
                (NS_CP, "lastPrinted"),
            ]);
            if filled(&src, NS_CP, "revision").is_some_and(|v| v != "1") {
                return Err("修订次数没改成 1".into());
            }
        }
        if ex.opts.title {
            empty.extend([
                (NS_DC, "title"),
                (NS_DC, "subject"),
                (NS_CP, "keywords"),
                (NS_DC, "description"),
            ]);
        }
        for (ns, name) in empty {
            if filled(&src, ns, name).is_some() {
                return Err(format!("{core} 的 {name} 还有内容"));
            }
        }
    }
    if ex.opts.properties {
        if let Some(app) = part_of(REL_APP)
            && let Ok(src) = np.get_str(&app)
        {
            for name in ["Company", "Manager", "HyperlinkBase"] {
                if filled(&src, NS_EP, name).is_some() {
                    return Err(format!("{app} 的 {name} 还有内容"));
                }
            }
            if filled(&src, NS_EP, "Template").is_some_and(|t| t.contains(['/', '\\'])) {
                return Err(format!("{app} 的 Template 还带着路径"));
            }
        }
        if part_of(REL_CUSTOM).is_some() {
            return Err("还有自定义属性（custom.xml）".into());
        }
        if let Some(s) = settings_of(np, main)
            && verify::parse(&s)
                .map_err(|e| e.to_string())?
                .root_element()
                .children()
                .any(|c| w(&c, "attachedTemplate"))
        {
            return Err("settings.xml 里还有 attachedTemplate".into());
        }
    }
    if ex.personal {
        let s = settings_of(np, main).ok_or("没有 settings.xml")?;
        let t = verify::parse(&s).map_err(|e| e.to_string())?;
        for name in ["removePersonalInformation", "removeDateAndTime"] {
            if !t.root_element().children().any(|c| w(&c, name) && on(&c)) {
                return Err(format!("settings.xml 里没有 {name}"));
            }
        }
    }
    Ok(())
}

fn settings_of(pkg: &Package, main: &str) -> Option<String> {
    let path = relationships(pkg, &patch::rels_path(main))
        .into_iter()
        .find(|r| r.1.ends_with("/settings"))
        .map(|r| patch::resolve_target(main, &r.2))?;
    pkg.get_str(&path).ok()
}
