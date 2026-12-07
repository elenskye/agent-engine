//! 带表上对象的样本（feature `samples`）：筛选、条件格式（含扩展里的）、数据验证、备注、新式批注、超链接、定义的名称。
//! 照 Excel 存的样子手写，不经过本引擎的写入器。清单第 3 期的例子按这里的行数、条数算（`local/tmp/phase3` 有说明）。

use super::{CT, DECL, MAIN, REL, Spec, Strings, cf, cn, cs, data, row, sheet, styles, ws};

const VML_CT: &str = "application/vnd.openxmlformats-officedocument.vmlDrawing";
const MS_REL: &str = "http://schemas.microsoft.com/office/2017/10/relationships";
const TC_NS: &str = "http://schemas.microsoft.com/office/spreadsheetml/2018/threadedcomments";
const THREAD_ID: &str = "{9A1F0C3D-0000-4000-8000-000000000002}";
const PERSON_ID: &str = "{5C3B5A2E-0000-4000-8000-000000000001}";

/// 旧式备注的 VML：每条一个 `v:shape`，`x:Row`、`x:Column` 从 0 数。`notes` 是 (行, 列, 锚点)，都从 0 数。
fn vml(notes: &[(u32, u32, &str)]) -> String {
    let mut out = String::from(
        "<xml xmlns:v=\"urn:schemas-microsoft-com:vml\" xmlns:o=\"urn:schemas-microsoft-com:office:office\" xmlns:x=\"urn:schemas-microsoft-com:office:excel\"><o:shapelayout v:ext=\"edit\"><o:idmap v:ext=\"edit\" data=\"1\"/></o:shapelayout><v:shapetype id=\"_x0000_t202\" coordsize=\"21600,21600\" o:spt=\"202\" path=\"m,l,21600r21600,l21600,xe\"><v:stroke joinstyle=\"miter\"/><v:path gradientshapeok=\"t\" o:connecttype=\"rect\"/></v:shapetype>",
    );
    for (i, (r, c, anchor)) in notes.iter().enumerate() {
        out.push_str(&format!(
            "<v:shape id=\"_x0000_s{}\" type=\"#_x0000_t202\" style=\"position:absolute;margin-left:59.25pt;margin-top:1.5pt;width:108pt;height:59.25pt;z-index:{};visibility:hidden\" fillcolor=\"#ffffe1\" o:insetmode=\"auto\"><v:fill color2=\"#ffffe1\"/><v:shadow on=\"t\" color=\"black\" obscured=\"t\"/><v:path o:connecttype=\"none\"/><v:textbox style=\"mso-direction-alt:auto\"><div style=\"text-align:left\"></div></v:textbox><x:ClientData ObjectType=\"Note\"><x:MoveWithCells/><x:SizeWithCells/><x:Anchor>{anchor}</x:Anchor><x:AutoFill>False</x:AutoFill><x:Row>{r}</x:Row><x:Column>{c}</x:Column></x:ClientData></v:shape>",
            1025 + i,
            i + 1
        ));
    }
    out + "</xml>"
}

/// 旧式备注部件：一个作者，几条 (格子, 字)。
fn comments(author: &str, notes: &[(&str, &str)]) -> String {
    let list: String = notes
        .iter()
        .map(|(at, text)| {
            format!(
                "<comment ref=\"{at}\" authorId=\"0\" shapeId=\"0\"><text><t xml:space=\"preserve\">{}</t></text></comment>",
                crate::xml::esc(text)
            )
        })
        .collect();
    format!(
        "{DECL}<comments xmlns=\"{MAIN}\"><authors><author>{}</author></authors><commentList>{list}</commentList></comments>",
        crate::xml::esc(author)
    )
}

