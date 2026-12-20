//! PowerPoint 认不认这个字体，不认会换成什么（`docs/design.md` §4.5）。
#[cfg(target_os = "macos")]
pub(crate) use crate::sys::coretext::Face;
#[cfg(target_os = "macos")]
pub(crate) use mac::{find, line_height, replaced, spare};

#[cfg(not(target_os = "macos"))]
pub(crate) use other::{Face, find, line_height, replaced, spare};

#[cfg(not(target_os = "macos"))]
mod other {
    use std::sync::Arc;
    /// 量不了，一律用字宽表。
    pub(crate) enum Face {}
    impl Face {
        pub fn advance(&self, _: char) -> Option<f64> {
            match *self {}
        }
        pub fn advances(&self, _: &[char]) -> Option<Vec<f64>> {
            match *self {}
        }
    }
    pub(crate) fn line_height(face: &Face) -> f64 {
        match *face {}
    }
    pub(crate) fn find(_: &str, _: bool, _: bool, _: bool) -> Option<Arc<Face>> {
        None
    }
    pub(crate) fn spare(_: bool) -> Option<Arc<Face>> {
        None
    }
    /// 不知道那台机器的 PowerPoint 认得什么，不说缺。
    pub(crate) fn replaced(_: &str, _: bool) -> Option<String> {
        None
    }
}

#[cfg(target_os = "macos")]
mod mac {
    use crate::sys::coretext::{Face, families};
    use std::{
        collections::HashMap,
        path::Path,
        sync::{Arc, LazyLock, Mutex, PoisonError},
    };

    /// PowerPoint 自带、不装进系统的字体。
    const BUNDLED: &str = "/Applications/Microsoft PowerPoint.app/Contents/Resources/DFonts";
    const DEFAULT_EAST_ASIAN: &str = "Microsoft YaHei";
    /// 主题没写中文字体时（实测）。
    const UNSET_EAST_ASIAN: &str = "SimSun";
    const DEFAULT_LATIN: &str = "Calibri";
    /// 名字是文件给的，记着的个数要有上限。
    const CACHED: usize = 512;

    type Key = (String, bool, bool);
    static CACHE: LazyLock<Mutex<HashMap<Key, Option<Arc<Face>>>>> = LazyLock::new(Mutex::default);
    static INDEX: LazyLock<Vec<Entry>> = LazyLock::new(index);

    /// 系统字体的各种写法（别的语言的名字、空格不一样）→ CoreText 认的族名。
    static ALIASES: LazyLock<HashMap<String, String>> = LazyLock::new(|| {
        let mut out = HashMap::new();
        for family in families() {
            let names = Face::installed(&family, false, false)
                .map(|f| names(&f.name_table()))
                .unwrap_or_default();
            for (id, name) in names {
                if matches!(id, 1 | 16) {
                    out.entry(key(&name)).or_insert_with(|| family.clone());
                }
            }
            out.insert(key(&family), family);
        }
        out
    });

    struct Entry {
        face: Arc<Face>,
        family: Vec<String>,
        /// 全名、PostScript 名、排印上的族名（一族好几种粗细）。
        other: Vec<String>,
    }

    /// 大小写、空格不算数。
    fn key(name: &str) -> String {
        name.chars()
            .filter(|c| !c.is_whitespace())
            .flat_map(char::to_lowercase)
            .collect()
    }

    fn index() -> Vec<Entry> {
        let mut files: Vec<_> = std::fs::read_dir(BUNDLED)
            .into_iter()
            .flatten()
            .filter_map(|f| Some(f.ok()?.path()))
            .collect();
        files.sort();
        files
            .iter()
            .flat_map(|p| Face::in_file(p))
            .map(|face| {
                let (mut family, mut other) = (vec![], vec![]);
                for (id, name) in names(&face.name_table()) {
                    if id == 1 { &mut family } else { &mut other }.push(key(&name));
                }
                Entry {
                    face: Arc::new(face),
                    family,
                    other,
                }
            })
            .collect()
    }

    /// `name` 表里各种语言的族名（1）、全名（4）、PostScript 名（6）、排印族名（16）。
    fn names(table: &[u8]) -> Vec<(u16, String)> {
        let short = |at: usize| Some(u16::from_be_bytes(table.get(at..at + 2)?.try_into().ok()?));
        let record = |i: usize| {
            let at = 6 + i * 12;
            let (platform, id) = (short(at)?, short(at + 6)?);
            if !matches!(platform, 0 | 3) || !matches!(id, 1 | 4 | 6 | 16) {
                return None;
            }
            let start = short(4)? as usize + short(at + 10)? as usize;
            let units: Vec<_> = table
                .get(start..start + short(at + 8)? as usize)?
                .as_chunks::<2>()
                .0
                .iter()
                .map(|b| u16::from_be_bytes(*b))
                .collect();
            Some((id, String::from_utf16(&units).ok()?))
        };
        (0..short(2).unwrap_or(0) as usize)
            .filter_map(record)
            .collect()
    }

    fn bundled(name: &str, bold: bool, italic: bool) -> Option<Arc<Face>> {
        let name = key(name);
        let pick = |of: fn(&Entry) -> &[String]| {
            INDEX
                .iter()
                .filter(|e| of(e).contains(&name))
                .min_by_key(|e| (e.face.italic() != italic, e.face.bold() != bold))
        };
        pick(|e| &e.family)
            .or_else(|| pick(|e| &e.other))
            .map(|e| e.face.clone())
    }

