//! 现场生成测试用 PDF。需开启 `samples` feature。

use crate::Error;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Sample {
    TextEn,
    TextZh,
    TwoColumnEn,
    TwoColumnZh,
    Mixed,
    ScannedTwoColumn,
    Labels,
    Outline,
    Form,
    Annotated,
    Links,
    Locked,
    Damaged,
    NotPdf,
}

/// `locked.pdf` 的用户密码，仅用于测试样本。
pub const LOCKED_PASSWORD: &str = "engine-pdf-fixture";

impl Sample {
    pub const ALL: [Self; 14] = [
        Self::TextEn,
        Self::TextZh,
        Self::TwoColumnEn,
        Self::TwoColumnZh,
        Self::Mixed,
        Self::ScannedTwoColumn,
        Self::Labels,
        Self::Outline,
        Self::Form,
        Self::Annotated,
        Self::Links,
        Self::Locked,
        Self::Damaged,
        Self::NotPdf,
    ];

    pub fn filename(self) -> &'static str {
        match self {
            Self::TextEn => "text_en.pdf",
            Self::TextZh => "text_zh.pdf",
            Self::TwoColumnEn => "two_column_en.pdf",
            Self::TwoColumnZh => "two_column_zh.pdf",
            Self::Mixed => "mixed.pdf",
            Self::ScannedTwoColumn => "scanned_two_column.pdf",
            Self::Labels => "labels.pdf",
            Self::Outline => "outline.pdf",
            Self::Form => "form.pdf",
            Self::Annotated => "annotated.pdf",
            Self::Links => "links.pdf",
            Self::Locked => "locked.pdf",
            Self::Damaged => "damaged.pdf",
            Self::NotPdf => "not_pdf.txt",
        }
    }

    /// 生成样本字节。非 macOS 返回 `Error::Unsupported`。
    pub fn generate(self) -> Result<Vec<u8>, Error> {
        crate::sys::generate(self)
    }

    /// 指定物理页的源文字。扫描文字同样有转录，两栏按左栏、右栏排列。
    pub fn source_text(self, page: u32) -> Option<String> {
        let index = page.checked_sub(1)? as usize;
        let text: &[&str] = match self {
            Self::Labels => &LABEL_TEXT,
            Self::Outline => &["Outline introduction", "Outline detail", "Outline appendix"],
            Self::Form => &["Form fields\nText\nCheckbox\nRadio\nDrop-down"],
            Self::Annotated => &["Highlight Underline Strikeout"],
            Self::Links => &["Link source", "Link destination"],
            _ => &[],
        };
        if !text.is_empty() {
            return text.get(index).map(|line| (*line).to_owned());
        }
        match *self.pages().get(index)? {
            Page::Text(lines) | Page::Scan(lines) => Some(lines.join("\n")),
            Page::Columns { left, right, .. } => Some([left, right].concat().join("\n")),
            Page::Blank | Page::Image | Page::Formula => None,
        }
    }

    pub(crate) fn pages(self) -> &'static [Page] {
        match self {
            Self::TextEn | Self::Locked => &TEXT_EN,
            Self::TextZh => &TEXT_ZH,
            Self::TwoColumnEn => &[Page::Columns {
                left: LEFT_EN,
                right: RIGHT_EN,
            }],
            Self::TwoColumnZh | Self::ScannedTwoColumn => &[Page::Columns {
                left: LEFT_ZH,
                right: RIGHT_ZH,
            }],
            Self::Mixed => &MIXED,
            Self::Labels
            | Self::Outline
            | Self::Form
            | Self::Annotated
            | Self::Links
            | Self::Damaged
            | Self::NotPdf => &[],
        }
    }
}

