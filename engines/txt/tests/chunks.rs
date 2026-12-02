//! 切块（v0.4.0）：每份能读的生成样本，几种块大小下每个字都在、只在一块里，块不超过上限，编号不重，位置写得出来。

use std::collections::HashSet;

use engine_txt::Options;
use engine_txt::samples;

#[test]
fn every_sample_chunks_cleanly() {
    let mut read = 0;
    for s in samples::generate() {
        let Ok(doc) = engine_txt::from_bytes(&s.bytes, Some(s.name), &Options::default()) else {
            continue;
        };
        read += 1;
        let want: String = doc
            .units
            .iter()
            .flat_map(|u| u.text.chars())
            .filter(|c| !c.is_whitespace())
            .collect();
        for max in [1, 40, 600, 100_000] {
            let chunks = doc.chunks(max);
            let got: String = chunks
                .iter()
                .flat_map(|c| c.text.chars())
                .filter(|c| !c.is_whitespace())
                .collect();
            assert_eq!(got, want, "{} max {max}：字对不上", s.name);
            let mut keys = HashSet::new();
            let mut at = 0;
            for c in &chunks {
                assert!(
                    c.chars <= max && c.chars > 0,
                    "{} max {max}：{} 字",
                    s.name,
                    c.chars
                );
                assert!(
                    keys.insert(c.key.clone()),
                    "{} max {max}：编号重了 {}",
                    s.name,
                    c.key
                );
                assert!(
                    c.units.start <= at && c.units.end > c.units.start,
                    "{} max {max}：区间不连着",
                    s.name
                );
                at = at.max(c.units.end);
                assert!(!c.label().is_empty());
            }
            assert!(
                chunks.is_empty() || at == doc.units.len(),
                "{} max {max}：没盖住全部单元",
                s.name
            );
        }
    }
    assert!(read > 10, "能读的样本太少：{read}");
}
