//! 代码生成的样本（feature `samples`，设计稿 §11）。测试、旧代码对照、`examples/excel_samples` 都从这里取。
//!
//! 改了这里的样本，要重存对照（`ENGINE_EXCEL_BLESS=1 cargo test --features samples --test baseline`），
//! 标了 `to_excel` 的还要重转固定样本（`scripts/fixed-samples.sh`，见 `samples/README.md`）。

mod charts;
mod gallery;
mod ledger;
mod objects;

use crate::xml::esc_attr;
pub use charts::{charts_xlsx, chartsheet_xlsx};
pub use gallery::{
    dot_gif, gallery_xlsx, logo_png, other_images, photo_jpeg, square_png, turned_jpeg,
};
pub use ledger::{date1904_ledger_xlsx, ledger_xlsx};
pub use objects::objects_xlsx;
use std::io::Write;

/// 一份样本。
pub struct Sample {
    /// 相对 `samples/out/` 的路径，如 `xlsx/budget.xlsx`。
    pub path: &'static str,
    pub bytes: Vec<u8>,
    /// 借本机 Excel 另存成固定样本（Excel 存的 .xlsx、.xls、.xlsb）。只有 Excel 能干净打开的才标
    /// （Pomelo 的 budget 不标：它的 calcChain 用了占位的命名空间，Excel 要修复才打得开）。
    pub to_excel: bool,
}

/// 全部样本（不含现拼的大表）。
pub fn all() -> Vec<Sample> {
    let x = |path, bytes, to_excel| Sample {
        path,
        bytes,
        to_excel,
    };
    let mut out = vec![
        x("xlsx/budget.xlsx", budget_xlsx(), false),
        x("xlsx/platform.xlsx", platform_xlsx(), true),
        x("xlsx/kinds.xlsx", kinds_xlsx(), true),
        x("xlsx/structure.xlsx", structure_xlsx(), true),
        x("xlsx/date1904.xlsx", date1904_xlsx(), true),
        x("xlsx/recalc.xlsx", recalc_xlsx(), false),
        x("xlsx/calc.xlsx", calc_xlsx(), false),
        x("xlsx/markers.xlsx", markers_xlsx(), false),
        x("xlsx/odd.xlsx", odd_xlsx(), false),
        x("xlsx/empty.xlsx", empty_xlsx(), true),
        x("xlsx/tables.xlsx", tables_xlsx(), false),
        x("xlsx/pivot.xlsx", pivot_xlsx(), false),
        x("xlsx/charts.xlsx", charts_xlsx(), false),
        x("xlsx/chartsheet.xlsx", chartsheet_xlsx(), false),
        x("xlsx/objects.xlsx", objects_xlsx(), false),
        x("xlsx/gallery.xlsx", gallery_xlsx(), true),
        x("images/logo.png", logo_png(), false),
        x("images/square.png", square_png(), false),
        x("images/photo.jpeg", photo_jpeg(), false),
        x("images/dot.gif", dot_gif(), false),
        x("xlsx/ledger.xlsx", ledger_xlsx(), false),
        x("xlsm/macro.xlsm", macro_xlsm(), false),
        x("bad/not-a-sheet.docx", not_a_sheet(), false),
        x("bad/damaged.xlsx", damaged_xlsx(), false),
        x("bad/no-workbook.xlsx", no_workbook_xlsx(), false),
        x("old/report2003.xls", xml2003_xls(), false),
        x("old/gbk2003.xml", xml2003_gbk(), false),
        x("web/table.xls", web_table_xls(), false),
        x("web/single-file.xls", web_mht_xls(), false),
    ];
    out.extend(
        other_images()
            .into_iter()
            .map(|(path, bytes)| x(path, bytes, false)),
    );
    out.extend(
        csv_samples()
            .into_iter()
            .map(|(path, bytes)| x(path, bytes, false)),
    );
    out
}

// ---------- 打包 ----------

const MAIN: &str = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
const REL: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships";
const PKG_REL: &str = "http://schemas.openxmlformats.org/package/2006/relationships";
const TYPES: &str = "http://schemas.openxmlformats.org/package/2006/content-types";
const DECL: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n";
const CT: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml";

/// 一组部件打成 zip（都用 deflate）。
pub fn zipped(parts: &[(&str, &[u8])]) -> Vec<u8> {
    let mut w = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let opts = zip::write::SimpleFileOptions::default()
        .compression_method(zip::CompressionMethod::Deflated);
    for (name, data) in parts {
        w.start_file(*name, opts).expect("zip");
        w.write_all(data).expect("zip");
    }
    w.finish().expect("zip").into_inner()
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Work,
    Chart,
}

struct Part {
    name: String,
    state: Option<&'static str>,
    kind: Kind,
    /// 完整的工作表（或图表页）XML。
    xml: String,
    /// 这张表自己的关系（`<Relationship …/>`，不带外层）。
    rels: String,
}

fn sheet(name: &str, xml: String) -> Part {
    Part {
        name: name.into(),
        state: None,
        kind: Kind::Work,
        xml,
        rels: String::new(),
    }
}

/// 一份工作簿的写法。
#[derive(Default)]
struct Spec {
    sheets: Vec<Part>,
    /// 共享字符串（`<si>…</si>` 一个一个）；空的就不写 sharedStrings.xml。
    strings: Vec<String>,
    /// 完整的 styles.xml；空的就不写。
    styles: String,
    workbook_pr: String,
    defined_names: String,
    calc_pr: String,
    /// 别的部件：(路径, 内容, 内容类型)；内容类型空的不写 Override（按扩展名的 Default 认）。
    extra: Vec<(String, String, String)>,
    /// 按扩展名的内容类型：(扩展名, 内容类型)，如 VML。
    defaults: Vec<(String, String)>,
    /// 工作簿关系里另加的（`<Relationship …/>`，如透视缓存）。
    workbook_rels: String,
}

impl Spec {
    fn build(&self) -> Vec<u8> {
        let mut types = format!(
            "{DECL}<Types xmlns=\"{TYPES}\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Override PartName=\"/xl/workbook.xml\" ContentType=\"{CT}.sheet.main+xml\"/>"
        );
        let mut rels = format!("{DECL}<Relationships xmlns=\"{PKG_REL}\">");
        let mut sheets = String::new();
        let mut parts: Vec<(String, Vec<u8>)> = vec![];
        let (mut nw, mut nc) = (0, 0);
        for (i, s) in self.sheets.iter().enumerate() {
            let id = i + 1;
            let (path, rel_type, ct) = match s.kind {
                Kind::Work => {
                    nw += 1;
                    (
                        format!("worksheets/sheet{nw}.xml"),
                        "worksheet",
                        format!("{CT}.worksheet+xml"),
                    )
                }
                Kind::Chart => {
                    nc += 1;
                    (
                        format!("chartsheets/sheet{nc}.xml"),
                        "chartsheet",
                        format!("{CT}.chartsheet+xml"),
                    )
                }
            };
            types.push_str(&format!(
                "<Override PartName=\"/xl/{path}\" ContentType=\"{ct}\"/>"
            ));
            rels.push_str(&format!(
                "<Relationship Id=\"rId{id}\" Type=\"{REL}/{rel_type}\" Target=\"{path}\"/>"
            ));
            let state = s
                .state
                .map_or(String::new(), |st| format!(" state=\"{st}\""));
            sheets.push_str(&format!(
                "<sheet name=\"{}\" sheetId=\"{id}\"{state} r:id=\"rId{id}\"/>",
                esc_attr(&s.name)
            ));
            if !s.rels.is_empty() {
                let (dir, file) = path.rsplit_once('/').unwrap();
                parts.push((
                    format!("xl/{dir}/_rels/{file}.rels"),
                    format!(
                        "{DECL}<Relationships xmlns=\"{PKG_REL}\">{}</Relationships>",
                        s.rels
                    )
                    .into_bytes(),
                ));
            }
            parts.push((format!("xl/{path}"), s.xml.clone().into_bytes()));
        }
        let mut next = self.sheets.len() + 1;
        if !self.styles.is_empty() {
            types.push_str(&format!(
                "<Override PartName=\"/xl/styles.xml\" ContentType=\"{CT}.styles+xml\"/>"
            ));
            rels.push_str(&format!(
                "<Relationship Id=\"rId{next}\" Type=\"{REL}/styles\" Target=\"styles.xml\"/>"
            ));
            parts.push(("xl/styles.xml".into(), self.styles.clone().into_bytes()));
            next += 1;
        }
        if !self.strings.is_empty() {
            types.push_str(&format!("<Override PartName=\"/xl/sharedStrings.xml\" ContentType=\"{CT}.sharedStrings+xml\"/>"));
            rels.push_str(&format!("<Relationship Id=\"rId{next}\" Type=\"{REL}/sharedStrings\" Target=\"sharedStrings.xml\"/>"));
            let n = self.strings.len();
            parts.push((
                "xl/sharedStrings.xml".into(),
                format!(
                    "{DECL}<sst xmlns=\"{MAIN}\" count=\"{n}\" uniqueCount=\"{n}\">{}</sst>",
                    self.strings.concat()
                )
                .into_bytes(),
            ));
        }
        for (ext, ct) in &self.defaults {
            types = types.replacen(
                "<Default Extension=\"xml\"",
                &format!(
                    "<Default Extension=\"{ext}\" ContentType=\"{ct}\"/><Default Extension=\"xml\""
                ),
                1,
            );
        }
        for (path, _, ct) in self.extra.iter().filter(|(_, _, ct)| !ct.is_empty()) {
            types.push_str(&format!(
                "<Override PartName=\"/{path}\" ContentType=\"{ct}\"/>"
            ));
        }
        types.push_str("</Types>");
        rels.push_str(&self.workbook_rels);
        rels.push_str("</Relationships>");
        let defined = if self.defined_names.is_empty() {
            String::new()
        } else {
            format!("<definedNames>{}</definedNames>", self.defined_names)
        };
        let workbook = format!(
            "{DECL}<workbook xmlns=\"{MAIN}\" xmlns:r=\"{REL}\">{}<bookViews><workbookView/></bookViews><sheets>{sheets}</sheets>{defined}{}</workbook>",
            self.workbook_pr, self.calc_pr
        );
        let root = format!(
            "{DECL}<Relationships xmlns=\"{PKG_REL}\"><Relationship Id=\"rId1\" Type=\"{REL}/officeDocument\" Target=\"xl/workbook.xml\"/></Relationships>"
        );
        let mut all: Vec<(String, Vec<u8>)> = vec![
            ("[Content_Types].xml".into(), types.into_bytes()),
            ("_rels/.rels".into(), root.into_bytes()),
            ("xl/workbook.xml".into(), workbook.into_bytes()),
            ("xl/_rels/workbook.xml.rels".into(), rels.into_bytes()),
        ];
        all.extend(parts);
        all.extend(
            self.extra
                .iter()
                .map(|(p, x, _)| (p.clone(), x.clone().into_bytes())),
        );
        let refs: Vec<(&str, &[u8])> = all
            .iter()
            .map(|(n, d)| (n.as_str(), d.as_slice()))
            .collect();
        zipped(&refs)
    }
}

/// 工作表 XML：`body` 是 `<worksheet>` 里面的全部（照 Excel 要的元素顺序写）。
fn ws(body: &str) -> String {
    format!("{DECL}<worksheet xmlns=\"{MAIN}\" xmlns:r=\"{REL}\">{body}</worksheet>")
}

