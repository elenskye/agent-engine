//! CoreText 的字体度量：按名字找系统字体、从文件建字体（不注册到系统）、取字宽和行高。
//!
//! 声明照 CoreFoundation、CoreText 的头文件手写，只有用到的几个。
use std::{ffi::c_void, os::unix::ffi::OsStrExt, path::Path, ptr};

type Ref = *const c_void;
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct Advance {
    width: f64,
    height: f64,
}
#[repr(C)]
struct Range {
    location: isize,
    length: isize,
}
#[repr(C)]
struct Callbacks {
    _opaque: [u8; 0],
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFTypeDictionaryKeyCallBacks: Callbacks;
    static kCFTypeDictionaryValueCallBacks: Callbacks;
    static kCFTypeSetCallBacks: Callbacks;
    fn CFRelease(v: Ref);
    fn CFAttributedStringCreate(alloc: Ref, text: Ref, attributes: Ref) -> Ref;
    fn CFArrayGetCount(v: Ref) -> isize;
    fn CFArrayGetValueAtIndex(v: Ref, i: isize) -> Ref;
    fn CFDataGetLength(v: Ref) -> isize;
    fn CFDataGetBytePtr(v: Ref) -> *const u8;
    fn CFStringGetLength(v: Ref) -> isize;
    fn CFStringGetCharacters(v: Ref, range: Range, buffer: *mut u16);
    fn CFStringCreateWithCharacters(alloc: Ref, chars: *const u16, len: isize) -> Ref;
    fn CFURLCreateFromFileSystemRepresentation(
        alloc: Ref,
        path: *const u8,
        len: isize,
        directory: u8,
    ) -> Ref;
    fn CFDictionaryCreate(
        alloc: Ref,
        keys: *const Ref,
        values: *const Ref,
        len: isize,
        key_callbacks: *const Callbacks,
        value_callbacks: *const Callbacks,
    ) -> Ref;
    fn CFSetCreate(alloc: Ref, values: *const Ref, len: isize, callbacks: *const Callbacks) -> Ref;
}
#[link(name = "CoreText", kind = "framework")]
unsafe extern "C" {
    static kCTFontFamilyNameAttribute: Ref;
    static kCTFontDisplayNameAttribute: Ref;
    static kCTFontNameAttribute: Ref;
    static kCTFontAttributeName: Ref;
    fn CTLineCreateWithAttributedString(text: Ref) -> Ref;
    fn CTLineGetGlyphRuns(line: Ref) -> Ref;
    fn CTRunGetGlyphCount(run: Ref) -> isize;
    fn CTRunGetAdvances(run: Ref, range: Range, buffer: *mut Advance);
    fn CTRunGetStringIndices(run: Ref, range: Range, buffer: *mut isize);
    fn CTFontDescriptorCreateWithAttributes(attributes: Ref) -> Ref;
    fn CTFontDescriptorCreateMatchingFontDescriptor(descriptor: Ref, mandatory: Ref) -> Ref;
    fn CTFontManagerCopyAvailableFontFamilyNames() -> Ref;
    fn CTFontManagerCreateFontDescriptorsFromURL(url: Ref) -> Ref;
    fn CTFontCreateWithFontDescriptor(descriptor: Ref, size: f64, matrix: Ref) -> Ref;
    fn CTFontCreateCopyWithSymbolicTraits(
        font: Ref,
        size: f64,
        matrix: Ref,
        value: u32,
        mask: u32,
    ) -> Ref;
    fn CTFontGetSymbolicTraits(font: Ref) -> u32;
    fn CTFontCopyFamilyName(font: Ref) -> Ref;
    fn CTFontGetAscent(font: Ref) -> f64;
    fn CTFontGetDescent(font: Ref) -> f64;
    fn CTFontGetLeading(font: Ref) -> f64;
    fn CTFontCopyTable(font: Ref, tag: u32, options: u32) -> Ref;
    fn CTFontGetGlyphsForCharacters(
        font: Ref,
        chars: *const u16,
        glyphs: *mut u16,
        count: isize,
    ) -> bool;
    fn CTFontGetAdvancesForGlyphs(
        font: Ref,
        orientation: u32,
        glyphs: *const u16,
        advances: *mut Advance,
        count: isize,
    ) -> f64;
}

const ITALIC: u32 = 1;
const BOLD: u32 = 2;
/// 量的时候用的字号，够大就没有取整、点阵字形的影响。
const SIZE: f64 = 1000.0;

/// 一个自己持有的 CF 对象，非空，丢掉时放掉一次。
struct Owned(Ref);
impl Owned {
    /// `v` 是某个 Create、Copy 函数刚交回的：归调用方，或者是空。
    fn new(v: Ref) -> Option<Self> {
        if v.is_null() { None } else { Some(Self(v)) }
    }
}
impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: `new` 只收归我们的非空引用，且 `Owned` 不能复制，所以只放一次。
        unsafe { CFRelease(self.0) }
    }
}

