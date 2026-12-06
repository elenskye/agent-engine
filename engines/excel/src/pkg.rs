//! OOXML 包（读的 `xlsx.rs` 和各写入器共用）：部件路径和关系的换算、按真解压的字节卡上限。
//! 核对（`verify/`）不用这里，自己在 `verify/pkg.rs` 另写一份，两边换算错了不会一起错。

use crate::xml::attr;
use quick_xml::Reader;
use quick_xml::events::Event;
use std::io::Read;

// ---------- 卡上限 ----------

/// 解压出来的部件超过上限（放在 io 错误里带出来）。
#[derive(Debug)]
struct PartTooLarge;

impl std::fmt::Display for PartTooLarge {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "part too large")
    }
}

impl std::error::Error for PartTooLarge {}

/// 解压时数着字节，超过上限就报错（防压缩炸弹：声明的大小可能是假的）。
pub(crate) struct Limited<R> {
    pub(crate) inner: R,
    pub(crate) left: u64,
}

impl<R: Read> Read for Limited<R> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        let n = self.inner.read(buf)?;
        if n as u64 > self.left {
            return Err(std::io::Error::other(PartTooLarge));
        }
        self.left -= n as u64;
        Ok(n)
    }
}

pub(crate) fn is_too_large(e: &std::io::Error) -> bool {
    e.get_ref().is_some_and(|x| x.is::<PartTooLarge>())
}

// ---------- 路径 ----------

/// 部件所在的目录（带结尾的 `/`）。
pub(crate) fn dir_of(part: &str) -> &str {
    part.rfind('/').map_or("", |i| &part[..=i])
}

/// 部件的关系文件。根的关系（`""`）是 `_rels/.rels`。
pub(crate) fn rels_of(part: &str) -> String {
    let (dir, file) = part.rsplit_once('/').unwrap_or(("", part));
    if dir.is_empty() {
        format!("_rels/{file}.rels")
    } else {
        format!("{dir}/_rels/{file}.rels")
    }
}

/// 关系文件 → 它是谁的关系；不是关系文件交 `None`。
pub(crate) fn owner_of(rels: &str) -> Option<String> {
    let (dir, file) = rels.rsplit_once('/').unwrap_or(("", rels));
    let file = file.strip_suffix(".rels")?;
    if dir == "_rels" {
        return Some(file.to_string());
    }
    let dir = dir.strip_suffix("/_rels")?;
    Some(format!("{dir}/{file}"))
}

/// 关系里的 Target → 包里的路径（相对 `base` 目录，带结尾的 `/`；`/` 开头的从根算；`..` 往上）。
pub(crate) fn resolve(base: &str, target: &str) -> String {
    let joined = match target.strip_prefix('/') {
        Some(abs) => abs.to_string(),
        None => format!("{base}{target}"),
    };
    let mut parts: Vec<&str> = vec![];
    for p in joined.split('/') {
        match p {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            p => parts.push(p),
        }
    }
    parts.join("/")
}

/// 从 `from` 所在目录到 `to` 的相对写法（`to` 不在同一棵目录下时写成 `/` 开头的绝对路径，Excel 都认）。
pub(crate) fn relative(from: &str, to: &str) -> String {
    let base: Vec<&str> = dir_of(from).split('/').filter(|s| !s.is_empty()).collect();
    let target: Vec<&str> = to.split('/').collect();
    let common = base.iter().zip(&target).take_while(|(a, b)| a == b).count();
    if common == 0 && !base.is_empty() {
        return format!("/{to}");
    }
    format!(
        "{}{}",
        "../".repeat(base.len() - common),
        target[common..].join("/")
    )
}

// ---------- 关系 ----------

/// 一条关系。`target` 是包里的路径（外部的照原样）。
#[derive(Debug, Clone)]
pub(crate) struct Rel {
    pub id: String,
    /// 类型的全文和最后一段（`worksheet`、`drawing`…）。
    pub ty: String,
    pub kind: String,
    pub target: String,
    pub external: bool,
}

impl Rel {
    pub fn is(&self, kind: &str) -> bool {
        self.kind == kind
    }
}

/// 解析关系部件；`base` 是关系所属部件的目录（`dir_of`）。读不懂的地方停下，交已经认出的。
pub(crate) fn parse_rels(xml: &str, base: &str) -> Vec<Rel> {
    let mut out = vec![];
    let mut r = Reader::from_str(xml);
    loop {
        match r.read_event() {
            Ok(Event::Empty(e) | Event::Start(e)) if e.local_name().as_ref() == "Relationship" => {
                let (Some(id), Some(ty), Some(target)) =
                    (attr(&e, "Id"), attr(&e, "Type"), attr(&e, "Target"))
                else {
                    continue;
                };
                let external = attr(&e, "TargetMode").is_some_and(|m| m == "External");
                let kind = ty.rsplit('/').next().unwrap_or("").to_string();
                let target = if external {
                    target
                } else {
                    resolve(base, &target)
                };
                out.push(Rel {
                    id,
                    ty,
                    kind,
                    target,
                    external,
                });
            }
            Ok(Event::Eof) | Err(_) => break,
            _ => {}
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths() {
        assert_eq!(
            resolve("xl/", "worksheets/sheet1.xml"),
            "xl/worksheets/sheet1.xml"
        );
        assert_eq!(
            resolve("xl/worksheets/", "../drawings/drawing1.xml"),
            "xl/drawings/drawing1.xml"
        );
        assert_eq!(
            resolve("xl/", "/xl/charts/chart1.xml"),
            "xl/charts/chart1.xml"
        );
        assert_eq!(rels_of("xl/workbook.xml"), "xl/_rels/workbook.xml.rels");
        assert_eq!(rels_of("workbook.xml"), "_rels/workbook.xml.rels");
        assert_eq!(
            owner_of("xl/_rels/workbook.xml.rels").unwrap(),
            "xl/workbook.xml"
        );
        assert_eq!(owner_of("_rels/.rels").unwrap(), "");
        assert_eq!(
            relative("xl/worksheets/sheet1.xml", "xl/drawings/drawing1.xml"),
            "../drawings/drawing1.xml"
        );
        assert_eq!(
            relative("xl/drawings/drawing1.xml", "xl/charts/chart2.xml"),
            "../charts/chart2.xml"
        );
        assert_eq!(
            relative("xl/workbook.xml", "xl/worksheets/sheet1.xml"),
            "worksheets/sheet1.xml"
        );
        assert_eq!(
            relative("book/workbook.xml", "xl/charts/c.xml"),
            "/xl/charts/c.xml"
        );
    }
}