fn data(rows: &[String]) -> String {
    format!("<sheetData>{}</sheetData>", rows.concat())
}

fn row(r: u32, attrs: &str, cells: &[String]) -> String {
    format!("<row r=\"{r}\"{attrs}>{}</row>", cells.concat())
}

/// 共享字符串格。
fn cs(at: &str, i: usize) -> String {
    format!("<c r=\"{at}\" t=\"s\"><v>{i}</v></c>")
}

/// 数字格，`s` 是样式号（0 不写）。
fn cn(at: &str, v: &str, s: u32) -> String {
    let s = if s == 0 {
        String::new()
    } else {
        format!(" s=\"{s}\"")
    };
    format!("<c r=\"{at}\"{s}><v>{v}</v></c>")
}

/// 行内字符串格。
fn ci(at: &str, text: &str) -> String {
    format!(
        "<c r=\"{at}\" t=\"inlineStr\"><is><t xml:space=\"preserve\">{}</t></is></c>",
        esc_attr(text)
    )
}

/// 公式格：`f` 是 `<f>` 里的字（不转义的写法），`v` 是存的结果（空的就不写 `<v>`），`t` 是结果的类型。
fn cf(at: &str, f: &str, v: &str, t: &str) -> String {
    let t = if t.is_empty() {
        String::new()
    } else {
        format!(" t=\"{t}\"")
    };
    let v = if v.is_empty() {
        String::new()
    } else {
        format!("<v>{}</v>", esc_attr(v))
    };
    format!("<c r=\"{at}\"{t}><f>{}</f>{v}</c>", esc_attr(f))
}

fn si(text: &str) -> String {
    format!("<si><t xml:space=\"preserve\">{}</t></si>", esc_attr(text))
}

/// 一列文字的共享字符串，交回各自的编号。
struct Strings(Vec<String>);

impl Strings {
    fn add(&mut self, text: &str) -> usize {
        self.add_raw(si(text))
    }
    fn add_raw(&mut self, xml: String) -> usize {
        if let Some(i) = self.0.iter().position(|x| *x == xml) {
            return i;
        }
        self.0.push(xml);
        self.0.len() - 1
    }
}

/// styles.xml：`num_fmts` 是自定义格式 (编号, 写法)，`xfs` 是每种格子的 (numFmtId, 别的写法)。
/// 末尾带一个差异格式（`<dxfs>`）把 14 号重定义成百分比：它只管条件格式和表格样式，读格子时不该算（真实文件里见过）。
fn styles(num_fmts: &[(u32, &str)], xfs: &[(u32, &str)]) -> String {
    let fmts = if num_fmts.is_empty() {
        String::new()
    } else {
        format!(
            "<numFmts count=\"{}\">{}</numFmts>",
            num_fmts.len(),
            num_fmts
                .iter()
                .map(|(id, code)| format!(
                    "<numFmt numFmtId=\"{id}\" formatCode=\"{}\"/>",
                    esc_attr(code)
                ))
                .collect::<String>()
        )
    };
    let cell_xfs: String = std::iter::once(&(0u32, ""))
        .chain(xfs.iter())
        .map(|(id, rest)| {
            let apply = if *id == 0 { "" } else { " applyNumberFormat=\"1\"" };
            if rest.is_empty() { format!("<xf numFmtId=\"{id}\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\"{apply}/>") } else { format!("<xf numFmtId=\"{id}\" fontId=\"0\" fillId=\"0\" borderId=\"0\" xfId=\"0\"{apply}>{rest}</xf>") }
        })
        .collect();
    format!(
        "{DECL}<styleSheet xmlns=\"{MAIN}\">{fmts}<fonts count=\"2\"><font><sz val=\"11\"/><name val=\"Calibri\"/></font><font><sz val=\"9\"/><name val=\"Calibri\"/></font></fonts><fills count=\"2\"><fill><patternFill patternType=\"none\"/></fill><fill><patternFill patternType=\"gray125\"/></fill></fills><borders count=\"1\"><border><left/><right/><top/><bottom/><diagonal/></border></borders><cellStyleXfs count=\"1\"><xf numFmtId=\"0\" fontId=\"0\" fillId=\"0\" borderId=\"0\"/></cellStyleXfs><cellXfs count=\"{}\">{cell_xfs}</cellXfs><cellStyles count=\"1\"><cellStyle name=\"Normal\" xfId=\"0\" builtinId=\"0\"/></cellStyles><dxfs count=\"1\"><dxf><numFmt numFmtId=\"14\" formatCode=\"0.00%\"/></dxf></dxfs></styleSheet>",
        xfs.len() + 1
    )
}

// ---------- 搬来的两份 ----------

/// Pomelo `youzi/excel.rs` 的 `tests::sample_xlsx`，原样：共享字符串（含富文本）、日期、百分比、自定义日期格式、
/// 共享公式、合并的标题、合计、第二张表引用带空格的表名、定义的名称、`calcChain`。
pub fn budget_xlsx() -> Vec<u8> {
    let sheet1 = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><dimension ref="A1:E6"/><sheetViews><sheetView workbookViewId="0"/></sheetViews><sheetFormatPr defaultRowHeight="15"/><cols><col min="1" max="1" width="12" customWidth="1"/></cols><sheetData><row r="1" spans="1:5" ht="20" customHeight="1"><c r="A1" s="1" t="s"><v>0</v></c><c r="B1" s="1"/></row><row r="2" spans="1:5"><c r="A2" t="s"><v>1</v></c><c r="B2" t="s"><v>2</v></c><c r="C2" t="s"><v>3</v></c><c r="D2" t="s"><v>4</v></c><c r="E2" t="s"><v>5</v></c></row><row r="3" spans="1:5"><c r="A3" t="s"><v>6</v></c><c r="B3"><v>3000</v></c><c r="C3" s="2"><v>46296</v></c><c r="D3"><f t="shared" ref="D3:D5" si="0">B3*2</f><v>6000</v></c><c r="E3" s="3"><v>0.125</v></c></row><row r="4" spans="1:5"><c r="A4" t="s"><v>7</v></c><c r="B4"><v>120.5</v></c><c r="C4" s="2"><v>46300</v></c><c r="D4"><f t="shared" si="0"/><v>241</v></c><c r="E4" t="s"><v>8</v></c></row><row r="5" spans="1:5"><c r="A5" t="s"><v>9</v></c><c r="B5"><v>80</v></c><c r="C5" s="2"><v>46301</v></c><c r="D5"><f t="shared" si="0"/><v>160</v></c></row><row r="6" spans="1:5"><c r="A6" t="s"><v>10</v></c><c r="B6"><f>SUM(B3:B5)</f><v>3200.5</v></c></row></sheetData><mergeCells count="1"><mergeCell ref="A1:B1"/></mergeCells><conditionalFormatting sqref="B3:B5"><cfRule type="expression" dxfId="0" priority="1"><formula>B3&gt;100</formula></cfRule></conditionalFormatting><pageMargins left="0.7" right="0.7" top="0.75" bottom="0.75" header="0.3" footer="0.3"/></worksheet>"#;
    let sheet2 = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetData><row r="1"><c r="A1"><f>'预算 表'!B6*2</f><v>6401</v></c><c r="B1"><f>'预算 表'!B4</f><v>120.5</v></c><c r="C1"><v>7</v></c></row></sheetData></worksheet>"#;
    let strings = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<sst xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" count="11" uniqueCount="11"><si><t>十月预算</t></si><si><t>项目</t></si><si><t>金额</t></si><si><t>日期</t></si><si><t>两倍</t></si><si><t>比例</t></si><si><t>房租</t></si><si><r><rPr><b/></rPr><t>水</t></r><r><t>电</t></r></si><si><t>007</t></si><si><t>网费</t></si><si><t>合计</t></si></sst>"#;
    let styles = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<styleSheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><numFmts count="1"><numFmt numFmtId="164" formatCode="yyyy&quot;年&quot;m&quot;月&quot;d&quot;日&quot;"/></numFmts><fonts count="1"><font><sz val="12"/></font></fonts><fills count="2"><fill><patternFill patternType="none"/></fill><fill><patternFill patternType="gray125"/></fill></fills><borders count="1"><border/></borders><cellStyleXfs count="1"><xf numFmtId="0" fontId="0" fillId="0" borderId="0"/></cellStyleXfs><cellXfs count="4"><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"/><xf numFmtId="0" fontId="0" fillId="0" borderId="0" xfId="0"><alignment horizontal="center"/></xf><xf numFmtId="164" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/><xf numFmtId="10" fontId="0" fillId="0" borderId="0" xfId="0" applyNumberFormat="1"/></cellXfs></styleSheet>"#;
    let workbook = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<workbook xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"><bookViews><workbookView/></bookViews><sheets><sheet name="预算 表" sheetId="1" r:id="rId1"/><sheet name="引用" sheetId="2" r:id="rId2"/></sheets><definedNames><definedName name="合计格">'预算 表'!$B$6</definedName></definedNames><calcPr calcId="191029"/></workbook>"#;
    let rels = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet1.xml"/><Relationship Id="rId2" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/worksheet" Target="worksheets/sheet2.xml"/><Relationship Id="rId3" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/styles" Target="styles.xml"/><Relationship Id="rId4" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/sharedStrings" Target="sharedStrings.xml"/><Relationship Id="rId5" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/calcChain" Target="calcChain.xml"/></Relationships>"#;
    let types = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/xl/workbook.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml"/><Override PartName="/xl/worksheets/sheet1.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/><Override PartName="/xl/worksheets/sheet2.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml"/><Override PartName="/xl/styles.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml"/><Override PartName="/xl/sharedStrings.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.sharedStrings+xml"/><Override PartName="/xl/calcChain.xml" ContentType="application/vnd.openxmlformats-officedocument.spreadsheetml.calcChain+xml"/></Types>"#;
    let root = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="xl/workbook.xml"/></Relationships>"#;
    let calc_chain = r#"<calcChain xmlns="x"><c r="B6" i="1"/></calcChain>"#;
    zipped(&[
        ("[Content_Types].xml", types.as_bytes()),
        ("_rels/.rels", root.as_bytes()),
        ("xl/workbook.xml", workbook.as_bytes()),
        ("xl/_rels/workbook.xml.rels", rels.as_bytes()),
        ("xl/worksheets/sheet1.xml", sheet1.as_bytes()),
        ("xl/worksheets/sheet2.xml", sheet2.as_bytes()),
        ("xl/sharedStrings.xml", strings.as_bytes()),
        ("xl/styles.xml", styles.as_bytes()),
        ("xl/calcChain.xml", calc_chain.as_bytes()),
    ])
}

/// Pith `research/fixtures.rs` 的 `platform_xlsx`：一张表，字符串用行内写法，能当数的写成数，没有样式表。
pub fn platform_xlsx() -> Vec<u8> {
    let rows: &[&[&str]] = &[
        &["示例招聘平台 2024 年第四季度岗位数据"],
        &["城市", "季度", "新发布岗位数（个）", "平均招聘月薪（元）"],
        &["示例市", "2024Q4", "48200", "8520"],
        &["样本市", "2024Q4", "61500", "9140"],
    ];
    let mut body = String::new();
    for (r, cells) in rows.iter().enumerate() {
        body.push_str(&format!("<row r=\"{}\">", r + 1));
        for (c, cell) in cells.iter().enumerate() {
            let at = format!("{}{}", (b'A' + c as u8) as char, r + 1);
            if !cell.is_empty() && cell.parse::<f64>().is_ok() {
                body.push_str(&format!("<c r=\"{at}\"><v>{cell}</v></c>"));
            } else {
                body.push_str(&format!(
                    "<c r=\"{at}\" t=\"inlineStr\"><is><t>{}</t></is></c>",
                    esc_attr(cell)
                ));
            }
        }
        body.push_str("</row>");
    }
    Spec {
        sheets: vec![sheet(
            "岗位与薪资",
            ws(&format!("<sheetData>{body}</sheetData>")),
        )],
        ..Spec::default()
    }
    .build()
}

