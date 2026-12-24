//! 改文件的结果里的 `items`（`docs/decisions.md`「给确认卡片的 `items`」、design §8.8）：写入器不直接往 `preview`、`rejected`、`warnings`
//! 里推字，改调 `Report` 的方法；它同时记 `items` 和三组字，保证两边一字不差。
//! - `done`、`follow`、`reject` 记一处（`follow` 紧跟在同一 `op` + `index` 的最后一条后面）；
//! - `warn` 挂到同一 `op` + `index` 的最后一条上（`ok` 升成 `warning`），`refuse` 把记过的一处改成拒绝；
//! - 说不清是哪一项的提醒、整批的拒绝走 `warn_all`、`reject_all`，只进顶层；`summary` 只进 `preview`。

use super::EditResult;
use serde::{Deserialize, Serialize};

/// 一处改动能不能做。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Ok,
    /// 能做，`notes` 里有提醒。
    Warning,
    /// 做不了（原因在 `notes`），整批不出文件。
    Rejected,
}

/// `at` 是什么位置。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    Cell,
    Range,
    Rows,
    Cols,
    Sheet,
    Name,
    Chart,
    Image,
    Table,
    Pivot,
}

/// 一处改动，给 App 做确认卡片。位置一律按改之前、和请求里写的一样；`before`、`after` 是给人看的字。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Item {
    /// 请求里哪一组（参数名）。
    pub op: String,
    /// 那一组里的第几项，从 0 数。
    pub index: usize,
    /// 跟着改的（不是请求点名的），不能单独勾。
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub follow: bool,
    pub kind: Kind,
    /// 在哪张表上（改之前的名字）；`kind` 是 `sheet`、整份的名称时没有。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sheet: Option<String>,
    pub at: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub before: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after: Option<String>,
    /// 这一条代表几行、几列、几格；只代表一处时没有。
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub count: Option<u64>,
    pub status: Status,
    /// 提醒或拒绝的原因，和顶层 `warnings`、`rejected` 里的一字不差。
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<String>,
    /// `preview` 里对应的那一行（被拒绝的是 `rejected` 里那一行）。
    pub text: String,
}

fn some(s: String) -> Option<String> {
    (!s.is_empty()).then_some(s)
}

impl Item {
    /// 一处：`sheet` 空串、`kind` 是 `sheet` 时不给表名。
    pub(crate) fn new(
        op: &str,
        index: usize,
        kind: Kind,
        sheet: &str,
        at: impl Into<String>,
    ) -> Item {
        Item {
            op: op.into(),
            index,
            follow: false,
            kind,
            sheet: (kind != Kind::Sheet && !sheet.is_empty()).then(|| sheet.to_string()),
            at: at.into(),
            before: None,
            after: None,
            count: None,
            status: Status::Ok,
            notes: vec![],
            text: String::new(),
        }
    }

    /// 原来的样子；空串不给。
    pub(crate) fn before(mut self, s: impl Into<String>) -> Item {
        self.before = some(s.into());
        self
    }

    /// 改成的样子；空串不给。
    pub(crate) fn after(mut self, s: impl Into<String>) -> Item {
        self.after = some(s.into());
        self
    }

    /// 代表几处（总给）。
    pub(crate) fn count(mut self, n: u64) -> Item {
        self.count = Some(n);
        self
    }

    /// 代表几处（不止一处时才给）。
    pub(crate) fn many(mut self, n: u64) -> Item {
        self.count = (n > 1).then_some(n);
        self
    }

    fn is(&self, op: &str, index: usize) -> bool {
        self.op == op && self.index == index
    }
}

#[derive(Debug)]
enum Entry {
    Item(Item),
    /// 只进 `preview` 的总结行。
    Summary(String),
}

/// 写入器记结果的地方；`into_result` 出 `EditResult`。
#[derive(Debug, Default)]
pub(crate) struct Report {
    entries: Vec<Entry>,
    rejected: Vec<String>,
    warnings: Vec<String>,
    pub(crate) bytes: Option<Vec<u8>>,
}

impl Report {
    /// 能做的一处。
    pub(crate) fn done(&mut self, mut item: Item, text: impl Into<String>) {
        item.text = text.into();
        self.entries.push(Entry::Item(item));
    }

