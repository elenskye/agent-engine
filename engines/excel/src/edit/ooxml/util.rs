//! 小工具：读部件（按真解压的字节卡上限）、`_xHHHH_` 转义、属性串、拒绝原因的写法。
use super::*;

/// 规划和写出的内部函数用字符串交回拒绝原因，取消也走这条路；入口处再查一次 `Cancel`，换成
/// `Error::Cancelled`。所以这里不直接用 `Cancel::check`。
pub(super) fn check_cancel(cancel: Option<&Cancel>) -> Result<(), String> {
    if cancel.is_some_and(Cancel::is_cancelled) {
        return Err("操作已取消".into());
    }
    Ok(())
}

pub(super) fn bad() -> String {
    "工作簿里有读不懂的 XML，不能这样改".into()
}

pub(super) fn tail_bad(sheet: &str) -> String {
    format!("表「{sheet}」的条件格式、数据验证或超链接的范围认不出，不能增删行")
}

pub(super) fn too_large(max: u64) -> Error {
    Error::TooLarge {
        limit_mb: max / (1024 * 1024),
    }
}

/// 工作簿各部件在包里的位置（按关系找，名字照包里的写法）。没有关系指着的样式、共享字符串、计算链，
/// 再看工作簿旁边的默认名字。
#[derive(Debug, Clone)]
pub(super) struct Paths {
    pub(super) workbook: String,
    pub(super) workbook_rels: String,
    pub(super) styles: Option<String>,
    pub(super) strings: Option<String>,
    pub(super) calc_chain: Option<String>,
}

impl Paths {
    pub(super) fn find(pkg: &Package) -> crate::Result<Paths> {
        let workbook = pkg.workbook_path()?;
        let dir = dir_of(&workbook);
        let workbook_rels = pkg
            .actual(&rels_of(&workbook))
            .unwrap_or_else(|| rels_of(&workbook));
        let rels = pkg.rels(&workbook)?;
        let find = |kind: &str, default: &str| {
            rels.iter()
                .find(|r| r.is(kind) && !r.external && pkg.has(&r.target))
                .map(|r| r.target.clone())
                .or_else(|| pkg.actual(&format!("{dir}{default}")))
        };
        Ok(Paths {
            styles: find("styles", "styles.xml"),
            strings: find("sharedStrings", "sharedStrings.xml"),
            calc_chain: find("calcChain", "calcChain.xml"),
            workbook,
            workbook_rels,
        })
    }
}

/// 图表部件、透视缓存定义（按包里的先后）：(部件, 是不是透视缓存)。关系指着的，加上照老规矩按路径认的
/// （`xl/charts/`、`xl/pivotCache/pivotCacheDefinition*`，没有关系指着的也算）。
pub(super) fn chart_and_pivot_parts(pkg: &Package) -> crate::Result<Vec<(String, bool)>> {
    let kinds = pkg.graph()?.kinds();
    Ok(pkg
        .names
        .iter()
        .filter_map(|n| {
            let kind = kinds.get(n).map(String::as_str);
            let xml = n.ends_with(".xml") && !n.contains("/_rels/");
            if matches!(kind, Some("pivotCacheDefinition"))
                || (xml && n.starts_with("xl/pivotCache/pivotCacheDefinition"))
            {
                Some((n.clone(), true))
            } else if matches!(kind, Some("chart" | "chartEx"))
                || (xml && n.starts_with("xl/charts/"))
            {
                Some((n.clone(), false))
            } else {
                None
            }
        })
        .collect())
}

/// 解压一个部件（名字大小写不同也认），按真解压出来的字节数卡上限（ZIP 头里写的大小可能是假的）。
pub(super) fn read_part(data: &[u8], name: &str, max: u64) -> crate::Result<Option<String>> {
    Package::open(data, max)?.read(name)
}

#[cfg(test)]
pub(super) fn part(data: &[u8], name: &str) -> crate::Result<Option<String>> {
    read_part(data, name, Limits::default().max_part)
}

pub(super) fn raw_attrs(e: &BytesStart, skip: &[&str]) -> String {
    let mut out = String::new();
    for a in e.attributes().flatten() {
        let key = a.key.as_ref().to_string();
        if !skip.contains(&key.as_str()) {
            out.push_str(&format!(" {key}=\"{}\"", a.value.replace('"', "&quot;")));
        }
    }
    out
}

/// 去掉 `raw_attrs` 写出的属性串里的几个属性（按本地名）。
pub(super) fn without_keys(attrs: &str, keys: &[&str]) -> String {
    let mut out = String::new();
    let mut rest = attrs;
    while let Some(eq) = rest.find("=\"") {
        let Some(close) = rest[eq + 2..].find('"').map(|i| eq + 2 + i + 1) else {
            break;
        };
        let key = rest[..eq].trim();
        let local = key.rsplit(':').next().unwrap_or(key);
        if !keys.contains(&local) {
            out.push_str(&rest[..close]);
        }
        rest = &rest[close..];
    }
    out.push_str(rest);
    out
}