// ---------- 新拼的 ----------

/// 每种格子各一个（A 列写是什么，B 列是格子，C 列有一段共享公式）。
pub fn kinds_xlsx() -> Vec<u8> {
    let st = Strings(vec![]);
    // 样式号：1 日期 14、2 日期时间 22、3 时间 20、4 年月日、5 带区域和星期、6 引号里有 d/y/s 的数字、
    // 7 百分比 9、8 百分比 10、9 自定义百分比、10 换行
    let styles = styles(
        &[
            (164, "yyyy\"年\"m\"月\"d\"日\""),
            (165, "[$-804]yyyy\"年\"m\"月\"d\"日\" dddd"),
            (166, "#,##0.00\" days\""),
            (167, "0.0%"),
        ],
        &[
            (14, ""),
            (22, ""),
            (20, ""),
            (164, ""),
            (165, ""),
            (166, ""),
            (9, ""),
            (10, ""),
            (167, ""),
            (0, "<alignment wrapText=\"1\"/>"),
        ],
    );
    let st = std::cell::RefCell::new(st);
    let t = |text: &str| st.borrow_mut().add(text);
    let mut rows = vec![];
    let mut add = |r: u32, what: &str, cells: Vec<String>| {
        let mut all = vec![cs(&format!("A{r}"), st.borrow_mut().add(what))];
        all.extend(cells);
        rows.push(row(r, "", &all));
    };
    add(1, "种类", vec![cs("B1", t("值")), cs("C1", t("两倍"))]);
    add(2, "共享字符串", vec![cs("B2", t("房租"))]);
    let rich = st
        .borrow_mut()
        .add_raw("<si><r><rPr><b/><sz val=\"11\"/></rPr><t>水</t></r><r><t>电</t></r></si>".into());
    add(3, "富文本", vec![cs("B3", rich)]);
    let ruby = st.borrow_mut().add_raw("<si><t>東京</t><rPh sb=\"0\" eb=\"2\"><t>トウキョウ</t></rPh><phoneticPr fontId=\"1\"/></si>".into());
    add(4, "注音", vec![cs("B4", ruby)]);
    add(5, "行内字符串", vec![ci("B5", "行内的字")]);
    add(
        6,
        "数字",
        vec![
            cn("B6", "3000", 0),
            "<c r=\"C6\"><f t=\"shared\" ref=\"C6:C8\" si=\"0\">B6*2</f><v>6000</v></c>".into(),
        ],
    );
    add(
        7,
        "小数",
        vec![
            cn("B7", "120.5", 0),
            "<c r=\"C7\"><f t=\"shared\" si=\"0\"/><v>241</v></c>".into(),
        ],
    );
    add(
        8,
        "浮点误差",
        vec![
            cn("B8", "0.30000000000000004", 0),
            "<c r=\"C8\"><f t=\"shared\" si=\"0\"/><v>0.60000000000000009</v></c>".into(),
        ],
    );
    add(9, "很大的数", vec![cn("B9", "1.2345678901234567E+19", 0)]);
    add(10, "负数", vec![cn("B10", "-42", 0)]);
    add(11, "日期（14 号）", vec![cn("B11", "46296", 1)]);
    add(12, "日期时间（22 号）", vec![cn("B12", "46296.5", 2)]);
    add(13, "时间（20 号）", vec![cn("B13", "0.25", 3)]);
    add(14, "年月日", vec![cn("B14", "46300", 4)]);
    add(15, "带区域和星期", vec![cn("B15", "46301", 5)]);
    add(16, "引号里有字母的数字格式", vec![cn("B16", "1234.5", 6)]);
    add(17, "百分比（9 号）", vec![cn("B17", "0.5", 7)]);
    add(18, "百分比（10 号）", vec![cn("B18", "0.125", 8)]);
    add(19, "自定义百分比", vec![cn("B19", "0.0375", 9)]);
    add(20, "布尔", vec!["<c r=\"B20\" t=\"b\"><v>1</v></c>".into()]);
    add(
        21,
        "错误",
        vec!["<c r=\"B21\" t=\"e\"><v>#DIV/0!</v></c>".into()],
    );
    add(22, "公式", vec![cf("B22", "B6*2", "6000", "")]);
    add(23, "没存结果的公式", vec![cf("B23", "SUM(B6:B7)", "", "")]);
    add(
        24,
        "新函数",
        vec![cf("B24", "_xlfn.CONCAT(\"a\",\"b\")", "ab", "str")],
    );
    add(
        25,
        "文字结果的公式",
        vec![cf("B25", "B2&\"费\"", "房租费", "str")],
    );
    add(
        26,
        "数组公式",
        vec!["<c r=\"B26\"><f t=\"array\" ref=\"B26:B27\">B6:B7*2</f><v>6000</v></c>".into()],
    );
    add(27, "数组公式的范围", vec![cn("B27", "241", 0)]);
    add(28, "编号", vec![cs("B28", t("007"))]);
    add(29, "身份证号", vec![cs("B29", t("110101199003071234"))]);
    add(
        30,
        "很长的格子",
        vec![cs("B30", t(&"很长的格子，".repeat(60)))],
    );
    add(
        31,
        "带换行",
        vec![format!(
            "<c r=\"B31\" s=\"10\" t=\"s\"><v>{}</v></c>",
            t("第一行\n第二行")
        )],
    );
    add(32, "序号 1（1900-01-01）", vec![cn("B32", "1", 1)]);
    add(33, "序号 59（1900-02-28）", vec![cn("B33", "59", 1)]);
    add(
        34,
        "序号 60（Excel 的 1900-02-29）",
        vec![cn("B34", "60", 1)],
    );
    add(35, "序号 61（1900-03-01）", vec![cn("B35", "61", 1)]);
    add(
        36,
        "只有样式的空格子",
        vec!["<c r=\"B36\" s=\"1\"/>".into()],
    );
    add(37, "错误结果的公式", vec![cf("B37", "1/0", "#DIV/0!", "e")]);
    add(38, "布尔结果的公式", vec![cf("B38", "B6>100", "1", "b")]);
    let n = rows.len();
    let body = format!(
        "<dimension ref=\"A1:C{n}\"/><sheetViews><sheetView workbookViewId=\"0\"/></sheetViews><sheetFormatPr defaultRowHeight=\"15\"/><cols><col min=\"1\" max=\"1\" width=\"30\" customWidth=\"1\"/><col min=\"2\" max=\"2\" width=\"20\" customWidth=\"1\"/></cols>{}<pageMargins left=\"0.7\" right=\"0.7\" top=\"0.75\" bottom=\"0.75\" header=\"0.3\" footer=\"0.3\"/>",
        data(&rows)
    );
    Spec {
        sheets: vec![sheet("格子", ws(&body))],
        strings: st.into_inner().0,
        styles,
        calc_pr: "<calcPr calcId=\"191029\"/>".into(),
        ..Spec::default()
    }
    .build()
}

/// 表的样子：合并的标题、空行、第 3 行才是表头、隐藏的行和列、竖着合并的格子、筛选、数据验证、超链接；
/// 隐藏的表、很隐藏的表、设了保护的表、表名带引号和空格、只有数字的表、只有一列的表。Excel 能干净打开。
pub fn structure_xlsx() -> Vec<u8> {
    let mut st = Strings(vec![]);
    let styles = styles(&[], &[(14, "")]);
    let s = |st: &mut Strings, at: &str, t: &str| cs(at, st.add(t));
    // 数据
    let mut r = vec![row(
        1,
        " ht=\"24\" customHeight=\"1\"",
        &[
            s(&mut st, "A1", "二〇二六年开销"),
            "<c r=\"B1\"/><c r=\"C1\"/><c r=\"D1\"/>".into(),
        ],
    )];
    r.push(row(
        3,
        "",
        &[
            s(&mut st, "A3", "项目"),
            s(&mut st, "B3", "金额"),
            s(&mut st, "C3", "日期"),
            s(&mut st, "D3", "备注"),
        ],
    ));
    r.push(row(
        4,
        "",
        &[
            s(&mut st, "A4", "房租"),
            cn("B4", "3000", 0),
            cn("C4", "46296", 1),
            s(&mut st, "D4", "押一付三"),
        ],
    ));
    r.push(row(
        5,
        "",
        &[
            s(&mut st, "A5", "水电"),
            cn("B5", "120.5", 0),
            cn("C5", "46300", 1),
        ],
    ));
    r.push(row(
        6,
        " hidden=\"1\"",
        &[s(&mut st, "A6", "隐藏的一行"), cn("B6", "1", 0)],
    ));
    r.push(row(
        7,
        "",
        &[
            s(&mut st, "A7", "网费"),
            cn("B7", "80", 0),
            cn("C7", "46301", 1),
            s(&mut st, "D7", "两个月一起交"),
        ],
    ));
    r.push(row(
        8,
        "",
        &[
            s(&mut st, "A8", "电话"),
            cn("B8", "50", 0),
            "<c r=\"C8\" s=\"1\"/>".into(),
        ],
    ));
    r.push(row(
        9,
        "",
        &[
            s(&mut st, "A9", "合计"),
            cf("B9", "SUBTOTAL(9,B4:B8)", "3250.5", ""),
            cf("C9", "'Bob''s 表'!B2", "7", ""),
        ],
    ));
    let data_body = format!(
        "<dimension ref=\"A1:D9\"/><sheetViews><sheetView tabSelected=\"1\" workbookViewId=\"0\"/></sheetViews><sheetFormatPr defaultRowHeight=\"15\"/><cols><col min=\"1\" max=\"1\" width=\"14\" customWidth=\"1\"/><col min=\"4\" max=\"4\" width=\"0\" hidden=\"1\" customWidth=\"1\"/></cols>{}<autoFilter ref=\"A3:D8\"/><mergeCells count=\"2\"><mergeCell ref=\"A1:D1\"/><mergeCell ref=\"C7:C8\"/></mergeCells><dataValidations count=\"1\"><dataValidation type=\"whole\" allowBlank=\"1\" showErrorMessage=\"1\" sqref=\"B4:B8\"><formula1>0</formula1><formula2>100000</formula2></dataValidation></dataValidations><hyperlinks><hyperlink ref=\"A4\" r:id=\"rId1\"/></hyperlinks><pageMargins left=\"0.7\" right=\"0.7\" top=\"0.75\" bottom=\"0.75\" header=\"0.3\" footer=\"0.3\"/>",
        data(&r)
    );
    let mut data_sheet = sheet("数据", ws(&data_body));
    data_sheet.rels = format!(
        "<Relationship Id=\"rId1\" Type=\"{REL}/hyperlink\" Target=\"https://example.invalid/rent\" TargetMode=\"External\"/>"
    );
    // 隐藏的、很隐藏的
    let mut hidden = sheet(
        "隐藏的表",
        ws(&data(&[
            row(1, "", &[s(&mut st, "A1", "名字"), s(&mut st, "B1", "数量")]),
            row(2, "", &[s(&mut st, "A2", "藏起来的"), cn("B2", "5", 0)]),
        ])),
    );
    hidden.state = Some("hidden");
    let mut very = sheet(
        "很隐藏",
        ws(&data(&[row(1, "", &[s(&mut st, "A1", "更深的")])])),
    );
    very.state = Some("veryHidden");
    // 设了保护的
    let locked = sheet(
        "锁定",
        ws(&format!(
            "{}<sheetProtection sheet=\"1\" objects=\"1\" scenarios=\"1\"/>",
            data(&[row(1, "", &[s(&mut st, "A1", "不能改"), cn("B1", "1", 0)])])
        )),
    );
    // 表名带引号和空格
    let quoted = sheet(
        "Bob's 表",
        ws(&data(&[
            row(1, "", &[s(&mut st, "A1", "键"), s(&mut st, "B1", "值")]),
            row(2, "", &[s(&mut st, "A2", "七"), cn("B2", "7", 0)]),
        ])),
    );
    // 只有数字：猜不出表头
    let numbers = sheet(
        "只有数字",
        ws(&data(
            &(1..=4)
                .map(|i| {
                    row(
                        i,
                        "",
                        &[
                            cn(&format!("A{i}"), &i.to_string(), 0),
                            cn(&format!("B{i}"), &(i * 10).to_string(), 0),
                        ],
                    )
                })
                .collect::<Vec<_>>(),
        )),
    );
    // 只有一列
    let one_col = sheet(
        "单列",
        ws(&data(
            &["名单", "张三", "李四", "王五"]
                .iter()
                .enumerate()
                .map(|(i, t)| row(i as u32 + 1, "", &[s(&mut st, &format!("A{}", i + 1), t)]))
                .collect::<Vec<_>>(),
        )),
    );
    Spec {
        sheets: vec![data_sheet, hidden, very, locked, quoted, numbers, one_col],
        strings: st.0,
        styles,
        defined_names: "<definedName name=\"_xlnm._FilterDatabase\" localSheetId=\"0\" hidden=\"1\">数据!$A$3:$D$8</definedName>".into(),
        calc_pr: "<calcPr calcId=\"191029\"/>".into(),
        ..Spec::default()
    }
    .build()
}