    /// 跟着改的一处：紧跟在同一 `op` + `index` 的最后一条后面（还没有就放最后）。
    pub(crate) fn follow(&mut self, mut item: Item, text: impl Into<String>) {
        item.follow = true;
        item.text = text.into();
        let at = self
            .entries
            .iter()
            .rposition(|e| matches!(e, Entry::Item(x) if x.is(&item.op, item.index)))
            .map_or(self.entries.len(), |k| k + 1);
        self.entries.insert(at, Entry::Item(item));
    }

    /// 做不了的一处。
    pub(crate) fn reject(&mut self, mut item: Item, line: impl Into<String>) {
        let line = line.into();
        item.status = Status::Rejected;
        item.notes.push(line.clone());
        item.text = line.clone();
        self.rejected.push(line);
        self.entries.push(Entry::Item(item));
    }

    /// 记过的一处（`at` 给了就找同一位置的那条）后来查出做不了：改成拒绝，原因同时进顶层。找不到就整批拒绝。
    pub(crate) fn refuse(
        &mut self,
        op: &str,
        index: usize,
        at: Option<&str>,
        line: impl Into<String>,
    ) {
        let line = line.into();
        self.rejected.push(line.clone());
        let found = self
            .position(op, index, at)
            .or_else(|| self.position(op, index, None));
        if let Some(Entry::Item(item)) = found.map(|k| &mut self.entries[k]) {
            if item.status != Status::Rejected {
                item.status = Status::Rejected;
                item.text = line.clone();
            }
            item.notes.push(line);
        }
    }

    /// 提醒挂到同一 `op` + `index` 的最后一条上；找不到只进顶层。
    pub(crate) fn warn(&mut self, op: &str, index: usize, line: impl Into<String>) {
        self.warn_at(op, index, None, line);
    }

    /// 同 `warn`，`at` 给了就挂到同一位置的那条。
    pub(crate) fn warn_at(
        &mut self,
        op: &str,
        index: usize,
        at: Option<&str>,
        line: impl Into<String>,
    ) {
        let line = line.into();
        self.warnings.push(line.clone());
        if let Some(item) = self.last(op, index, at) {
            if item.status == Status::Ok {
                item.status = Status::Warning;
            }
            item.notes.push(line);
        }
    }

    /// 说不清是哪一项的提醒。
    pub(crate) fn warn_all(&mut self, line: impl Into<String>) {
        self.warnings.push(line.into());
    }

    /// 整批的拒绝。
    pub(crate) fn reject_all(&mut self, line: impl Into<String>) {
        self.rejected.push(line.into());
    }

    /// 只进 `preview` 的总结行（改完以后表的顺序、一共替换几格）。
    pub(crate) fn summary(&mut self, line: impl Into<String>) {
        self.entries.push(Entry::Summary(line.into()));
    }

    /// 这一项已经记过。
    pub(crate) fn has(&self, op: &str, index: usize) -> bool {
        self.position(op, index, None).is_some()
    }

    /// 顶层的拒绝（含整批的）。
    pub(crate) fn rejected(&self) -> &[String] {
        &self.rejected
    }

    pub(crate) fn is_rejected(&self) -> bool {
        !self.rejected.is_empty()
    }

    /// 顶层的拒绝去掉紧挨着重复的（几处查出同一个原因时）。
    pub(crate) fn dedup_rejected(&mut self) {
        self.rejected.dedup();
    }

    /// 把另一份记录接在后面（`op`、`index` 照原样）。
    pub(crate) fn append(&mut self, other: Report) {
        self.entries.extend(other.entries);
        self.rejected.extend(other.rejected);
        self.warnings.extend(other.warnings);
    }

    /// 照请求的先后重排（`groups` 是参数的组照清单的先后，组里照 `index`；同一项的几条和跟在后面的总结行
    /// 不换先后）。预览照文件里的先后写出来的（CSV）最后调一次。
    pub(crate) fn order(&mut self, groups: &[&str]) {
        let mut key = (usize::MAX, 0);
        let mut keyed: Vec<((usize, usize), Entry)> = std::mem::take(&mut self.entries)
            .into_iter()
            .map(|e| {
                if let Entry::Item(x) = &e {
                    let rank = groups
                        .iter()
                        .position(|g| *g == x.op)
                        .unwrap_or(groups.len());
                    key = (rank, x.index);
                }
                (key, e)
            })
            .collect();
        keyed.sort_by_key(|(k, _)| *k);
        self.entries = keyed.into_iter().map(|(_, e)| e).collect();
    }

