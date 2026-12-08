//! 表格对象和透视表的样本（1.2.0 第 4 期）：「流水」12 行流水（普通区域，是透视表的数据源）、「订单」上的
//! 表格对象「订单」（计算列）、「汇总」用结构化引用和定义的名称点过去、「透视」上两张透视表（一张的数据源写成
//! 表加范围，一张写成定义的名称）。照 Excel 存的样子手写，不经过本引擎的写入器；清单的例子按这里的数算。

use super::{
    CT, DECL, MAIN, PKG_REL, REL, Spec, Strings, cf, cn, cs, data, row, sheet, styles, table_part,
    ws,
};

/// 流水：(日期, 日期的序号, 地区, 产品, 数量, 金额)。
const LEDGER: &[(&str, u32, &str, &str, u32, u32)] = &[
    ("2025-11-03", 45964, "华东", "苹果", 10, 300),
    ("2025-11-18", 45979, "华北", "梨", 5, 100),
    ("2025-12-02", 45993, "华东", "桃", 8, 320),
    ("2025-12-20", 46011, "华南", "苹果", 4, 120),
    ("2026-01-05", 46027, "华北", "苹果", 6, 180),
    ("2026-01-22", 46044, "华东", "梨", 12, 240),
    ("2026-02-03", 46056, "华南", "桃", 3, 120),
    ("2026-02-14", 46067, "华东", "苹果", 7, 210),
    ("2026-03-01", 46082, "华北", "桃", 5, 200),
    ("2026-03-09", 46090, "华南", "梨", 9, 180),
    ("2026-04-11", 46123, "华东", "桃", 2, 80),
    ("2026-04-28", 46140, "华北", "苹果", 10, 300),
];

const REGIONS: [&str; 3] = ["华东", "华北", "华南"];
const PRODUCTS: [&str; 3] = ["苹果", "梨", "桃"];

const MARGINS: &str = "<pageMargins left=\"0.7\" right=\"0.7\" top=\"0.75\" bottom=\"0.75\" header=\"0.3\" footer=\"0.3\"/>";

/// 透视缓存：数据源（`worksheetSource` 的属性）和五个字段（地区、产品带共享项）。
fn cache(source: &str) -> String {
    let items = |list: &[&str]| -> String {
        let s: String = list.iter().map(|v| format!("<s v=\"{v}\"/>")).collect();
        format!("<sharedItems count=\"{}\">{s}</sharedItems>", list.len())
    };
    format!(
        "{DECL}<pivotCacheDefinition xmlns=\"{MAIN}\" xmlns:r=\"{REL}\" r:id=\"rId1\" refreshedBy=\"引擎样本\" refreshedDate=\"46296.5\" createdVersion=\"6\" refreshedVersion=\"6\" minRefreshableVersion=\"3\" recordCount=\"12\"><cacheSource type=\"worksheet\"><worksheetSource {source}/></cacheSource><cacheFields count=\"5\"><cacheField name=\"日期\" numFmtId=\"14\"><sharedItems containsSemiMixedTypes=\"0\" containsNonDate=\"0\" containsDate=\"1\" containsString=\"0\" minDate=\"2025-11-03T00:00:00\" maxDate=\"2026-04-28T00:00:00\"/></cacheField><cacheField name=\"地区\" numFmtId=\"0\">{}</cacheField><cacheField name=\"产品\" numFmtId=\"0\">{}</cacheField><cacheField name=\"数量\" numFmtId=\"0\"><sharedItems containsSemiMixedTypes=\"0\" containsString=\"0\" containsNumber=\"1\" containsInteger=\"1\" minValue=\"2\" maxValue=\"12\"/></cacheField><cacheField name=\"金额\" numFmtId=\"0\"><sharedItems containsSemiMixedTypes=\"0\" containsString=\"0\" containsNumber=\"1\" containsInteger=\"1\" minValue=\"80\" maxValue=\"320\"/></cacheField></cacheFields></pivotCacheDefinition>",
        items(&REGIONS),
        items(&PRODUCTS)
    )
}