/// 从 1904 年算的日期。
pub fn date1904_xlsx() -> Vec<u8> {
    let styles = styles(&[], &[(14, ""), (22, "")]);
    let mut st = Strings(vec![]);
    let rows = vec![
        row(1, "", &[cs("A1", st.add("事件")), cs("B1", st.add("日期"))]),
        row(2, "", &[cs("A2", st.add("开学")), cn("B2", "44835", 1)]),
        row(3, "", &[cs("A3", st.add("开会")), cn("B3", "44835.5", 2)]),
        row(4, "", &[cs("A4", st.add("序号 0")), cn("B4", "0", 1)]),
    ];
    Spec {
        sheets: vec![sheet("日期", ws(&data(&rows)))],
        strings: st.0,
        styles,
        workbook_pr: "<workbookPr date1904=\"1\"/>".into(),
        calc_pr: "<calcPr calcId=\"191029\"/>".into(),
        ..Spec::default()
    }
    .build()
}

/// 整份要全量重算（引擎写过、Excel 还没存过的样子）：每个公式的结果都待 Excel 重算。
pub fn recalc_xlsx() -> Vec<u8> {
    let mut st = Strings(vec![]);
    let rows = vec![
        row(1, "", &[cs("A1", st.add("项目")), cs("B1", st.add("金额"))]),
        row(2, "", &[cs("A2", st.add("房租")), cn("B2", "3200", 0)]),
        row(3, "", &[cs("A3", st.add("水电")), cn("B3", "120.5", 0)]),
        row(
            4,
            "",
            &[
                cs("A4", st.add("合计")),
                cf("B4", "SUM(B2:B3)", "3120.5", ""),
            ],
        ),
    ];
    Spec {
        sheets: vec![sheet("预算", ws(&data(&rows)))],
        strings: st.0,
        calc_pr: "<calcPr calcId=\"191029\" fullCalcOnLoad=\"1\"/>".into(),
        ..Spec::default()
    }
    .build()
}

/// 借 Excel 重算用：两格算出错误值（除以 0、引用写着 `#REF!`），一格合计；存的结果都是旧的。
pub fn calc_xlsx() -> Vec<u8> {
    let mut st = Strings(vec![]);
    let rows = vec![
        row(1, "", &[cs("A1", st.add("项目")), cs("B1", st.add("数"))]),
        row(2, "", &[cs("A2", st.add("甲")), cn("B2", "10", 0)]),
        row(3, "", &[cs("A3", st.add("乙")), cn("B3", "0", 0)]),
        row(4, "", &[cs("A4", st.add("比")), cf("B4", "B2/B3", "5", "")]),
        row(
            5,
            "",
            &[cs("A5", st.add("断")), cf("B5", "#REF!+1", "1", "")],
        ),
        row(
            6,
            "",
            &[cs("A6", st.add("合计")), cf("B6", "SUM(B2:B3)", "12", "")],
        ),
    ];
    Spec {
        sheets: vec![sheet("检查", ws(&data(&rows)))],
        strings: st.0,
        ..Spec::default()
    }
    .build()
}

/// 带宏的工作簿：一张小表加一个假的 `vbaProject.bin`（只用来测改了以后宏部件原样保留；不是真的 VBA 工程，
/// Excel 打不开它，所以不转固定样本）。
pub fn macro_xlsm() -> Vec<u8> {
    let mut st = Strings(vec![]);
    let rows = vec![
        row(1, "", &[cs("A1", st.add("项目")), cs("B1", st.add("金额"))]),
        row(2, "", &[cs("A2", st.add("房租")), cn("B2", "3200", 0)]),
        row(3, "", &[cs("A3", st.add("水电")), cn("B3", "120.5", 0)]),
        row(
            4,
            "",
            &[
                cs("A4", st.add("合计")),
                cf("B4", "SUM(B2:B3)", "3320.5", ""),
            ],
        ),
    ];
    Spec {
        sheets: vec![sheet("账目", ws(&data(&rows)))],
        strings: st.0,
        extra: vec![(
            "xl/vbaProject.bin".into(),
            "fake vbaProject.bin for tests".into(),
            "application/vnd.ms-office.vbaProject".into(),
        )],
        ..Spec::default()
    }
    .build()
}

/// 只放标记的表：有图、有批注、有表格对象、有透视表、扩展的条件格式，外加一张图表页。
/// 标记指向的部件只有个壳，Excel 打开会要修复，所以不转固定样本。
pub fn markers_xlsx() -> Vec<u8> {
    let one = |text: &str| {
        data(&[
            row(1, "", &[ci("A1", text), cn("B1", "1", 0)]),
            row(2, "", &[ci("A2", "第二行"), cn("B2", "2", 0)]),
        ])
    };
    let mut drawing = sheet(
        "有图",
        ws(&format!("{}<drawing r:id=\"rId1\"/>", one("有图"))),
    );
    drawing.rels = format!(
        "<Relationship Id=\"rId1\" Type=\"{REL}/drawing\" Target=\"../drawings/drawing1.xml\"/>"
    );
    let mut comments = sheet(
        "有批注",
        ws(&format!("{}<legacyDrawing r:id=\"rId2\"/>", one("有批注"))),
    );
    comments.rels = format!(
        "<Relationship Id=\"rId1\" Type=\"{REL}/comments\" Target=\"../comments1.xml\"/><Relationship Id=\"rId2\" Type=\"{REL}/vmlDrawing\" Target=\"../drawings/vmlDrawing1.vml\"/>"
    );
    let mut table = sheet(
        "有表格对象",
        ws(&format!(
            "{}<tableParts count=\"1\"><tablePart r:id=\"rId1\"/></tableParts>",
            one("有表格对象")
        )),
    );
    table.rels =
        format!("<Relationship Id=\"rId1\" Type=\"{REL}/table\" Target=\"../tables/table1.xml\"/>");
    let mut pivot = sheet("有透视表", ws(&one("有透视表")));
    pivot.rels = format!(
        "<Relationship Id=\"rId1\" Type=\"{REL}/pivotTable\" Target=\"../pivotTables/pivotTable1.xml\"/>"
    );
    let ext = sheet(
        "扩展格式",
        ws(&format!(
            "{}<extLst><ext uri=\"{{78C0D931-6437-407d-A8EE-F0AAD7539E65}}\"/></extLst>",
            one("扩展格式")
        )),
    );
    let chart = Part {
        name: "图表页".into(),
        state: None,
        kind: Kind::Chart,
        xml: format!(
            "{DECL}<chartsheet xmlns=\"{MAIN}\" xmlns:r=\"{REL}\"><sheetViews><sheetView workbookViewId=\"0\"/></sheetViews><drawing r:id=\"rId1\"/></chartsheet>"
        ),
        rels: format!(
            "<Relationship Id=\"rId1\" Type=\"{REL}/drawing\" Target=\"../drawings/drawing2.xml\"/>"
        ),
    };
    let shell = |root: &str| format!("{DECL}<{root}/>");
    Spec {
        sheets: vec![drawing, comments, table, pivot, ext, chart],
        extra: vec![
            ("xl/drawings/drawing1.xml".into(), shell("xdr:wsDr xmlns:xdr=\"http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing\""), "application/vnd.openxmlformats-officedocument.drawing+xml".into()),
            ("xl/drawings/drawing2.xml".into(), shell("xdr:wsDr xmlns:xdr=\"http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing\""), "application/vnd.openxmlformats-officedocument.drawing+xml".into()),
            ("xl/comments1.xml".into(), format!("{DECL}<comments xmlns=\"{MAIN}\"><authors><author>站主</author></authors><commentList><comment ref=\"A1\" authorId=\"0\"><text><t>一条批注</t></text></comment></commentList></comments>"), format!("{CT}.comments+xml")),
            ("xl/tables/table1.xml".into(), format!("{DECL}<table xmlns=\"{MAIN}\" id=\"1\" name=\"表1\" displayName=\"表1\" ref=\"A1:B2\"><tableColumns count=\"2\"><tableColumn id=\"1\" name=\"有表格对象\"/><tableColumn id=\"2\" name=\"1\"/></tableColumns></table>"), format!("{CT}.table+xml")),
        ],
        ..Spec::default()
    }
    .build()
}

