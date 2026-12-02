//! 量大表的时间和内存（`docs/decisions/0003`）：
//!
//! ```sh
//! cargo run --release --features samples --example excel_samples -- --big   # 先写出 samples/out/xlsx/big.xlsx
//! /usr/bin/time -l target/release/examples/measure samples/out/xlsx/big.xlsx head
//! ```
//!
//! 第二个参数是做什么：`open`（只打开）、`head`（读前 200 行）、`tail`（读最后 200 行）、`where`（按条件查整张表）、
//! `outline`、`grid`（整张表的文字）、`sheet`（整张读进来）。内存看 `/usr/bin/time -l` 的峰值，一种做法跑一次。

use engine_excel::{Book, Cond, Op, Open, Read};
use std::time::Instant;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let path = args.first().expect("measure <文件> <做什么>");
    let what = args.get(1).map_or("head", String::as_str);
    let bytes = std::fs::read(path).unwrap();
    let t = Instant::now();
    let book = Book::open(&bytes, &Open::new(path)).unwrap();
    let opened = t.elapsed();
    let first = book.sheets[0].name.clone();
    let t = Instant::now();
    let note = match what {
        "open" => String::new(),
        "head" => {
            let r = book
                .read(&Read {
                    sheet: first,
                    ..Read::default()
                })
                .unwrap();
            format!("{} 行，{} 字", r.rows.len(), r.text.chars().count())
        }
        "tail" => {
            let last = book.outline().unwrap().sheets[0].last_row;
            let t = Instant::now();
            let r = book
                .read(&Read {
                    sheet: first,
                    rows: Some(format!("{}-", last.saturating_sub(199).max(1))),
                    ..Read::default()
                })
                .unwrap();
            format!("{} 行（不算先读 outline：{:?}）", r.rows.len(), t.elapsed())
        }
        "where" => {
            let r = book
                .read(&Read {
                    sheet: first,
                    filter: vec![Cond {
                        column: Some("A".into()),
                        op: Op::Contains,
                        value: "9999".into(),
                    }],
                    ..Read::default()
                })
                .unwrap();
            format!("符合 {:?} 行，列出 {} 行", r.matched, r.rows.len())
        }
        "outline" => {
            let o = book.outline().unwrap();
            format!("{} 张表，第一张 {} 行", o.sheets.len(), o.sheets[0].rows)
        }
        "grid" => {
            let g = book.grid(&first).unwrap();
            format!("{} 行", g.rows.len())
        }
        "sheet" => {
            let s = book.sheet(&first).unwrap();
            format!("{} 行", s.rows.len())
        }
        other => panic!("不认识 {other}"),
    };
    println!(
        "{path}（{} 字节）：打开 {opened:?}，{what} {:?} {note}",
        bytes.len(),
        t.elapsed()
    );
}
