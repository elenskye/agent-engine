//! 用假的识别测：系统漏字、认错、切块时，结果里有没有照实说。

use super::*;
use crate::vision::{Page, order};

const WIDTH: usize = 640;
const HEIGHT: usize = 200;

/// 画一块黑，充当字。
struct Canvas(Vec<u8>);

impl Canvas {
    fn new() -> Self {
        Self(vec![255; WIDTH * HEIGHT])
    }

    fn fill(&mut self, x: usize, y: usize, w: usize, h: usize) {
        for row in y..y + h {
            self.0[row * WIDTH + x..][..w].fill(0);
        }
    }

    fn gray(&self) -> Gray<'_> {
        Gray {
            width: WIDTH as u32,
            height: HEIGHT as u32,
            stride: WIDTH,
            pixels: &self.0,
        }
    }
}

fn bounds(x: f64, y: f64, w: f64, h: f64) -> Bounds {
    let (width, height) = (WIDTH as f64, HEIGHT as f64);
    Bounds {
        x: x / width,
        y: 1.0 - (y + h) / height,
        width: w / width,
        height: h / height,
    }
}

/// 一行 20 高、每个字 10 宽的字。
fn line(text: &str, x: f64, y: f64) -> Line {
    let count = text.chars().count();
    let place = bounds(x, y, count as f64 * 10.0, 20.0);
    Line {
        text: text.into(),
        confidence: 1.0,
        bounds: place,
        spans: (0..count)
            .map(|i| (i as f64 / count as f64, (i + 1) as f64 / count as f64))
            .collect(),
        place,
        quad: None,
    }
}

fn page(lines: Vec<Line>) -> Page {
    Page {
        lines,
        turned: 0.0,
        mirrored: false,
        layout: order::Layout::Image,
        columns: documents::Columns::default(),
    }
}

/// 两行两列，每格 200×40，从 (100, 50) 起。
fn cells(texts: [&str; 4]) -> Vec<Found> {
    texts
        .iter()
        .enumerate()
        .map(|(i, text)| {
            let (row, col) = (i / 2, i % 2);
            let b = bounds(
                100.0 + 200.0 * col as f64,
                50.0 + 40.0 * row as f64,
                200.0,
                40.0,
            );
            let (right, top) = (b.x + b.width, b.y + b.height);
            Found {
                table: 0,
                rows: row..row + 1,
                cols: col..col + 1,
                text: (*text).into(),
                confidence: 1.0,
                corners: [(b.x, top), (right, top), (right, b.y), (b.x, b.y)],
            }
        })
        .collect()
}

/// 整张看交回 `cells`，裁出来看什么也没有；拼图里每段都认成 `again`。
struct Fake {
    cells: Vec<Found>,
    again: &'static str,
    sheets: usize,
}

impl Fake {
    fn new(texts: [&str; 4]) -> Self {
        Self {
            cells: cells(texts),
            again: "",
            sheets: 0,
        }
    }
}

impl Eyes for Fake {
    fn tables(&mut self, gray: &Gray<'_>) -> Result<Vec<Found>, Error> {
        let whole = gray.width as usize == WIDTH && gray.height as usize == HEIGHT;
        Ok(if whole {
            self.cells.clone()
        } else {
            Vec::new()
        })
    }

    fn lines(&mut self, gray: &Gray<'_>) -> Result<Vec<Line>, Error> {
        self.sheets += 1;
        // 拼图只有一段时，一行就占满整张。
        let mut line = line(self.again, 0.0, 0.0);
        line.bounds = Bounds {
            x: 0.05,
            y: 0.3,
            width: 0.6,
            height: 0.3,
        };
        assert!(gray.pixels.contains(&0));
        Ok(vec![line])
    }
}

fn read(canvas: &Canvas, lines: Vec<Line>, eyes: &mut Fake) -> Table {
    let mut found = find(&canvas.gray(), &page(lines), eyes, &Cancel::new()).unwrap();
    assert_eq!(found.len(), 1);
    found.remove(0)
}

