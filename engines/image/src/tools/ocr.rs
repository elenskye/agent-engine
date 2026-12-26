//! 图片 OCR 和查找共用同一份阅读顺序和转正后的像素坐标。

use std::{collections::BTreeSet, fmt::Write, ops::Range};

use engine_core::call::{Ctx, Output, Quote, ToolError};
use engine_core::find::{Finder, Match, Query, Source, one_line};
use serde_json::{Value, json};

use super::{prep::parse_rect, read_input, tool_error};
use crate::bitmap::RgbaImage;
use crate::limits::MAX_DECODE_PIXELS;
use crate::transform::{self, Rect};
use crate::vision::{self, Bounds, Gray, Line, Options, Page, Positions, order};
use crate::vision::{barcodes, documents, tables};
use crate::{Error, decode, sniff};

mod extras;
use extras::{Extras, Tables};

/// 歪了这么多度才在文字里说，小的只记在 `data` 里。
const WORTH_SAYING: i64 = 10;

struct Reading {
    width: u32,
    height: u32,
    /// 识别输入对应的转正后原图区域，整图缩小识别时仍是原图尺寸。
    region: Rect,
    text: String,
    lines: Vec<(Range<usize>, Line)>,
    /// 图里的字顺时针偏了几度。
    turned: i64,
    mirrored: bool,
    /// 竖排的行（从 0 起的行序）。
    vertical: BTreeSet<usize>,
    /// 看着有竖排字、没认出来。
    missed: bool,
    extras: Extras,
}

/// 占到这么多字的是竖排，就算整页竖排（页眉、页码常是横的）。
const VERTICAL_PAGE: f64 = 0.8;
/// 置信度低于它的行标问号。竖排是另一种识别，分数的算法不同：认对的列在 0.78 以上，发糊的页都不到 0.68。
const DOUBTFUL: f32 = 0.5;
const DOUBTFUL_COLUMN: f32 = 0.7;
const MISSED: &str = "可能有竖排字没认出来，用 image_crop 看。";
const NO_TABLES: &str = "认表格的行列要 macOS 26，这里只有逐行的文字。";

impl Reading {
    fn new(width: u32, height: u32, region: Rect, page: Page) -> Self {
        let (text, ordered) =
            order::assemble_with_layout(page.lines, |l| l.place, |l| &l.text, page.layout);
        let mut position = 0;
        let mut lines: Vec<_> = ordered
            .into_iter()
            .map(|line| {
                let start = position + text[position..].find(&line.text).expect("原行已按顺序写入");
                position = start + line.text.len();
                (start..position, line)
            })
            .collect();
        let (mut text, mut vertical) = (text, BTreeSet::new());
        let missed = page.columns.missed;
        if !page.columns.columns.is_empty() {
            let placed = documents::place(text, lines, page.columns);
            (text, lines, vertical) = (placed.text, placed.lines, placed.vertical);
        }
        Self {
            width,
            height,
            region,
            text,
            lines,
            turned: -page.turned.round() as i64,
            mirrored: page.mirrored,
            vertical,
            missed,
            extras: Extras::default(),
        }
    }

    /// 图是镜像的、字是歪的，在文字开头说一句，`data` 里也标上。
    fn note(&self, text: &mut String, data: &mut Value) {
        if self.mirrored {
            data["mirrored"] = json!(true);
            text.push_str("图是镜像的，按翻过来的认。\n");
        }
        if self.turned != 0 {
            data["turned"] = json!(self.turned);
        }
        if self.turned.abs() >= WORTH_SAYING {
            let way = if self.turned > 0 { "顺" } else { "逆" };
            let _ = writeln!(
                text,
                "图里的字{way}时针歪了 {} 度，按转正的认。",
                self.turned.abs()
            );
        }
    }

    /// 有竖排、或有竖排没认出来时，在结果里写明。
    fn mark_vertical(&self, output: &mut Output) {
        if !self.vertical.is_empty() {
            let chars = |lines: &mut dyn Iterator<Item = &(Range<usize>, Line)>| {
                lines.map(|(_, l)| l.text.chars().count()).sum::<usize>() as f64
            };
            let vertical = chars(&mut self.vertical.iter().map(|&i| &self.lines[i]));
            let whole = vertical >= VERTICAL_PAGE * chars(&mut self.lines.iter());
            output.data["vertical"] = json!(if whole { "page" } else { "part" });
        }
        if self.missed {
            output.data["vertical_missed"] = json!(true);
            let line = if output.text.ends_with('\n') {
                ""
            } else {
                "\n"
            };
            let _ = write!(output.text, "{line}{MISSED}");
        }
    }