/// 仿扫描件：把 `doc` 的第 `page` 页画成灰度图（最长边 2400 像素），做成一份只有图、没有文字层的单页 PDF。
/// 原页的文字层（[`crate::Document::text`]）就是 OCR 的标准答案。非 macOS 返回 `Error::Unsupported`。
pub fn scan(doc: &crate::Document, page: u32) -> Result<Vec<u8>, Error> {
    doc.scan(page)
}

/// 手写一份最小的 PDF，给生成器画不出来的边界情况用（页标签、旋转、CropBox、只有几个字的页）。
///
/// - `catalog_extra`：加进 Catalog 字典的条目，如 `/PageLabels << … >>`；不需要就给 `""`。
/// - `pages`：每页 `(页字典的额外条目, 内容流)`。页字典要自己写 `/MediaBox`；内容流里可以用 `/F1`（Helvetica）。
pub fn raw_pdf(catalog_extra: &str, pages: &[(&str, &str)]) -> Vec<u8> {
    raw_pdf_with_objects(catalog_extra, pages, &[])
}

/// 同 [`raw_pdf`]，另在页之后追加对象，编号从 `4 + 2 × 页数` 起（第 n 页是 `2n + 2 0 R`）。
pub fn raw_pdf_with_objects(
    catalog_extra: &str,
    pages: &[(&str, &str)],
    extra_objects: &[&str],
) -> Vec<u8> {
    use std::fmt::Write;

    let kids = (0..pages.len())
        .map(|i| format!("{} 0 R", 4 + i * 2))
        .collect::<Vec<_>>()
        .join(" ");
    let mut objects = vec![
        format!("<< /Type /Catalog /Pages 2 0 R {catalog_extra} >>"),
        format!("<< /Type /Pages /Kids [{kids}] /Count {} >>", pages.len()),
        "<< /Type /Font /Subtype /Type1 /BaseFont /Helvetica >>".into(),
    ];
    for (index, (page, stream)) in pages.iter().enumerate() {
        objects.push(format!(
            "<< /Type /Page /Parent 2 0 R {page} /Contents {} 0 R /Resources << /Font << /F1 3 0 R >> >> >>",
            5 + index * 2
        ));
        objects.push(format!(
            "<< /Length {} >>\nstream\n{stream}\nendstream",
            stream.len()
        ));
    }
    objects.extend(extra_objects.iter().map(|object| (*object).to_owned()));
    let mut pdf = String::from("%PDF-1.4\n");
    let mut offsets = Vec::new();
    for (index, object) in objects.iter().enumerate() {
        offsets.push(pdf.len());
        writeln!(pdf, "{} 0 obj\n{object}\nendobj", index + 1).unwrap();
    }
    let xref = pdf.len();
    let size = offsets.len() + 1;
    write!(pdf, "xref\n0 {size}\n0000000000 65535 f \n").unwrap();
    for offset in offsets {
        writeln!(pdf, "{offset:010} 00000 n ").unwrap();
    }
    writeln!(
        pdf,
        "trailer\n<< /Size {size} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF"
    )
    .unwrap();
    pdf.into_bytes()
}

/// [`fragmented`] 每行的原文：24 行英文段落，只有字母、数字、空格和 `, . -`。
pub const FRAGMENTED_TEXT: [&str; 24] = [
    "The harbor wakes before sunrise when the first lamps are lit along the quay.",
    "Fishermen haul their nets onto the stones and count the catch in silence.",
    "A clerk at the customs office writes each total into a leather ledger.",
    "By seven the market stalls are full of salt, rope, bread, and bright tin.",
    "Children carry baskets of shells to the steps of the old stone library.",
    "The librarian sorts letters that arrived overnight on the northern ferry.",
    "One letter describes a storm that kept the lighthouse dark for two nights.",
    "Another asks whether the town still keeps the maps drawn by the first settlers.",
    "The council meets at noon to discuss repairs to the eastern breakwater.",
    "Engineers estimate that the work will take eleven weeks and forty crates.",
    "Several members argue that the funds should go to the school instead.",
    "After a long debate the council votes to split the money between both.",
    "In the afternoon the fog returns and the harbor bell rings every minute.",
    "Sailors wait in the tavern and trade stories about distant islands.",
    "A visiting scholar takes notes on the dialect spoken by the older pilots.",
    "She plans to publish a short study of local words for wind and tide.",
    "At dusk the lamplighter walks the length of the quay with a tall pole.",
    "The ferry leaves for the mainland carrying mail, wool, and three passengers.",
    "Late at night the library lights stay on while the clerk finishes the ledger.",
    "The totals match the morning count, and the clerk locks the heavy door.",
    "Outside the wind turns west and the boats settle against the stone wall.",
    "The lighthouse keeper climbs the tower and trims the wick before midnight.",
    "Far out at sea a cargo ship slows down and signals for a pilot at dawn.",
    "The town sleeps, and the tide rises quietly over the lowest steps.",
];

