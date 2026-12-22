//! 竖排中文：普通识别认不出竖着写的字，这里找出它漏下的一列列字，用 macOS 26 的文档识别补进来。
//!
//! 先看有没有：把图转 90 度找成行的字（只找框、不认字），没被横排行盖住的才算；一列都没有就到此为止。
//! 有才调文档识别，只收竖排、普通识别没认过的列（`spot`）。竖排占多数的图还由它定哪边朝上、是不是镜像
//! （`upright`）。横排的行一行都不动、先后也不变，竖排的成块插进去（`place`）。
//! 坐标用 Vision 的归一化坐标（0–1，左下原点）；列会拍斜，先后和重叠都按列的中轴线算，不按外框。

#[cfg(any(target_os = "macos", test))]
mod glyphs;
#[cfg(any(target_os = "macos", test))]
pub(crate) mod spot;
#[cfg(any(target_os = "macos", test))]
pub(super) mod upright;

use std::collections::BTreeSet;
use std::ops::Range;

#[cfg(target_os = "macos")]
use super::Options;
use super::{Bounds, Line, order};
#[cfg(any(target_os = "macos", test))]
use super::{Gray, Quad};
#[cfg(any(target_os = "macos", test))]
use crate::Error;
#[cfg(target_os = "macos")]
use engine_core::Cancel;

/// 竖排的一列。`line.quad` 从文字自己的左上角起，沿着读的方向往下；`spans` 也是沿这个方向量的。
#[derive(Clone, Debug, PartialEq)]
pub struct Column {
    pub line: Line,
    stem: Stem,
}

#[cfg(any(target_os = "macos", test))]
impl Column {
    /// `upright` 是转正以后的四角，只用来排先后。
    pub(super) fn new(line: Line, upright: Quad) -> Self {
        let stem = Stem::new(upright);
        Self { line, stem }
    }
}

/// 一列的中轴线和宽（转正以后的坐标）。
#[derive(Clone, Copy, Debug, PartialEq)]
struct Stem {
    /// 上端和下端。
    axis: [(f64, f64); 2],
    /// 列宽（图宽的比例）。
    thickness: f64,
}

#[cfg(any(target_os = "macos", test))]
impl Stem {
    fn new([tl, tr, br, bl]: Quad) -> Self {
        let middle = |a: (f64, f64), b: (f64, f64)| ((a.0 + b.0) / 2.0, (a.1 + b.1) / 2.0);
        Self {
            axis: [middle(tl, bl), middle(tr, br)],
            // 横着量的列宽：斜的四边形上下两端的横边。
            thickness: ((tl.0 - bl.0).abs() + (tr.0 - br.0).abs()) / 2.0,
        }
    }
}

/// 横排、竖排合在一起的阅读顺序：全文、每行在全文里的字节区间、哪几行是竖排。
pub struct Placed {
    pub text: String,
    pub lines: Vec<(Range<usize>, Line)>,
    pub vertical: BTreeSet<usize>,
}

/// 补进来的竖排。
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Columns {
    pub columns: Vec<Column>,
    /// 看着有竖排字、却没认出来。
    pub missed: bool,
    /// 转正以后的图的宽高（像素），只用来算斜度和距离。
    pub size: (f64, f64),
}

/// 这台机器、这次编译认不认得了竖排：要 macOS 26，编的时候要开 `documents`、有 swiftc。
pub fn available() -> bool {
    #[cfg(all(target_os = "macos", feature = "documents"))]
    {
        crate::sys::documents::available()
    }
    #[cfg(not(all(target_os = "macos", feature = "documents")))]
    {
        false
    }
}