/// 别的程序写的怪样子：元素带 `x:` 前缀、行和格子没有 `r`、关系用绝对路径、`t="d"` 的 ISO 日期、`<v>` 前后有空白、
/// 共享字符串不在默认位置。不转固定样本。
pub fn odd_xlsx() -> Vec<u8> {
    let x = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
    let sheet1 = format!(
        "{DECL}<x:worksheet xmlns:x=\"{x}\"><x:sheetData><x:row><x:c t=\"s\"><x:v>0</x:v></x:c><x:c t=\"s\"><x:v>1</x:v></x:c></x:row><x:row><x:c t=\"s\"><x:v>2</x:v></x:c><x:c><x:v> 42 </x:v></x:c></x:row><x:row r=\"5\"><x:c r=\"B5\" t=\"d\"><x:v>2026-10-01T12:00:00</x:v></x:c><x:c t=\"inlineStr\"><x:is><x:t>跟在 B5 后面</x:t></x:is></x:c></x:row></x:sheetData></x:worksheet>"
    );
    let strings = format!(
        "{DECL}<x:sst xmlns:x=\"{x}\"><x:si><x:t>名字</x:t></x:si><x:si><x:t>数量</x:t></x:si><x:si><x:t>苹果</x:t></x:si></x:sst>"
    );
    let workbook = format!(
        "{DECL}<x:workbook xmlns:x=\"{x}\" xmlns:r=\"{REL}\"><x:sheets><x:sheet name=\"别的程序\" sheetId=\"1\" r:id=\"R1\"/></x:sheets></x:workbook>"
    );
    let rels = format!(
        "{DECL}<Relationships xmlns=\"{PKG_REL}\"><Relationship Id=\"R1\" Type=\"{REL}/worksheet\" Target=\"/xl/worksheets/data.xml\"/><Relationship Id=\"R2\" Type=\"{REL}/sharedStrings\" Target=\"/xl/strings/shared.xml\"/></Relationships>"
    );
    let types = format!(
        "{DECL}<Types xmlns=\"{TYPES}\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Override PartName=\"/xl/workbook.xml\" ContentType=\"{CT}.sheet.main+xml\"/><Override PartName=\"/xl/worksheets/data.xml\" ContentType=\"{CT}.worksheet+xml\"/><Override PartName=\"/xl/strings/shared.xml\" ContentType=\"{CT}.sharedStrings+xml\"/></Types>"
    );
    let root = format!(
        "{DECL}<Relationships xmlns=\"{PKG_REL}\"><Relationship Id=\"rId1\" Type=\"{REL}/officeDocument\" Target=\"/xl/workbook.xml\"/></Relationships>"
    );
    zipped(&[
        ("[Content_Types].xml", types.as_bytes()),
        ("_rels/.rels", root.as_bytes()),
        ("xl/workbook.xml", workbook.as_bytes()),
        ("xl/_rels/workbook.xml.rels", rels.as_bytes()),
        ("xl/worksheets/data.xml", sheet1.as_bytes()),
        ("xl/strings/shared.xml", strings.as_bytes()),
    ])
}

/// 只有一张空表。
pub fn empty_xlsx() -> Vec<u8> {
    Spec {
        sheets: vec![sheet("Sheet1", ws("<sheetData/>"))],
        ..Spec::default()
    }
    .build()
}

/// 不是表格：一份最小的 .docx。
pub fn not_a_sheet() -> Vec<u8> {
    let doc = "<w:document xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\"><w:body><w:p><w:r><w:t>不是表格</w:t></w:r></w:p></w:body></w:document>";
    zipped(&[
        ("[Content_Types].xml", b"<Types/>"),
        ("word/document.xml", doc.as_bytes()),
    ])
}

/// 坏了：只剩前一半字节。
pub fn damaged_xlsx() -> Vec<u8> {
    let full = budget_xlsx();
    full[..full.len() / 2].to_vec()
}

/// 包是好的，但没有 workbook.xml。
pub fn no_workbook_xlsx() -> Vec<u8> {
    zipped(&[
        ("[Content_Types].xml", b"<Types/>"),
        ("xl/worksheets/sheet1.xml", ws("<sheetData/>").as_bytes()),
    ])
}

/// 现拼的大表：`rows` 行 × `cols` 列（第一行表头），数字、文字、日期轮着来，共享字符串。不提交，测试时现拼。
pub fn big_xlsx(rows: u32, cols: u32) -> Vec<u8> {
    let styles = styles(&[], &[(14, "")]);
    let mut strings = vec![];
    let mut body = String::with_capacity(rows as usize * cols as usize * 40);
    body.push_str("<sheetData>");
    for r in 1..=rows {
        body.push_str(&format!("<row r=\"{r}\">"));
        for c in 1..=cols {
            let at = format!("{}{r}", crate::addr::col_name(c));
            if r == 1 {
                strings.push(si(&format!("列{c}")));
                body.push_str(&format!(
                    "<c r=\"{at}\" t=\"s\"><v>{}</v></c>",
                    strings.len() - 1
                ));
                continue;
            }
            match c % 3 {
                0 => body.push_str(&format!(
                    "<c r=\"{at}\" s=\"1\"><v>{}</v></c>",
                    45000 + r % 1000
                )),
                1 => body.push_str(&format!(
                    "<c r=\"{at}\" t=\"inlineStr\"><is><t>第{r}行第{c}列</t></is></c>"
                )),
                _ => body.push_str(&format!("<c r=\"{at}\"><v>{}.5</v></c>", r * c)),
            }
        }
        body.push_str("</row>");
    }
    body.push_str("</sheetData>");
    Spec {
        sheets: vec![sheet("大表", ws(&body))],
        strings,
        styles,
        ..Spec::default()
    }
    .build()
}

// ---------- Excel 2003 的 XML、冒充 .xls 的网页 ----------

/// Excel 2003 的 XML 表格，照 Excel 另存「XML 电子表格 2003」的写法：样式（日期、百分比、时间）、合并的标题、
/// 隐藏的行和列、R1C1 的公式（相对、绝对、范围、别的表）、布尔、错误、富文本、`ss:Index` 跳格；第二张表隐藏、
/// 设了保护。
pub fn xml2003_xls() -> Vec<u8> {
    r#"<?xml version="1.0"?>
<?mso-application progid="Excel.Sheet"?>
<Workbook xmlns="urn:schemas-microsoft-com:office:spreadsheet"
 xmlns:o="urn:schemas-microsoft-com:office:office"
 xmlns:x="urn:schemas-microsoft-com:office:excel"
 xmlns:ss="urn:schemas-microsoft-com:office:spreadsheet"
 xmlns:html="http://www.w3.org/TR/REC-html40">
 <DocumentProperties xmlns="urn:schemas-microsoft-com:office:office">
  <Author>样本</Author>
 </DocumentProperties>
 <Styles>
  <Style ss:ID="Default" ss:Name="Normal">
   <Alignment ss:Vertical="Bottom"/>
   <Font ss:FontName="宋体" x:CharSet="134" ss:Size="11"/>
  </Style>
  <Style ss:ID="s62"><NumberFormat ss:Format="Short Date"/></Style>
  <Style ss:ID="s63"><NumberFormat ss:Format="0.0%"/></Style>
  <Style ss:ID="s64"><NumberFormat ss:Format="Short Time"/></Style>
  <Style ss:ID="s65"><Font ss:Bold="1"/></Style>
 </Styles>
 <Worksheet ss:Name="开销">
  <Table ss:ExpandedColumnCount="5" ss:ExpandedRowCount="10" x:FullColumns="1" x:FullRows="1">
   <Column ss:Width="80"/>
   <Column ss:Index="5" ss:Hidden="1" ss:AutoFitWidth="0"/>
   <Row>
    <Cell ss:MergeAcross="3" ss:StyleID="s65"><Data ss:Type="String">二〇二六年开销</Data></Cell>
   </Row>
   <Row ss:Index="3">
    <Cell><Data ss:Type="String">项目</Data></Cell>
    <Cell><Data ss:Type="String">金额</Data></Cell>
    <Cell><Data ss:Type="String">日期</Data></Cell>
    <Cell><Data ss:Type="String">占比</Data></Cell>
    <Cell><Data ss:Type="String">备注</Data></Cell>
   </Row>
   <Row>
    <Cell><Data ss:Type="String">房租</Data></Cell>
    <Cell><Data ss:Type="Number">3000</Data></Cell>
    <Cell ss:StyleID="s62"><Data ss:Type="DateTime">2026-10-01T00:00:00.000</Data></Cell>
    <Cell ss:StyleID="s63" ss:Formula="=RC[-2]/R9C2"><Data ss:Type="Number">0.92293493308721737</Data></Cell>
    <Cell><Data ss:Type="String">押一付三</Data></Cell>
   </Row>
   <Row>
    <Cell><Data ss:Type="String">水电</Data></Cell>
    <Cell><Data ss:Type="Number">120.5</Data></Cell>
    <Cell ss:StyleID="s62"><Data ss:Type="DateTime">2026-10-05T00:00:00.000</Data></Cell>
    <Cell ss:StyleID="s63" ss:Formula="=RC[-2]/R9C2"><Data ss:Type="Number">3.7071219812336566E-2</Data></Cell>
   </Row>
   <Row ss:Hidden="1">
    <Cell><Data ss:Type="String">隐藏的一行</Data></Cell>
    <Cell><Data ss:Type="Number">1</Data></Cell>
   </Row>
   <Row>
    <Cell><ss:Data ss:Type="String" xmlns="http://www.w3.org/TR/REC-html40"><B>网</B><Font>费</Font></ss:Data></Cell>
    <Cell><Data ss:Type="Number">80</Data></Cell>
    <Cell ss:Index="5"><Data ss:Type="String">两个月&#10;一起交</Data></Cell>
   </Row>
   <Row>
    <Cell><Data ss:Type="String">交了吗</Data></Cell>
    <Cell><Data ss:Type="Boolean">1</Data></Cell>
    <Cell ss:StyleID="s64"><Data ss:Type="DateTime">1899-12-31T06:30:00.000</Data></Cell>
    <Cell ss:Formula="=1/0"><Data ss:Type="Error">#DIV/0!</Data></Cell>
   </Row>
   <Row>
    <Cell><Data ss:Type="String">合计</Data></Cell>
    <Cell ss:Formula="=SUBTOTAL(9,R[-5]C:R[-2]C)"><Data ss:Type="Number">3250.5</Data></Cell>
    <Cell ss:Formula="=备用!R1C2*2"><Data ss:Type="Number">14</Data></Cell>
   </Row>
   <Row>
    <Cell><Data ss:Type="String">编号</Data></Cell>
    <Cell><Data ss:Type="String">007</Data></Cell>
   </Row>
  </Table>
  <WorksheetOptions xmlns="urn:schemas-microsoft-com:office:excel">
   <Selected/>
   <Panes><Pane><Number>3</Number><ActiveRow>3</ActiveRow></Pane></Panes>
   <ProtectObjects>False</ProtectObjects>
   <ProtectScenarios>False</ProtectScenarios>
  </WorksheetOptions>
 </Worksheet>
 <Worksheet ss:Name="备用" ss:Protected="1">
  <Table>
   <Row><Cell><Data ss:Type="String">七</Data></Cell><Cell><Data ss:Type="Number">7</Data></Cell></Row>
  </Table>
  <WorksheetOptions xmlns="urn:schemas-microsoft-com:office:excel">
   <Visible>SheetHidden</Visible>
   <ProtectObjects>True</ProtectObjects>
   <ProtectScenarios>True</ProtectScenarios>
  </WorksheetOptions>
 </Worksheet>
</Workbook>
"#
    .as_bytes()
    .to_vec()
}

/// 网站导出的那种：开头声明 gb2312、整份 GBK 编码，只有一张表、没有样式。
pub fn xml2003_gbk() -> Vec<u8> {
    let text = r#"<?xml version="1.0" encoding="gb2312"?>
<Workbook xmlns="urn:schemas-microsoft-com:office:spreadsheet" xmlns:ss="urn:schemas-microsoft-com:office:spreadsheet">
<Worksheet ss:Name="统计表"><Table>
<Row><Cell><Data ss:Type="String">城市</Data></Cell><Cell><Data ss:Type="String">金额</Data></Cell></Row>
<Row><Cell><Data ss:Type="String">示例市</Data></Cell><Cell><Data ss:Type="Number">48200</Data></Cell></Row>
<Row><Cell><Data ss:Type="String">样本市</Data></Cell><Cell><Data ss:Type="Number">61500</Data></Cell></Row>
</Table></Worksheet></Workbook>
"#;
    encoding_rs::GBK.encode(text).0.into_owned()
}