fn texts(table: &Table) -> Vec<(&str, bool)> {
    let cells = table.cells.iter();
    cells.map(|c| (c.text.as_str(), c.doubtful)).collect()
}

#[test]
fn ordinary_text_wins_and_differences_are_marked() {
    // 文档识别丢了小数点、漏了一格、多认了一格。
    let lines = vec![
        line("name", 110.0, 60.0),
        line("0.97", 310.0, 60.0),
        line("age", 110.0, 100.0),
    ];
    let mut eyes = Fake::new(["name", "097", "", "5"]);
    let table = read(&Canvas::new(), lines, &mut eyes);
    assert_eq!(
        texts(&table),
        [("name", false), ("0.97", true), ("age", false), ("5", true)]
    );
    assert_eq!(table.cells[1].other.as_deref(), Some("097"));
    assert_eq!(table.cells[3].other, None);
    assert_eq!(table.lines, [0, 1, 2]);
    assert_eq!(
        table.markdown(),
        "| name | 0.97 ? |\n| --- | --- |\n| age | 5 ? |\n"
    );
}

#[test]
fn one_line_across_two_cells_is_split_where_the_cells_meet() {
    // 普通识别把一整行认成一行，中间空得很开。
    let row = spread(&[("name", 110.0), ("0.97", 310.0)], 60.0);
    let mut eyes = Fake::new(["name", "0.97", "", ""]);
    let table = read(&Canvas::new(), vec![row], &mut eyes);
    assert_eq!(texts(&table)[..2], [("name", false), ("0.97", false)]);
}

#[test]
fn text_in_the_frame_but_in_no_cell_is_reported() {
    let mut eyes = Fake::new(["a1", "b1", "a2", "b2"]);
    // 右下那格系统没给，格子里的字没处放。
    eyes.cells.pop();
    eyes.cells[1].rows = 0..1;
    let lines = vec![
        line("a1", 110.0, 60.0),
        line("b1", 310.0, 60.0),
        line("a2", 110.0, 100.0),
        line("lost words", 350.0, 105.0),
        line("outside", 110.0, 5.0),
    ];
    let table = read(&Canvas::new(), lines, &mut eyes);
    assert_eq!(table.missed, ["lost words"]);
    // 表外的行不算进来；漏下的算，字已经列在 missed 里。
    assert_eq!(table.lines, [0, 1, 2, 3]);
}

#[test]
fn a_sentence_spread_over_cells_goes_back_to_one() {
    let lines = vec![
        line("name", 110.0, 60.0),
        spread(&[("see", 250.0), ("the", 330.0), ("notes", 400.0)], 100.0),
    ];
    let mut eyes = Fake::new(["name", "", "", "see the notes"]);
    let table = read(&Canvas::new(), lines, &mut eyes);
    assert_eq!(texts(&table)[2..], [("", false), ("see the notes", false)]);
}

/// 从 `x` 起一词一词摆的一行，词的左边在 `at`。
fn spread(words: &[(&str, f64)], y: f64) -> Line {
    let text = words.iter().map(|w| w.0).collect::<Vec<_>>().join(" ");
    let start = words[0].1;
    let mut spans = Vec::new();
    let mut end = start;
    for (word, x) in words {
        if !spans.is_empty() {
            spans.push((end, *x));
        }
        for i in 0..word.chars().count() {
            end = x + 10.0 * (i + 1) as f64;
            spans.push((end - 10.0, end));
        }
    }
    let mut line = line(&text, start, y);
    line.bounds = bounds(start, y, end - start, 20.0);
    line.spans = spans
        .into_iter()
        .map(|(a, b)| ((a - start) / (end - start), (b - start) / (end - start)))
        .collect();
    line
}

