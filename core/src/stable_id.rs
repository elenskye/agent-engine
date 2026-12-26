//! 段落的稳定编号（`docs/design.md` §11，`docs/decisions.md`「段落的稳定编号」）：按一段自己的字算一个 8 位的短编号。
//!
//! 文件别处增、删、改、挪，这一段的编号不变；这一段自己的字改了，编号就变（App 再按内容去找）。
//! 换编码、换行、段首缩进、全角半角不影响编号。一份文件里同样的字（或撞了号）照先后加 `-2`、`-3`。
//!
//! **编号给出去就不能变**：统一字的规矩和算法都写死在这里，不跟着 find 的归一化走；
//! 测试里写死了几组字和编号，谁改了算法就过不了。

use std::collections::HashMap;

/// 编号用的字母表（Crockford base32 的小写：去掉 i、l、o、u，不容易看混）。
const ALPHABET: &[u8; 32] = b"0123456789abcdefghjkmnpqrstvwxyz";

/// 统一后的字（编号就是按它算的）：去掉所有空白（Rust 的 `char::is_whitespace`，含全角空格、换行），
/// 全角的 ASCII（U+FF01「！」到 U+FF5E「～」）换成半角。
pub fn normalized(text: &str) -> String {
    text.chars()
        .filter(|c| !c.is_whitespace())
        .map(|c| match c {
            '\u{ff01}'..='\u{ff5e}' => char::from_u32(c as u32 - 0xfee0).unwrap_or(c),
            _ => c,
        })
        .collect()
}

/// 一段字的编号（不带重复的后缀）：8 个字母和数字（40 位）。
pub fn of(text: &str) -> String {
    let h = fmix64(fnv1a64(normalized(text).as_bytes()));
    let bits = h >> 24;
    (0..8)
        .rev()
        .map(|i| ALPHABET[((bits >> (5 * i)) & 31) as usize] as char)
        .collect()
}

/// 一份文件里依次每段的编号：同一个编号第二次出现起加 `-2`、`-3`……，一份文件之内不重。
pub fn assign<'a, I>(texts: I) -> Vec<String>
where
    I: IntoIterator<Item = &'a str>,
{
    let mut seen: HashMap<String, u32> = HashMap::new();
    texts
        .into_iter()
        .map(|t| {
            let id = of(t);
            let n = seen.entry(id.clone()).or_insert(0);
            *n += 1;
            if *n == 1 { id } else { format!("{id}-{n}") }
        })
        .collect()
}

/// FNV-1a 64 位。
pub(crate) fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

/// MurmurHash3 的收尾（让相近的字算出的位散开）。
fn fmix64(mut k: u64) -> u64 {
    k ^= k >> 33;
    k = k.wrapping_mul(0xff51_afd7_ed55_8ccd);
    k ^= k >> 33;
    k = k.wrapping_mul(0xc4ce_b9fe_1a85_ec53);
    k ^= k >> 33;
    k
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 写死的编号：改了统一字的规矩或算法，这里就过不了（编号给出去就不能变）。
    #[test]
    fn ids_never_change() {
        for (text, id) in FROZEN {
            assert_eq!(of(text), *id, "{text:?}");
        }
    }

    /// 2026-11-29 定下，另用 Python 照同一算法算过一遍。
    const FROZEN: &[(&str, &str)] = &[
        ("", "xz81yr5t"),
        ("天色渐渐暗下来，街上的灯一盏一盏亮了。", "660wsxxg"),
        (
            "It was the best of times, it was the worst of times.",
            "8b9bv0kc",
        ),
        ("第三回 托内兄如海荐西宾 接外孙贾母惜孤女", "03dy57mb"),
        ("（本章完）", "095n0bh0"),
    ];

    #[test]
    fn whitespace_and_width_do_not_matter() {
        let a = of("天色渐渐暗下来，\n街上的灯一盏一盏亮了。");
        assert_eq!(a, of("　　天色渐渐暗下来，街上的灯一盏一盏亮了。"));
        assert_eq!(a, of("天色渐渐暗下来，\r\n街上的灯一盏一盏亮了。 "));
        assert_eq!(a, of("天色渐渐暗下来,街上的灯一盏一盏亮了。"));
        assert_eq!(of("Ｈｅｌｌｏ，　ｗｏｒｌｄ"), of("Hello, world"));
        // 别的字变了，编号就变；大小写、简繁不统一
        assert_ne!(a, of("天色渐渐暗下来，街上的灯一盏一盏亮起来。"));
        assert_ne!(of("Hello"), of("hello"));
        assert_ne!(of("认知"), of("認知"));
        assert_eq!(a.len(), 8);
        assert!(a.bytes().all(|b| ALPHABET.contains(&b)));
    }

    #[test]
    fn repeats_get_a_suffix_and_others_stay_put() {
        let ids = assign(["甲", "乙", "甲", "（本章完）", "甲"]);
        let jia = of("甲");
        assert_eq!(ids[0], jia);
        assert_eq!(ids[1], of("乙"));
        assert_eq!(ids[2], format!("{jia}-2"));
        assert_eq!(ids[4], format!("{jia}-3"));
        // 前面插一段、删一段、改一段，没动的段编号不变
        let before = assign(["一", "二", "三", "四"]);
        let after = assign(["零", "一", "二改了", "四"]);
        assert_eq!(after[1], before[0]);
        assert_eq!(after[3], before[3]);
        assert_ne!(after[2], before[1]);
    }

    #[test]
    fn few_collisions_on_many_paragraphs() {
        // 二十万段不同的字，40 位的编号撞号的期望约 0.02 对
        let mut seen = std::collections::HashSet::new();
        let mut clashes = 0;
        for i in 0..200_000u32 {
            if !seen.insert(of(&format!("第{i}段：河水在三月里涨起来。"))) {
                clashes += 1;
            }
        }
        assert!(clashes <= 2, "{clashes}");
    }
}
