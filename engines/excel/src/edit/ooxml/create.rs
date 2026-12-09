//! 新建工作簿：表名规范化、第一行加粗、列宽按字数，和给模型看的预览。
use super::*;

/// 去掉 Excel 禁用的表名字符并处理重名。
pub(super) fn clean_sheets(sheets: Vec<NewSheet>) -> Vec<NewSheet> {
    let mut seen = std::collections::HashSet::new();
    sheets
        .into_iter()
        .enumerate()
        .map(|(i, s)| {
            let clean: String = s
                .name
                .chars()
                .map(|c| {
                    if ":\\/?*[]".contains(c) || c.is_control() {
                        ' '
                    } else {
                        c
                    }
                })
                .collect();
            let clean = clean
                .trim()
                .trim_matches('\'')
                .trim()
                .chars()
                .take(28)
                .collect::<String>();
            let base = if clean.is_empty() {
                format!("Sheet{}", i + 1)
            } else {
                clean
            };
            let mut name = base.clone();
            let mut k = 2;
            while !seen.insert(name.to_lowercase()) {
                let suffix = format!(" {k}");
                let prefix: String = base.chars().take(31 - suffix.len()).collect();
                name = format!("{prefix}{suffix}");
                k += 1;
            }
            NewSheet { name, rows: s.rows }
        })
        .collect()
}

pub(super) const NEW_STYLES: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><fonts count="2"><font><sz val="12"/><name val="PingFang SC"/></font><font><b/><sz val="12"/><name val="PingFang SC"/></font></fonts><fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills><borders count="1"><border><left/><right/><top/><bottom/><diagonal/></border></borders><cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs><cellXfs count="4"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/><xf numFmtId="0" fontId="1" fillId="0" borderId="0" xfId="0" applyFont="1"/><xf numFmtId="14" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/><xf numFmtId="10" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/></cellXfs><cellStyles count="1"><cellStyle name="Normal" xfId="0" builtinId="0"/></cellStyles></styleSheet>"#;

/// 加粗的日期、百分比（样式 4、5），接在 `</cellXfs>` 前面。
pub(super) const HEADER_XFS: &str = r#"<xf numFmtId="14" fontId="1" fillId="0" borderId="0" xfId="0" applyNumberFormat="1" applyFont="1"/><xf numFmtId="10" fontId="1" fillId="0" borderId="0" xfId="0" applyNumberFormat="1" applyFont="1"/></cellXfs>"#;

pub(super) fn text_width(s: &str) -> f64 {
    s.chars()
        .map(|c| if c.is_ascii() { 1.0 } else { 2.0 })
        .sum::<f64>()
        .clamp(6.0, 60.0)
        + 2.0
}

