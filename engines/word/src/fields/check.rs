//! 重算以后的独立核对（另一条路：自己用 roxmltree 把新、旧文件的域和书签读一遍，不用 `scan`、`calc`）：
//!
//! - 没改到的部件逐字节一样；改到的部件每段除了域的结果，字一字不差；域代码一个不少、一个不变；
//! - 域的结果只在说好的几处变，变成说好的字；
//! - 每个算了的 `SEQ` 等于自己数出来的号（正文里，`\r`、`\c`、`\s`、`\h` 和数字格式；脚注里也有同名 SEQ 的不比）；
//! - 每个算了的只取字的 `REF`（没有 `\n`、`\r`、`\w`、`\t`、`\p`）等于新文件里书签包着的字。

use std::collections::{BTreeMap, HashMap, HashSet};

use roxmltree::Node;

use crate::document::Document;
use crate::{NS_W, verify};

/// 说好的
#[derive(Default)]
pub(crate) struct Expect {
    /// 改到的部件
    pub(crate) parts: HashSet<String>,
    /// （部件，部件里第几个域）→（原来的结果，新的结果），给人看的写法（不间断连字符是「-」）
    pub(crate) changed: HashMap<(String, usize), (String, String)>,
    /// 算了的 SEQ（正文部件里第几个域）
    pub(crate) seq: HashSet<usize>,
    /// 算了的只取字的 REF（部件，第几个域）
    pub(crate) refs: HashSet<(String, usize)>,
    /// 正文每段的标题级别（下标是段号 - 1）
    pub(crate) heads: Vec<u8>,
}

/// 读出来的一个域
#[derive(Clone, Debug)]
struct F {
    para: usize,
    instr: String,
    result: String,
    copy: bool,
    in_code: bool,
}

#[derive(Default)]
struct Ex {
    /// 每段（按文件先后）不在域结果里的字
    paras: Vec<String>,
    fields: Vec<F>,
    /// 书签名（小写）→ 包着的字
    marks: HashMap<String, String>,
    /// 正文里每个脚注引用前面有几个域（脚注里的 SEQ 插在这里数）
    note_refs: Vec<(usize, i64)>,
}

struct Open {
    k: usize,
    code: bool,
    simple: bool,
}

struct Reader {
    ex: Ex,
    /// 段的栈（文本框里的段套在外面那段里）
    para_stack: Vec<usize>,
    fields: Vec<Open>,
    marks: HashMap<String, (String, String)>,
    copy: usize,
}

const MC: &str = "http://schemas.openxmlformats.org/markup-compatibility/2006";

impl Reader {
    fn text(&mut self, s: &str) {
        if self.fields.iter().any(|o| o.code) {
            return;
        }
        for o in &self.fields {
            self.ex.fields[o.k].result.push_str(s);
        }
        if self.fields.is_empty()
            && let Some(&p) = self.para_stack.last()
        {
            self.ex.paras[p].push_str(s);
        }
        for (_, t) in self.marks.values_mut() {
            t.push_str(s);
        }
    }

    fn math_text(&mut self, s: &str) {
        if self.fields.is_empty() {
            for (_, t) in self.marks.values_mut() {
                t.push_str(s);
            }
        } else {
            self.text(s);
        }
    }

    fn open(&mut self, instr: String, simple: bool) {
        let in_code = self.fields.iter().any(|o| o.code);
        let k = self.ex.fields.len();
        self.ex.fields.push(F {
            // 段号从 1 起
            para: self.para_stack.last().map_or(0, |p| p + 1),
            instr,
            result: String::new(),
            copy: self.copy > 0,
            in_code,
        });
        self.fields.push(Open {
            k,
            code: !simple,
            simple,
        });
    }