fn records() -> String {
    let index = |list: &[&str], v: &str| list.iter().position(|x| *x == v).unwrap_or(0);
    let rows: String = LEDGER
        .iter()
        .map(|(date, _, region, product, qty, amount)| {
            format!(
                "<r><d v=\"{date}T00:00:00\"/><x v=\"{}\"/><x v=\"{}\"/><n v=\"{qty}\"/><n v=\"{amount}\"/></r>",
                index(&REGIONS, region),
                index(&PRODUCTS, product)
            )
        })
        .collect();
    format!(
        "{DECL}<pivotCacheRecords xmlns=\"{MAIN}\" xmlns:r=\"{REL}\" count=\"12\">{rows}</pivotCacheRecords>"
    )
}

/// 透视表：按第 `field` 个字段（共享项 3 个）分行、对金额求和，放在 `location`。
fn pivot_table(name: &str, cache_id: u32, location: &str, field: usize) -> String {
    let fields: String = (0..5)
        .map(|i| {
            if i == field {
                "<pivotField axis=\"axisRow\" showAll=\"0\"><items count=\"4\"><item x=\"0\"/><item x=\"1\"/><item x=\"2\"/><item t=\"default\"/></items></pivotField>".to_string()
            } else if i == 4 {
                "<pivotField dataField=\"1\" showAll=\"0\"/>".to_string()
            } else {
                "<pivotField showAll=\"0\"/>".to_string()
            }
        })
        .collect();
    format!(
        "{DECL}<pivotTableDefinition xmlns=\"{MAIN}\" name=\"{name}\" cacheId=\"{cache_id}\" applyNumberFormats=\"0\" applyBorderFormats=\"0\" applyFontFormats=\"0\" applyPatternFormats=\"0\" applyAlignmentFormats=\"0\" applyWidthHeightFormats=\"1\" dataCaption=\"值\" updatedVersion=\"6\" minRefreshableVersion=\"3\" useAutoFormatting=\"1\" itemPrintTitles=\"1\" createdVersion=\"6\" indent=\"0\" outline=\"1\" outlineData=\"1\" multipleFieldFilters=\"0\" rowHeaderCaption=\"行标签\"><location ref=\"{location}\" firstHeaderRow=\"1\" firstDataRow=\"1\" firstDataCol=\"1\"/><pivotFields count=\"5\">{fields}</pivotFields><rowFields count=\"1\"><field x=\"{field}\"/></rowFields><rowItems count=\"4\"><i><x/></i><i><x v=\"1\"/></i><i><x v=\"2\"/></i><i t=\"grand\"><x/></i></rowItems><colItems count=\"1\"><i/></colItems><dataFields count=\"1\"><dataField name=\"求和项:金额\" fld=\"4\" baseField=\"0\" baseItem=\"0\"/></dataFields></pivotTableDefinition>"
    )
}

/// 流水、订单、汇总、透视四张表，见模块说明。
pub fn ledger_xlsx() -> Vec<u8> {
    ledger(false)
}

/// 同一份 `ledger_xlsx`，只是日期从 1904 年算（`workbookPr date1904`，流水的序号少 1462）：比两种起算的结果一样。
pub fn date1904_ledger_xlsx() -> Vec<u8> {
    ledger(true)
}

