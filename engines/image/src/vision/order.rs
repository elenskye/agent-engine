//! 把 Vision 交回的行排成阅读顺序。
//!
//! 递归切块（XY-cut）：一块里先找竖直栏缝，有就分成「通栏标题、左边、右边、页脚」四块；没有就在最宽的
//! 横向空白处上下分开；两样都没有就是一块正文，从上到下、同一行从左到右。多栏靠递归一层层分开。
//! 坐标用 Vision 的归一化坐标（0–1，左下原点）。

use super::Bounds;

/// 行框左右各放宽这么多再找栏缝（页宽的比例）。
const HALF_GAP: f64 = 0.004;
/// 宽度至少这么多的行才算正文行（页宽的比例）；表格里的短格子不算，不会被当成分栏。
const BODY_WIDTH: f64 = 0.12;
/// 栏缝两边各至少要有这么多行正文，才算分栏。
const BODY_LINES: usize = 3;

/// 阅读顺序的分栏规则。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Layout {
    #[default]
    Pdf,
    Image,
}

/// 用归一化框排列带任意载荷的行，同时拼出文字（PDF 规则）。
pub fn assemble<T>(
    lines: Vec<T>,
    bounds: impl Fn(&T) -> Bounds,
    line_text: impl Fn(&T) -> &str,
) -> (String, Vec<T>) {
    assemble_with_layout(lines, bounds, line_text, Layout::Pdf)
}

/// 图片可要求分栏两侧多数行真正并排，避免把聊天气泡分成两栏。
pub fn assemble_with_layout<T>(
    lines: Vec<T>,
    bounds: impl Fn(&T) -> Bounds,
    line_text: impl Fn(&T) -> &str,
    layout: Layout,
) -> (String, Vec<T>) {
    let mut blocks = Vec::new();
    cut(lines, &mut blocks, &bounds, layout);

    let mut text = String::new();
    let mut ordered = Vec::new();
    for block in blocks {
        if !text.is_empty() {
            text.push_str("\n\n");
        }
        let rows = rows(block, &bounds, layout);
        write_rows(&rows, &mut text, &bounds, &line_text);
        ordered.extend(rows.into_iter().flatten());
    }
    (text, ordered)
}

/// 递归切块，按阅读顺序把块放进 `out`。
fn cut<T>(lines: Vec<T>, out: &mut Vec<Vec<T>>, bounds: &impl Fn(&T) -> Bounds, layout: Layout) {
    if lines.len() < 2 {
        if !lines.is_empty() {
            out.push(lines);
        }
        return;
    }
    if let Some(split) = gutter(&lines, bounds, layout) {
        let mut parts: [Vec<T>; 4] = Default::default();
        for item in lines {
            let b = bounds(&item);
            let y = mid_y(b);
            let part = if y >= split.header {
                0
            } else if y <= split.footer {
                3
            } else if b.x + b.width / 2.0 < split.x {
                1
            } else {
                2
            };
            parts[part].push(item);
        }
        for part in parts {
            cut(part, out, bounds, layout);
        }
    } else if let Some(y) = widest_row_gap(&lines, bounds) {
        let (upper, lower) = lines.into_iter().partition(|item| mid_y(bounds(item)) > y);
        cut(upper, out, bounds, layout);
        cut(lower, out, bounds, layout);
    } else {
        out.push(lines);
    }
}

/// 分栏：栏缝的位置，以及栏上面的通栏部分（中线不低于 `header`）和栏下面的通栏部分（中线不高于 `footer`）。
struct Split {
    x: f64,
    header: f64,
    footer: f64,
}

/// 找竖直栏缝：两边都有几行正文、上下有重叠（并排，而不是一上一下）；跨过栏缝的行只能在并排区域的上面
/// （通栏标题）或下面（页脚）。有几条时取最靠中间的，多栏靠递归一层层分开。
fn gutter<T>(lines: &[T], bounds: &impl Fn(&T) -> Bounds, layout: Layout) -> Option<Split> {
    let left_edge = lines
        .iter()
        .map(bounds)
        .map(|b| b.x)
        .fold(f64::INFINITY, f64::min);
    let right_edge = lines
        .iter()
        .map(bounds)
        .map(|b| b.x + b.width)
        .fold(f64::NEG_INFINITY, f64::max);
    let center = (left_edge + right_edge) / 2.0;
    let mut candidates: Vec<f64> = lines
        .iter()
        .map(bounds)
        .flat_map(|b| [b.x - HALF_GAP, b.x + b.width + HALF_GAP])
        .filter(|&x| left_edge < x && x < right_edge)
        .collect();
    candidates.sort_by(|a, b| (a - center).abs().total_cmp(&(b - center).abs()));
    candidates
        .into_iter()
        .find_map(|x| split_at(lines, x, bounds, layout))
}

