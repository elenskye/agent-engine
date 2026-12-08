//! 一批请求 → 改完以后表的顺序、名字、隐藏；查表名合不合规矩和一批里的冲突。只看表名清单，不读部件。

use super::SheetEdit;
use crate::edit::{Item, Kind, Report};
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) enum State {
    Visible,
    Hidden,
    VeryHidden,
}

/// 改完以后的一张表从哪来。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Origin {
    /// 原来的第几张。
    Old(usize),
    /// `copy` 的第几项。
    Copy(usize),
    /// `add` 的第几项。
    Add(usize),
}

#[derive(Debug, Clone)]
pub(super) struct Final {
    pub origin: Origin,
    pub name: String,
    pub state: State,
}

#[derive(Debug, Default)]
pub(super) struct Layout {
    pub sheets: Vec<Final>,
    /// 要删的（原来的第几张）。
    pub deleted: HashSet<usize>,
    /// 改名：原来的第几张 → 新名字。
    pub renamed: HashMap<usize, String>,
    /// 原来的第几张 → `delete`、`rename` 里第几项。
    pub deleted_op: HashMap<usize, usize>,
    pub renamed_op: HashMap<usize, usize>,
    /// `copy` 每一项的原表。
    pub copy_source: Vec<usize>,
    /// 只有提醒（挂在各项上）；写入器接着往里记。
    pub report: Report,
}

impl Layout {
    pub(super) fn position(&self, origin: Origin) -> Option<usize> {
        self.sheets.iter().position(|s| s.origin == origin)
    }
}

/// 照 Excel 的规矩查新表名，不行交一句原因。
pub(super) fn bad_name(name: &str) -> Option<String> {
    if name.trim().is_empty() {
        return Some("表名不能是空的".into());
    }
    if name.encode_utf16().count() > 31 {
        return Some(format!("「{name}」超过 31 个字"));
    }
    if let Some(c) = name.chars().find(|c| "[]:*?/\\".contains(*c)) {
        return Some(format!("「{name}」里有 Excel 不许的字符 {c}"));
    }
    if name.chars().any(char::is_control) {
        return Some(format!("「{name}」里有控制字符"));
    }
    if name.starts_with('\'') || name.ends_with('\'') {
        return Some(format!("「{name}」不能以 ' 开头或结尾"));
    }
    if name.eq_ignore_ascii_case("history") {
        return Some("表名不能叫 History（Excel 留着用）".into());
    }
    None
}

fn key(name: &str) -> String {
    name.to_lowercase()
}

/// 请求里一项：位置是表名（`add`、`copy` 的新名字另由文字说）。
pub(super) fn item(op: &str, k: usize, name: &str) -> Item {
    Item::new(op, k, Kind::Sheet, "", name)
}