/// 冒充 .xls 的网页：HTML 表格，gb2312。
pub fn web_table_xls() -> Vec<u8> {
    let text = "<html xmlns:o=\"urn:schemas-microsoft-com:office:office\" xmlns:x=\"urn:schemas-microsoft-com:office:excel\">\r\n<head><meta http-equiv=Content-Type content=\"text/html; charset=gb2312\"></head>\r\n<body><table border=1><tr><td>城市</td><td>金额</td></tr><tr><td>示例市</td><td>48200</td></tr></table></body></html>\r\n";
    encoding_rs::GBK.encode(text).0.into_owned()
}

/// Excel 存成「单个文件网页」（.mht）再改名 .xls 的。
pub fn web_mht_xls() -> Vec<u8> {
    b"MIME-Version: 1.0\r\nX-Document-Type: Workbook\r\nContent-Type: multipart/related; boundary=\"----=_NextPart_01\"\r\n\r\n------=_NextPart_01\r\nContent-Type: text/html; charset=\"us-ascii\"\r\n\r\n<html></html>\r\n".to_vec()
}

// ---------- CSV ----------

const CSV_SIMPLE: &str = "二〇二四年示例市统计\n城市,季度,说明,金额\n示例市,2024Q4,\"带逗号, 和\"\"引号\"\"\",48200\n样本市,2024Q4,\"两行\n内容\",61500\n";
const CSV_TRAD: &str = "二〇二四年示例市統計\n城市,季度,說明,金額\n臺北市,2024Q4,\"帶逗號, 和\"\"引號\"\"\",48200\n高雄市,2024Q4,\"兩行\n內容\",61500\n";

fn crlf(s: &str) -> String {
    s.replace('\n', "\r\n")
}

fn utf16(s: &str, le: bool, bom: bool) -> Vec<u8> {
    let mut out = vec![];
    if bom {
        out.extend(if le { [0xFF, 0xFE] } else { [0xFE, 0xFF] });
    }
    for u in s.encode_utf16() {
        out.extend(if le { u.to_le_bytes() } else { u.to_be_bytes() });
    }
    out
}

/// CSV 样本：各种编码、分隔符、换行和引号的写法。
pub fn csv_samples() -> Vec<(&'static str, Vec<u8>)> {
    let gbk = encoding_rs::GBK.encode(&crlf(CSV_SIMPLE)).0.into_owned();
    let big5 = encoding_rs::BIG5.encode(&crlf(CSV_TRAD)).0.into_owned();
    let tabbed = CSV_SIMPLE
        .replace(',', "\t")
        .replace("带逗号\t 和", "带制表符\t 和");
    let mut bom = vec![0xEF, 0xBB, 0xBF];
    bom.extend(crlf(CSV_SIMPLE).into_bytes());
    vec![
        ("csv/utf8.csv", CSV_SIMPLE.as_bytes().to_vec()),
        ("csv/utf8-bom-crlf.csv", bom),
        ("csv/utf16le-tab.csv", utf16(&crlf(&tabbed), true, true)),
        ("csv/utf16be.csv", utf16(CSV_SIMPLE, false, true)),
        ("csv/utf16le-nobom.csv", utf16(CSV_SIMPLE, true, false)),
        ("csv/gbk.csv", gbk),
        ("csv/big5.csv", big5),
        ("csv/semicolon.csv", "Stadt;Quartal;Wert;Anteil\nBerlin;2024Q4;\"1,5\";12,5%\nMünchen;2024Q4;\"2;5\";7,25%\n".as_bytes().to_vec()),
        ("csv/tab.tsv", "名字\t数量\t备注\n苹果\t3\t\"红的\t大的\"\n香蕉\t\t\n".as_bytes().to_vec()),
        ("csv/cr.csv", "名字,数量\r苹果,3\r香蕉,5\r".as_bytes().to_vec()),
        ("csv/quotes.csv", "a,b,c,d\n\"\",\"x\"\"\",\" 前后空格 \",\n\"多\n行\n格子\",2,,\n1,\"\"\"开头的引号\",3,4\n".as_bytes().to_vec()),
    ]
}

// ---------- 工作表的增删改（excel_sheet） ----------

/// 给 `excel_sheet` 的测试：五张表（带空格的「预算 表」、跨表公式的「汇总」、隐藏的「参数」、图表页「图1」、
/// 有透视表的「透视」），全局和局部的定义的名称（打印区域）、数据验证和条件格式里的跨表公式、表内超链接、
/// 图表的数据、透视缓存的数据源、打印设置、docProps/app.xml 的表名清单、calcChain。图表和透视表只有个壳，
/// Excel 打开会要修复，不进 [`all`]、不转固定样本。
pub fn sheets_xlsx() -> Vec<u8> {
    const DRAW: &str = "http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing";
    const CHART: &str = "http://schemas.openxmlformats.org/drawingml/2006/chart";
    let budget = ws(&format!(
        "<sheetPr codeName=\"Sheet1\"/><dimension ref=\"A1:B4\"/><sheetViews><sheetView tabSelected=\"1\" workbookViewId=\"0\"/></sheetViews><sheetFormatPr defaultRowHeight=\"15\"/><cols><col min=\"1\" max=\"1\" width=\"14\" customWidth=\"1\"/></cols>{}<autoFilter ref=\"A1:B3\"/><mergeCells count=\"1\"><mergeCell ref=\"C1:D1\"/></mergeCells><conditionalFormatting sqref=\"B2:B3\"><cfRule type=\"expression\" dxfId=\"0\" priority=\"1\"><formula>B2&gt;汇总!$B$1</formula></cfRule></conditionalFormatting><dataValidations count=\"1\"><dataValidation type=\"list\" allowBlank=\"1\" sqref=\"A2:A3\"><formula1>参数!$A$1:$A$3</formula1></dataValidation></dataValidations><hyperlinks><hyperlink ref=\"A4\" location=\"'汇总'!A1\" display=\"汇总\"/></hyperlinks><pageMargins left=\"0.7\" right=\"0.7\" top=\"0.75\" bottom=\"0.75\" header=\"0.3\" footer=\"0.3\"/><pageSetup paperSize=\"9\" orientation=\"portrait\" r:id=\"rId1\"/>",
        data(&[
            row(
                1,
                "",
                &[ci("A1", "项目"), ci("B1", "金额"), ci("C1", "说明")]
            ),
            row(2, "", &[ci("A2", "房租"), cn("B2", "3000", 0)]),
            row(3, "", &[ci("A3", "水电"), cn("B3", "120", 0)]),
            row(
                4,
                "",
                &[ci("A4", "合计"), cf("B4", "SUM(B2:B3)", "3120", "")]
            ),
        ])
    ));
    let summary = ws(&data(&[
        row(
            1,
            "",
            &[
                ci("A1", "合计"),
                cf("B1", "'预算 表'!B4", "3120", ""),
                cf("C1", "\"见 '预算 表'!B4\"", "见 '预算 表'!B4", "str"),
            ],
        ),
        row(
            2,
            "",
            &[
                ci("A2", "两项"),
                cf("B2", "SUM('预算 表'!B2:B3)*参数!A1", "3120", ""),
                cf("C2", "INDIRECT(\"'预算 表'!B2\")", "3000", ""),
            ],
        ),
    ]));
    let params = ws(&data(&[
        row(1, "", &[cn("A1", "1", 0)]),
        row(2, "", &[cn("A2", "2", 0)]),
        row(3, "", &[cn("A3", "3", 0)]),
    ]));
    let pivot_sheet = ws(&data(&[row(1, "", &[ci("A1", "透视表在这")])]));
    let chartsheet = format!(
        "{DECL}<chartsheet xmlns=\"{MAIN}\" xmlns:r=\"{REL}\"><sheetViews><sheetView workbookViewId=\"0\"/></sheetViews><drawing r:id=\"rId1\"/></chartsheet>"
    );
    let drawing = format!(
        "{DECL}<xdr:wsDr xmlns:xdr=\"{DRAW}\" xmlns:c=\"{CHART}\" xmlns:r=\"{REL}\"><xdr:absoluteAnchor><xdr:graphicFrame><c:chart r:id=\"rId1\"/></xdr:graphicFrame></xdr:absoluteAnchor></xdr:wsDr>"
    );
    let chart = format!(
        "{DECL}<c:chartSpace xmlns:c=\"{CHART}\"><c:chart><c:plotArea><c:barChart><c:ser><c:cat><c:strRef><c:f>'预算 表'!$A$2:$A$3</c:f></c:strRef></c:cat><c:val><c:numRef><c:f>'预算 表'!$B$2:$B$3</c:f></c:numRef></c:val></c:ser></c:barChart></c:plotArea></c:chart></c:chartSpace>"
    );
    let cache = format!(
        "{DECL}<pivotCacheDefinition xmlns=\"{MAIN}\" xmlns:r=\"{REL}\"><cacheSource type=\"worksheet\"><worksheetSource ref=\"A1:B3\" sheet=\"预算 表\"/></cacheSource><cacheFields count=\"0\"/></pivotCacheDefinition>"
    );
    let pivot = format!(
        "{DECL}<pivotTableDefinition xmlns=\"{MAIN}\" name=\"透视1\" cacheId=\"1\"><location ref=\"A3:B5\" firstHeaderRow=\"1\" firstDataRow=\"1\" firstDataCol=\"1\"/></pivotTableDefinition>"
    );
    let workbook = format!(
        "{DECL}<workbook xmlns=\"{MAIN}\" xmlns:r=\"{REL}\"><bookViews><workbookView activeTab=\"0\"/></bookViews><sheets><sheet name=\"预算 表\" sheetId=\"1\" r:id=\"rId1\"/><sheet name=\"汇总\" sheetId=\"2\" r:id=\"rId2\"/><sheet name=\"参数\" sheetId=\"3\" state=\"hidden\" r:id=\"rId3\"/><sheet name=\"图1\" sheetId=\"4\" r:id=\"rId4\"/><sheet name=\"透视\" sheetId=\"5\" r:id=\"rId5\"/></sheets><definedNames><definedName name=\"_xlnm.Print_Area\" localSheetId=\"0\">'预算 表'!$A$1:$B$4</definedName><definedName name=\"合计格\">'预算 表'!$B$4</definedName><definedName name=\"税率\" localSheetId=\"1\">参数!$A$1</definedName></definedNames><calcPr calcId=\"191029\"/><pivotCaches><pivotCache cacheId=\"1\" r:id=\"rId8\"/></pivotCaches></workbook>"
    );
    let r = |id: u32, ty: &str, target: &str| {
        format!("<Relationship Id=\"rId{id}\" Type=\"{REL}/{ty}\" Target=\"{target}\"/>")
    };
    let rels =
        |inner: String| format!("{DECL}<Relationships xmlns=\"{PKG_REL}\">{inner}</Relationships>");
    let wb_rels = rels(
        [
            r(1, "worksheet", "worksheets/sheet1.xml"),
            r(2, "worksheet", "worksheets/sheet2.xml"),
            r(3, "worksheet", "worksheets/sheet3.xml"),
            r(4, "chartsheet", "chartsheets/sheet1.xml"),
            r(5, "worksheet", "worksheets/sheet4.xml"),
            r(6, "styles", "styles.xml"),
            r(7, "calcChain", "calcChain.xml"),
            r(
                8,
                "pivotCacheDefinition",
                "pivotCache/pivotCacheDefinition1.xml",
            ),
        ]
        .concat(),
    );
    let ov =
        |path: &str, ct: &str| format!("<Override PartName=\"/{path}\" ContentType=\"{ct}\"/>");
    let types = format!(
        "{DECL}<Types xmlns=\"{TYPES}\"><Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/><Default Extension=\"xml\" ContentType=\"application/xml\"/><Default Extension=\"bin\" ContentType=\"application/vnd.openxmlformats-officedocument.spreadsheetml.printerSettings\"/>{}</Types>",
        [
            ov("xl/workbook.xml", &format!("{CT}.sheet.main+xml")),
            ov("xl/worksheets/sheet1.xml", &format!("{CT}.worksheet+xml")),
            ov("xl/worksheets/sheet2.xml", &format!("{CT}.worksheet+xml")),
            ov("xl/worksheets/sheet3.xml", &format!("{CT}.worksheet+xml")),
            ov("xl/worksheets/sheet4.xml", &format!("{CT}.worksheet+xml")),
            ov("xl/chartsheets/sheet1.xml", &format!("{CT}.chartsheet+xml")),
            ov(
                "xl/drawings/drawing1.xml",
                "application/vnd.openxmlformats-officedocument.drawing+xml"
            ),
            ov(
                "xl/charts/chart1.xml",
                "application/vnd.openxmlformats-officedocument.drawingml.chart+xml"
            ),
            ov(
                "xl/pivotTables/pivotTable1.xml",
                &format!("{CT}.pivotTable+xml")
            ),
            ov(
                "xl/pivotCache/pivotCacheDefinition1.xml",
                &format!("{CT}.pivotCacheDefinition+xml")
            ),
            ov("xl/styles.xml", &format!("{CT}.styles+xml")),
            ov("xl/calcChain.xml", &format!("{CT}.calcChain+xml")),
            ov(
                "docProps/app.xml",
                "application/vnd.openxmlformats-officedocument.extended-properties+xml"
            ),
        ]
        .concat()
    );
    let root = rels(format!(
        "<Relationship Id=\"rId1\" Type=\"{REL}/officeDocument\" Target=\"xl/workbook.xml\"/><Relationship Id=\"rId2\" Type=\"{REL}/extended-properties\" Target=\"docProps/app.xml\"/>"
    ));
    let app = format!(
        "{DECL}<Properties xmlns=\"http://schemas.openxmlformats.org/officeDocument/2006/extended-properties\" xmlns:vt=\"http://schemas.openxmlformats.org/officeDocument/2006/docPropsVTypes\"><Application>Microsoft Excel</Application><HeadingPairs><vt:vector size=\"6\" baseType=\"variant\"><vt:variant><vt:lpstr>工作表</vt:lpstr></vt:variant><vt:variant><vt:i4>4</vt:i4></vt:variant><vt:variant><vt:lpstr>图表</vt:lpstr></vt:variant><vt:variant><vt:i4>1</vt:i4></vt:variant><vt:variant><vt:lpstr>命名范围</vt:lpstr></vt:variant><vt:variant><vt:i4>2</vt:i4></vt:variant></vt:vector></HeadingPairs><TitlesOfParts><vt:vector size=\"7\" baseType=\"lpstr\"><vt:lpstr>预算 表</vt:lpstr><vt:lpstr>汇总</vt:lpstr><vt:lpstr>参数</vt:lpstr><vt:lpstr>透视</vt:lpstr><vt:lpstr>图1</vt:lpstr><vt:lpstr>'预算 表'!Print_Area</vt:lpstr><vt:lpstr>汇总!税率</vt:lpstr></vt:vector></TitlesOfParts></Properties>"
    );
    let styles = styles(&[], &[]);
    let calc_chain = format!(
        "{DECL}<calcChain xmlns=\"{MAIN}\"><c r=\"B4\" i=\"1\"/><c r=\"B1\" i=\"2\"/></calcChain>"
    );
    let parts: Vec<(&str, Vec<u8>)> = vec![
        ("[Content_Types].xml", types.into_bytes()),
        ("_rels/.rels", root.into_bytes()),
        ("docProps/app.xml", app.into_bytes()),
        ("xl/workbook.xml", workbook.into_bytes()),
        ("xl/_rels/workbook.xml.rels", wb_rels.into_bytes()),
        ("xl/worksheets/sheet1.xml", budget.into_bytes()),
        (
            "xl/worksheets/_rels/sheet1.xml.rels",
            rels(r(
                1,
                "printerSettings",
                "../printerSettings/printerSettings1.bin",
            ))
            .into_bytes(),
        ),
        (
            "xl/printerSettings/printerSettings1.bin",
            b"fake printer settings".to_vec(),
        ),
        ("xl/worksheets/sheet2.xml", summary.into_bytes()),
        ("xl/worksheets/sheet3.xml", params.into_bytes()),
        ("xl/worksheets/sheet4.xml", pivot_sheet.into_bytes()),
        (
            "xl/worksheets/_rels/sheet4.xml.rels",
            rels(r(1, "pivotTable", "../pivotTables/pivotTable1.xml")).into_bytes(),
        ),
        ("xl/pivotTables/pivotTable1.xml", pivot.into_bytes()),
        (
            "xl/pivotTables/_rels/pivotTable1.xml.rels",
            rels(r(
                1,
                "pivotCacheDefinition",
                "../pivotCache/pivotCacheDefinition1.xml",
            ))
            .into_bytes(),
        ),
        (
            "xl/pivotCache/pivotCacheDefinition1.xml",
            cache.into_bytes(),
        ),
        ("xl/chartsheets/sheet1.xml", chartsheet.into_bytes()),
        (
            "xl/chartsheets/_rels/sheet1.xml.rels",
            rels(r(1, "drawing", "../drawings/drawing1.xml")).into_bytes(),
        ),
        ("xl/drawings/drawing1.xml", drawing.into_bytes()),
        (
            "xl/drawings/_rels/drawing1.xml.rels",
            rels(r(1, "chart", "../charts/chart1.xml")).into_bytes(),
        ),
        ("xl/charts/chart1.xml", chart.into_bytes()),
        ("xl/styles.xml", styles.into_bytes()),
        ("xl/calcChain.xml", calc_chain.into_bytes()),
    ];
    let refs: Vec<(&str, &[u8])> = parts.iter().map(|(n, d)| (*n, d.as_slice())).collect();
    zipped(&refs)
}