/// 一个字体（某一种粗细、斜体）。
pub(crate) struct Face(Owned, String);
// SAFETY: 族名是 Rust 字符串，CTFont 不可变；Apple 的文档写明字体对象可以在几个线程里同时用，CFRelease 也是线程安全的。
unsafe impl Send for Face {}
// SAFETY: 同上。
unsafe impl Sync for Face {}

fn string(s: &str) -> Option<Owned> {
    let units: Vec<u16> = s.encode_utf16().collect();
    // SAFETY: 指针和长度来自同一个活着的 Vec，函数把内容拷走。
    Owned::new(unsafe {
        CFStringCreateWithCharacters(ptr::null(), units.as_ptr(), units.len() as isize)
    })
}

/// 系统里装了的字体的族名。
pub(crate) fn families() -> Vec<String> {
    // SAFETY: 数组归我们，函数结束才放掉；里面都是 CFString，长度和缓冲区配套。
    unsafe {
        let Some(list) = Owned::new(CTFontManagerCopyAvailableFontFamilyNames()) else {
            return vec![];
        };
        (0..CFArrayGetCount(list.0))
            .map(|i| {
                let name = CFArrayGetValueAtIndex(list.0, i);
                let length = CFStringGetLength(name);
                let mut units = vec![0; length as usize];
                let all = Range {
                    location: 0,
                    length,
                };
                CFStringGetCharacters(name, all, units.as_mut_ptr());
                String::from_utf16_lossy(&units)
            })
            .collect()
    }
}

impl Face {
    fn new(font: Owned) -> Self {
        // SAFETY: 字体活着；Copy 返回归我们的 CFString，拷出 UTF-16 后释放。
        let family = unsafe {
            Owned::new(CTFontCopyFamilyName(font.0)).map(|name| {
                let length = CFStringGetLength(name.0);
                let mut units = vec![0; length as usize];
                CFStringGetCharacters(
                    name.0,
                    Range {
                        location: 0,
                        length,
                    },
                    units.as_mut_ptr(),
                );
                String::from_utf16_lossy(&units)
            })
        }
        .unwrap_or_default();
        Self(font, family)
    }

    pub fn family(&self) -> &str {
        &self.1
    }

    fn create(descriptor: Ref) -> Option<Self> {
        // SAFETY: 调用处给的都是活着的 CTFontDescriptor；matrix 允许是空。
        Owned::new(unsafe { CTFontCreateWithFontDescriptor(descriptor, SIZE, ptr::null()) })
            .map(Self::new)
    }

    /// 系统里装了的字体，按族名、全名、PostScript 名找；没有就是 `None`，不给替身。
    pub fn installed(name: &str, bold: bool, italic: bool) -> Option<Self> {
        let value = string(name)?;
        // SAFETY: 系统导出的常量字符串，进程里一直有效。
        let keys = unsafe {
            [
                kCTFontFamilyNameAttribute,
                kCTFontDisplayNameAttribute,
                kCTFontNameAttribute,
            ]
        };
        let found = keys.into_iter().find_map(|key| {
            // SAFETY: 键和值各一个、都活着，长度写 1；用 CFType 的回调，字典和集合自己留一份引用。
            // 中间的对象都由 `Owned` 放掉，CreateMatching 交回的归我们。
            unsafe {
                let attributes = Owned::new(CFDictionaryCreate(
                    ptr::null(),
                    &key,
                    &value.0,
                    1,
                    &raw const kCFTypeDictionaryKeyCallBacks,
                    &raw const kCFTypeDictionaryValueCallBacks,
                ))?;
                let must = Owned::new(CFSetCreate(
                    ptr::null(),
                    &key,
                    1,
                    &raw const kCFTypeSetCallBacks,
                ))?;
                let wanted = Owned::new(CTFontDescriptorCreateWithAttributes(attributes.0))?;
                Owned::new(CTFontDescriptorCreateMatchingFontDescriptor(
                    wanted.0, must.0,
                ))
            }
        })?;
        let face = Self::create(found.0)?;
        let traits = if bold { BOLD } else { 0 } | if italic { ITALIC } else { 0 };
        if traits == 0 {
            return Some(face);
        }
        // SAFETY: 字体活着；没有这种变体时交回空，就用原来的。
        let variant = Owned::new(unsafe {
            CTFontCreateCopyWithSymbolicTraits(face.0.0, SIZE, ptr::null(), traits, traits)
        });
        Some(variant.map_or(face, Self::new))
    }