/// 按格子类型生成工作簿，第一行加粗。
pub(super) fn new_xlsx(
    sheets: &[NewSheet],
    limits: &Limits,
    cancel: Option<&Cancel>,
) -> Result<Vec<u8>, Fail> {
    if sheets.is_empty() || sheets.iter().all(|s| s.rows.is_empty()) {
        return Err("没有内容".into());
    }
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    let mut put = |name: &str, text: &str| -> Result<(), String> {
        w.start_file(name, opts).map_err(|e| e.to_string())?;
        w.write_all(text.as_bytes()).map_err(|e| e.to_string())
    };
    let overrides: String = (1..=sheets.len()).map(|i| format!(r#"<Override PartName="/xl/worksheets/sheet{i}.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/>"#)).collect();
    put(
        CONTENT_TYPES,
        &format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/>{overrides}</Types>"#
        ),
    )?;
    put(
        "_rels/.rels",
        r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#,
    )?;
    let list: String = sheets
        .iter()
        .enumerate()
        .map(|(i, s)| {
            format!(
                r#"<sheet name="{}" sheetId="{}" r:id="rId{}"/>"#,
                esc_attr(&s.name),
                i + 1,
                i + 1
            )
        })
        .collect();
    put(
        WORKBOOK,
        &format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><sheets>{list}</sheets><calcPr fullCalcOnLoad="1"/></workbook>"#
        ),
    )?;
    let rels: String = (1..=sheets.len()).map(|i| format!(r#"<Relationship Id="rId{i}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet{i}.xml"/>"#)).collect();
    put(
        WORKBOOK_RELS,
        &format!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships">{rels}<Relationship Id="rId{}" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/></Relationships>"#,
            sheets.len() + 1
        ),
    )?;
    // 表头里有日期、百分比时多加两种样式：加粗 + 日期、加粗 + 百分比。
    let header_formats = sheets
        .iter()
        .filter_map(|s| s.rows.first())
        .flatten()
        .any(|v| {
            matches!(
                typed(v, None, false, false, false),
                Ok(Typed::Date(_) | Typed::Percent(_))
            )
        });
    if header_formats {
        put(
            STYLES,
            &NEW_STYLES
                .replace(r#"<cellXfs count="4">"#, r#"<cellXfs count="6">"#)
                .replace("</cellXfs>", HEADER_XFS),
        )?;
    } else {
        put(STYLES, NEW_STYLES)?;
    }
    for (i, s) in sheets.iter().enumerate() {
        let mut body = String::new();
        let mut widths: Vec<f64> = vec![];
        let here = |what: String| format!("表「{}」{what}", s.name);
        if s.rows.len() > MAX_ROW as usize {
            return Err(here("超出了 Excel 的行数".into()).into());
        }
        for (ri, row) in s.rows.iter().enumerate() {
            check_cancel(cancel)?;
            if row.len() > MAX_COL as usize {
                return Err(here(format!("第 {} 行超出了 Excel 的列数", ri + 1)).into());
            }
            let n = ri as u32 + 1;
            body.push_str(&format!("<row r=\"{n}\">"));
            for (ci, value) in row.iter().enumerate() {
                let col = ci as u32 + 1;
                if widths.len() <= ci {
                    widths.resize(ci + 1, 6.0);
                }
                widths[ci] = widths[ci].max(text_width(value));
                let addr = cell_name(col, n);
                let v = typed(value, None, false, false, false)
                    .map_err(|e| here(format!("{addr}：{e}")))?;
                if let Typed::Formula(f) = &v
                    && names_itself(f, &s.name, col, n)
                {
                    return Err(here(format!("{addr}：{}", self_loop(&addr))).into());
                }
                if v == Typed::Empty {
                    continue;
                }
                let s = match (&v, ri) {
                    (Typed::Date(_), 0) => Some(4),
                    (Typed::Percent(_), 0) => Some(5),
                    (_, 0) => Some(1),
                    (Typed::Date(_), _) => Some(2),
                    (Typed::Percent(_), _) => Some(3),
                    _ => None,
                };
                let mut c = Cell {
                    col,
                    s,
                    t: None,
                    other: String::new(),
                    f: None,
                    v: None,
                    is_raw: None,
                    rest: String::new(),
                    raw: None,
                };
                let mut none = Styles::default();
                fill(&mut c, &mut none, false, v, "");
                body.push_str(&cell_xml("", n, &c));
            }
            body.push_str("</row>");
            if body.len() as u64 > limits.max_part {
                return Err(Error::too_large(limits.max_part).into());
            }
        }
        let cols = if widths.is_empty() {
            String::new()
        } else {
            format!(
                "<cols>{}</cols>",
                widths
                    .iter()
                    .enumerate()
                    .map(|(k, w)| format!(
                        r#"<col min="{0}" max="{0}" width="{1:.1}" customWidth="1"/>"#,
                        k + 1,
                        w
                    ))
                    .collect::<String>()
            )
        };
        put(
            &format!("xl/worksheets/sheet{}.xml", i + 1),
            &format!(
                r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main">{cols}<sheetData>{body}</sheetData></worksheet>"#
            ),
        )?;
    }
    let made = w.finish().map_err(|e| e.to_string())?.into_inner();
    if made.len() as u64 > limits.max_file {
        return Err(Error::too_large(limits.max_file).into());
    }
    Ok(made)
}

/// 用 Markdown 预览每张表的前几行：一张表一段，都是表名加表格。
/// 新建的结果：一张表一条 item（「新建表「支出」：2 行 × 2 列」），后面跟着这张表的样子（总结，只进 `preview`）。
/// `given` 是请求里的表名（被改过时进 `before`）。
pub(super) fn report(given: &[NewSheet], sheets: &[NewSheet]) -> crate::edit::Report {
    use crate::edit::{Item, Kind, Report};
    let mut report = Report::default();
    for (k, (s, block)) in sheets.iter().zip(preview(sheets)).enumerate() {
        let width = s.rows.iter().map(Vec::len).max().unwrap_or(0);
        let size = format!("{} 行 × {width} 列", s.rows.len());
        let before = given
            .get(k)
            .map(|g| g.name.as_str())
            .filter(|g| *g != s.name);
        report.done(
            Item::new("sheets", k, Kind::Sheet, "", s.name.clone())
                .before(before.unwrap_or_default())
                .after(size.clone()),
            format!("新建表「{}」：{size}", s.name),
        );
        report.summary(block);
    }
    report
}

fn preview(sheets: &[NewSheet]) -> Vec<String> {
    const ROWS: usize = 30;
    sheets
        .iter()
        .map(|s| {
            let width = s.rows.iter().map(Vec::len).max().unwrap_or(1).max(1);
            let line = |r: &[String]| {
                format!(
                    "| {} |",
                    (0..width)
                        .map(|i| r
                            .get(i)
                            .map_or("", |v| v.as_str())
                            .replace('|', "\\|")
                            .replace('\n', " "))
                        .collect::<Vec<_>>()
                        .join(" | ")
                )
            };
            let mut out = vec![];
            if let Some(h) = s.rows.first() {
                out.push(line(h));
                out.push(format!("|{}", " --- |".repeat(width)));
            }
            out.extend(s.rows.iter().skip(1).take(ROWS).map(|r| line(r)));
            if s.rows.len() > ROWS + 1 {
                out.push(String::new());
                out.push(format!("……还有 {} 行", s.rows.len() - ROWS - 1));
            }
            out.join("\n")
        })
        .collect()
}