    fn pixels(&self, b: Bounds) -> Rect {
        let r = self.region;
        let axis = |start: f64, end: f64, len: u32, offset: u32| {
            let scale = f64::from(len);
            let a = (start * scale).floor().clamp(0.0, scale - 1.0) as u32;
            let b = (end * scale).ceil().clamp(f64::from(a + 1), scale) as u32;
            (offset + a, b - a)
        };
        let (x, w) = axis(b.x, b.x + b.width, r.w, r.x);
        let (y, h) = axis(1.0 - b.y - b.height, 1.0 - b.y, r.h, r.y);
        Rect { x, y, w, h }
    }

    fn page(&self, after: usize, max_chars: usize) -> Result<Output, ToolError> {
        let total = self.lines.len();
        if after > total {
            return Err(tool_error(Error::BadArgs(
                "after 超出识别行数，请从头读取".into(),
            )));
        }
        let mut data = json!({"width": self.width, "height": self.height});
        let mut text = String::new();
        self.note(&mut text, &mut data);
        if after == 0 {
            self.write_codes(&mut text, &mut data);
        }
        match &self.extras.tables {
            None => {}
            Some(Tables::Unavailable) => {
                data["tables_unavailable"] = json!(true);
                let _ = writeln!(text, "{NO_TABLES}");
            }
            Some(Tables::Found(found)) => {
                data["tables"] = json!([]);
                if found.is_empty() {
                    text.push_str("没有认出表格。\n");
                }
            }
        }
        // 写进表格的行不再单列；表格写在它第一行的位置，算那一行的字数。
        let tables = self.tables();
        let place = |index: usize| {
            (0..tables.len()).filter(move |&t| tables[t].1.first().copied() == Some(index))
        };
        if after == 0 {
            for t in (0..tables.len()).filter(|&t| tables[t].1.is_empty()) {
                self.write_table(t, &mut text, &mut data);
            }
        }
        let mut lines = Vec::new();
        let mut chars = 0;
        for (index, (at, line)) in self.lines.iter().enumerate().skip(after) {
            let tabled = tables.iter().any(|(_, lines)| lines.contains(&index));
            let len = if tabled {
                place(index)
                    .map(|t: usize| extras::size(&tables[t].0))
                    .sum()
            } else {
                line.text.chars().count()
            };
            if !lines.is_empty() && chars + len > max_chars {
                break;
            }
            for t in place(index) {
                self.write_table(t, &mut text, &mut data);
            }
            if !tabled
                && index > after
                && self.text[self.lines[index - 1].0.end..at.start].contains("\n\n")
            {
                text.push('\n');
            }
            let vertical = self.vertical.contains(&index);
            let doubtful = line.confidence < if vertical { DOUBTFUL_COLUMN } else { DOUBTFUL };
            let mark = if doubtful { " ?" } else { "" };
            let n = index + 1;
            if !tabled {
                let _ = writeln!(text, "[{n}] {}{mark}", line.text);
            }
            lines.push(json!({"n": n, "text": line.text, "box": box_json(self.pixels(line.bounds)), "confidence": line.confidence}));
            if vertical {
                lines.last_mut().expect("刚放进去")["vertical"] = json!(true);
            }
            chars += len;
        }
        let no_text = total == 0
            && !tables
                .iter()
                .any(|(table, _)| table.cells.iter().any(|c| !c.text.trim().is_empty()));
        if no_text {
            text.push_str("没有识别出文字。");
        }
        let end = after + lines.len();
        let truncated = end < total;
        data["lines"] = json!(lines);
        data["total"] = json!(total);
        data["truncated"] = json!(truncated);
        data["no_text"] = json!(no_text);
        let next = truncated.then(|| {
            let cursor = end.to_string();
            data["next"] = json!(cursor);
            json!({"after":cursor})
        });
        let mut output = Output {
            text,
            data,
            next,
            ..Default::default()
        };
        self.mark_vertical(&mut output);
        Ok(output)
    }

