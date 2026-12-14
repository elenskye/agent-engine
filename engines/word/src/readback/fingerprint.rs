//! wfp2：定长边界或 JSON 序列分隔字段。只喂语义值，相邻同格式、同修订状态的字合起来喂。
//! 脚注尾注喂正文引用的先后序号，不喂 XML id（Word 插入、另存时会重编）。
//! Word 另存会抖动的连续量（图片显示尺寸和裁切、表格列宽）不喂，读回时带容差比；表格列数、合并格照喂。

use std::sync::Arc;

use engine_core::Cancel;
use serde::Serialize;
use sha2::{Digest, Sha256};

use super::Fingerprint;
use super::format::Values;
use super::snapshot::Snapshot;
use crate::read::Container;
use crate::{Error, Result};

fn keys(props: &Values) -> impl Iterator<Item = (&&'static str, &String)> {
    props.iter().map(|(name, value)| (name, &value.key))
}

fn feed(hash: &mut Sha256, value: impl Serialize) -> Result<()> {
    let bytes = serde_json::to_vec(&value).map_err(|e| Error::Internal(e.to_string()))?;
    hash.update((bytes.len() as u64).to_le_bytes());
    hash.update(bytes);
    Ok(())
}

pub(super) fn of(doc: &Snapshot, cancel: &Cancel) -> Result<Fingerprint> {
    let mut hash = Sha256::new();
    for (story, paragraphs) in &doc.stories {
        feed(&mut hash, ("story", story, paragraphs.len()))?;
        for p in paragraphs {
            cancel.check()?;
            let container = match &p.place.container {
                Container::Footnote { .. } | Container::Endnote { .. } => {
                    serde_json::json!({ "note": p.note })
                }
                other => serde_json::to_value(other).map_err(|e| Error::Internal(e.to_string()))?,
            };
            feed(
                &mut hash,
                (
                    "paragraph",
                    container,
                    keys(&p.format.values).collect::<Vec<_>>(),
                ),
            )?;
            feed(
                &mut hash,
                p.objects
                    .iter()
                    .map(|o| (o.at, &o.key, &o.image))
                    .collect::<Vec<_>>(),
            )?;
            if let Some(c) = &p.cell {
                feed(&mut hash, ("cell", c.columns.len(), &c.span, &c.merge))?;
            }
            if !p.breaks.is_empty() {
                feed(&mut hash, ("breaks", &p.breaks))?;
            }
            if !p.links.is_empty() || !p.fields.is_empty() {
                feed(&mut hash, ("links", &p.links, "fields", &p.fields))?;
            }
            if let Some(f) = &p.empty_format {
                feed(&mut hash, ("empty", keys(&f.values).collect::<Vec<_>>()))?;
            }
            let mut group = p.glyphs.as_ref();
            while let Some(first) = group.first() {
                let n = group
                    .iter()
                    .take_while(|g| {
                        g.mark == first.mark
                            && (Arc::ptr_eq(&g.format, &first.format)
                                || keys(&g.format.values).eq(keys(&first.format.values)))
                    })
                    .count();
                let text: String = group[..n].iter().map(|g| g.ch).collect();
                feed(
                    &mut hash,
                    (
                        "chars",
                        first.mark,
                        text,
                        keys(&first.format.values).collect::<Vec<_>>(),
                    ),
                )?;
                group = &group[n..];
            }
        }
    }
    for section in &doc.pages {
        cancel.check()?;
        feed(&mut hash, ("page", keys(section).collect::<Vec<_>>()))?;
    }
    for c in &doc.comments {
        cancel.check()?;
        feed(
            &mut hash,
            (
                "comment", &c.author, &c.date, &c.quote, &c.text, c.reply_to, c.resolved, &c.anchor,
            ),
        )?;
    }
    for r in &doc.revision_content {
        cancel.check()?;
        feed(&mut hash, ("revision", r))?;
    }
    Ok(Fingerprint {
        value: format!("wfp2:{}", crate::verify::hex(&hash.finalize())),
    })
}