    fn walk(&mut self, n: Node) {
        for c in n.children().filter(|c| c.is_element()) {
            let ns = c.tag_name().namespace();
            let name = c.tag_name().name();
            if ns == Some(MC) && name == "Fallback" {
                self.copy += 1;
                self.walk(c);
                self.copy -= 1;
                continue;
            }
            if ns == Some(crate::NS_M)
                && name == "t"
                && self.fields.is_empty()
                && self.marks.is_empty()
            {
                continue;
            }
            if ns == Some(crate::NS_M) && name == "d" {
                let props = c.children().find(|n| n.has_tag_name((crate::NS_M, "dPr")));
                for (k, arg) in c
                    .children()
                    .filter(|n| n.has_tag_name((crate::NS_M, "e")))
                    .map(Some)
                    .chain(std::iter::once(None))
                    .enumerate()
                {
                    let (key, default) = match (arg, k) {
                        (None, _) => ("endChr", ")"),
                        (Some(_), 0) => ("begChr", "("),
                        _ => ("sepChr", "|"),
                    };
                    let val = props
                        .and_then(|p| p.children().find(|n| n.has_tag_name((crate::NS_M, key))))
                        .map_or(default, |n| n.attribute((crate::NS_M, "val")).unwrap_or(""));
                    self.math_text(val);
                    if let Some(e) = arg {
                        self.walk(e);
                    }
                }
                continue;
            }
            if ns == Some(crate::NS_M) && name != "t" {
                self.walk(c);
                continue;
            }
            let name = if c.has_tag_name((crate::NS_M, "t"))
                && self.fields.last().is_some_and(|f| f.code)
            {
                "instrText"
            } else {
                name
            };
            if ns != Some(NS_W) && ns != Some(crate::NS_M) {
                self.walk(c);
                continue;
            }
            match name {
                "p" => {
                    let k = self.ex.paras.len();
                    self.ex.paras.push(String::new());
                    self.para_stack.push(k);
                    self.walk(c);
                    self.para_stack.pop();
                }
                "del" | "moveFrom" | "pPr" | "rPr" | "sectPr" | "tblPr" | "trPr" | "tcPr"
                | "sdtPr" | "tblGrid" => {}
                "t" if ns == Some(crate::NS_M) => self.math_text(c.text().unwrap_or("")),
                "t" => self.text(c.text().unwrap_or("")),
                "tab" => self.text("\t"),
                "br" | "cr" => self.text("\n"),
                "noBreakHyphen" => self.text("-"),
                "instrText" => {
                    if let Some(o) = self.fields.last()
                        && o.code
                    {
                        let k = o.k;
                        self.ex.fields[k].instr.push_str(c.text().unwrap_or(""));
                    }
                }
                "fldChar" => match c.attribute((NS_W, "fldCharType")) {
                    Some("begin") => self.open(String::new(), false),
                    Some("separate") => {
                        if let Some(o) = self.fields.last_mut()
                            && !o.simple
                        {
                            o.code = false;
                        }
                    }
                    Some("end") if self.fields.last().is_some_and(|o| !o.simple) => {
                        self.fields.pop();
                    }
                    _ => {}
                },
                "fldSimple" => {
                    self.open(c.attribute((NS_W, "instr")).unwrap_or("").to_string(), true);
                    self.walk(c);
                    self.fields.pop();
                }
                "footnoteReference" | "endnoteReference" => {
                    if self.copy == 0
                        && name == "footnoteReference"
                        && let Some(id) = c
                            .attribute((NS_W, "id"))
                            .and_then(|v| v.parse::<i64>().ok())
                    {
                        self.ex.note_refs.push((self.ex.fields.len(), id));
                    }
                }
                "bookmarkStart" => {
                    if let (Some(id), Some(nm)) =
                        (c.attribute((NS_W, "id")), c.attribute((NS_W, "name")))
                    {
                        self.marks
                            .insert(id.to_string(), (nm.to_lowercase(), String::new()));
                    }
                }
                "bookmarkEnd" => {
                    if let Some(id) = c.attribute((NS_W, "id"))
                        && let Some((nm, t)) = self.marks.remove(id)
                    {
                        self.ex.marks.entry(nm).or_insert(t);
                    }
                }
                _ => self.walk(c),
            }
        }
    }
}

