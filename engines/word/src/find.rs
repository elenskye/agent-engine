//! 统一的 find（engine-core 的 `Finder`，设计稿 §4）。
//!
//! 单元是「读」的一段：纯文字（域代码、删除的文字、公式不算，插入的字算），兼容副本（`mc:Fallback`）跳过。
//! 先找正文（含表格、文本框），再找脚注和尾注、页眉页脚、批注。位置是 [`WordLoc`]：所在容器、段落编号、
//! 段内第几个字（从 0 起）；`label` 是给人看的写法（「第 37 段」「表格 2 第 3 行第 1 格（第 52 段）」「脚注 4」）。

use engine_core::Cancel;
use engine_core::find::{Finder, Found, Query, Source};
use serde::Serialize;

use crate::read::{Container, Para, Parts, Reading};
use crate::{Error, Result};

/// 一处命中在文档里的位置
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct WordLoc {
    /// 所在容器（JSON 里展开：`"in": "table", "table": 2, "row": 3, "col": 1`）
    #[serde(flatten)]
    pub container: Container,
    /// 段落编号：正文（含表格、文本框）用全文的编号，脚注、页眉、批注里从 1 编
    pub para: usize,
    /// 这一段的稳定编号（和「读」的 `key` 一样）
    pub key: String,
    /// 给人看的位置
    pub label: String,
    /// 段内第几个字到第几个字（Unicode 字符，从 0 起，不含后一个）
    pub chars: [usize; 2],
}

/// 在哪里找
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Scope {
    pub parts: Parts,
    /// 只在这些正文段落里找（每项含两头）。脚注、尾注、批注跟着引用它们的段落走，页眉页脚不找
    pub paras: Option<Vec<(usize, usize)>>,
}

impl Default for Scope {
    fn default() -> Self {
        Scope {
            parts: Parts::ALL,
            paras: None,
        }
    }
}

/// 段落范围的写法：`"35"`、`"10-200"`、`"100-"`（到最后），几段用逗号隔开（`"1-5,8,20-"`）
pub fn paras(spec: &str) -> Result<Vec<(usize, usize)>> {
    let bad = || {
        Error::BadRange(format!(
            "段落范围写法不对：「{}」。写成 \"35\"、\"10-200\" 或 \"100-\"，几段用逗号隔开",
            spec.chars().take(40).collect::<String>()
        ))
    };
    let mut out = Vec::new();
    for piece in spec
        .split([',', '，'])
        .map(str::trim)
        .filter(|p| !p.is_empty())
    {
        let num = |s: &str| s.trim().parse::<usize>().ok().filter(|n| *n >= 1);
        let range = match piece.split_once(['-', '–', '—', '~']) {
            None => num(piece).map(|n| (n, n)),
            Some((a, b)) if b.trim().is_empty() => num(a).map(|a| (a, usize::MAX)),
            Some((a, b)) => match (num(a), num(b)) {
                (Some(a), Some(b)) if a <= b => Some((a, b)),
                _ => None,
            },
        };
        out.push(range.ok_or_else(bad)?);
    }
    if out.is_empty() {
        return Err(bad());
    }
    Ok(out)
}

/// 在一份整份读出的 `Reading`（`ReadOptions::ALL`，`parts` 和 `scope.parts` 一样）里找。
pub fn find(
    reading: &Reading,
    query: &Query,
    scope: &Scope,
    cancel: &Cancel,
) -> Result<Found<WordLoc>> {
    let within = |n: usize| {
        scope
            .paras
            .as_ref()
            .is_none_or(|r| r.iter().any(|(a, b)| n >= *a && n <= *b))
    };
    if let Some(ranges) = &scope.paras
        && let Some((a, _)) = ranges.iter().find(|(a, _)| *a > reading.total.max(1))
    {
        return Err(Error::BadRange(format!(
            "没有第 {a} 段：正文一共 {} 段",
            reading.total
        )));
    }
    let mut units: Vec<&Para> = Vec::new();
    if scope.parts.body {
        units.extend(reading.paras.iter().filter(|p| within(p.para)));
    }
    let follows = |p: &&Para| scope.paras.is_none() || p.at.is_some_and(within);
    if scope.parts.notes {
        units.extend(reading.notes.iter().filter(follows));
    }
    if scope.parts.headers && scope.paras.is_none() {
        units.extend(reading.headers.iter());
    }
    if scope.parts.comments {
        units.extend(reading.comments.iter().filter(follows));
    }
    let mut finder = Finder::new(query);
    for (i, p) in units.into_iter().filter(|p| !p.copy).enumerate() {
        if i % 256 == 0 {
            cancel.check()?;
        }
        let text = p.plain.as_str();
        finder.scan(text, Source::Text, |r| {
            let chars = [
                text[..r.start].chars().count(),
                text[..r.end].chars().count(),
            ];
            WordLoc {
                container: p.container.clone(),
                para: p.para,
                key: p.key.clone(),
                label: label_of(p, chars),
                chars,
            }
        });
    }
    cancel.check()?;
    Ok(finder.finish())
}

/// 位置标签；命中落在插入的修订里的注明「（修订 7：张三插入）」
fn label_of(p: &Para, chars: [usize; 2]) -> String {
    let hits: Vec<&crate::read::Inserted> = p
        .inserted
        .iter()
        .filter(|s| s.chars[0] < chars[1] && chars[0] < s.chars[1])
        .collect();
    if hits.is_empty() {
        return p.label.clone();
    }
    let mut notes: Vec<String> = Vec::new();
    for h in hits {
        let n = format!(
            "修订 {}：{}{}",
            h.revision,
            crate::revisions::author_label(&h.author),
            if h.moved { "移来" } else { "插入" }
        );
        if !notes.contains(&n) {
            notes.push(n);
        }
    }
    format!("{}（{}）", p.label, notes.join("；"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ranges_are_parsed() {
        assert_eq!(paras("35").unwrap(), vec![(35, 35)]);
        assert_eq!(
            paras(" 1-5，8, 20- ").unwrap(),
            vec![(1, 5), (8, 8), (20, usize::MAX)]
        );
        for bad in ["", "0", "5-3", "a-b", "-4"] {
            let e = paras(bad).unwrap_err();
            assert_eq!(e.kind(), "bad_range", "{bad}");
            assert!(e.to_string().starts_with("段落范围写法不对"), "{e}");
        }
    }
}