fn ledger(date1904: bool) -> Vec<u8> {
    let shift = if date1904 { 1462 } else { 0 };
    let mut st = Strings(vec![]);
    let s = |st: &mut Strings, at: &str, t: &str| cs(at, st.add(t));

    // 流水
    let mut rows = vec![row(
        1,
        "",
        &["日期", "地区", "产品", "数量", "金额"]
            .iter()
            .zip('A'..)
            .map(|(t, c)| s(&mut st, &format!("{c}1"), t))
            .collect::<Vec<_>>(),
    )];
    for (i, (_, serial, region, product, qty, amount)) in LEDGER.iter().enumerate() {
        let r = i as u32 + 2;
        rows.push(row(
            r,
            "",
            &[
                cn(&format!("A{r}"), &(serial - shift).to_string(), 1),
                s(&mut st, &format!("B{r}"), region),
                s(&mut st, &format!("C{r}"), product),
                cn(&format!("D{r}"), &qty.to_string(), 0),
                cn(&format!("E{r}"), &amount.to_string(), 0),
            ],
        ));
    }
    let ledger = sheet(
        "流水",
        ws(&format!(
            "<dimension ref=\"A1:E13\"/><sheetViews><sheetView tabSelected=\"1\" workbookViewId=\"0\"/></sheetViews><sheetFormatPr defaultRowHeight=\"15\"/>{}{MARGINS}",
            data(&rows)
        )),
    );

    // 订单：表格对象「订单」A1:F4，金额是计算列。
    let calc = "订单[[#This Row],[单价]]*订单[[#This Row],[数量]]";
    let mut rows = vec![row(
        1,
        "",
        &["单号", "客户", "单价", "数量", "金额", "备注"]
            .iter()
            .zip('A'..)
            .map(|(t, c)| s(&mut st, &format!("{c}1"), t))
            .collect::<Vec<_>>(),
    )];
    for (i, (id, who, price, qty, note)) in [
        ("D001", "甲", 30, 2, "加急"),
        ("D002", "乙", 25, 4, ""),
        ("D003", "甲", 40, 1, ""),
    ]
    .iter()
    .enumerate()
    {
        let r = i as u32 + 2;
        let mut cells = vec![
            s(&mut st, &format!("A{r}"), id),
            s(&mut st, &format!("B{r}"), who),
            cn(&format!("C{r}"), &price.to_string(), 0),
            cn(&format!("D{r}"), &qty.to_string(), 0),
            cf(&format!("E{r}"), calc, &(price * qty).to_string(), ""),
        ];
        if !note.is_empty() {
            cells.push(s(&mut st, &format!("F{r}"), note));
        }
        rows.push(row(r, "", &cells));
    }
    let mut orders = sheet(
        "订单",
        ws(&format!(
            "<dimension ref=\"A1:F4\"/><sheetFormatPr defaultRowHeight=\"15\"/>{}{MARGINS}<tableParts count=\"1\"><tablePart r:id=\"rId1\"/></tableParts>",
            data(&rows)
        )),
    );
    orders.rels =
        format!("<Relationship Id=\"rId1\" Type=\"{REL}/table\" Target=\"../tables/table1.xml\"/>");

    // 汇总
    let summary = sheet(
        "汇总",
        ws(&data(&[
            row(
                1,
                "",
                &[
                    s(&mut st, "A1", "客户数"),
                    cf("B1", "COUNTA(订单[客户])", "3", ""),
                ],
            ),
            row(
                2,
                "",
                &[
                    s(&mut st, "A2", "订单金额"),
                    cf("B2", "SUM(订单金额)", "200", ""),
                ],
            ),
            row(
                3,
                "",
                &[
                    s(&mut st, "A3", "流水合计"),
                    cf("B3", "SUM(流水!E2:E13)", "2350", ""),
                ],
            ),
        ])),
    );

    // 透视：「按地区」A3:B7、「按产品」D3:E7，格子里存着上次刷新的值。
    let by = |labels: &[&str], sums: &[u32]| -> Vec<(String, u32)> {
        labels
            .iter()
            .map(|l| l.to_string())
            .chain(std::iter::once("总计".to_string()))
            .zip(sums.iter().copied())
            .collect()
    };
    let left = by(&REGIONS, &[1150, 780, 420, 2350]);
    let right = by(&PRODUCTS, &[1110, 520, 720, 2350]);
    let mut rows = vec![
        row(1, "", &[s(&mut st, "A1", "按地区汇总")]),
        row(
            3,
            "",
            &[
                s(&mut st, "A3", "行标签"),
                s(&mut st, "B3", "求和项:金额"),
                s(&mut st, "D3", "行标签"),
                s(&mut st, "E3", "求和项:金额"),
            ],
        ),
    ];
    for (i, ((a, x), (b, y))) in left.iter().zip(&right).enumerate() {
        let r = i as u32 + 4;
        rows.push(row(
            r,
            "",
            &[
                s(&mut st, &format!("A{r}"), a),
                cn(&format!("B{r}"), &x.to_string(), 0),
                s(&mut st, &format!("D{r}"), b),
                cn(&format!("E{r}"), &y.to_string(), 0),
            ],
        ));
    }
    let mut pivots = sheet(
        "透视",
        ws(&format!(
            "<sheetFormatPr defaultRowHeight=\"15\"/>{}{MARGINS}",
            data(&rows)
        )),
    );
    pivots.rels = format!(
        "<Relationship Id=\"rId1\" Type=\"{REL}/pivotTable\" Target=\"../pivotTables/pivotTable1.xml\"/><Relationship Id=\"rId2\" Type=\"{REL}/pivotTable\" Target=\"../pivotTables/pivotTable2.xml\"/>"
    );

    let rels_ct = "application/vnd.openxmlformats-package.relationships+xml".to_string();
    let rels = |target: &str, kind: &str| {
        format!(
            "{DECL}<Relationships xmlns=\"{PKG_REL}\"><Relationship Id=\"rId1\" Type=\"{REL}/{kind}\" Target=\"{target}\"/></Relationships>"
        )
    };
    let mut extra = vec![(
        "xl/tables/table1.xml".into(),
        table_part(
            1,
            "订单",
            "A1:F4",
            false,
            "A1:F4",
            &[
                ("单号", "", ""),
                ("客户", "", ""),
                ("单价", "", ""),
                ("数量", "", ""),
                ("金额", "", calc),
                ("备注", "", ""),
            ],
        ),
        format!("{CT}.table+xml"),
    )];
    for (n, name, location, field, source) in [
        (1, "按地区", "A3:B7", 1, "ref=\"A1:E13\" sheet=\"流水\""),
        (2, "按产品", "D3:E7", 2, "name=\"流水区\""),
    ] {
        extra.extend([
            (
                format!("xl/pivotTables/pivotTable{n}.xml"),
                pivot_table(name, n, location, field),
                format!("{CT}.pivotTable+xml"),
            ),
            (
                format!("xl/pivotTables/_rels/pivotTable{n}.xml.rels"),
                rels(
                    &format!("../pivotCache/pivotCacheDefinition{n}.xml"),
                    "pivotCacheDefinition",
                ),
                rels_ct.clone(),
            ),
            (
                format!("xl/pivotCache/pivotCacheDefinition{n}.xml"),
                cache(source),
                format!("{CT}.pivotCacheDefinition+xml"),
            ),
            (
                format!("xl/pivotCache/_rels/pivotCacheDefinition{n}.xml.rels"),
                rels(&format!("pivotCacheRecords{n}.xml"), "pivotCacheRecords"),
                rels_ct.clone(),
            ),
            (
                format!("xl/pivotCache/pivotCacheRecords{n}.xml"),
                records(),
                format!("{CT}.pivotCacheRecords+xml"),
            ),
        ]);
    }
    Spec {
        sheets: vec![ledger, orders, summary, pivots],
        strings: st.0,
        styles: styles(&[], &[(14, "")]),
        defined_names: "<definedName name=\"流水区\">流水!$A$1:$E$13</definedName><definedName name=\"订单金额\">订单[金额]</definedName>".into(),
        calc_pr: "<calcPr calcId=\"191029\"/><pivotCaches><pivotCache cacheId=\"1\" r:id=\"rId99\"/><pivotCache cacheId=\"2\" r:id=\"rId100\"/></pivotCaches>".into(),
        workbook_rels: format!(
            "<Relationship Id=\"rId99\" Type=\"{REL}/pivotCacheDefinition\" Target=\"pivotCache/pivotCacheDefinition1.xml\"/><Relationship Id=\"rId100\" Type=\"{REL}/pivotCacheDefinition\" Target=\"pivotCache/pivotCacheDefinition2.xml\"/>"
        ),
        extra,
        workbook_pr: if date1904 {
            "<workbookPr date1904=\"1\"/>".into()
        } else {
            String::new()
        },
        ..Spec::default()
    }
    .build()
}