/// 手写一页文字层会被 PDFKit 切碎的 PDF（[`crate::read`] 里的碎行判断用它测）：字母 t、l 微微转一个角度
/// （0.03 弧度，看不出来），PDFKit 就把一行切成一两个字一段（「ru l / ed t / ha t」），和 Notion、Chrome
/// 打印成的 PDF 一样；PDFium 照样读成整行，本机识别也认得出。Helvetica 按它的字宽排，原文见 [`FRAGMENTED_TEXT`]。
pub fn fragmented() -> Vec<u8> {
    use std::fmt::Write;

    const SIZE: f64 = 12.0;
    const TILT: f64 = 0.03;
    let mut stream = String::new();
    for (row, line) in FRAGMENTED_TEXT.iter().enumerate() {
        let y = 740.0 - row as f64 * 18.0;
        let (mut x, mut start, mut run, mut tilted) = (40.0, 40.0, String::new(), false);
        let mut flush = |run: &mut String, start: f64, tilted: bool| {
            if run.is_empty() {
                return;
            }
            let (sin, cos) = if tilted { TILT.sin_cos() } else { (0.0, 1.0) };
            let _ = writeln!(
                stream,
                "BT /F1 {SIZE} Tf {cos:.5} {sin:.5} {:.5} {cos:.5} {start:.3} {y} Tm ({run}) Tj ET",
                -sin
            );
            run.clear();
        };
        for ch in line.chars() {
            let tilt = matches!(ch, 't' | 'l');
            if tilt != tilted {
                flush(&mut run, start, tilted);
                (start, tilted) = (x, tilt);
            }
            run.push(ch);
            x += f64::from(helvetica_width(ch)) * SIZE / 1000.0;
        }
        flush(&mut run, start, tilted);
    }
    raw_pdf("", &[("/MediaBox [0 0 612 792]", &stream)])
}

/// Helvetica 的字宽（千分之一字号，Adobe 的 AFM），[`FRAGMENTED_TEXT`] 用到的字。
fn helvetica_width(ch: char) -> u32 {
    match ch {
        ' ' | ',' | '.' | 'f' | 't' | 'I' => 278,
        'i' | 'j' | 'l' => 222,
        'r' | '-' => 333,
        'c' | 'k' | 's' | 'v' | 'x' | 'y' | 'z' | 'J' => 500,
        'm' | 'M' => 833,
        'w' => 722,
        'W' => 944,
        'A' | 'B' | 'E' | 'K' | 'P' | 'S' | 'V' | 'X' | 'Y' => 667,
        'C' | 'D' | 'H' | 'N' | 'R' | 'U' => 722,
        'F' | 'T' | 'Z' => 611,
        'G' | 'O' | 'Q' => 778,
        _ => 556,
    }
}

pub(crate) enum Page {
    Text(&'static [&'static str]),
    Scan(&'static [&'static str]),
    Columns {
        left: &'static [&'static str],
        right: &'static [&'static str],
    },
    Blank,
    Image,
    Formula,
}