    fn find(&self, query: &Query) -> Output {
        let mut finder = Finder::new(query);
        finder.scan(&self.text, Source::Ocr, |range| {
            let mut boxes = Vec::new();
            let mut lines = Vec::new();
            for (index, (at, line)) in self.lines.iter().enumerate() {
                let start = range.start.max(at.start);
                let end = range.end.min(at.end);
                if start < end {
                    boxes.push(self.pixels(line.part(start - at.start..end - at.start)));
                    lines.push(index + 1);
                }
            }
            let position = boxes.iter().copied().reduce(|a, b| {
                let x = a.x.min(b.x);
                let y = a.y.min(b.y);
                Rect { x, y, w: (a.x + a.w).max(b.x + b.w) - x, h: (a.y + a.h).max(b.y + b.h) - y }
            }).map(|r| transform::position(r, self.width, self.height));
            json!({"boxes": boxes.into_iter().map(box_json).collect::<Vec<_>>(), "lines": lines, "position": position.unwrap_or("未知")})
        });
        let found = finder.finish();
        let mut data = json!(found);
        let mut text = String::new();
        self.note(&mut text, &mut data);
        let _ = match (found.total, found.hits.first().map(|h| h.how)) {
            (0, _) if self.lines.is_empty() => write!(text, "没有识别出文字。"),
            (0, _) => write!(text, "没有找到。"),
            (total, Some(Match::Words)) => write!(text, "整句没有找到，按词找到 {total} 处。"),
            (total, _) => write!(text, "找到 {total} 处。"),
        };
        for hit in &found.hits {
            let lines = hit.location["lines"].as_array().expect("行号");
            let numbers = lines
                .iter()
                .map(Value::to_string)
                .collect::<Vec<_>>()
                .join("、");
            let position = hit.location["position"].as_str().unwrap_or_default();
            let _ = write!(
                text,
                "\n- 第 {numbers} 行（{position}）　{}**{}**{}",
                one_line(&hit.before),
                one_line(&hit.matched),
                one_line(&hit.after)
            );
        }
        if found.truncated {
            let _ = write!(
                text,
                "\n只列了前 {} 处，可缩小 box 或提高 max_hits。",
                found.hits.len()
            );
        }
        let mut output = Output {
            text,
            data,
            ..Default::default()
        };
        self.mark_vertical(&mut output);
        output
    }
}

fn box_json(r: Rect) -> Value {
    json!({"x": r.x, "y": r.y, "w": r.w, "h": r.h})
}

fn gray_pixels(image: &RgbaImage) -> Vec<u8> {
    let luminance = |p: &image::Rgba<u8>| {
        (299 * u32::from(p[0]) + 587 * u32::from(p[1]) + 114 * u32::from(p[2]) + 500) / 1000
    };
    // 按不透明度加权：只有半透明字的图也看得出字是亮是暗。
    let (sum, count) = image.pixels().fold((0u64, 0u64), |(sum, count), p| {
        let alpha = u64::from(p[3]);
        (sum + u64::from(luminance(p)) * alpha, count + alpha)
    });
    let background = if count > 0 && sum > count * 127 {
        0
    } else {
        255
    };
    image
        .pixels()
        .map(|p| {
            let alpha = u32::from(p[3]);
            ((luminance(p) * alpha + background * (255 - alpha) + 127) / 255) as u8
        })
        .collect()
}