/// 找字、认竖排要用的系统识别。
#[cfg(any(target_os = "macos", test))]
pub(super) trait Eyes {
    /// 成行的字在哪，只找框；`down` 找竖着的列，否则找横着的行。
    fn strips(&mut self, gray: &Gray<'_>, down: bool) -> Result<Vec<spot::Strip>, Error>;
    /// 文档识别，横竖都交回。认不了竖排的系统上是 None。
    fn documents(&mut self, gray: &Gray<'_>) -> Option<Result<Vec<spot::Found>, Error>>;
}

#[cfg(target_os = "macos")]
pub(super) struct System<'a> {
    pub options: &'a Options,
    pub cancel: &'a Cancel,
}

#[cfg(all(target_os = "macos", feature = "documents"))]
impl Eyes for System<'_> {
    fn strips(&mut self, gray: &Gray<'_>, down: bool) -> Result<Vec<spot::Strip>, Error> {
        crate::sys::documents::strips(gray, down, self.cancel)
    }

    fn documents(&mut self, gray: &Gray<'_>) -> Option<Result<Vec<spot::Found>, Error>> {
        available().then(|| crate::sys::documents::recognize(gray, self.options, self.cancel))
    }
}

/// 没开 `documents`：什么都找不到，结果和只认横排一样。
#[cfg(all(target_os = "macos", not(feature = "documents")))]
impl Eyes for System<'_> {
    fn strips(&mut self, _: &Gray<'_>, _: bool) -> Result<Vec<spot::Strip>, Error> {
        let _ = (self.options, self.cancel);
        Ok(Vec::new())
    }

    fn documents(&mut self, _: &Gray<'_>) -> Option<Result<Vec<spot::Found>, Error>> {
        None
    }
}

/// 把竖排的列成块插进已排好的横排文字。横排各行的文字和先后不变。
pub fn place(text: String, lines: Vec<(Range<usize>, Line)>, found: Columns) -> Placed {
    let size = found.size;
    let blocks = blocks(found.columns, size);
    let mut at: Vec<usize> = blocks
        .iter()
        .map(|block| {
            let mut at = before(&lines, block.bounds, size);
            // 横排同一行里的几段不拆开。
            while at > 0 && at < lines.len() {
                let between = &text[lines[at - 1].0.end..lines[at].0.start];
                if between.contains('\n') {
                    break;
                }
                at -= 1;
            }
            at
        })
        .collect();
    // 竖排各块从右到左：前一块不落到后一块后面，除非中间隔着和它左右并排的横排行。
    for i in (0..at.len().saturating_sub(1)).rev() {
        let next = at[i + 1];
        if next < at[i]
            && lines[next..at[i]]
                .iter()
                .all(|(_, line)| mid_y(line.place) < blocks[i].bounds.y)
        {
            at[i] = next;
        }
    }
    let mut out = Placed {
        text: String::new(),
        lines: Vec::new(),
        vertical: BTreeSet::new(),
    };
    let mut blocks: Vec<_> = blocks.into_iter().map(Some).collect();
    let mut end = 0;
    let mut lines = lines.into_iter();
    for i in 0..=lines.len() {
        let mut inserted = false;
        for (_, block) in at.iter().zip(&mut blocks).filter(|(at, _)| **at == i) {
            let block = block.take().expect("每块只插一次");
            if !out.text.is_empty() {
                out.text.push_str("\n\n");
            }
            let offset = out.text.len();
            out.text.push_str(&block.text);
            for (range, column) in block.columns {
                out.vertical.insert(out.lines.len());
                out.lines
                    .push((offset + range.start..offset + range.end, column.line));
            }
            inserted = true;
        }
        let Some((range, line)) = lines.next() else {
            break;
        };
        if inserted {
            out.text.push_str("\n\n");
        } else {
            out.text.push_str(&text[end..range.start]);
        }
        let start = out.text.len();
        out.text.push_str(&text[range.clone()]);
        end = range.end;
        out.lines.push((start..out.text.len(), line));
    }
    out
}

struct Block {
    text: String,
    columns: Vec<(Range<usize>, Column)>,
    bounds: Bounds,
}

fn mid_y(b: Bounds) -> f64 {
    b.y + b.height / 2.0
}