const EN_1: &[&str] = &[
    "Page one begins at the harbor before sunrise.",
    "Three small boats return with the morning tide.",
    "The keeper records 42 lamps, 7 ropes, and 12 crates.",
    "By noon, the fog has lifted from the eastern shore.",
];
const EN_2: &[&str] = &[
    "Page two follows the river through a quiet valley.",
    "A wooden bridge connects the farms to the market.",
    "At 09:30, the first train crosses the northern ridge.",
    "The station clock runs exactly two minutes slow.",
];
const EN_3: &[&str] = &[
    "Page three ends in a library beside the main square.",
    "A reader copies four lines from an old field journal.",
    "The entry is dated October 15, 2026.",
    "A blue envelope holds the original map.",
];

const ZH_1: &[&str] = &[
    "第一页记录清晨的港口，三艘小船顺着涨潮归来。",
    "管理员在表格里写下 42 盏灯、7 根绳和 12 个木箱。",
    "观测站编号为 PDF-01，记录时间是 08:30。",
    "到了中午，东岸的薄雾渐渐散去，远处可以看见灯塔。",
];
const ZH_2: &[&str] = &[
    "第二页沿着河流穿过安静的山谷，岸边分布着几个村落。",
    "一座木桥连接农田和市场，桥下的河水十分清澈。",
    "早上 09:30，第一班列车驶过北面的山脊。",
    "站里的时钟慢了 2 分钟，记录编号是 Train-02。",
];
const ZH_3: &[&str] = &[
    "第三页来到广场旁的图书馆，窗台上摆着几盆绿植。",
    "读者从旧日记中抄下四行文字，日期是 2026 年 10 月 15 日。",
    "蓝色信封里收着旧地图，上面标有 A1、B2、C3。",
    "管理员说：“请把地图放回原处。”",
];

const TEXT_EN: [Page; 3] = [Page::Text(EN_1), Page::Text(EN_2), Page::Text(EN_3)];
const TEXT_ZH: [Page; 3] = [Page::Text(ZH_1), Page::Text(ZH_2), Page::Text(ZH_3)];

const LEFT_EN: &[&str] = &[
    "01 The survey starts by the harbor.",
    "Two lamps mark the safe channel.",
    "",
    "02 The crew checks the tide table.",
    "Each reading goes into the logbook.",
];
const RIGHT_EN: &[&str] = &[
    "03 The survey continues upstream.",
    "A bridge marks the second station.",
    "",
    "04 The crew returns before sunset.",
    "The final report lists four readings.",
];
const LEFT_ZH: &[&str] = &[
    "01 调查从港口开始，先登记船只。",
    "两座灯塔标出航道，渔船缓缓靠岸。",
    "",
    "02 船员翻看潮汐表，核对涨潮时间。",
    "每一条观测数据都登记在航行日志。",
];
const RIGHT_ZH: &[&str] = &[
    "03 调查向上游继续，河道逐渐变窄。",
    "旧木桥附近设有第二个水位观测站。",
    "",
    "04 船员在日落前返回，整理样本。",
    "最终报告列出四组数据和观测日期。",
];

const MIXED: [Page; 10] = [
    Page::Text(EN_1),
    Page::Scan(EN_2),
    Page::Blank,
    Page::Text(ZH_1),
    Page::Scan(ZH_2),
    Page::Image,
    Page::Text(EN_3),
    Page::Formula,
    Page::Blank,
    Page::Text(ZH_3),
];

pub(crate) const LABEL_TEXT: [&str; 6] = [
    "Preface: first page",
    "Preface: second page",
    "Preface: third page",
    "Body: first page",
    "Body: second page",
    "Body: third page",
];

#[cfg(all(test, not(target_os = "macos")))]
#[test]
fn sample_generation_requires_macos() {
    assert!(matches!(Sample::TextEn.generate(), Err(Error::Unsupported)));
}
