//! 按物理页码读取；游标定位到同一份稿、同一范围中的文字片段。
mod images;
pub(crate) mod render;

use crate::{Document, Error, Result, model::*};
use engine_core::{Cancel, call::Attachment};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Part {
    Body,
    Notes,
    Comments,
}

#[derive(Debug, Clone)]
pub struct Scope {
    pub pages: Option<String>,
    pub parts: Vec<Part>,
    pub cancel: Option<Cancel>,
}

impl Default for Scope {
    fn default() -> Self {
        Self {
            pages: None,
            parts: vec![Part::Body, Part::Notes, Part::Comments],
            cancel: None,
        }
    }
}

impl Scope {
    pub(crate) fn check(&self) -> Result<()> {
        if let Some(cancel) = &self.cancel {
            cancel.check()?;
        }
        Ok(())
    }

    pub(crate) fn selected(&self, total: usize) -> Result<Vec<usize>> {
        if self.parts.is_empty() {
            return Err(Error::BadArgs);
        }
        let Some(spec) = &self.pages else {
            return Ok((1..=total).collect());
        };
        let mut pages = BTreeSet::new();
        let parse = |s: &str| {
            let s = s.trim();
            if s.is_empty() || !s.bytes().all(|b| b.is_ascii_digit()) {
                return Err(Error::BadArgs);
            }
            s.parse::<usize>().map_err(|_| Error::BadArgs)
        };
        for piece in spec.split([',', '，']) {
            let (start, end) = match piece.split_once(['-', '–', '—']) {
                Some((a, b)) => {
                    let start = parse(a)?;
                    let end = if b.trim().is_empty() {
                        total
                    } else {
                        parse(b)?
                    };
                    if !b.trim().is_empty() && end < start {
                        return Err(Error::BadArgs);
                    }
                    if start == 0 || start > total || end > total {
                        return Err(Error::BadPage(total));
                    }
                    (start, end)
                }
                None => {
                    let n = parse(piece)?;
                    if n == 0 || n > total {
                        return Err(Error::BadPage(total));
                    }
                    (n, n)
                }
            };
            pages.extend(start..=end);
        }
        Ok(pages.into_iter().collect())
    }
}

#[derive(Debug, Clone)]
pub struct ReadOptions {
    pub scope: Scope,
    pub images: bool,
    pub max_chars: usize,
    pub after: Option<String>,
}