    /// 一个字体文件里的全部字体。
    pub fn in_file(path: &Path) -> Vec<Self> {
        let bytes = path.as_os_str().as_bytes();
        // SAFETY: 路径的指针和长度配套，内容被拷走；URL 由 `Owned` 放掉。
        let descriptors = unsafe {
            Owned::new(CFURLCreateFromFileSystemRepresentation(
                ptr::null(),
                bytes.as_ptr(),
                bytes.len() as isize,
                0,
            ))
            .and_then(|url| Owned::new(CTFontManagerCreateFontDescriptorsFromURL(url.0)))
        };
        let Some(descriptors) = descriptors else {
            return vec![];
        };
        // SAFETY: 数组活着。
        let count = unsafe { CFArrayGetCount(descriptors.0) };
        (0..count)
            // SAFETY: 下标在范围里；取出的是借来的引用，数组活着时有效，字体建好后自己留引用。
            .filter_map(|i| Self::create(unsafe { CFArrayGetValueAtIndex(descriptors.0, i) }))
            .collect()
    }

    pub fn bold(&self) -> bool {
        self.traits() & BOLD != 0
    }
    pub fn italic(&self) -> bool {
        self.traits() & ITALIC != 0
    }
    fn traits(&self) -> u32 {
        // SAFETY: 字体活着。
        unsafe { CTFontGetSymbolicTraits(self.0.0) }
    }

    /// 字体文件里的 `name` 表，原样的字节。
    pub fn name_table(&self) -> Vec<u8> {
        // SAFETY: 字体活着；交回的 CFData 归我们，拷完才放掉；长度和指针来自同一个 CFData，空表不取。
        unsafe {
            let Some(data) = Owned::new(CTFontCopyTable(self.0.0, u32::from_be_bytes(*b"name"), 0))
            else {
                return vec![];
            };
            let len = CFDataGetLength(data.0);
            let start = CFDataGetBytePtr(data.0);
            if len <= 0 || start.is_null() {
                return vec![];
            }
            std::slice::from_raw_parts(start, len as usize).to_vec()
        }
    }

    /// 字体的自然行高，以字号为 1。
    pub fn line_height(&self) -> f64 {
        // SAFETY: self 持有活着的 CTFont，三个函数只读其度量。
        unsafe {
            (CTFontGetAscent(self.0.0) + CTFontGetDescent(self.0.0) + CTFontGetLeading(self.0.0))
                / SIZE
        }
    }

    /// 一个字多宽，以字号为 1；没有这个字形的是 `None`。
    pub fn advance(&self, c: char) -> Option<f64> {
        let mut units = [0; 2];
        let count = c.encode_utf16(&mut units).len();
        let mut glyphs = [0; 2];
        let mut advance = Advance::default();
        // SAFETY: 两个数组都至少有 `count` 个；宽度只量第一个字形（代理对的第二个总是 0），收的地方也是一个。
        unsafe {
            if !CTFontGetGlyphsForCharacters(
                self.0.0,
                units.as_ptr(),
                glyphs.as_mut_ptr(),
                count as isize,
            ) || glyphs[0] == 0
            {
                return None;
            }
            CTFontGetAdvancesForGlyphs(self.0.0, 0, glyphs.as_ptr(), &mut advance, 1);
        }
        Some(advance.width / SIZE)
    }

    /// 连着排的一串字各多宽（带字偶距），以字号为 1；没有的字形由系统找别的字体代。排不出来是 `None`。
    pub fn advances(&self, chars: &[char]) -> Option<Vec<f64>> {
        // 第几个 UTF-16 单元是第几个字。
        let mut owner = vec![];
        for (i, c) in chars.iter().enumerate() {
            owner.extend(std::iter::repeat_n(i, c.len_utf16()));
        }
        let text = string(&chars.iter().collect::<String>())?;
        let mut out = vec![0.0; chars.len()];
        // SAFETY: 键是系统导出的常量，值是活着的字体，各一个、长度写 1。Create 交回的都由 `Owned` 放掉；run 是
        // 从数组借的，`line` 活着时有效。两个缓冲区都照 run 自己报的个数开，长度写 0 表示全取。
        unsafe {
            let attributes = Owned::new(CFDictionaryCreate(
                ptr::null(),
                &raw const kCTFontAttributeName,
                &self.0.0,
                1,
                &raw const kCFTypeDictionaryKeyCallBacks,
                &raw const kCFTypeDictionaryValueCallBacks,
            ))?;
            let styled = Owned::new(CFAttributedStringCreate(ptr::null(), text.0, attributes.0))?;
            let line = Owned::new(CTLineCreateWithAttributedString(styled.0))?;
            let runs = CTLineGetGlyphRuns(line.0);
            for i in 0..CFArrayGetCount(runs) {
                let run = CFArrayGetValueAtIndex(runs, i);
                let count = CTRunGetGlyphCount(run).max(0) as usize;
                let all = || Range {
                    location: 0,
                    length: 0,
                };
                let mut advances = vec![Advance::default(); count];
                let mut indices = vec![0isize; count];
                CTRunGetAdvances(run, all(), advances.as_mut_ptr());
                CTRunGetStringIndices(run, all(), indices.as_mut_ptr());
                for (advance, at) in advances.iter().zip(indices) {
                    if let Some(&i) = owner.get(at as usize) {
                        out[i] += advance.width / SIZE;
                    }
                }
            }
        }
        Some(out)
    }
}