fn read(xml: &str) -> Result<Ex, String> {
    let tree = verify::parse(xml).map_err(|e| e.to_string())?;
    let mut r = Reader {
        ex: Ex::default(),
        para_stack: Vec::new(),
        fields: Vec::new(),
        marks: HashMap::new(),
        copy: 0,
    };
    r.walk(tree.root_element());
    Ok(r.ex)
}

/// 自己数的 SEQ（正文部件；`heads` 是每段的标题级别）：第几个域 → 号；数不了的（格式不认）不在里面
fn count_seq(ex: &Ex, heads: &[u8], skip_names: &HashSet<String>) -> BTreeMap<usize, String> {
    let mut out = BTreeMap::new();
    // 名字 → （数到几，上次用的时候各级标题数到几）
    let mut names: HashMap<String, (i64, [u64; 10])> = HashMap::new();
    let mut ticks = [0u64; 10];
    let mut next_para = 1;
    for (k, f) in ex.fields.iter().enumerate() {
        // 先过这个域所在段和它前面的标题段
        while next_para <= f.para {
            let h = heads.get(next_para - 1).copied().unwrap_or(0) as usize;
            if h > 0 {
                for t in ticks.iter_mut().skip(h) {
                    *t += 1;
                }
            }
            next_para += 1;
        }
        if f.copy || f.in_code {
            continue;
        }
        let words: Vec<&str> = f.instr.split_whitespace().collect();
        if words.first().is_none_or(|w| !w.eq_ignore_ascii_case("SEQ")) || words.len() < 2 {
            continue;
        }
        let name = words[1].to_lowercase();
        if skip_names.contains(&name) {
            continue;
        }
        let arg = |s: &str| {
            words
                .iter()
                .position(|w| w.eq_ignore_ascii_case(s))
                .and_then(|i| words.get(i + 1))
                .copied()
        };
        let has = |s: &str| words.iter().any(|w| w.eq_ignore_ascii_case(s));
        let e = names.entry(name).or_insert((0, [0; 10]));
        if let Some(l) = arg("\\s").and_then(|v| v.parse::<usize>().ok()) {
            let l = l.clamp(1, 9);
            if e.1[l] != ticks[l] {
                e.0 = 0;
            }
        }
        let v = if let Some(r) = arg("\\r").and_then(|v| v.parse::<i64>().ok()) {
            e.0 = r;
            r
        } else if has("\\c") {
            e.0
        } else {
            e.0 += 1;
            e.0
        };
        e.1 = ticks;
        let fmt = words
            .iter()
            .enumerate()
            .filter(|(_, w)| **w == "\\*")
            .filter_map(|(i, _)| words.get(i + 1))
            .find(|w| {
                !w.eq_ignore_ascii_case("MERGEFORMAT") && !w.eq_ignore_ascii_case("CHARFORMAT")
            });
        let shown = match fmt {
            _ if has("\\h") && fmt.is_none() => Some(String::new()),
            None => Some(v.to_string()),
            Some(fm) => super::calc::seq_format(v, fm),
        };
        if let Some(s) = shown {
            out.insert(k, s);
        }
    }
    out
}