impl Default for ReadOptions {
    fn default() -> Self {
        Self {
            scope: Scope::default(),
            images: false,
            max_chars: 20_000,
            after: None,
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct SlotInfo {
    pub kind: SlotKind,
    pub idx: u32,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
}

impl From<&Slot> for SlotInfo {
    fn from(slot: &Slot) -> Self {
        Self {
            kind: slot.kind,
            idx: slot.idx,
            name: slot.layout_name.clone(),
        }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct ElementReading {
    pub id: ElementId,
    pub name: String,
    pub kind: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub slot: Option<SlotInfo>,
    #[serde(rename = "box", skip_serializing_if = "Option::is_none")]
    pub frame: Option<[f64; 4]>,
    pub text: String,
    pub hidden: bool,
    pub ambiguous: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct PageReading {
    pub page: usize,
    pub slide_id: u32,
    pub layout: String,
    pub hidden: bool,
    pub elements: Vec<ElementReading>,
}

#[derive(Debug)]
pub struct Reading {
    pub heading: String,
    /// 本次正文，顺次拼接即可还原完整的读出文字。
    pub text: String,
    /// 本次计入 max_chars 的正文字符数。
    pub chars: usize,
    pub pages_total: usize,
    pub pages: Vec<PageReading>,
    pub next: Option<String>,
    pub warnings: Vec<String>,
    /// 图片附件说明。
    pub context: Vec<String>,
    /// 续读提示，放在资料边界内。
    pub continuation: Vec<String>,
    pub attachments: Vec<Attachment>,
}

#[derive(Debug, Default)]
pub(super) struct Block<'a> {
    text: String,
    element: Option<&'a Element>,
    repeat: Option<usize>,
    raw: Option<String>,
    frame: bool,
    warning: Option<&'a str>,
}

impl Document {
    pub fn read(&self, options: &ReadOptions) -> Result<Reading> {
        let deck = self.deck();
        let scope = &options.scope;
        scope.check()?;

        let overview = scope.pages.is_none();
        let budget = options.max_chars.clamp(500, 100_000);
        // 页范围、部件顺序及文件指纹都参与游标校验。
        let mut digest = Sha256::new();
        digest.update(self.fingerprint_source().as_bytes());
        digest.update(format!("{:?}:{:?}:{overview}", scope.pages, scope.parts).as_bytes());
        let scope_hash: String = digest
            .finalize()
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let key = format!("{}-{scope_hash}", &self.fingerprint_source()[..16]);
        let (start_page, start_item, start_block, start_byte) = match &options.after {
            None => (0, 0, 0, 0),
            Some(after) => {
                let mut parts = after.split(':');
                if parts.next() != Some(key.as_str()) {
                    return Err(Error::StaleCursor);
                }
                let mut num = || {
                    parts
                        .next()
                        .and_then(|s| s.parse::<usize>().ok())
                        .ok_or(Error::StaleCursor)
                };
                let position = (num()?, num()?, num()?, num()?);
                if parts.next().is_some() {
                    return Err(Error::StaleCursor);
                }
                position
            }
        };
        let selected = scope.selected(deck.pages.len())?;
        if start_page > selected.len() {
            return Err(Error::StaleCursor);
        }
        let mut reading = Reading {
            heading: render::heading(deck),
            text: String::new(),
            chars: 0,
            pages_total: deck.pages.len(),
            pages: Vec::new(),
            next: None,
            warnings: Vec::new(),
            context: Vec::new(),
            continuation: Vec::new(),
            attachments: Vec::new(),
        };
        let mut attached = images::Images::default();
        let mut left = budget;
        let mut frame_left = 8_000;
        // 游标直接指向本页的元素（或备注、批注）及其行；前面的文字不再生成。
        for index in start_page..=selected.len() {
            scope.check()?;
            let page = selected.get(index).and_then(|n| deck.pages.get(n - 1));
            let first_item = if index == start_page { start_item } else { 0 };
            let items = page
                .filter(|_| !overview)
                .map(|p| render::items(p, scope))
                .unwrap_or_default();
            let summaries = if page.is_none() {
                render::summary(deck, overview)
            } else {
                Vec::new()
            };
            let count = if !items.is_empty() {
                items.len()
            } else if page.is_some() {
                1
            } else {
                summaries.len()
            };
            if index == start_page && options.after.is_some() && first_item >= count {
                return Err(Error::StaleCursor);
            }
            let mut ids = BTreeMap::new();
            if let Some(p) = page.filter(|_| !overview) {
                for e in p.walk() {
                    *ids.entry(&e.id).or_insert(0usize) += 1;
                }
            }
            let mut items = items.into_iter();
            let mut summaries = summaries.into_iter();
            for item in first_item..count {
                scope.check()?;
                let first = if index == start_page && item == first_item {
                    start_block
                } else {
                    0
                };
                let skip = if item == first_item { first_item } else { 0 };
                let mut blocks: Box<dyn Iterator<Item = (usize, Block<'_>)>> = match page {
                    Some(p) if overview => {
                        let text = render::overview(deck, p);
                        let only = Block {
                            text,
                            ..Default::default()
                        };
                        Box::new(std::iter::once((0, only)).skip(first))
                    }
                    Some(p) => {
                        let entry = items.nth(skip).ok_or(Error::StaleCursor)?;
                        render::blocks(deck, p, entry, first)?
                    }
                    None => {
                        let only = summaries.nth(skip).ok_or(Error::StaleCursor)?;
                        Box::new(std::iter::once((0, only)).skip(first))
                    }
                };
                let mut last_element = None;
                let mut valid = false;
                for (number, mut block) in blocks.by_ref() {
                    scope.check()?;
                    if number == first {
                        valid = true;
                    }
                    let offset = if index == start_page && item == first_item && number == first {
                        start_byte
                    } else {
                        0
                    };
                    // 先转义再截断，否则结束标签可能正好被分页切开。
                    block.text = block.text.replace("</file-text", "<\\/file-text");
                    let rest = block.text.get(offset..).ok_or(Error::StaleCursor)?;
                    if rest.is_empty() {
                        continue;
                    }
                    let available = if block.frame {
                        &mut frame_left
                    } else {
                        &mut left
                    };
                    if *available == 0 {
                        reading.next = Some(format!("{key}:{index}:{item}:{number}:{offset}"));
                        return Ok(reading);
                    }
                    let end = rest
                        .char_indices()
                        .nth(*available)
                        .map_or(rest.len(), |(i, _)| i);
                    let piece = &rest[..end];
                    if reading.text.is_empty() && options.after.is_some() {
                        if let Some(p) = page {
                            let element = block
                                .element
                                .map(|e| format!(" [{}]", e.id))
                                .unwrap_or_default();
                            reading
                                .continuation
                                .push(format!("（续读第 {} 页{element}）", p.number));
                        }
                        if let Some(row) = block.repeat
                            && let Some(element) = block.element
                        {
                            let header = render::repeat_header(element)?;
                            reading.continuation.push(format!(
                                "（续表，第 {row} 行起，表头：{}）",
                                render::flat(&header)
                            ));
                        }
                    }
                    reading.text.push_str(piece);
                    if let Some(warning) = block.warning {
                        reading.warnings.push(warning.to_owned());
                    }
                    let chars = piece.chars().count();
                    *available -= chars;
                    if !block.frame {
                        reading.chars += chars;
                    }
                    if let Some(p) = page {
                        if reading.pages.last().is_none_or(|r| r.page != p.number) {
                            reading.pages.push(PageReading {
                                page: p.number,
                                slide_id: p.slide_id,
                                layout: render::layout(deck, p),
                                hidden: p.hidden,
                                elements: Vec::new(),
                            });
                        }
                        if let Some(element) = block.element {
                            let page_reading = reading.pages.last_mut().expect("已登记本页");
                            if last_element.is_none() {
                                page_reading.elements.push(ElementReading {
                                    id: element.id.clone(),
                                    name: element.name.clone(),
                                    kind: render::kind(&element.kind),
                                    slot: element.slot.as_ref().map(SlotInfo::from),
                                    frame: render::percent(deck.size, element),
                                    text: String::new(),
                                    hidden: element.hidden,
                                    ambiguous: ids.get(&element.id).copied().unwrap_or(0) > 1,
                                });
                                last_element = Some(element);
                            }
                            if let Some(raw) = &block.raw {
                                // 原文不带展示外壳；用同一块的字符进度分配原文片段。
                                let before = block.text[..offset].chars().count();
                                let start =
                                    raw.char_indices().nth(before).map_or(raw.len(), |(i, _)| i);
                                let stop = if end == rest.len() {
                                    raw.len()
                                } else {
                                    raw[start..]
                                        .char_indices()
                                        .nth(chars)
                                        .map_or(raw.len(), |(i, _)| start + i)
                                };
                                page_reading
                                    .elements
                                    .last_mut()
                                    .expect("已登记元素")
                                    .text
                                    .push_str(&raw[start..stop]);
                            }
                            if options.images
                                && block.frame
                                && offset == 0
                                && matches!(element.kind, Kind::Picture(_))
                            {
                                attached.add(self, p.number, element, scope, &mut reading)?;
                            }
                        }
                    }
                    if end < rest.len() {
                        reading.next =
                            Some(format!("{key}:{index}:{item}:{number}:{}", offset + end));
                        return Ok(reading);
                    }
                }
                if index == start_page && item == first_item && options.after.is_some() && !valid {
                    return Err(Error::StaleCursor);
                }
            }
        }
        Ok(reading)
    }
}