/// 算出改完以后的样子；有冲突、找不到的表、不合规矩的名字时交回全部原因（挂在各项上）。
pub(super) fn plan(old: &[(String, State)], req: &SheetEdit) -> Result<Layout, Report> {
    let mut report = Report::default();
    let rejected = &mut report;
    let have = || {
        old.iter()
            .map(|(n, _)| n.as_str())
            .collect::<Vec<_>>()
            .join("、")
    };
    let find = |name: &str, it: &Item, rejected: &mut Report| -> Option<usize> {
        let found = crate::book::pick_sheet(old.iter().map(|(n, _)| n.as_str()), name);
        if found.is_none() {
            rejected.reject(
                it.clone(),
                format!("没有叫「{name}」的表（有：{}）", have()),
            );
        }
        found
    };
    let label = |i: usize| old[i].0.clone();

    // 删
    let mut deleted = HashSet::new();
    let mut deleted_op = HashMap::new();
    let mut renamed_op = HashMap::new();
    for (k, name) in req.delete.iter().enumerate() {
        let it = item("delete", k, name);
        if let Some(i) = find(name, &it, rejected) {
            if deleted.insert(i) {
                deleted_op.insert(i, k);
            } else {
                rejected.reject(it, format!("表「{}」在 delete 里写了两次", label(i)));
            }
        }
    }
    let busy = |i: usize, what: &str, it: &Item, rejected: &mut Report| {
        if deleted.contains(&i) {
            rejected.reject(
                it.clone(),
                format!("表「{}」要删，同一批里不能再{what}", label(i)),
            );
        }
    };
    // 改名
    let mut renamed: HashMap<usize, String> = HashMap::new();
    for (k, r) in req.rename.iter().enumerate() {
        let it = item("rename", k, &r.sheet).after(r.to.clone());
        let Some(i) = find(&r.sheet, &it, rejected) else {
            continue;
        };
        let it = item("rename", k, &old[i].0)
            .before(old[i].0.clone())
            .after(r.to.clone());
        busy(i, "改名", &it, rejected);
        if let Some(why) = bad_name(&r.to) {
            rejected.reject(it, format!("表「{}」不能改名：{why}", label(i)));
        } else if r.to == old[i].0 {
            rejected.reject(it, format!("表「{}」改名前后一样", label(i)));
        } else if renamed.insert(i, r.to.clone()).is_some() {
            rejected.reject(it, format!("表「{}」在 rename 里写了两次", label(i)));
        } else {
            renamed_op.insert(i, k);
        }
    }
    // 复制、新建
    let mut copy_source = vec![];
    let mut anchored: HashMap<usize, Vec<Origin>> = HashMap::new();
    let mut at_end: Vec<Origin> = vec![];
    for (k, c) in req.copy.iter().enumerate() {
        let it = item("copy", k, &c.sheet).after(c.name.clone());
        let source = find(&c.sheet, &it, rejected);
        copy_source.push(source.unwrap_or(0));
        if let Some(i) = source {
            busy(i, "复制", &it, rejected);
        }
        if let Some(why) = bad_name(&c.name) {
            rejected.reject(it.clone(), format!("复制出来的表不能这样起名：{why}"));
        }
        let anchor = match &c.after {
            Some(a) => find(a, &it, rejected),
            None => source,
        };
        if let Some(a) = anchor {
            if c.after.is_some() {
                busy(a, "当 after", &it, rejected);
            }
            anchored.entry(a).or_default().push(Origin::Copy(k));
        }
    }
    for (k, a) in req.add.iter().enumerate() {
        let it = item("add", k, &a.name);
        if let Some(why) = bad_name(&a.name) {
            rejected.reject(it.clone(), format!("新表不能这样起名：{why}"));
        }
        match &a.after {
            Some(name) => {
                if let Some(i) = find(name, &it, rejected) {
                    busy(i, "当 after", &it, rejected);
                    anchored.entry(i).or_default().push(Origin::Add(k));
                }
            }
            None => at_end.push(Origin::Add(k)),
        }
    }
    // 先后：先删，再接上复制的和新建的（同一张后面的按 copy、add 的先后）
    let mut order: Vec<Origin> = vec![];
    for i in 0..old.len() {
        if !deleted.contains(&i) {
            order.push(Origin::Old(i));
        }
        if let Some(list) = anchored.get_mut(&i) {
            list.sort_by_key(|o| match o {
                Origin::Copy(k) => (0, *k),
                Origin::Add(k) => (1, *k),
                Origin::Old(k) => (2, *k),
            });
            order.extend(list.iter().copied());
        }
    }
    order.extend(at_end);
    let n = order.len();
    if n == 0 {
        rejected.reject_all("不能把表都删光，至少要留一张");
    }
    // 挪
    // 原来没有这个名字时，认这一批复制、新建的表（放到第一个只能这样写）
    let fresh = |name: &str| -> Option<Origin> {
        let new: Vec<(Origin, &String)> = req
            .copy
            .iter()
            .enumerate()
            .map(|(k, c)| (Origin::Copy(k), &c.name))
            .chain(
                req.add
                    .iter()
                    .enumerate()
                    .map(|(k, a)| (Origin::Add(k), &a.name)),
            )
            .collect();
        new.iter()
            .find(|(_, n)| n.as_str() == name)
            .or_else(|| new.iter().find(|(_, n)| key(n) == key(name)))
            .map(|(o, _)| *o)
    };
    let origin_label = |o: Origin| match o {
        Origin::Old(i) => label(i),
        Origin::Copy(k) => req.copy[k].name.clone(),
        Origin::Add(k) => req.add[k].name.clone(),
    };
    let mut pinned: Vec<Option<Origin>> = vec![None; n];
    let mut listed = HashSet::new();
    for (k, m) in req.moves.iter().enumerate() {
        let it = item("move", k, &m.sheet).after(format!("第 {} 个", m.to));
        let known = old
            .iter()
            .any(|(o, _)| o == &m.sheet || key(o) == key(&m.sheet));
        let origin = match fresh(&m.sheet).filter(|_| !known) {
            Some(o) => o,
            None => {
                let Some(i) = find(&m.sheet, &it, rejected) else {
                    continue;
                };
                busy(i, "挪动", &it, rejected);
                Origin::Old(i)
            }
        };
        if !listed.insert(origin) {
            rejected.reject(
                it,
                format!("表「{}」在 move 里写了两次", origin_label(origin)),
            );
            continue;
        }
        if m.to == 0 || m.to as usize > n {
            rejected.reject(
                it,
                format!(
                    "表「{}」挪不到第 {} 个：改完以后一共 {n} 张表，写 1 到 {n}",
                    origin_label(origin),
                    m.to
                ),
            );
            continue;
        }
        let slot = &mut pinned[m.to as usize - 1];
        if let Some(j) = slot {
            rejected.reject(
                it,
                format!(
                    "表「{}」和「{}」都要挪到第 {} 个",
                    origin_label(*j),
                    origin_label(origin),
                    m.to
                ),
            );
            continue;
        }
        *slot = Some(origin);
    }
    let pins = pinned.clone();
    let mut rest = order.into_iter().filter(|o| !pins.contains(&Some(*o)));
    let order: Vec<Origin> = pinned
        .into_iter()
        .map(|p| p.or_else(|| rest.next()))
        .collect::<Option<Vec<_>>>()
        .unwrap_or_default();

    // 隐藏
    // 本来就是那样的：没什么可做也出一条，text 和提醒是同一句
    let mut same: Vec<(Item, String)> = vec![];
    let mut state: HashMap<usize, State> = HashMap::new();
    let mut touched = HashSet::new();
    for (names, hide) in [(&req.hide, true), (&req.show, false)] {
        let op = if hide { "hide" } else { "show" };
        for (k, name) in names.iter().enumerate() {
            let it = item(op, k, name);
            let Some(i) = find(name, &it, rejected) else {
                continue;
            };
            let it = item(op, k, &old[i].0);
            busy(i, if hide { "隐藏" } else { "取消隐藏" }, &it, rejected);
            if !touched.insert(i) {
                rejected.reject(
                    it,
                    format!("表「{}」在 hide、show 里写了不止一次", label(i)),
                );
                continue;
            }
            match (hide, old[i].1) {
                (true, State::Visible) => {
                    state.insert(i, State::Hidden);
                }
                (true, _) => same.push((it, format!("表「{}」本来就隐藏着", label(i)))),
                (false, State::Visible) => {
                    same.push((it, format!("表「{}」本来就显示着", label(i))))
                }
                (false, _) => {
                    state.insert(i, State::Visible);
                }
            }
        }
    }

    let sheets: Vec<Final> = order
        .iter()
        .map(|&origin| match origin {
            Origin::Old(i) => Final {
                origin,
                name: renamed.get(&i).cloned().unwrap_or_else(|| old[i].0.clone()),
                state: state.get(&i).copied().unwrap_or(old[i].1),
            },
            Origin::Copy(k) => Final {
                origin,
                name: req.copy[k].name.clone(),
                state: State::Visible,
            },
            Origin::Add(k) => Final {
                origin,
                name: req.add[k].name.clone(),
                state: State::Visible,
            },
        })
        .collect();
    let mut seen: HashMap<String, &str> = HashMap::new();
    for s in &sheets {
        if seen.insert(key(&s.name), &s.name).is_some() {
            rejected.reject_all(format!(
                "改完以后会有两张表叫「{}」（表名不分大小写），换一个名字",
                s.name
            ));
        }
    }
    if !sheets.is_empty() && sheets.iter().all(|s| s.state != State::Visible) {
        rejected.reject_all("至少要留一张显示的表，不能把表都隐藏或删掉");
    }
    if report.is_rejected() {
        report.dedup_rejected();
        return Err(report);
    }
    for (it, line) in same {
        let (op, k) = (it.op.clone(), it.index);
        report.done(it, line.clone());
        report.warn(&op, k, line);
    }
    Ok(Layout {
        sheets,
        deleted,
        renamed,
        deleted_op,
        renamed_op,
        copy_source,
        report,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sheets::{AddSheet, CopySheet, MoveSheet, RenameSheet};

    fn old() -> Vec<(String, State)> {
        ["甲", "乙", "丙", "丁"]
            .iter()
            .map(|n| (n.to_string(), State::Visible))
            .collect()
    }

    fn names(l: &Layout) -> Vec<&str> {
        l.sheets.iter().map(|s| s.name.as_str()).collect()
    }

    #[test]
    fn order_deletes_then_inserts_then_pins_moves() {
        let req = SheetEdit {
            delete: vec!["乙".into()],
            rename: vec![RenameSheet {
                sheet: "丙".into(),
                to: "乙".into(),
            }],
            copy: vec![CopySheet {
                sheet: "甲".into(),
                name: "甲2".into(),
                after: None,
            }],
            add: vec![
                AddSheet {
                    name: "新".into(),
                    after: Some("甲".into()),
                    rows: vec![],
                },
                AddSheet {
                    name: "尾".into(),
                    after: None,
                    rows: vec![],
                },
            ],
            moves: vec![MoveSheet {
                sheet: "丁".into(),
                to: 1,
            }],
            ..SheetEdit::default()
        };
        let l = plan(&old(), &req).unwrap();
        assert_eq!(names(&l), ["丁", "甲", "甲2", "新", "乙", "尾"]);
    }

    #[test]
    fn conflicts_and_bad_names_are_rejected() {
        let req = SheetEdit {
            delete: vec!["甲".into()],
            rename: vec![
                RenameSheet {
                    sheet: "甲".into(),
                    to: "x".into(),
                },
                RenameSheet {
                    sheet: "乙".into(),
                    to: "丙".into(),
                },
                RenameSheet {
                    sheet: "丁".into(),
                    to: "a/b".into(),
                },
            ],
            moves: vec![MoveSheet {
                sheet: "乙".into(),
                to: 9,
            }],
            hide: vec!["无".into()],
            ..SheetEdit::default()
        };
        let why = plan(&old(), &req).unwrap_err().rejected().join("\n");
        for part in [
            "表「甲」要删，同一批里不能再改名",
            "a/b」里有 Excel 不许的字符 /",
            "挪不到第 9 个",
            "没有叫「无」的表",
            "两张表叫「丙」",
        ] {
            assert!(why.contains(part), "{part}\n{why}");
        }
        assert!(bad_name("History").is_some());
        assert!(bad_name(&"字".repeat(32)).is_some());
        assert!(bad_name("'a").is_some());
        assert!(bad_name("a'b").is_none());
    }

    #[test]
    fn keeps_one_visible_sheet() {
        let req = SheetEdit {
            hide: vec!["甲".into(), "乙".into(), "丙".into()],
            delete: vec!["丁".into()],
            ..SheetEdit::default()
        };
        assert!(plan(&old(), &req).unwrap_err().rejected()[0].contains("至少要留一张显示的表"));
        let swap = SheetEdit {
            rename: vec![
                RenameSheet {
                    sheet: "甲".into(),
                    to: "乙".into(),
                },
                RenameSheet {
                    sheet: "乙".into(),
                    to: "甲".into(),
                },
            ],
            ..SheetEdit::default()
        };
        assert_eq!(
            names(&plan(&old(), &swap).unwrap()),
            ["乙", "甲", "丙", "丁"]
        );
    }
}