/// 给 Excel 打开的 `excel_sheet` 验收：三张表（「预算 表」「汇总」、隐藏的「参数」），跨表公式、全局的名称、
/// 「预算 表」的打印区域。Excel 能干净打开。
pub fn sheets_plain_xlsx() -> Vec<u8> {
    let budget = ws(&format!(
        "<sheetViews><sheetView tabSelected=\"1\" workbookViewId=\"0\"/></sheetViews><sheetFormatPr defaultRowHeight=\"15\"/>{}<pageMargins left=\"0.7\" right=\"0.7\" top=\"0.75\" bottom=\"0.75\" header=\"0.3\" footer=\"0.3\"/>",
        data(&[
            row(1, "", &[ci("A1", "项目"), ci("B1", "金额")]),
            row(2, "", &[ci("A2", "房租"), cn("B2", "3000", 0)]),
            row(3, "", &[ci("A3", "水电"), cn("B3", "120", 0)]),
            row(
                4,
                "",
                &[ci("A4", "合计"), cf("B4", "SUM(B2:B3)*参数!A1", "3120", "")]
            ),
        ])
    ));
    let summary = ws(&data(&[row(
        1,
        "",
        &[
            ci("A1", "合计"),
            cf("B1", "'预算 表'!B4+合计格", "6240", ""),
        ],
    )]));
    let mut params = sheet("参数", ws(&data(&[row(1, "", &[cn("A1", "1", 0)])])));
    params.state = Some("hidden");
    Spec {
        sheets: vec![sheet("预算 表", budget), sheet("汇总", summary), params],
        styles: styles(&[], &[]),
        defined_names: "<definedName name=\"_xlnm.Print_Area\" localSheetId=\"0\">'预算 表'!$A$1:$B$4</definedName><definedName name=\"合计格\">'预算 表'!$B$4</definedName>".into(),
        calc_pr: "<calcPr calcId=\"191029\"/>".into(),
        ..Spec::default()
    }
    .build()
}

// ---------- 表格对象和透视表 ----------

/// 一个表格对象部件。`columns` 是 (列名, 别的属性, 计算列的公式)。
fn table_part(
    id: u32,
    name: &str,
    range: &str,
    totals: bool,
    filter: &str,
    columns: &[(&str, &str, &str)],
) -> String {
    let totals = if totals { " totalsRowCount=\"1\"" } else { "" };
    let cols: String = columns
        .iter()
        .enumerate()
        .map(|(i, (n, rest, f))| {
            let n = esc_attr(n);
            if f.is_empty() {
                format!("<tableColumn id=\"{}\" name=\"{n}\"{rest}/>", i + 1)
            } else {
                format!(
                    "<tableColumn id=\"{}\" name=\"{n}\"{rest}><calculatedColumnFormula>{}</calculatedColumnFormula></tableColumn>",
                    i + 1,
                    esc_attr(f)
                )
            }
        })
        .collect();
    format!(
        "{DECL}<table xmlns=\"{MAIN}\" id=\"{id}\" name=\"{name}\" displayName=\"{name}\" ref=\"{range}\"{totals}><autoFilter ref=\"{filter}\"/><tableColumns count=\"{}\">{cols}</tableColumns><tableStyleInfo name=\"TableStyleMedium2\" showFirstColumn=\"0\" showLastColumn=\"0\" showRowStripes=\"1\" showColumnStripes=\"0\"/></table>",
        columns.len()
    )
}