/// 竖排各列的先后：把页面放倒（右边朝上、上边朝左），一列就成了一行，再用横排的切块规则，
/// 上下分栏、标题和正文之间的空白都照样认。放倒之前按多数列的斜度扶正。
fn blocks(columns: Vec<Column>, (w, h): (f64, f64)) -> Vec<Block> {
    let lean = |c: &Column| {
        let [start, end] = c.stem.axis;
        ((end.0 - start.0) * w) / ((start.1 - end.1) * h)
    };
    // 斜度的中位数，长的列说了算。
    let mut leans: Vec<(f64, f64)> = columns
        .iter()
        .map(|c| (lean(c), c.line.place.height))
        .collect();
    leans.sort_by(|a, b| a.0.total_cmp(&b.0));
    let half = leans.iter().map(|l| l.1).sum::<f64>() / 2.0;
    let mut sum = 0.0;
    let lean = leans
        .iter()
        .find(|l| {
            sum += l.1;
            sum >= half
        })
        .map_or(0.0, |l| l.0);
    let laid = |c: &Column| {
        let [start, end] = c.stem.axis;
        let upright = |(x, y): (f64, f64)| x + lean * (y - 0.5) * h / w;
        let x = (upright(start) + upright(end)) / 2.0;
        Bounds {
            x: 1.0 - start.1,
            y: x - c.stem.thickness / 2.0,
            width: start.1 - end.1,
            height: c.stem.thickness,
        }
    };
    let (text, ordered) =
        order::assemble_with_layout(columns, laid, |c| &c.line.text, order::Layout::Image);
    let mut out: Vec<Block> = Vec::new();
    let mut end = 0;
    for column in ordered {
        let start = end
            + text[end..]
                .find(&column.line.text)
                .expect("各列已按顺序写入");
        let gap = &text[end..start];
        end = start + column.line.text.len();
        let b = column.line.place;
        match out.last_mut().filter(|_| !gap.contains("\n\n")) {
            Some(block) => {
                block.text.push_str(gap);
                let at = block.text.len();
                block.text.push_str(&column.line.text);
                block.columns.push((at..block.text.len(), column));
                let a = block.bounds;
                let (x, y) = (a.x.min(b.x), a.y.min(b.y));
                block.bounds = Bounds {
                    x,
                    y,
                    width: (a.x + a.width).max(b.x + b.width) - x,
                    height: (a.y + a.height).max(b.y + b.height) - y,
                };
            }
            None => out.push(Block {
                text: column.line.text.clone(),
                columns: vec![(0..column.line.text.len(), column)],
                bounds: b,
            }),
        }
    }
    out
}

/// 行离竖排块不到几倍行高算挨着。
const NEAR: f64 = 2.0;

