//! 守结构上的规矩：核对（`src/verify.rs`、`src/verify/`）不许用写入器的代码（包括写入器的包读法 `crate::pkg`），
//! 只能用请求的类型和公开入口。

use std::path::{Path, PathBuf};

/// 写入器的模块。核对里出现这些路径就算违反。
const WRITERS: &[&str] = &[
    "edit::ooxml",
    "edit::csv",
    "format::write",
    "sheets::write",
    "sheets::scan",
    "sheets::layout",
    "sheets::refs",
    "sheets::names",
    "chart::apply",
    "chart::build",
    "chart::model",
    "chart::combo",
    "chart::style",
    "chart::rework",
    "chart::part",
    // 图表和图片共用的锚点、组合、drawing 部件
    "drawing",
    // 图片（`excel_image`）
    "image::apply",
    "image::model",
    // 插图前处理：核对自己从文件里读，不重转一遍对答案
    "engine_image::office",
    // 表格对象、透视表（`excel_table`）和结构化引用的改写（核对自己的一份在 `verify/structured.rs`）
    "structured",
    "table::apply",
    "table::objects",
    "table::pivot",
    "table::pivot_edit",
    "table::names",
    // 写入器用的两棵小元素树
    "xml::patch",
    "xml::tree",
    // 前缀改写（核对自己的一份在 `verify/plain.rs`）、复制表带对象、表名的引号（核对自己的在 `verify/`）
    "xmlns",
    "sheets::copy",
    "formula::quote_sheet",
    "formula::needs_quotes",
    "formula::split_sheet",
    "formula::unquote_sheet",
    // 写入器改开始标签里属性的小工具（放在共用的 `xml.rs`，核对不用）
    "xml::attr_span",
    "xml::value_span",
    "xml::set_attr",
    "xml::with_attr",
];

/// 写入器读请求的小函数（范围、列名、日期的写法）。核对自己读一份（`verify/req.rs`），一处读错不会两边一起错。
const REQUEST_READERS: &[&str] = &[
    "format::Target",
    "format::filter_area",
    "format::areas_of",
    "read::one_column",
    "value::date_text",
];

fn rust_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).unwrap() {
        let path = entry.unwrap().path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|e| e == "rs") {
            out.push(path);
        }
    }
}

/// 去掉注释和空白，只留代码。
fn code(text: &str) -> String {
    text.lines()
        .map(|line| line.split("//").next().unwrap_or(""))
        .collect::<String>()
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect()
}

/// 把 `a::{b,c::{d}}` 展开成 `a::b`、`a::c::d`。
fn expand(path: &str, prefix: &str, out: &mut Vec<String>) {
    let Some(open) = path.find('{') else {
        out.push(format!("{prefix}{path}"));
        return;
    };
    let head = format!("{prefix}{}", &path[..open]);
    let inner = &path[open + 1..path.rfind('}').unwrap_or(path.len())];
    let mut depth = 0;
    let mut start = 0;
    for (i, c) in inner.char_indices() {
        match c {
            '{' => depth += 1,
            '}' => depth -= 1,
            ',' if depth == 0 => {
                expand(&inner[start..i], &head, out);
                start = i + 1;
            }
            _ => {}
        }
    }
    expand(&inner[start..], &head, out);
}

/// 代码里所有 `crate::…` 路径（`use` 的花括号展开）。
fn crate_paths(code: &str) -> Vec<String> {
    let mut out = vec![];
    for (at, _) in code.match_indices("crate::") {
        let rest = &code[at..];
        let mut depth = 0;
        let mut end = rest.len();
        for (i, c) in rest.char_indices() {
            match c {
                '{' => depth += 1,
                '}' if depth > 0 => depth -= 1,
                c if depth == 0 && !(c.is_alphanumeric() || c == '_' || c == ':') => {
                    end = i;
                    break;
                }
                _ => {}
            }
        }
        expand(&rest[..end], "", &mut out);
    }
    out
}

#[test]
fn verify_does_not_use_writers() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = vec![src.join("verify.rs")];
    rust_files(&src.join("verify"), &mut files);
    let mut bad = vec![];
    for file in &files {
        let code = code(&std::fs::read_to_string(file).unwrap());
        let paths = crate_paths(&code);
        for writer in WRITERS {
            // 只有一段的（`structured`）核对里也有同名的自己那份（`super::structured`），只认 `crate::` 起头的路径
            let hit = paths
                .iter()
                .any(|p| p.starts_with(&format!("crate::{writer}")))
                || (writer.contains("::") && code.contains(&format!("{writer}::")));
            if hit {
                bad.push(format!("{}：{writer}", file.display()));
            }
        }
    }
    assert!(bad.is_empty(), "核对用了写入器：{bad:#?}");
}

#[test]
fn verify_reads_requests_its_own_way() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = vec![src.join("verify.rs")];
    rust_files(&src.join("verify"), &mut files);
    let mut bad = vec![];
    for file in &files {
        let code = code(&std::fs::read_to_string(file).unwrap());
        let paths = crate_paths(&code);
        for reader in REQUEST_READERS {
            let name = reader.rsplit("::").next().unwrap();
            let hit = paths.iter().any(|p| {
                p == &format!("crate::{reader}")
                    || p.starts_with(&format!("crate::{reader}::"))
                    || p.starts_with(&format!("crate::{reader}as"))
            }) || code.contains(&format!("{reader}::"))
                || code.contains(&format!("{reader}("));
            if hit {
                bad.push(format!("{}：{reader}（{name}）", file.display()));
            }
        }
    }
    assert!(bad.is_empty(), "核对借了写入器读请求的函数：{bad:#?}");
}

/// 包那一层：写入器共用 `crate::pkg` 和它底下的 `engine_core::opc`，核对用自己的 `verify/pkg.rs`，换算路径各走各的。
#[test]
fn verify_reads_packages_its_own_way() {
    let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
    let mut files = vec![src.join("verify.rs")];
    rust_files(&src.join("verify"), &mut files);
    let bad: Vec<String> = files
        .iter()
        .filter(|f| {
            let code = code(&std::fs::read_to_string(f).unwrap());
            let own = |p: &String| p.starts_with("crate::pkg");
            crate_paths(&code).iter().any(own) || code.contains("opc")
        })
        .map(|f| f.display().to_string())
        .collect();
    assert!(bad.is_empty(), "核对用了写入器的包读法：{bad:#?}");
}

#[test]
fn expand_finds_nested_writers() {
    let paths = crate_paths(&code(
        "use crate::edit::{Edit, ooxml::{recalc, NewCells}};\nuse crate::chart::xml;",
    ));
    assert!(paths.contains(&"crate::edit::ooxml::recalc".to_string()));
    assert!(paths.contains(&"crate::chart::xml".to_string()));
    assert!(paths.contains(&"crate::edit::Edit".to_string()));
}