/// 三张表：「名单」（筛选、条件格式、数据验证、备注、超链接）、「汇总」（用名称的公式）、「扩展」（扩展里的条件格式、
/// 新式批注和它的旧式占位）；五个定义的名称（一个局部、打印区域、隐藏的筛选范围）。有新式批注和 x14 扩展，不转固定样本。
pub fn objects_xlsx() -> Vec<u8> {
    let mut st = Strings(vec![]);
    let s = |st: &mut Strings, at: &str, t: &str| cs(at, st.add(t));
    let mut rows = vec![row(
        1,
        "",
        &[
            s(&mut st, "A1", "姓名"),
            s(&mut st, "B1", "部门"),
            s(&mut st, "C1", "分数"),
            s(&mut st, "D1", "状态"),
            s(&mut st, "E1", "主页"),
        ],
    )];
    let people = [
        ("张三", "销售", 88, "是", "张三的主页"),
        ("李四", "技术", 92, "否", "看汇总"),
        ("王五", "销售", 75, "是", ""),
        ("赵六", "财务", 60, "否", ""),
        ("钱七", "技术", 95, "是", ""),
        ("孙八", "销售", 82, "是", ""),
        ("周九", "财务", 70, "否", ""),
        ("吴十", "技术", 58, "否", ""),
    ];
    for (i, (name, dept, score, ok, home)) in people.iter().enumerate() {
        let r = i as u32 + 2;
        let mut cells = vec![
            s(&mut st, &format!("A{r}"), name),
            s(&mut st, &format!("B{r}"), dept),
            cn(&format!("C{r}"), &score.to_string(), 0),
            s(&mut st, &format!("D{r}"), ok),
        ];
        if !home.is_empty() {
            cells.push(s(&mut st, &format!("E{r}"), home));
        }
        // 筛选「部门 = 销售」：别的部门的行藏着
        let attrs = if *dept == "销售" {
            ""
        } else {
            " hidden=\"1\""
        };
        rows.push(row(r, attrs, &cells));
    }
    let mut roster = sheet(
        "名单",
        ws(&format!(
            "<sheetPr filterMode=\"1\"/><dimension ref=\"A1:E9\"/><sheetViews><sheetView tabSelected=\"1\" workbookViewId=\"0\"/></sheetViews><sheetFormatPr defaultRowHeight=\"15\"/>{}\
<autoFilter ref=\"A1:D9\"><filterColumn colId=\"1\"><filters><filter val=\"销售\"/></filters></filterColumn></autoFilter>\
<conditionalFormatting sqref=\"C2:C9\"><cfRule type=\"cellIs\" dxfId=\"0\" priority=\"1\" operator=\"greaterThan\"><formula>90</formula></cfRule></conditionalFormatting>\
<conditionalFormatting sqref=\"D2:D9\"><cfRule type=\"containsText\" dxfId=\"1\" priority=\"2\" operator=\"containsText\" text=\"否\"><formula>NOT(ISERROR(SEARCH(\"否\",D2)))</formula></cfRule></conditionalFormatting>\
<conditionalFormatting sqref=\"C2:C9\"><cfRule type=\"colorScale\" priority=\"3\"><colorScale><cfvo type=\"min\"/><cfvo type=\"max\"/><color rgb=\"FFF8696B\"/><color rgb=\"FF63BE7B\"/></colorScale></cfRule></conditionalFormatting>\
<dataValidations count=\"2\"><dataValidation type=\"whole\" allowBlank=\"1\" showInputMessage=\"1\" showErrorMessage=\"1\" prompt=\"0 到 100 的整数\" sqref=\"C2:C9\"><formula1>0</formula1><formula2>100</formula2></dataValidation><dataValidation type=\"list\" allowBlank=\"1\" showInputMessage=\"1\" showErrorMessage=\"1\" sqref=\"D2:D9\"><formula1>\"是,否\"</formula1></dataValidation></dataValidations>\
<hyperlinks><hyperlink ref=\"E2\" r:id=\"rId3\"/><hyperlink ref=\"E3\" location=\"汇总!A1\" display=\"看汇总\"/></hyperlinks>\
<pageMargins left=\"0.7\" right=\"0.7\" top=\"0.75\" bottom=\"0.75\" header=\"0.3\" footer=\"0.3\"/><legacyDrawing r:id=\"rId2\"/>",
            data(&rows)
        )),
    );
    roster.rels = format!(
        "<Relationship Id=\"rId1\" Type=\"{REL}/comments\" Target=\"../comments1.xml\"/><Relationship Id=\"rId2\" Type=\"{REL}/vmlDrawing\" Target=\"../drawings/vmlDrawing1.vml\"/><Relationship Id=\"rId3\" Type=\"{REL}/hyperlink\" Target=\"https://example.invalid/zhang\" TargetMode=\"External\"/>"
    );

    let summary = sheet(
        "汇总",
        ws(&format!(
            "<dimension ref=\"A1:B2\"/><sheetViews><sheetView workbookViewId=\"0\"/></sheetViews><sheetFormatPr defaultRowHeight=\"15\"/>{}<pageMargins left=\"0.7\" right=\"0.7\" top=\"0.75\" bottom=\"0.75\" header=\"0.3\" footer=\"0.3\"/>",
            data(&[
                row(
                    1,
                    "",
                    &[
                        s(&mut st, "A1", "平均分"),
                        cf("B1", "AVERAGE(分数)", "77.5", "")
                    ]
                ),
                row(
                    2,
                    "",
                    &[
                        s(&mut st, "A2", "人数"),
                        cf("B2", "COUNTA(名单!A2:A9)", "8", "")
                    ]
                ),
            ])
        )),
    );

    let mut ext_rows = vec![row(1, "", &[s(&mut st, "A1", "数值")])];
    for v in 1..=3u32 {
        ext_rows.push(row(
            v + 1,
            "",
            &[cn(&format!("A{}", v + 1), &v.to_string(), 0)],
        ));
    }
    let mut ext = sheet(
        "扩展",
        ws(&format!(
            "<dimension ref=\"A1:A4\"/><sheetViews><sheetView workbookViewId=\"0\"/></sheetViews><sheetFormatPr defaultRowHeight=\"15\"/>{}\
<conditionalFormatting sqref=\"A2:A4\"><cfRule type=\"cellIs\" dxfId=\"1\" priority=\"2\" operator=\"lessThan\"><formula>2</formula></cfRule></conditionalFormatting>\
<pageMargins left=\"0.7\" right=\"0.7\" top=\"0.75\" bottom=\"0.75\" header=\"0.3\" footer=\"0.3\"/><legacyDrawing r:id=\"rId2\"/>\
<extLst><ext uri=\"{{78C0D931-6437-407d-A8EE-F0AAD7539E65}}\" xmlns:x14=\"http://schemas.microsoft.com/office/spreadsheetml/2009/9/main\"><x14:conditionalFormattings><x14:conditionalFormatting xmlns:xm=\"http://schemas.microsoft.com/office/excel/2006/main\"><x14:cfRule type=\"dataBar\" priority=\"1\" id=\"{{00000000-0000-4000-8000-0000000000AA}}\"><x14:dataBar minLength=\"0\" maxLength=\"100\" gradient=\"0\"><x14:cfvo type=\"autoMin\"/><x14:cfvo type=\"autoMax\"/><x14:negativeFillColor rgb=\"FFFF0000\"/><x14:axisColor rgb=\"FF000000\"/></x14:dataBar></x14:cfRule><xm:sqref>A2:A4</xm:sqref></x14:conditionalFormatting></x14:conditionalFormattings></ext></extLst>",
            data(&ext_rows)
        )),
    );
    ext.rels = format!(
        "<Relationship Id=\"rId1\" Type=\"{REL}/comments\" Target=\"../comments2.xml\"/><Relationship Id=\"rId2\" Type=\"{REL}/vmlDrawing\" Target=\"../drawings/vmlDrawing2.vml\"/><Relationship Id=\"rId3\" Type=\"{MS_REL}/threadedComment\" Target=\"../threadedComments/threadedComment1.xml\"/>"
    );

    // 差异格式两条：0 只有底色，1 只有字色
    let styles = styles(&[], &[]).replace(
        "<dxfs count=\"1\"><dxf><numFmt numFmtId=\"14\" formatCode=\"0.00%\"/></dxf></dxfs>",
        "<dxfs count=\"2\"><dxf><fill><patternFill><bgColor rgb=\"FFC6EFCE\"/></patternFill></fill></dxf><dxf><font><color rgb=\"FF9C0006\"/></font></dxf></dxfs>",
    );
    let placeholder = String::from(
        "[Threaded comment]\n\nYour version of Excel allows you to read this threaded comment; however, any edits to it will get removed if the file is opened in a newer version of Excel. Learn more: https://go.microsoft.com/fwlink/?linkid=870924\n\nComment:\n    要核对",
    );
    let threaded = format!(
        "{DECL}<ThreadedComments xmlns=\"{TC_NS}\" xmlns:x=\"{MAIN}\"><threadedComment ref=\"A1\" dT=\"2026-12-01T08:00:00.00\" personId=\"{PERSON_ID}\" id=\"{THREAD_ID}\"><text>要核对</text></threadedComment></ThreadedComments>"
    );
    let persons = format!(
        "{DECL}<personList xmlns=\"{TC_NS}\" xmlns:x=\"{MAIN}\"><person displayName=\"审稿人\" id=\"{PERSON_ID}\" userId=\"审稿人\" providerId=\"None\"/></personList>"
    );
    Spec {
        sheets: vec![roster, summary, ext],
        strings: st.0,
        styles,
        defined_names: "<definedName name=\"分数\">名单!$C$2:$C$9</definedName><definedName name=\"税率\">0.13</definedName><definedName name=\"起点\" localSheetId=\"0\">名单!$A$1</definedName><definedName name=\"_xlnm.Print_Area\" localSheetId=\"0\">名单!$A$1:$E$9</definedName><definedName name=\"_xlnm._FilterDatabase\" localSheetId=\"0\" hidden=\"1\">名单!$A$1:$D$9</definedName>".into(),
        calc_pr: "<calcPr calcId=\"191029\"/>".into(),
        workbook_rels: format!(
            "<Relationship Id=\"rId9\" Type=\"{MS_REL}/person\" Target=\"persons/person.xml\"/>"
        ),
        defaults: vec![("vml".into(), VML_CT.into())],
        extra: vec![
            (
                "xl/comments1.xml".into(),
                comments("编者", &[("A2", "组长"), ("B5", "兼职")]),
                format!("{CT}.comments+xml"),
            ),
            (
                "xl/drawings/vmlDrawing1.vml".into(),
                vml(&[(1, 0, "1, 15, 0, 10, 3, 15, 4, 4"), (4, 1, "2, 15, 3, 10, 4, 15, 7, 4")]),
                String::new(),
            ),
            (
                "xl/comments2.xml".into(),
                comments(&format!("tc={THREAD_ID}"), &[("A1", &placeholder)]),
                format!("{CT}.comments+xml"),
            ),
            (
                "xl/drawings/vmlDrawing2.vml".into(),
                vml(&[(0, 0, "1, 15, 0, 2, 3, 15, 4, 4")]),
                String::new(),
            ),
            (
                "xl/threadedComments/threadedComment1.xml".into(),
                threaded,
                "application/vnd.ms-excel.threadedcomments+xml".into(),
            ),
            (
                "xl/persons/person.xml".into(),
                persons,
                "application/vnd.ms-excel.person+xml".into(),
            ),
        ],
        ..Spec::default()
    }
    .build()
}