fn split_at<T>(
    lines: &[T],
    x: f64,
    bounds: &impl Fn(&T) -> Bounds,
    layout: Layout,
) -> Option<Split> {
    let crosses = |b: &Bounds| b.x - HALF_GAP < x && x < b.x + b.width + HALF_GAP;
    let side = |left: bool| {
        let (mut count, mut low, mut high) = (0, f64::INFINITY, f64::NEG_INFINITY);
        for b in lines.iter().map(bounds) {
            if b.width >= BODY_WIDTH && !crosses(&b) && (b.x < x) == left {
                count += 1;
                low = low.min(mid_y(b));
                high = high.max(mid_y(b));
            }
        }
        (count, low, high)
    };
    let (left, right) = (side(true), side(false));
    let (bottom, top) = (left.1.max(right.1), left.2.min(right.2));
    if left.0 < BODY_LINES || right.0 < BODY_LINES || bottom >= top {
        return None;
    }
    let (mut header, mut footer) = (f64::INFINITY, f64::NEG_INFINITY);
    for b in lines.iter().map(bounds).filter(crosses) {
        let y = mid_y(b);
        if y > top {
            header = header.min(y);
        } else if y < bottom {
            footer = footer.max(y);
        } else {
            return None;
        }
    }
    if layout == Layout::Image {
        // 仅统计分栏区域的正文行，两侧各自至少一半行有真正并排的对侧行。
        let (left, right): (Vec<_>, Vec<_>) = lines
            .iter()
            .map(bounds)
            .filter(|b| {
                b.width >= BODY_WIDTH && !crosses(b) && mid_y(*b) < header && mid_y(*b) > footer
            })
            .partition(|b| b.x < x);
        let paired = |a: &[Bounds], b: &[Bounds]| {
            a.iter()
                .filter(|a| {
                    b.iter()
                        .any(|b| (mid_y(**a) - mid_y(*b)).abs() <= a.height.min(b.height))
                })
                .count()
                * 2
                >= a.len()
        };
        if !paired(&left, &right) || !paired(&right, &left) {
            return None;
        }
    }
    Some(Split { x, header, footer })
}

/// 最宽的横向空白（没有任何行占着的一段高度）的中线。只认比一行字高还宽的空白（标题和正文、段落和段落之间），
/// 普通行距不算——和 `write_rows` 空一行的规则一致，所以切不切这一刀不改变单栏的输出。
fn widest_row_gap<T>(lines: &[T], bounds: &impl Fn(&T) -> Bounds) -> Option<f64> {
    let mut heights: Vec<f64> = lines.iter().map(bounds).map(|b| b.height).collect();
    heights.sort_by(f64::total_cmp);
    let line_height = heights[heights.len() / 2];
    let mut spans: Vec<(f64, f64)> = lines
        .iter()
        .map(bounds)
        .map(|b| (b.y, b.y + b.height))
        .collect();
    spans.sort_by(|a, b| b.1.total_cmp(&a.1));
    let mut best: Option<(f64, f64)> = None;
    let mut floor = spans[0].0;
    for &(bottom, top) in &spans[1..] {
        let gap = floor - top;
        if gap > line_height && best.is_none_or(|(width, _)| gap > width) {
            best = Some((gap, (floor + top) / 2.0));
        }
        floor = floor.min(bottom);
    }
    best.map(|(_, y)| y)
}

