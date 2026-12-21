//! 系统字体、中文补字和使用报告。
use std::collections::BTreeSet;
use std::sync::Mutex;

use resvg::usvg::{
    self, Font, FontData, FontFamily, FontKey, FontResolver, FontdbResolver, fontdb,
};

const CHINESE: &[&str] = &["PingFang SC", "Hiragino Sans GB", "Songti SC"];

pub(super) struct Fonts {
    db: std::sync::Arc<fontdb::Database>,
    resolver: FontdbResolver,
    missing: Mutex<BTreeSet<String>>,
    sans: String,
}

/// 找不到的字体最多记几个。
const MISSING_CAP: usize = 50;

impl Fonts {
    pub(super) fn new() -> Self {
        let mut system = fontdb::Database::new();
        system.load_system_fonts();
        // FontdbResolver 按库中顺序尝试支持缺字的字体；中文字体先放。
        let mut faces: Vec<_> = system.faces().cloned().collect();
        faces.sort_by_key(|face| {
            CHINESE
                .iter()
                .position(|family| face.families.iter().any(|(name, _)| name == family))
                .unwrap_or(CHINESE.len())
        });
        let mut db = fontdb::Database::new();
        for face in faces {
            db.push_face_info(face);
        }
        let choose = |names: &[&str], mono: bool| {
            names
                .iter()
                .find(|name| {
                    db.faces()
                        .any(|face| face.families.iter().any(|(family, _)| family == **name))
                })
                .map(|name| (*name).to_string())
                .or_else(|| {
                    db.faces()
                        .find(|face| !mono || face.monospaced)
                        .map(|face| face.families[0].0.clone())
                })
                .unwrap_or_default()
        };
        let sans = choose(
            &["Helvetica", "Arial", "DejaVu Sans", "Liberation Sans"],
            false,
        );
        let serif = choose(
            &[
                "Times New Roman",
                "Times",
                "DejaVu Serif",
                "Liberation Serif",
            ],
            false,
        );
        let mono = choose(
            &["Menlo", "Monaco", "DejaVu Sans Mono", "Liberation Mono"],
            true,
        );
        db.set_sans_serif_family(sans.clone());
        let default_family = sans.clone();
        db.set_serif_family(serif);
        db.set_monospace_family(mono);
        db.set_cursive_family(sans.clone());
        db.set_fantasy_family(sans);
        let db = std::sync::Arc::new(db);
        let shared = db.clone();
        Self {
            db,
            resolver: FontdbResolver::new(move || shared),
            missing: Mutex::new(BTreeSet::new()),
            sans: default_family,
        }
    }

    /// 没写 font-family 时用的字体（usvg 的默认值是按名字找的，要给真实的字体名）。
    pub(super) fn sans(&self) -> &str {
        &self.sans
    }

    pub(super) fn report(&self, tree: &usvg::Tree) -> (Vec<String>, Vec<String>) {
        let used: BTreeSet<_> = self
            .db
            .faces()
            .enumerate()
            .filter(|(i, _)| tree.font(FontKey(*i as u64)).is_some())
            .map(|(_, face)| face.families[0].0.clone())
            .collect();
        (
            used.into_iter().collect(),
            self.missing.lock().unwrap().iter().cloned().collect(),
        )
    }
}

impl FontResolver for Fonts {
    fn select_font(&self, font: &Font) -> Option<FontKey> {
        for family in font.families() {
            if let FontFamily::Named(name) = family
                && !self
                    .db
                    .faces()
                    .any(|face| face.families.iter().any(|(f, _)| f == name))
            {
                let mut missing = self.missing.lock().unwrap();
                if missing.len() < MISSING_CAP {
                    missing.insert(name.chars().take(100).collect());
                }
            }
        }
        self.resolver.select_font(font)
    }

    fn select_fallback(&self, c: char, font: &Font, used: &[FontKey]) -> Option<FontKey> {
        self.resolver.select_fallback(c, font, used)
    }

    fn load(&self, key: FontKey) -> Option<FontData> {
        self.resolver.load(key)
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn font_loading_time() {
        let start = std::time::Instant::now();
        let fonts = super::Fonts::new();
        eprintln!(
            "系统字体 {} 个字面，加载耗时 {:?}",
            fonts.db.len(),
            start.elapsed()
        );
    }
}