    /// 系统的苹方 PowerPoint 认不到（实测）。
    fn pingfang(name: &str) -> bool {
        let name = key(name);
        name.starts_with("pingfang") || name.starts_with("苹方") || name.starts_with("蘋方")
    }

    fn known(name: &str, bold: bool, italic: bool) -> Option<Arc<Face>> {
        let name = name.trim();
        if name.is_empty() || pingfang(name) {
            return None;
        }
        let at = (name.to_owned(), bold, italic);
        let cache = || CACHE.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(face) = cache().get(&at) {
            return face.clone();
        }
        let face = Face::installed(name, bold, italic)
            .map(Arc::new)
            .or_else(|| bundled(name, bold, italic))
            .or_else(|| Face::installed(ALIASES.get(&key(name))?, bold, italic).map(Arc::new));
        let mut cache = cache();
        if cache.len() >= CACHED {
            cache.clear();
        }
        cache.insert(at, face.clone());
        face
    }

    /// grid.pptx 的 PowerPoint 实测行高：这些已经量过的字体在 100% 行距时是
    /// 1.2 个字号。其余字体用 CoreText 自然行高（包括上伸、下伸和行间距）。
    pub(crate) fn line_height(face: &Face) -> f64 {
        match face.family() {
            "Arial" | "Microsoft YaHei" | "Georgia" | "Songti SC" | "Calibri" | "DengXian"
            | "Helvetica Neue" | "SimHei" | "Times New Roman" | "STSong" | "Cambria"
            | "Verdana" | "Hiragino Sans GB" => 1.2,
            _ => face.line_height(),
        }
    }

    /// 量字用的字体。认不得的 PowerPoint 先换成 Calibri，它没有的字形（中文）再由 [`spare`] 顶上：引号因此是西文的宽。
    pub(crate) fn find(
        name: &str,
        east_asian: bool,
        bold: bool,
        italic: bool,
    ) -> Option<Arc<Face>> {
        let name = if east_asian && name.trim().is_empty() {
            UNSET_EAST_ASIAN
        } else {
            name
        };
        known(name, bold, italic).or_else(|| known(DEFAULT_LATIN, bold, italic))
    }

    /// 字体里没有的中文字形用微软雅黑。
    pub(crate) fn spare(bold: bool) -> Option<Arc<Face>> {
        known(DEFAULT_EAST_ASIAN, bold, false)
    }

    /// 认得的是 `None`；不认得的给它会换成的字体。没装 PowerPoint 时说不准它自带什么，只认得出苹方。
    pub(crate) fn replaced(name: &str, east_asian: bool) -> Option<String> {
        if name.trim().is_empty()
            || known(name, false, false).is_some()
            || (!pingfang(name) && !Path::new(BUNDLED).is_dir())
        {
            return None;
        }
        Some(
            if east_asian {
                "微软雅黑"
            } else {
                DEFAULT_LATIN
            }
            .into(),
        )
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn recognized() {
            // 系统的：中英文名、大小写、空格。
            for name in ["Arial", "ARIAL", "Songti SC", "songti  sc", "宋体-简", ""] {
                assert_eq!(replaced(name, true), None, "{name}");
            }
            // 苹方系统里有，PowerPoint 认不到。
            for name in ["PingFang SC", "pingfangsc", "苹方-简", "PingFang TC"] {
                assert_eq!(replaced(name, true).as_deref(), Some("微软雅黑"), "{name}");
            }
            if !Path::new(BUNDLED).is_dir() {
                println!("没有 PowerPoint，跳过它自带的字体");
                assert_eq!(replaced("不存在的字体", true), None);
                return;
            }
            for name in [
                "微软雅黑",
                "Microsoft YaHei",
                "microsoft yahei",
                "MicrosoftYaHei",
                "等线",
                "DengXian",
                "黑体",
                "Calibri",
                "Calibri Light",
                "Cambria",
            ] {
                assert_eq!(replaced(name, true), None, "{name}");
            }
            assert_eq!(replaced("不存在的字体", true).as_deref(), Some("微软雅黑"));
            assert_eq!(replaced("No Such Font", false).as_deref(), Some("Calibri"));
        }

        #[test]
        fn weights() {
            let wide = |name, bold| {
                find(name, false, bold, false)
                    .unwrap()
                    .advance('a')
                    .unwrap()
            };
            assert!(wide("Helvetica Neue", true) > wide("Helvetica Neue", false));
            // 连着排有字偶距，比一个个加起来窄。
            let arial = find("Arial", false, false, false).unwrap();
            let pair: f64 = arial.advances(&['A', 'V']).unwrap().iter().sum();
            assert!(pair < arial.advance('A').unwrap() + arial.advance('V').unwrap());
            assert_eq!(arial.advance('中'), None);
        }

        #[test]
        fn broken_name_tables() {
            assert!(names(&[]).is_empty());
            assert!(names(&[0xff; 40]).is_empty());
            assert!(names(&[0, 0, 0xff, 0xff, 0, 6, 0, 3]).is_empty());
        }
    }
}