/// 这一块插在第几行横排之前：不在它上方的行里，离它最近的那几行的第一行。页眉在它前面、页码在它后面，
/// 正文旁边的竖排标题在那段正文前面；隔得远的左边一栏（左边那页）整栏在它前面。
fn before(lines: &[(Range<usize>, Line)], block: Bounds, (w, h): (f64, f64)) -> usize {
    let top = block.y + block.height;
    let on_left = |b: Bounds| (block.x - b.x - b.width) * w > b.height * h * NEAR;
    let left_column = lines
        .iter()
        .map(|(_, line)| line.place)
        .any(|b| on_left(b) && (block.y..top).contains(&mid_y(b)));
    let after: Vec<(usize, f64, f64)> = lines
        .iter()
        .enumerate()
        .map(|(i, (_, line))| (i, line.place))
        .filter(|&(_, b)| mid_y(b) < top && !(left_column && on_left(b)))
        .map(|(i, b)| {
            let x = (block.x - b.x - b.width).max(b.x - block.x - block.width);
            let y = (block.y - b.y - b.height).max(b.y - top);
            let gap = (x.max(0.0) * w).hypot(y.max(0.0) * h);
            (i, gap, b.height * h)
        })
        .collect();
    let nearest = after.iter().map(|l| l.1).fold(f64::INFINITY, f64::min);
    after
        .iter()
        .find(|(_, gap, height)| *gap <= nearest + height)
        .map_or(lines.len(), |l| l.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vision::around;

    const SIZE: (f64, f64) = (1000.0, 1500.0);

    /// 一列：上端中点、长、宽（像素，左上原点），`lean` 是每往下一像素往右偏多少。
    fn column(text: &str, x: f64, y: f64, long: f64, wide: f64, lean: f64) -> Column {
        let end = x + long * lean;
        let n = text.chars().count() as f64;
        let at = |x: f64, y: f64| (x / SIZE.0, 1.0 - y / SIZE.1);
        let quad = [
            at(x + wide / 2.0, y),
            at(end + wide / 2.0, y + long),
            at(end - wide / 2.0, y + long),
            at(x - wide / 2.0, y),
        ];
        let line = Line {
            text: text.into(),
            confidence: 1.0,
            bounds: around(quad),
            spans: (0..n as usize)
                .map(|i| (i as f64 / n, (i as f64 + 1.0) / n))
                .collect(),
            place: around(quad),
            quad: Some(quad),
        };
        Column::new(line, quad)
    }

    /// 排好的横排行：框是左上原点的像素。
    fn rows(rows: &[(&str, f64, f64, f64, f64)]) -> (String, Vec<(Range<usize>, Line)>) {
        let mut text = String::new();
        let mut lines = Vec::new();
        for &(line, x, y, w, h) in rows {
            if !text.is_empty() {
                text.push('\n');
            }
            let start = text.len();
            text.push_str(line);
            let bounds = Bounds {
                x: x / SIZE.0,
                y: 1.0 - (y + h) / SIZE.1,
                width: w / SIZE.0,
                height: h / SIZE.1,
            };
            let line = Line {
                text: line.into(),
                confidence: 1.0,
                bounds,
                spans: Vec::new(),
                place: bounds,
                quad: None,
            };
            lines.push((start..text.len(), line));
        }
        (text, lines)
    }

    fn found(columns: Vec<Column>) -> Columns {
        Columns {
            columns,
            missed: false,
            size: SIZE,
        }
    }

    fn placed(horizontal: &[(&str, f64, f64, f64, f64)], columns: Vec<Column>) -> Placed {
        let (text, lines) = rows(horizontal);
        let placed = place(text, lines, found(columns));
        for (range, line) in &placed.lines {
            assert_eq!(&placed.text[range.clone()], line.text);
        }
        placed
    }

    #[test]
    fn columns_go_right_to_left_between_header_and_page_number() {
        let columns = (0..5)
            .map(|i| {
                column(
                    &format!("第{i}列"),
                    300.0 + f64::from(i) * 60.0,
                    200.0,
                    1000.0,
                    40.0,
                    0.0,
                )
            })
            .collect();
        let out = placed(
            &[
                ("页眉", 100.0, 60.0, 200.0, 30.0),
                ("15", 150.0, 1400.0, 40.0, 30.0),
            ],
            columns,
        );
        assert_eq!(out.text, "页眉\n\n第4列\n第3列\n第2列\n第1列\n第0列\n\n15");
        assert_eq!(
            out.vertical.iter().copied().collect::<Vec<_>>(),
            [1, 2, 3, 4, 5]
        );
    }

    #[test]
    fn leaning_columns_keep_their_order_when_lengths_differ() {
        // 每列往下 1000 像素往左偏 150，列距只有 50：短列的中点落在邻列右边。
        let columns = vec![
            column("第三列", 600.0, 200.0, 1000.0, 36.0, -0.15),
            column("第二列短", 650.0, 200.0, 200.0, 36.0, -0.15),
            column("第一列", 700.0, 200.0, 1000.0, 36.0, -0.15),
        ];
        assert_eq!(placed(&[], columns).text, "第一列\n第二列短\n第三列");
    }

    #[test]
    fn upper_tier_comes_before_the_lower_one() {
        let mut columns = Vec::new();
        for (tier, y) in [("下", 800.0), ("上", 200.0)] {
            for i in 0..4 {
                let x = 700.0 - f64::from(i) * 60.0;
                columns.push(column(&format!("{tier}{i}"), x, y, 500.0, 40.0, 0.0));
            }
        }
        assert_eq!(
            placed(&[], columns).text,
            "上0\n上1\n上2\n上3\n\n下0\n下1\n下2\n下3"
        );
    }

    #[test]
    fn heading_stays_before_the_body_whichever_footer_is_near() {
        let mut columns: Vec<_> = (0..4)
            .map(|i| {
                column(
                    &format!("正文{i}"),
                    500.0 - f64::from(i) * 60.0,
                    200.0,
                    1000.0,
                    40.0,
                    0.0,
                )
            })
            .collect();
        columns.push(column("标题", 850.0, 300.0, 400.0, 60.0, 0.0));
        let out = placed(
            &[
                ("15", 300.0, 1300.0, 40.0, 30.0),
                ("水印", 850.0, 1400.0, 100.0, 30.0),
            ],
            columns,
        );
        assert_eq!(out.text, "标题\n\n正文0\n正文1\n正文2\n正文3\n\n15\n水印");
    }

    #[test]
    fn a_vertical_heading_goes_before_the_text_beside_it() {
        // 左右两栏横排，竖排标题贴着右栏左边。
        let left = (0..4).map(|i| ("左", 50.0, 200.0 + f64::from(i) * 50.0, 350.0, 30.0));
        let right = (0..4).map(|i| ("右", 600.0, 200.0 + f64::from(i) * 50.0, 350.0, 30.0));
        let lines: Vec<_> = left.chain(right).collect();
        let out = placed(&lines, vec![column("标题", 570.0, 190.0, 150.0, 30.0, 0.0)]);
        assert_eq!(out.text, "左\n左\n左\n左\n\n标题\n\n右\n右\n右\n右");
        assert_eq!(out.vertical.iter().copied().collect::<Vec<_>>(), [4]);
    }

    #[test]
    fn a_vertical_heading_on_the_right_page_follows_the_left_page() {
        let mut lines: Vec<_> = (0..8)
            .map(|i| ("左页", 50.0, 200.0 + f64::from(i) * 100.0, 350.0, 30.0))
            .collect();
        lines.push(("水印", 850.0, 1400.0, 100.0, 30.0));
        let out = placed(&lines, vec![column("标题", 700.0, 300.0, 200.0, 30.0, 0.0)]);
        assert_eq!(out.vertical.iter().copied().collect::<Vec<_>>(), [8]);
        assert!(out.text.ends_with("左页\n\n标题\n\n水印"), "{}", out.text);
    }

    #[test]
    fn nothing_to_add_changes_nothing() {
        let (text, lines) = rows(&[("甲", 0.0, 0.0, 9.0, 9.0), ("乙", 0.0, 90.0, 9.0, 9.0)]);
        let out = place(text.clone(), lines.clone(), found(Vec::new()));
        assert_eq!((out.text, out.lines), (text, lines));
        assert!(out.vertical.is_empty());
    }

    #[test]
    fn part_of_a_leaning_column_is_a_small_box() {
        let c = column("一二三四五六七八九十", 500.0, 100.0, 1000.0, 40.0, 0.1);
        // 第 6 个字：高 600–700，中轴线在那里是 550–560。
        let b = c.line.part(15..18);
        let near = |a: f64, b: f64| (a - b).abs() < 1e-9;
        assert!(near(b.x, 0.53) && near(b.width, 0.05), "{b:?}");
        assert!(near(1.0 - b.y - b.height, 600.0 / 1500.0) && near(b.height, 100.0 / 1500.0));
        let mut plain = c.line.clone();
        plain.spans.clear();
        assert_eq!(plain.part(0..3), plain.bounds);
    }
}