#[test]
fn a_sentence_sticking_out_stays_whole_and_a_side_note_stays_out() {
    // 表的右边在 500。一句话写出了边，整句留在格子里；隔开一大截的是旁边的字。
    let lines = vec![
        line("a1", 110.0, 60.0),
        spread(&[("to", 440.0), ("your", 470.0), ("rights", 520.0)], 60.0),
        spread(&[("b2", 440.0), ("aside", 560.0)], 100.0),
    ];
    let mut eyes = Fake::new(["a1", "to your", "", "b2"]);
    let table = read(&Canvas::new(), lines, &mut eyes);
    assert_eq!(table.cells[1].text, "to your rights");
    assert!(table.cells[1].doubtful);
    assert_eq!(table.cells[3].text, "b2");
    // 旁边有字的那行不算整行进了表，调用方照旧单列。
    assert_eq!(table.lines, [0, 1]);
    assert_eq!(table.missed, [""; 0]);
}

#[test]
fn unread_ink_is_read_again_or_marked() {
    let lines = || {
        vec![
            line("12", 110.0, 60.0),
            line("7.5", 310.0, 60.0),
            line("age", 110.0, 100.0),
        ]
    };
    let mut canvas = Canvas::new();
    // 认得的「12」、谁也没认出来的一块墨，还有框线。
    canvas.fill(110, 63, 8, 14);
    canvas.fill(121, 63, 8, 14);
    canvas.fill(400, 103, 8, 14);
    for y in [50, 90, 129] {
        canvas.fill(100, y, 400, 1);
    }
    for x in [100, 300, 499] {
        for y in 50..130 {
            canvas.fill(x, y, 1, 1);
        }
    }
    let mut eyes = Fake::new(["12", "7.5", "age", ""]);
    eyes.again = "12012";
    let table = read(&canvas, lines(), &mut eyes);
    assert_eq!(eyes.sheets, 1);
    assert_eq!(table.cells[3].text, "0", "{}", table.markdown());
    assert!(!table.cells[3].unread);

    // 夹着也认不出：照实标出来。
    let mut eyes = Fake::new(["12", "7.5", "age", ""]);
    eyes.again = "12";
    let table = read(&canvas, lines(), &mut eyes);
    assert!(table.cells[3].unread);
    assert!(table.markdown().ends_with("| age | [没认出] |\n"));
    assert_eq!(table.cells.iter().filter(|c| c.unread).count(), 1);

    // 都认出来的不再认一遍。
    let mut all = lines();
    all.push(line("0", 398.0, 100.0));
    let mut eyes = Fake::new(["12", "7.5", "age", ""]);
    let table = read(&canvas, all, &mut eyes);
    assert_eq!((eyes.sheets, table.cells[3].text.as_str()), (0, "0"));
}

#[test]
fn markdown_keeps_merged_cells_and_escapes_bars() {
    let cell = |rows: Range<usize>, cols: Range<usize>, text: &str| Cell {
        rows,
        cols,
        text: text.into(),
        confidence: 1.0,
        bounds: bounds(0.0, 0.0, 1.0, 1.0),
        doubtful: false,
        other: None,
        unread: false,
    };
    let table = Table {
        rows: 2,
        cols: 3,
        bounds: bounds(0.0, 0.0, 1.0, 1.0),
        cells: vec![
            cell(0..2, 0..1, "a|b"),
            cell(0..1, 1..3, "two\nlines"),
            cell(1..2, 1..2, "c"),
            cell(1..2, 2..3, ""),
        ],
        missed: Vec::new(),
        lines: Vec::new(),
    };
    assert_eq!(
        table.markdown(),
        "| a\\|b | two<br>lines | 〃 |\n| --- | --- | --- |\n| 〃 | c |  |\n"
    );
}

#[test]
fn cancelling_stops_before_the_next_pass() {
    let cancel = Cancel::new();
    cancel.cancel();
    let mut eyes = Fake::new(["a", "b", "c", "d"]);
    let canvas = Canvas::new();
    let found = find(&canvas.gray(), &page(Vec::new()), &mut eyes, &cancel);
    assert_eq!(found, Err(Error::Cancelled));
}