fn read(args: &Value, ctx: &Ctx<'_>) -> Result<(Reading, engine_core::cursor::Stamp), ToolError> {
    if !cfg!(target_os = "macos") {
        return Err(ToolError::new(
            "unsupported",
            "本机文字识别只在 macOS 上可用。",
            "请在 Mac 上识别图片。",
            false,
        ));
    }
    let input = read_input(args, ctx)?;
    let stamp = engine_core::cursor::Stamp::new(args, &input.bytes)?;
    let probe = sniff::probe(&input.bytes).map_err(tool_error)?;
    let crop = parse_rect(&args["box"]);
    let cancel = ctx.cancel;
    let (image, width, height, region) = if probe.over_decode_limit() {
        if let Some(region) = crop {
            let decoded = decode::decode_piece(&input.bytes, region, cancel).map_err(tool_error)?;
            let (width, height) = decoded
                .probe
                .size()
                .ok_or_else(|| tool_error(Error::DecodeFailed("读不出宽高".into())))?;
            (decoded.bitmap.image, width, height, region)
        } else {
            probe.check_scaled_limits().map_err(tool_error)?;
            let (width, height) = probe
                .size()
                .ok_or_else(|| tool_error(Error::DecodeFailed("读不出宽高".into())))?;
            let (w, h) = transform::fit(width, height, None, Some(MAX_DECODE_PIXELS));
            let decoded =
                decode::decode_scaled(&input.bytes, w.max(h), cancel).map_err(tool_error)?;
            (
                transform::orient(decoded.bitmap.image, decoded.probe.orientation),
                width,
                height,
                Rect {
                    x: 0,
                    y: 0,
                    w: width,
                    h: height,
                },
            )
        }
    } else {
        let decoded = decode::decode(&input.bytes, cancel).map_err(tool_error)?;
        let image = transform::orient(decoded.bitmap.image, decoded.probe.orientation);
        let (width, height) = image.dimensions();
        let region = crop.unwrap_or(Rect {
            x: 0,
            y: 0,
            w: width,
            h: height,
        });
        let image = if crop.is_some() {
            transform::crop(&image, region).map_err(tool_error)?
        } else {
            image
        };
        (image, width, height, region)
    };
    cancel.check()?;
    let (w, h) = image.dimensions();
    let pixels = gray_pixels(&image);
    drop(image);
    cancel.check()?;
    let gray = Gray {
        width: w,
        height: h,
        stride: w as usize,
        pixels: &pixels,
    };
    let options = Options {
        languages: serde_json::from_value(args["languages"].clone())
            .map_err(|_| ToolError::of("bad_args"))?,
        // 两件工具采用同样的字框精度，切块合并和行号也一致。
        positions: Positions::Search,
        vertical: true,
        ..Options::default()
    };
    let page = vision::read(&gray, &options, cancel).map_err(tool_error)?;
    cancel.check()?;
    let codes = (args["barcodes"] == true)
        .then(|| barcodes::read(&gray, cancel))
        .transpose()
        .map_err(tool_error)?;
    // 排成阅读顺序以后行序会变，留一份识别时的对照。
    let found = if args["tables"] != true {
        None
    } else if tables::available() {
        let found = tables::read(&gray, &page, &options, cancel).map_err(tool_error)?;
        Some(Some((found, page.lines.clone())))
    } else {
        Some(None)
    };
    let mut reading = Reading::new(width, height, region, page);
    reading.extras = Extras {
        codes,
        tables: found.map(|found| {
            found.map_or(Tables::Unavailable, |(found, original)| {
                Tables::found(found, &original, &reading.lines)
            })
        }),
    };
    cancel.check()?;
    Ok((reading, stamp))
}

pub(super) fn ocr(
    _: &(),
    args: &Value,
    ctx: &Ctx<'_>,
    _: Option<&Quote>,
) -> Result<Output, ToolError> {
    let after = match args["after"].as_str() {
        Some(s) => s
            .parse::<usize>()
            .ok()
            .filter(|&n| n > 0)
            .ok_or_else(|| tool_error(Error::BadArgs("after 要用上次最后的行号".into())))?,
        None => 0,
    };
    let max_chars = args["max_chars"].as_u64().unwrap_or(20_000) as usize;
    let (reading, stamp) = read(args, ctx)?;
    let mut page = reading.page(after, max_chars)?;
    if let Some(next) = page.next.take() {
        let bound = stamp.bind(next);
        let _ = write!(page.text, "\n没读完。接着读：image_ocr 加参数 {bound}");
        page.next = Some(bound);
    }
    Ok(page)
}