/// 一块正文从上到下分行（框的高度重叠一半以上算同一行，表格的一行格子会接在一起），行内从左到右。
/// 图片可能拍歪了：几列格子一路低下去，只比高度会把好几行串成一行，所以左右有重叠的两项不算同一行，
/// 高度只和左右离得最近的那项比。
fn rows<T>(mut block: Vec<T>, bounds: &impl Fn(&T) -> Bounds, layout: Layout) -> Vec<Vec<T>> {
    block.sort_by(|a, b| mid_y(bounds(b)).total_cmp(&mid_y(bounds(a))));
    let mut rows: Vec<Vec<T>> = Vec::new();
    for item in block {
        let b = bounds(&item);
        // 和这一行差多高；不是同一行的没有。
        let distance = |a: Bounds| {
            let height = a.height.min(b.height);
            let d = (mid_y(a) - mid_y(b)).abs();
            // 图片里大小字常底边对齐（价格的「¥」和数字）。
            let level = layout == Layout::Image && (a.y - b.y).abs() <= height * 0.25;
            (d <= height * 0.5 || level).then_some(d)
        };
        let row = match layout {
            Layout::Pdf => rows
                .last_mut()
                .filter(|row| row.last().is_some_and(|a| distance(bounds(a)).is_some())),
            Layout::Image => rows
                .iter_mut()
                .filter_map(|row| {
                    let mut nearest = (f64::INFINITY, None);
                    for a in row.iter().map(bounds) {
                        let gap = a.x.max(b.x) - (a.x + a.width).min(b.x + b.width);
                        if -gap > a.width.min(b.width) * 0.5 {
                            return None;
                        }
                        if gap < nearest.0 {
                            nearest = (gap, distance(a));
                        }
                    }
                    nearest.1.map(|d| (d, row))
                })
                .min_by(|a, b| a.0.total_cmp(&b.0))
                .map(|(_, row)| row),
        };
        match row {
            Some(row) => row.push(item),
            None => rows.push(vec![item]),
        }
    }
    for row in &mut rows {
        row.sort_by(|a, b| bounds(a).x.total_cmp(&bounds(b).x));
    }
    if layout == Layout::Image {
        let middle = |row: &Vec<T>| {
            row.iter().map(|item| mid_y(bounds(item))).sum::<f64>() / row.len() as f64
        };
        rows.sort_by(|a, b| middle(b).total_cmp(&middle(a)));
    }
    rows
}

/// 写出分好的行；行距明显变大（段落、表格和正文之间）时空一行。
fn write_rows<T>(
    rows: &[Vec<T>],
    text: &mut String,
    bounds: &impl Fn(&T) -> Bounds,
    line_text: &impl Fn(&T) -> &str,
) {
    let mut previous: Option<(f64, f64)> = None;
    let start = text.len();
    for row in rows {
        let top = row
            .iter()
            .map(bounds)
            .map(|b| b.y + b.height)
            .fold(f64::NEG_INFINITY, f64::max);
        let bottom = row
            .iter()
            .map(bounds)
            .map(|b| b.y)
            .fold(f64::INFINITY, f64::min);
        let height = top - bottom;
        if text.len() > start {
            if previous.is_some_and(|(y, h)| y - top <= height.max(h)) {
                text.push('\n');
            } else {
                text.push_str("\n\n");
            }
        }
        for (index, line) in row.iter().enumerate() {
            if index > 0 {
                text.push(' ');
            }
            text.push_str(line_text(line));
        }
        previous = Some((bottom, height));
    }
}

