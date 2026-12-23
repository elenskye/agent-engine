//! 清单的 `files`：哪些参数是文件（`docs/design.md` §1.3）。

use super::ToolSpec;
use crate::call::{Files, ToolError};
use serde_json::Value;
use std::{cell::RefCell, collections::BTreeSet, path::PathBuf};

/// 路径的一段。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Step<'a> {
    Key(&'a str),
    /// `[]`：数组的每一项。
    Each,
    /// `**`：下面任意一层。
    Deep,
}

fn parse(path: &str) -> Option<Vec<Step<'_>>> {
    let mut steps = Vec::new();
    for part in path.split('.') {
        let name = part.trim_end_matches("[]");
        match name {
            "**" if part == "**" => steps.push(Step::Deep),
            "" => return None,
            _ if name.contains(['[', ']', '*']) => return None,
            _ => steps.push(Step::Key(name)),
        }
        steps.extend(std::iter::repeat_n(
            Step::Each,
            (part.len() - name.len()) / 2,
        ));
    }
    Some(steps)
}

pub(super) fn find<'p, 'v>(
    paths: &'p [String],
    args: &'v mut Value,
) -> Vec<(&'p str, &'v mut Value)> {
    let steps: Vec<_> = paths.iter().map(|p| parse(p).unwrap_or_default()).collect();
    let open = steps
        .iter()
        .enumerate()
        .filter(|(_, steps)| !steps.is_empty())
        .map(|(i, steps)| (i, steps.as_slice()))
        .collect();
    let mut found = Vec::new();
    walk(args, open, &mut found);
    found.sort_by_key(|(i, _)| *i);
    found
        .into_iter()
        .map(|(i, value)| (paths[i].as_str(), value))
        .collect()
}

/// `open`：走到这里还没走完的路径（第几条、剩下的段）。
fn walk<'v>(
    value: &'v mut Value,
    open: Vec<(usize, &[Step<'_>])>,
    found: &mut Vec<(usize, &'v mut Value)>,
) {
    if let Some((i, _)) = open.iter().find(|(_, rest)| rest.is_empty()) {
        if value.as_str().is_some_and(|s| !s.trim().is_empty()) {
            found.push((*i, value));
        }
        return;
    }
    if open.is_empty() {
        return;
    }
    let next = |at: Step<'_>| {
        let mut next = Vec::new();
        for &(i, rest) in &open {
            match rest {
                [Step::Deep, after @ ..] => {
                    next.push((i, rest));
                    if after.first() == Some(&at) {
                        next.push((i, &after[1..]));
                    }
                }
                [step, after @ ..] if *step == at => next.push((i, after)),
                _ => {}
            }
        }
        next
    };
    match value {
        Value::Object(fields) => {
            for (key, value) in fields.iter_mut() {
                walk(value, next(Step::Key(key)), found);
            }
        }
        Value::Array(items) => {
            for value in items {
                walk(value, next(Step::Each), found);
            }
        }
        _ => {}
    }
}

/// 每条都指得到一个 string 参数；顶层的 `file`、`files` 和 `revises` 指的一定要标。
pub(super) fn check(spec: &ToolSpec) -> Result<(), String> {
    let mut seen = BTreeSet::new();
    for path in &spec.files {
        let steps = parse(path).ok_or_else(|| format!("files 的 {path} 写法不对"))?;
        if !seen.insert(path) {
            return Err(format!("files 的 {path} 重复"));
        }
        let mut at = &spec.params;
        for (i, step) in steps.iter().enumerate() {
            at = match step {
                Step::Key(name) => &at["properties"][*name],
                Step::Each => &at["items"],
                // 往下的结构清单里不写，只要求后面正好是一个参数名
                Step::Deep if i > 0 && matches!(steps[i + 1..], [Step::Key(_)]) => break,
                Step::Deep => return Err(format!("files 的 {path} 写法不对")),
            };
        }
        let deep = steps.contains(&Step::Deep);
        if at["type"] != if deep { "object" } else { "string" } {
            return Err(format!("files 的 {path} 指不到参数"));
        }
    }
    let mut used = BTreeSet::new();
    for example in &spec.examples {
        let mut args = example.args.clone();
        used.extend(spec.file_args(&mut args).into_iter().map(|(p, _)| p));
    }
    if let Some(path) = spec.files.iter().find(|p| !used.contains(p.as_str())) {
        return Err(format!("files 的 {path} 没有示例用到"));
    }
    let params = &spec.params["properties"];
    let must = [("file", "file", "string"), ("files", "files[]", "array")]
        .into_iter()
        .filter(|(name, _, kind)| params[*name]["type"] == *kind)
        .map(|(_, path, _)| path)
        .chain(spec.revises.as_deref());
    for path in must {
        if !spec.files.iter().any(|p| p == path) {
            return Err(format!("{path} 是文件，files 里要写"));
        }
    }
    Ok(())
}

/// 跑例子时替下 `Ctx.files`：照样读，记下没在 `files` 里标出来的。
pub(crate) struct Declared<'a> {
    inner: &'a dyn Files,
    declared: BTreeSet<String>,
    undeclared: RefCell<BTreeSet<String>>,
}

impl<'a> Declared<'a> {
    pub(crate) fn new(spec: &ToolSpec, args: &Value, inner: &'a dyn Files) -> Self {
        let mut args = args.clone();
        let declared = spec
            .file_args(&mut args)
            .into_iter()
            .filter_map(|(_, value)| value.as_str().map(str::to_owned))
            .collect();
        Self {
            inner,
            declared,
            undeclared: RefCell::default(),
        }
    }

    fn note(&self, path: &str) {
        if !path.trim().is_empty() && !self.declared.contains(path) {
            self.undeclared.borrow_mut().insert(path.to_owned());
        }
    }

    pub(crate) fn undeclared(&self) -> Option<String> {
        let undeclared = self.undeclared.borrow();
        (!undeclared.is_empty()).then(|| format!("读了 files 没标的参数：{undeclared:?}"))
    }
}

impl Files for Declared<'_> {
    fn read(&self, path: &str) -> Result<Vec<u8>, ToolError> {
        self.note(path);
        self.inner.read(path)
    }

    fn local_path(&self, path: &str) -> Option<PathBuf> {
        self.note(path);
        self.inner.local_path(path)
    }
}