pub(super) fn find(
    _: &(),
    args: &Value,
    ctx: &Ctx<'_>,
    _: Option<&Quote>,
) -> Result<Output, ToolError> {
    let query: Query =
        serde_json::from_value(args.clone()).map_err(|_| ToolError::of("bad_args"))?;
    if query.text.trim().is_empty() {
        return Err(ToolError::of("bad_args"));
    }
    Ok(read(args, ctx)?.0.find(&query))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(text: &str, x: f64, y: f64, w: f64) -> Line {
        let count = text.chars().count();
        Line {
            text: text.into(),
            confidence: 1.0,
            bounds: Bounds {
                x,
                y,
                width: w,
                height: 0.0625,
            },
            spans: (0..count)
                .map(|i| (i as f64 / count as f64, (i + 1) as f64 / count as f64))
                .collect(),
            place: Bounds {
                x,
                y,
                width: w,
                height: 0.0625,
            },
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

    #[test]
    fn rounded_boxes_in_crop_and_scaled_whole_image() {
        let region = Rect {
            x: 100,
            y: 200,
            w: 800,
            h: 400,
        };
        let b = Bounds {
            x: 0.125,
            y: 0.25,
            width: 0.25,
            height: 0.125,
        };
        let reading = Reading::new(1000, 1000, region, page(vec![]));
        assert_eq!(
            reading.pixels(b),
            Rect {
                x: 200,
                y: 450,
                w: 200,
                h: 50
            }
        );
        let whole = Reading::new(
            10000,
            8000,
            Rect {
                x: 0,
                y: 0,
                w: 10000,
                h: 8000,
            },
            page(vec![]),
        );
        // Vision 的归一化框与实际缩过的输入尺寸无关。
        assert_eq!(
            whole.pixels(b),
            Rect {
                x: 1250,
                y: 5000,
                w: 2500,
                h: 1000
            }
        );
        let b = Bounds {
            x: 0.0001,
            y: -0.01,
            width: 1.01,
            height: 0.3,
        };
        let r = reading.pixels(b);
        assert_eq!(r.x, 100);
        assert_eq!(r.x + r.w, 900);
        assert_eq!(r.y + r.h, 600);
        let b = Bounds {
            x: 0.001,
            y: 0.5,
            width: 0.001,
            height: 0.001,
        };
        assert_eq!(
            reading.pixels(b),
            Rect {
                x: 100,
                y: 399,
                w: 2,
                h: 1
            }
        );
    }

    #[test]
    fn find_crosses_lines_and_uses_character_spans() {
        let reading = Reading::new(
            800,
            800,
            Rect {
                x: 0,
                y: 0,
                w: 800,
                h: 800,
            },
            page(vec![
                line("治效能", 0.125, 0.625, 0.375),
                line("政治", 0.125, 0.75, 0.25),
            ]),
        );
        // 两行原文，命中从第一行最后一个字起，落到下一行第一个字。
        let hit = reading.find(&Query::new("治治"));
        assert_eq!(hit.data["total"], 1);
        let h = &hit.data["hits"][0];
        assert_eq!(h["matched"], "治\n治");
        assert_eq!(h["location"]["lines"], json!([1, 2]));
        assert_eq!(
            h["location"]["boxes"],
            json!([
                {"x":200,"y":150,"w":100,"h":50},
                {"x":100,"y":250,"w":100,"h":50}
            ])
        );
        assert_eq!(h["source"], "ocr");
        assert_eq!(h["how"], "phrase");
    }

    #[test]
    fn finds_words_and_empty_text() {
        let region = Rect {
            x: 0,
            y: 0,
            w: 800,
            h: 800,
        };
        let mut no_spans = line("alpha middle beta", 0.125, 0.5, 0.5);
        no_spans.spans.clear();
        let reading = Reading::new(800, 800, region, page(vec![no_spans]));
        let found = reading.find(&Query::new("beta alpha"));
        assert_eq!(found.data["total"], 2);
        for hit in found.data["hits"].as_array().unwrap() {
            assert_eq!(hit["how"], "words");
            assert_eq!(
                hit["location"]["boxes"][0],
                json!({"x":100,"y":350,"w":400,"h":50})
            );
        }
        let mut query = Query::new("beta alpha");
        query.max_hits = 0;
        let count = reading.find(&query);
        assert_eq!(count.data, json!({"total":2,"truncated":true,"hits":[]}));
        let reading = Reading::new(800, 800, region, page(vec![]));
        assert_eq!(reading.page(0, 500).unwrap().data["no_text"], true);
        assert_eq!(
            reading.find(&Query::new("beta")).data,
            json!({"total":0,"truncated":false,"hits":[]})
        );
    }

    #[test]
    fn table_only() {
        use crate::vision::tables::{Cell, Table};
        let region = Rect {
            x: 0,
            y: 0,
            w: 100,
            h: 100,
        };
        let mut reading = Reading::new(100, 100, region, page(vec![]));
        let bounds = line("1", 0.1, 0.5, 0.1).bounds;
        let cell = Cell {
            rows: 0..1,
            cols: 0..1,
            text: "1".into(),
            confidence: 1.,
            bounds,
            doubtful: true,
            other: None,
            unread: false,
        };
        let table = Table {
            rows: 1,
            cols: 1,
            bounds,
            cells: vec![cell],
            missed: vec![],
            lines: vec![],
        };
        reading.extras.tables = Some(Tables::found(vec![table], &[], &[]));
        let out = reading.page(0, 500).unwrap();
        assert_eq!(out.data["no_text"], false);
        assert!(!out.text.contains("没有识别出文字"));
    }

    #[test]
    fn mirrored_and_turned_images_say_so() {
        let region = Rect {
            x: 0,
            y: 0,
            w: 800,
            h: 800,
        };
        let read = |turned, mirrored| {
            let lines = vec![line("HELLO", 0.125, 0.5, 0.5)];
            let page = Page {
                turned,
                mirrored,
                ..page(lines)
            };
            let reading = Reading::new(800, 800, region, page);
            (
                reading.page(0, 500).unwrap(),
                reading.find(&Query::new("hello")),
            )
        };
        let (ocr, find) = read(-35.4, true);
        for out in [&ocr, &find] {
            assert_eq!(
                (&out.data["turned"], &out.data["mirrored"]),
                (&json!(35), &json!(true))
            );
            assert!(out.text.starts_with(
                "图是镜像的，按翻过来的认。\n图里的字顺时针歪了 35 度，按转正的认。\n"
            ));
        }
        assert!(ocr.text.contains("[1] HELLO") && find.text.contains("找到 1 处。"));
        // 只歪几度：先后按转正的排，文字里不提。
        let (ocr, _) = read(5.0, false);
        assert_eq!(
            (ocr.text.as_str(), &ocr.data["turned"]),
            ("[1] HELLO\n", &json!(-5))
        );
        let (ocr, find) = read(0.0, false);
        for out in [ocr, find] {
            assert!(out.data.get("turned").is_none() && out.data.get("mirrored").is_none());
        }
    }

    #[test]
    fn pagination_keeps_whole_lines_and_global_numbering() {
        let mut lines = (0..8)
            .rev()
            .map(|i| line(&format!("Row {i}"), 0.125, 0.9 - f64::from(i) * 0.1, 0.5))
            .collect::<Vec<_>>();
        lines[7].confidence = 0.3;
        let region = Rect {
            x: 0,
            y: 0,
            w: 800,
            h: 800,
        };
        let reading = Reading::new(800, 800, region, page(lines));
        let mut after = 0;
        let mut seen = Vec::new();
        loop {
            let page = reading.page(after, 13).unwrap();
            if after == 0 {
                assert!(page.text.contains("[1] Row 0 ?"));
            }
            for line in page.data["lines"].as_array().unwrap() {
                seen.push(line["n"].as_u64().unwrap());
            }
            assert_eq!(page.data["total"], 8);
            let Some(next) = page.next else { break };
            after = next["after"].as_str().unwrap().parse().unwrap();
        }
        assert_eq!(seen, (1..=8).collect::<Vec<_>>());
        assert_eq!(
            reading.page(0, 1).unwrap().data["lines"][0]["text"],
            "Row 0"
        );
        assert!(reading.page(9, 13).is_err());
    }

    #[test]
    fn transparency_contrasts_with_opaque_pixels() {
        let mut image =
            RgbaImage::from_raw(2, 1, vec![255, 255, 255, 255, 255, 255, 255, 0]).unwrap();
        assert_eq!(gray_pixels(&image), [255, 0]);
        image.put_pixel(0, 0, image::Rgba([0, 0, 0, 255]));
        assert_eq!(gray_pixels(&image), [0, 255]);
        // 只有半透明白字：垫黑才看得见。
        image.put_pixel(0, 0, image::Rgba([255, 255, 255, 128]));
        assert_eq!(gray_pixels(&image), [128, 0]);
    }
}