fn mid_y(bounds: Bounds) -> f64 {
    bounds.y + bounds.height * 0.5
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::vision::Line;

    #[test]
    fn orders_columns_between_spanning_blocks() {
        let input = vec![
            line("右三", 0.59, 0.60, 0.30),
            line("左一", 0.09, 0.83, 0.27),
            line("右一", 0.59, 0.83, 0.30),
            line("页脚", 0.49, 0.12, 0.12),
            line("左三", 0.09, 0.60, 0.27),
            line("右二", 0.59, 0.79, 0.30),
            line("左二", 0.09, 0.79, 0.27),
            line("标题", 0.09, 0.93, 0.75),
        ];
        let (text, lines) = assemble(input, |line| line.bounds, |line| &line.text);
        assert_eq!(
            text,
            "标题\n\n左一\n左二\n\n左三\n\n右一\n右二\n\n右三\n\n页脚"
        );
        assert_eq!(
            lines
                .iter()
                .map(|line| line.text.as_str())
                .collect::<Vec<_>>(),
            [
                "标题", "左一", "左二", "左三", "右一", "右二", "右三", "页脚"
            ]
        );
    }

    #[test]
    fn orders_four_columns_whose_lines_share_baselines() {
        // 四栏、每栏四行，各栏的行在同一高度上（杂志常见）：要一栏读完再读下一栏，不能横着串。
        let mut input = Vec::new();
        for (column, x) in [0.04, 0.28, 0.52, 0.76].into_iter().enumerate() {
            for row in 0..4 {
                let y = 0.80 - row as f64 * 0.03;
                input.push(line(&format!("{}{}", column + 1, row + 1), x, y, 0.20));
            }
        }
        input.push(line("通栏标题", 0.04, 0.92, 0.70));
        input.reverse();
        let text = assemble(input, |line| line.bounds, |line| &line.text).0;
        assert_eq!(
            text,
            "通栏标题\n\n11\n12\n13\n14\n\n21\n22\n23\n24\n\n31\n32\n33\n34\n\n41\n42\n43\n44"
        );
    }

    #[test]
    fn keeps_short_table_entries_in_rows() {
        let (text, _) = assemble(
            vec![
                line("30", 0.65, 0.72, 0.03),
                line("C", 0.20, 0.72, 0.03),
                line("10", 0.65, 0.799, 0.03),
                line("A", 0.20, 0.80, 0.03),
                line("20", 0.65, 0.76, 0.03),
                line("B", 0.20, 0.76, 0.03),
            ],
            |line| line.bounds,
            |line| &line.text,
        );
        assert_eq!(text, "A 10\nB 20\nC 30");
    }

    /// 拍歪的三列目录：右边的格子比左边低，低到快和下一行的左边一样高。
    #[test]
    fn tilted_table_rows_stay_in_order() {
        let mut input = Vec::new();
        for row in 0..6 {
            for (column, x) in [0.05, 0.35, 0.65].into_iter().enumerate() {
                let y = 0.80 - row as f64 * 0.024 - column as f64 * 0.009;
                input.push(line(&format!("{row}{column}"), x, y, 0.1));
            }
        }
        input.reverse();
        let (text, _) = assemble_with_layout(input, |l| l.bounds, |l| &l.text, Layout::Image);
        let expected: Vec<_> = (0..6).map(|r| format!("{r}0 {r}1 {r}2")).collect();
        assert_eq!(text, expected.join("\n"));
    }

    #[test]
    fn big_and_small_text_on_one_baseline_is_one_row() {
        let sized = |text: &str, x: f64, height: f64| {
            let mut l = line(text, x, 0.5, 0.1);
            l.bounds.y = 0.5;
            l.bounds.height = height;
            l
        };
        let input = vec![sized("99", 0.3, 0.1), sized("特价", 0.1, 0.02)];
        let (text, _) = assemble_with_layout(input, |l| l.bounds, |l| &l.text, Layout::Image);
        assert_eq!(text, "特价 99");
    }

    /// 双栏两边的行距不同、行互相错开，照样一栏读完再读下一栏。
    #[test]
    fn staggered_columns_are_still_columns() {
        let mut input = Vec::new();
        for row in 0..6 {
            let y = 0.80 - f64::from(row) * 0.03;
            input.push(line(&format!("左{row}"), 0.1, y, 0.35));
            input.push(line(&format!("右{row}"), 0.55, y - 0.015, 0.35));
        }
        let (_, lines) = assemble_with_layout(input, |l| l.bounds, |l| &l.text, Layout::Image);
        let texts: Vec<_> = lines.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(texts[..6], ["左0", "左1", "左2", "左3", "左4", "左5"]);
    }

    #[test]
    fn image_chat_bubbles_follow_vertical_order() {
        let input = || {
            vec![
                line("左一", 0.1, 0.90, 0.3),
                line("右一", 0.6, 0.80, 0.3),
                line("左二", 0.1, 0.70, 0.3),
                line("右二", 0.6, 0.60, 0.3),
                line("左三", 0.1, 0.50, 0.3),
                line("右三", 0.6, 0.40, 0.3),
            ]
        };
        let (_, ordered) = assemble_with_layout(input(), |l| l.bounds, |l| &l.text, Layout::Image);
        let texts: Vec<_> = ordered.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(texts, ["左一", "右一", "左二", "右二", "左三", "右三"]);
        let (_, ordered) = assemble(input(), |l| l.bounds, |l| &l.text);
        assert_eq!(
            ordered.iter().map(|l| l.text.as_str()).collect::<Vec<_>>(),
            ["左一", "左二", "左三", "右一", "右二", "右三"]
        );
    }

    fn line(text: &str, x: f64, y: f64, width: f64) -> Line {
        Line {
            text: text.into(),
            confidence: 1.0,
            bounds: Bounds {
                x,
                y,
                width,
                height: 0.025,
            },
            spans: Vec::new(),
        }
    }
}