    /// 把这份记录里每一条都记到请求的 `op` + `index` 上（规划一项时还不知道它是第几项）。
    pub(crate) fn tagged(mut self, op: &str, index: usize) -> Report {
        for e in &mut self.entries {
            if let Entry::Item(x) = e {
                x.op = op.into();
                x.index = index;
            }
        }
        self
    }

    /// 同一 `op` + `index`（`at` 给了就同一位置）的最后一条；先找请求点名的那条，没有再算跟着改的。
    fn position(&self, op: &str, index: usize, at: Option<&str>) -> Option<usize> {
        let hit = |follow: bool| {
            self.entries.iter().rposition(|e| {
                matches!(e, Entry::Item(x) if x.is(op, index) && x.follow == follow
                    && at.is_none_or(|a| x.at == a))
            })
        };
        hit(false).or_else(|| hit(true))
    }

    fn last(&mut self, op: &str, index: usize, at: Option<&str>) -> Option<&mut Item> {
        let k = self.position(op, index, at)?;
        match &mut self.entries[k] {
            Entry::Item(x) => Some(x),
            Entry::Summary(_) => None,
        }
    }

    /// 照请求的先后排好再交回（见 `order`）。
    pub(crate) fn ordered_result(mut self, groups: &[&str]) -> EditResult {
        self.order(groups);
        self.into_result()
    }

    pub(crate) fn into_result(self) -> EditResult {
        let mut preview = vec![];
        let mut items = vec![];
        for e in self.entries {
            match e {
                Entry::Item(item) => {
                    if item.status != Status::Rejected {
                        preview.push(item.text.clone());
                    }
                    items.push(item);
                }
                Entry::Summary(line) => preview.push(line),
            }
        }
        EditResult {
            preview,
            rejected: self.rejected,
            warnings: self.warnings,
            items,
            bytes: self.bytes,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn follows_sit_after_their_item_and_warnings_attach() {
        let mut r = Report::default();
        r.done(
            Item::new("changes", 0, Kind::Cell, "表", "B3")
                .before("1")
                .after("2"),
            "B3：1 → 2",
        );
        r.done(Item::new("add_rows", 0, Kind::Rows, "表", "3"), "加行");
        r.summary("总结");
        r.follow(Item::new("changes", 0, Kind::Cell, "表", "B9"), "B9 跟着改");
        r.warn("add_rows", 0, "提醒");
        r.warn_all("别的提醒");
        let out = r.into_result();
        assert_eq!(out.preview, ["B3：1 → 2", "B9 跟着改", "加行", "总结"]);
        assert_eq!(out.warnings, ["提醒", "别的提醒"]);
        assert!(out.items[1].follow);
        assert_eq!(out.items[2].status, Status::Warning);
        assert_eq!(out.items[2].notes, ["提醒"]);
        let json = serde_json::to_value(&out.items[0]).unwrap();
        assert_eq!(
            json,
            serde_json::json!({ "op": "changes", "index": 0, "kind": "cell", "sheet": "表", "at": "B3",
                "before": "1", "after": "2", "status": "ok", "text": "B3：1 → 2" })
        );
    }

    #[test]
    fn refused_items_leave_the_preview() {
        let mut r = Report::default();
        r.done(Item::new("changes", 0, Kind::Cell, "表", "B3"), "B3：1 → 2");
        r.refuse("changes", 0, None, "B3 所在行也在删除清单中");
        r.reject(Item::new("changes", 1, Kind::Cell, "表", "x"), "不是地址");
        r.reject_all("整批");
        let out = r.into_result();
        assert!(out.preview.is_empty());
        assert_eq!(
            out.rejected,
            ["B3 所在行也在删除清单中", "不是地址", "整批"]
        );
        assert_eq!(out.items[0].status, Status::Rejected);
        assert_eq!(out.items[0].text, "B3 所在行也在删除清单中");
        assert_eq!(
            Item::new("rename", 0, Kind::Sheet, "引用", "引用").sheet,
            None
        );
    }
}
