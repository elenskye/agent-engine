use crate::{
    Deck, Error, Format, OldFormat, Result,
    pkg::{Package, content_type},
    sniff::zip_header,
};
use engine_core::Cancel;
use sha2::{Digest, Sha256};
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone, Copy)]
pub struct Limits {
    pub file: u64,
    pub part: u64,
    pub media: u64,
    pub entries: usize,
    pub total: u64,
}
impl Default for Limits {
    fn default() -> Self {
        Self {
            file: 200 * 1024 * 1024,
            part: 64 * 1024 * 1024,
            media: 100 * 1024 * 1024,
            entries: 20_000,
            total: 512 * 1024 * 1024,
        }
    }
}
#[derive(Debug, Clone, Default)]
pub struct Open {
    pub name: Option<String>,
    pub limits: Limits,
    pub cancel: Option<Cancel>,
}
#[derive(Debug)]
pub struct Document {
    package: Mutex<Package>,
    bytes: Arc<[u8]>,
    limits: Limits,
    deck: Deck,
    format: Format,
    sha256: String,
    pub(crate) converted_cached: bool,
}
impl Document {
    pub fn open(bytes: impl Into<Arc<[u8]>>, options: &Open) -> Result<Self> {
        let bytes = bytes.into();
        if bytes.len() as u64 > options.limits.file {
            return Err(Error::TooLarge);
        }
        if let Some(c) = &options.cancel {
            c.check()?;
        }
        zip_header(&bytes)?;
        let mut package = Package::new(bytes.clone(), options.limits)?;
        if package.has("Index/Document.iwa")
            || package.has("Index.zip")
            || package.has("index.apxl")
            || package.has("index.apxl.gz")
        {
            if package.entries().any(|n| crate::office::key_locked(&n)) {
                return Err(Error::Locked);
            }
            return Err(Error::OldFormat(OldFormat::Keynote));
        }
        let types = package.xml("[Content_Types].xml").map_err(|e| {
            if matches!(e, Error::Damaged(_))
                && !package.has("ppt/presentation.xml")
                && !options.name.as_deref().is_some_and(|n| {
                    n.rsplit_once('.').is_some_and(|(_, ext)| {
                        matches!(
                            ext.to_ascii_lowercase().as_str(),
                            "pptx" | "pptm" | "potx" | "potm" | "ppsx" | "ppsm"
                        )
                    })
                })
            {
                Error::NotPptx
            } else {
                e
            }
        })?;
        if types.name != "ct:Types" {
            return Err(Error::Damaged("内容类型部件无效".into()));
        }
        let rels = package.rels("")?;
        let has_ppt = types.children.iter().any(|e| {
            e.attr("ContentType")
                .and_then(Format::content_type)
                .is_some()
        });
        let main = rels
            .iter()
            .find(|r| r.kind == "officeDocument" && !r.external)
            .ok_or_else(|| {
                if has_ppt {
                    Error::Damaged("缺少主部件关系".into())
                } else {
                    Error::NotPptx
                }
            })?;
        let format = content_type(&types, &main.target)
            .and_then(Format::content_type)
            .ok_or_else(|| {
                if has_ppt {
                    Error::Damaged("主部件类型无效".into())
                } else {
                    Error::NotPptx
                }
            })?;
        let deck = crate::model::read(&mut package, &main.target, options.cancel.as_ref())?;
        Ok(Self {
            package: Mutex::new(package),
            limits: options.limits,
            bytes: bytes.clone(),
            deck,
            format,
            converted_cached: false,
            sha256: Sha256::digest(&bytes)
                .iter()
                .map(|b| format!("{b:02x}"))
                .collect(),
        })
    }
    pub(crate) fn converted(&mut self, kind: OldFormat, hash: String, cached: bool) {
        self.format = match kind {
            OldFormat::Ppt => Format::Ppt,
            OldFormat::Keynote => Format::Keynote,
        };
        self.sha256 = hash;
        self.converted_cached = cached;
    }

    pub(crate) fn readback_package(&self) -> Result<Package> {
        Package::new(self.bytes.clone(), self.limits)
    }

    pub fn deck(&self) -> &Deck {
        &self.deck
    }
    pub fn format(&self) -> Format {
        self.format
    }
    pub fn media(&self, part: &str) -> Result<Vec<u8>> {
        self.package
            .lock()
            .map_err(|_| Error::Damaged("部件无法读取".into()))?
            .media(part)
    }
    pub fn fingerprint_source(&self) -> &str {
        &self.sha256
    }
}