/// 核对重算交的新文件；不过交原因
pub(crate) fn verify(
    old: &Document,
    bytes: &[u8],
    parts: &[String],
    main: &str,
    ex: &Expect,
) -> Result<(), String> {
    let new = crate::verify::pkg::open(bytes).map_err(|e| format!("新文件打不开：{e}"))?;
    let (op, np) = (old.package(), new.package());
    for e in &op.entries {
        match np.get(&e.name) {
            None => return Err(format!("部件 {} 不见了", e.name)),
            Some(b) if !ex.parts.contains(&e.name) && b != e.data.as_slice() => {
                return Err(format!("部件 {} 不该变", e.name));
            }
            _ => {}
        }
    }
    if np.entries.len() != op.entries.len() {
        return Err("部件多了".into());
    }
    let mut new_body: Option<Ex> = None;
    let mut notes_seq: HashSet<String> = HashSet::new();
    let mut marks: HashMap<String, String> = HashMap::new();
    let mut reads: Vec<(String, Ex)> = Vec::new();
    for part in parts {
        let a = read(&op.get_str(part).map_err(|e| e.to_string())?)?;
        let b = read(&np.get_str(part).map_err(|e| e.to_string())?)?;
        if a.paras.len() != b.paras.len() {
            return Err(format!("{part}：段数变了"));
        }
        for (k, (x, y)) in a.paras.iter().zip(&b.paras).enumerate() {
            if x != y {
                return Err(format!("{part} 第 {} 段：域结果以外的字变了", k + 1));
            }
        }
        if a.fields.len() != b.fields.len() {
            return Err(format!("{part}：域的个数变了"));
        }
        for (k, (x, y)) in a.fields.iter().zip(&b.fields).enumerate() {
            if x.instr != y.instr {
                return Err(format!("{part}：第 {} 个域的代码变了", k + 1));
            }
            match ex.changed.get(&(part.clone(), k)) {
                Some((before, after)) => {
                    if &x.result != before || &y.result != after {
                        return Err(format!(
                            "{part}：第 {} 个域（{}）的结果应该从「{before}」变成「{after}」，读回来是「{}」",
                            k + 1,
                            y.instr.trim(),
                            y.result
                        ));
                    }
                }
                None if x.result != y.result => {
                    return Err(format!(
                        "{part}：第 {} 个域（{}）的结果不该变",
                        k + 1,
                        y.instr.trim()
                    ));
                }
                None => {}
            }
        }
        if part != main {
            for f in &b.fields {
                let w: Vec<&str> = f.instr.split_whitespace().collect();
                if w.first().is_some_and(|x| x.eq_ignore_ascii_case("SEQ"))
                    && let Some(n) = w.get(1)
                {
                    notes_seq.insert(n.to_lowercase());
                }
            }
        }
        for (k, v) in &b.marks {
            marks.entry(k.clone()).or_insert_with(|| v.clone());
        }
        reads.push((part.clone(), b));
    }
    for (part, b) in reads {
        if part == main {
            new_body = Some(b);
        } else {
            check_refs(&part, &b, &marks, ex)?;
        }
    }
    // 正文部件没改到时也要核对算了的 SEQ、REF：读一遍新的
    let body = match new_body {
        Some(b) => b,
        None => read(&np.get_str(main).map_err(|e| e.to_string())?)?,
    };
    for (k, v) in &body.marks {
        marks.entry(k.clone()).or_insert_with(|| v.clone());
    }
    check_refs(main, &body, &marks, ex)?;
    let counted = count_seq(&body, &ex.heads, &notes_seq);
    for k in &ex.seq {
        let Some(f) = body.fields.get(*k) else {
            return Err(format!("正文第 {} 个域不见了", k + 1));
        };
        if let Some(want) = counted.get(k)
            && *want != f.result
        {
            return Err(format!(
                "题注编号（{}）应该是「{want}」，读回来是「{}」",
                f.instr.trim(),
                f.result
            ));
        }
    }
    Ok(())
}

fn check_refs(
    part: &str,
    b: &Ex,
    marks: &HashMap<String, String>,
    ex: &Expect,
) -> Result<(), String> {
    for (k, f) in b.fields.iter().enumerate() {
        if !ex.refs.contains(&(part.to_string(), k)) {
            continue;
        }
        let Some(name) = f.instr.split_whitespace().nth(1) else {
            continue;
        };
        let name = name.trim_matches('"').to_lowercase();
        let Some(text) = marks.get(&name) else {
            return Err(format!("交叉引用（{}）的书签读不到", f.instr.trim()));
        };
        if *text != f.result {
            return Err(format!(
                "交叉引用（{}）应该是书签里的「{text}」，读回来是「{}」",
                f.instr.trim(),
                f.result
            ));
        }
    }
    Ok(())
}