/// 带表格对象的工作簿：「明细」上的表格对象「明细」A1:D5（表头、汇总行、计算列 小计 = 单价 × 数量），表格外
/// G1 是普通的合计；「清单」上的表格对象「清单表」A1:B4（有表头，没有汇总行）；「汇总」用结构化引用和普通引用
/// 点到两张表。
pub fn tables_xlsx() -> Vec<u8> {
    let mut st = Strings(vec![]);
    let s = |st: &mut Strings, at: &str, t: &str| cs(at, st.add(t));
    let calc = "明细[[#This Row],[单价]]*明细[[#This Row],[数量]]";
    let mut detail_rows = vec![row(
        1,
        "",
        &[
            s(&mut st, "A1", "品名"),
            s(&mut st, "B1", "单价"),
            s(&mut st, "C1", "数量"),
            s(&mut st, "D1", "小计"),
            s(&mut st, "F1", "总价"),
            cf("G1", "SUM(D2:D4)", "26", ""),
        ],
    )];
    for (r, (name, price, qty)) in [("苹果", 3, 4), ("梨", 2, 5), ("桃", 4, 1)]
        .iter()
        .enumerate()
    {
        let r = r as u32 + 2;
        let cells = vec![
            s(&mut st, &format!("A{r}"), name),
            cn(&format!("B{r}"), &price.to_string(), 0),
            cn(&format!("C{r}"), &qty.to_string(), 0),
            cf(&format!("D{r}"), calc, &(price * qty).to_string(), ""),
        ];
        detail_rows.push(row(r, "", &cells));
    }
    detail_rows.push(row(
        5,
        "",
        &[
            s(&mut st, "A5", "合计"),
            cf("D5", "SUBTOTAL(109,明细[小计])", "26", ""),
        ],
    ));
    let mut detail = sheet(
        "明细",
        ws(&format!(
            "<dimension ref=\"A1:G5\"/><sheetViews><sheetView tabSelected=\"1\" workbookViewId=\"0\"/></sheetViews><sheetFormatPr defaultRowHeight=\"15\"/>{}<pageMargins left=\"0.7\" right=\"0.7\" top=\"0.75\" bottom=\"0.75\" header=\"0.3\" footer=\"0.3\"/><tableParts count=\"1\"><tablePart r:id=\"rId1\"/></tableParts>",
            data(&detail_rows)
        )),
    );
    detail.rels =
        format!("<Relationship Id=\"rId1\" Type=\"{REL}/table\" Target=\"../tables/table1.xml\"/>");
    let mut list_rows = vec![row(
        1,
        "",
        &[s(&mut st, "A1", "事项"), s(&mut st, "B1", "天数")],
    )];
    for (r, (item, days)) in [("搬家", 2), ("装修", 30), ("采购", 5)].iter().enumerate() {
        let r = r as u32 + 2;
        list_rows.push(row(
            r,
            "",
            &[
                s(&mut st, &format!("A{r}"), item),
                cn(&format!("B{r}"), &days.to_string(), 0),
            ],
        ));
    }
    let mut list = sheet(
        "清单",
        ws(&format!(
            "<sheetFormatPr defaultRowHeight=\"15\"/>{}<pageMargins left=\"0.7\" right=\"0.7\" top=\"0.75\" bottom=\"0.75\" header=\"0.3\" footer=\"0.3\"/><tableParts count=\"1\"><tablePart r:id=\"rId1\"/></tableParts>",
            data(&list_rows)
        )),
    );
    list.rels =
        format!("<Relationship Id=\"rId1\" Type=\"{REL}/table\" Target=\"../tables/table2.xml\"/>");
    let summary = sheet(
        "汇总",
        ws(&data(&[
            row(
                1,
                "",
                &[
                    s(&mut st, "A1", "小计合计"),
                    cf("B1", "SUM(明细[小计])", "26", ""),
                ],
            ),
            row(
                2,
                "",
                &[s(&mut st, "A2", "汇总行"), cf("B2", "明细!D5", "26", "")],
            ),
            row(
                3,
                "",
                &[
                    s(&mut st, "A3", "总天数"),
                    cf("B3", "SUM(清单表[天数])", "37", ""),
                ],
            ),
        ])),
    );
    let ct = format!("{CT}.table+xml");
    Spec {
        sheets: vec![detail, list, summary],
        strings: st.0,
        styles: styles(&[], &[]),
        calc_pr: "<calcPr calcId=\"191029\"/>".into(),
        extra: vec![
            (
                "xl/tables/table1.xml".into(),
                table_part(
                    1,
                    "明细",
                    "A1:D5",
                    true,
                    "A1:D4",
                    &[
                        ("品名", " totalsRowLabel=\"合计\"", ""),
                        ("单价", "", ""),
                        ("数量", "", ""),
                        ("小计", " totalsRowFunction=\"sum\"", calc),
                    ],
                ),
                ct.clone(),
            ),
            (
                "xl/tables/table2.xml".into(),
                table_part(
                    2,
                    "清单表",
                    "A1:B4",
                    false,
                    "A1:B4",
                    &[("事项", "", ""), ("天数", "", "")],
                ),
                ct,
            ),
        ],
        ..Spec::default()
    }
    .build()
}

/// 带透视表的工作簿：「数据」上的表格对象「销售」A1:C4 是透视缓存的数据源（写成表格对象名），「透视」A3:B6
/// 是透视表「数据透视表1」（按地区求和，格子里存着上次刷新的值），「其他」不相干。
pub fn pivot_xlsx() -> Vec<u8> {
    let mut st = Strings(vec![]);
    let s = |st: &mut Strings, at: &str, t: &str| cs(at, st.add(t));
    let records = [
        ("华东", "苹果", 100),
        ("华北", "梨", 200),
        ("华东", "桃", 200),
    ];
    let mut data_rows = vec![row(
        1,
        "",
        &[
            s(&mut st, "A1", "地区"),
            s(&mut st, "B1", "产品"),
            s(&mut st, "C1", "金额"),
        ],
    )];
    for (i, (area, product, amount)) in records.iter().enumerate() {
        let r = i as u32 + 2;
        data_rows.push(row(
            r,
            "",
            &[
                s(&mut st, &format!("A{r}"), area),
                s(&mut st, &format!("B{r}"), product),
                cn(&format!("C{r}"), &amount.to_string(), 0),
            ],
        ));
    }
    let mut source = sheet(
        "数据",
        ws(&format!(
            "<sheetFormatPr defaultRowHeight=\"15\"/>{}<pageMargins left=\"0.7\" right=\"0.7\" top=\"0.75\" bottom=\"0.75\" header=\"0.3\" footer=\"0.3\"/><tableParts count=\"1\"><tablePart r:id=\"rId1\"/></tableParts>",
            data(&data_rows)
        )),
    );
    source.rels =
        format!("<Relationship Id=\"rId1\" Type=\"{REL}/table\" Target=\"../tables/table1.xml\"/>");
    let mut pivot = sheet(
        "透视",
        ws(&format!(
            "<sheetFormatPr defaultRowHeight=\"15\"/>{}<pageMargins left=\"0.7\" right=\"0.7\" top=\"0.75\" bottom=\"0.75\" header=\"0.3\" footer=\"0.3\"/>",
            data(&[
                row(
                    3,
                    "",
                    &[s(&mut st, "A3", "行标签"), s(&mut st, "B3", "求和项:金额")]
                ),
                row(4, "", &[s(&mut st, "A4", "华东"), cn("B4", "300", 0)]),
                row(5, "", &[s(&mut st, "A5", "华北"), cn("B5", "200", 0)]),
                row(6, "", &[s(&mut st, "A6", "总计"), cn("B6", "500", 0)]),
            ])
        )),
    );
    pivot.rels = format!(
        "<Relationship Id=\"rId1\" Type=\"{REL}/pivotTable\" Target=\"../pivotTables/pivotTable1.xml\"/>"
    );
    let other = sheet(
        "其他",
        ws(&data(&[row(
            1,
            "",
            &[s(&mut st, "A1", "备忘"), cn("B1", "1", 0)],
        )])),
    );
    let rels_ct = "application/vnd.openxmlformats-package.relationships+xml".to_string();
    let definition = format!(
        "{DECL}<pivotTableDefinition xmlns=\"{MAIN}\" name=\"数据透视表1\" cacheId=\"1\" applyNumberFormats=\"0\" applyBorderFormats=\"0\" applyFontFormats=\"0\" applyPatternFormats=\"0\" applyAlignmentFormats=\"0\" applyWidthHeightFormats=\"1\" dataCaption=\"值\" updatedVersion=\"6\" minRefreshableVersion=\"3\" useAutoFormatting=\"1\" itemPrintTitles=\"1\" createdVersion=\"6\" indent=\"0\" outline=\"1\" outlineData=\"1\" multipleFieldFilters=\"0\" rowHeaderCaption=\"行标签\"><location ref=\"A3:B6\" firstHeaderRow=\"1\" firstDataRow=\"1\" firstDataCol=\"1\"/><pivotFields count=\"3\"><pivotField axis=\"axisRow\" showAll=\"0\"><items count=\"3\"><item x=\"0\"/><item x=\"1\"/><item t=\"default\"/></items></pivotField><pivotField showAll=\"0\"/><pivotField dataField=\"1\" showAll=\"0\"/></pivotFields><rowFields count=\"1\"><field x=\"0\"/></rowFields><rowItems count=\"3\"><i><x/></i><i><x v=\"1\"/></i><i t=\"grand\"><x/></i></rowItems><colItems count=\"1\"><i/></colItems><dataFields count=\"1\"><dataField name=\"求和项:金额\" fld=\"2\" baseField=\"0\" baseItem=\"0\"/></dataFields></pivotTableDefinition>"
    );
    let cache = format!(
        "{DECL}<pivotCacheDefinition xmlns=\"{MAIN}\" xmlns:r=\"{REL}\" r:id=\"rId1\" refreshedBy=\"引擎样本\" refreshedDate=\"46296.5\" createdVersion=\"6\" refreshedVersion=\"6\" minRefreshableVersion=\"3\" recordCount=\"3\"><cacheSource type=\"worksheet\"><worksheetSource name=\"销售\"/></cacheSource><cacheFields count=\"3\"><cacheField name=\"地区\" numFmtId=\"0\"><sharedItems count=\"2\"><s v=\"华东\"/><s v=\"华北\"/></sharedItems></cacheField><cacheField name=\"产品\" numFmtId=\"0\"><sharedItems/></cacheField><cacheField name=\"金额\" numFmtId=\"0\"><sharedItems containsSemiMixedTypes=\"0\" containsString=\"0\" containsNumber=\"1\" containsInteger=\"1\" minValue=\"100\" maxValue=\"200\"/></cacheField></cacheFields></pivotCacheDefinition>"
    );
    let cached: String = records
        .iter()
        .map(|(area, product, amount)| {
            let x = if *area == "华东" { 0 } else { 1 };
            format!("<r><x v=\"{x}\"/><s v=\"{product}\"/><n v=\"{amount}\"/></r>")
        })
        .collect();
    let cache_records = format!(
        "{DECL}<pivotCacheRecords xmlns=\"{MAIN}\" xmlns:r=\"{REL}\" count=\"3\">{cached}</pivotCacheRecords>"
    );
    Spec {
        sheets: vec![source, pivot, other],
        strings: st.0,
        styles: styles(&[], &[]),
        calc_pr: "<calcPr calcId=\"191029\"/><pivotCaches><pivotCache cacheId=\"1\" r:id=\"rId99\"/></pivotCaches>".into(),
        workbook_rels: format!(
            "<Relationship Id=\"rId99\" Type=\"{REL}/pivotCacheDefinition\" Target=\"pivotCache/pivotCacheDefinition1.xml\"/>"
        ),
        extra: vec![
            (
                "xl/tables/table1.xml".into(),
                table_part(1, "销售", "A1:C4", false, "A1:C4", &[("地区", "", ""), ("产品", "", ""), ("金额", "", "")]),
                format!("{CT}.table+xml"),
            ),
            ("xl/pivotTables/pivotTable1.xml".into(), definition, format!("{CT}.pivotTable+xml")),
            (
                "xl/pivotTables/_rels/pivotTable1.xml.rels".into(),
                format!(
                    "{DECL}<Relationships xmlns=\"{PKG_REL}\"><Relationship Id=\"rId1\" Type=\"{REL}/pivotCacheDefinition\" Target=\"../pivotCache/pivotCacheDefinition1.xml\"/></Relationships>"
                ),
                rels_ct.clone(),
            ),
            ("xl/pivotCache/pivotCacheDefinition1.xml".into(), cache, format!("{CT}.pivotCacheDefinition+xml")),
            (
                "xl/pivotCache/_rels/pivotCacheDefinition1.xml.rels".into(),
                format!(
                    "{DECL}<Relationships xmlns=\"{PKG_REL}\"><Relationship Id=\"rId1\" Type=\"{REL}/pivotCacheRecords\" Target=\"pivotCacheRecords1.xml\"/></Relationships>"
                ),
                rels_ct,
            ),
            ("xl/pivotCache/pivotCacheRecords1.xml".into(), cache_records, format!("{CT}.pivotCacheRecords+xml")),
        ],
        ..Spec::default()
    }
    .build()
}
