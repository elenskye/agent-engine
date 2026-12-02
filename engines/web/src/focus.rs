//! 按问题挑段落（`focus`，v0.5，`docs/decisions/0010`）：本机给每段打分，不调模型、不花钱。
//!
//! - 打分是 BM25（k1 1.2、b 0.75），一篇里的段当文档集；分词前照 find 归一化（简繁、全角、大小写）。
//! - 拉丁字母和数字按词；中文、日文两字一组（只有一个字的就一个字）。问题里的「多少」「什么」「the」这类问法的词不算。
//! - 小标题这一段的分数也算给它下面的段（权重减半）：问「方法」时方法那一节的段靠前。小标题自己不挑。
//! - 挑最相关的 [`TOP`] 段（分数不到最高分的 [`FLOOR`] 的不要），照原文顺序；交出去时前后各带一段。

use crate::{Article, Block, BlockKind};
use engine_core::find::normalize;
use std::collections::{HashMap, HashSet};

/// 最多挑几段。
pub const TOP: usize = 8;
/// 分数不到最高分的这么多就不挑（只沾了一个常见词的段不凑数）。
pub const FLOOR: f64 = 0.3;
const K1: f64 = 1.2;
const B: f64 = 0.75;
/// 小标题的分数算给下面的段时的权重。
const HEADING_WEIGHT: f64 = 0.5;
/// 参考文献、注释、相关条目这类小标题下面的段，分数打这个折扣（一条条文献的标题常带着问的词，不该排在正文前面）。
const REFERENCE_WEIGHT: f64 = 0.5;
/// 挑出的是表头时，带上下面几行。
pub const TABLE_ROWS: usize = 12;

/// 挑出的一段。
#[derive(Debug, Clone, PartialEq)]
pub struct Picked {
    /// 在 `Article::blocks` 里的下标。
    pub index: usize,
    pub score: f64,
}

/// 挑的结果。
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Focus {
    /// 挑出的段，照原文顺序；一段都对不上时是空的。
    pub picked: Vec<Picked>,
    /// 一共几段。
    pub total: usize,
}

impl Focus {
    /// 交出去的段，照原文顺序、连着的并成一组：挑出的和前后各一段；挑出的是表格的一行时带上表头，
    /// 挑出的就是表头时带上下面最多 [`TABLE_ROWS`] 行。
    pub fn runs(&self, blocks: &[Block]) -> Vec<Vec<usize>> {
        let total = self.total.min(blocks.len());
        let mut shown: Vec<usize> = Vec::new();
        for p in &self.picked {
            let i = p.index;
            shown.extend([i.wrapping_sub(1), i, i + 1]);
            if blocks.get(i).is_some_and(|b| b.kind == BlockKind::TableRow) {
                let start = table_start(blocks, i);
                shown.push(start);
                if start == i {
                    shown.extend(
                        (i + 1..total)
                            .take(TABLE_ROWS)
                            .take_while(|&j| same_table(&blocks[i], &blocks[j])),
                    );
                }
            }
        }
        shown.retain(|&i| i < total);
        shown.sort_unstable();
        shown.dedup();
        let mut runs: Vec<Vec<usize>> = Vec::new();
        for i in shown {
            match runs.last_mut() {
                Some(run) if run.last().is_some_and(|&j| j + 1 == i) => run.push(i),
                _ => runs.push(vec![i]),
            }
        }
        runs
    }

    pub fn is_picked(&self, index: usize) -> bool {
        self.picked.iter().any(|p| p.index == index)
    }
}

/// 在 `article` 里挑和 `query` 最相关的段（最多 `top` 段）。
pub fn focus(article: &Article, query: &str, top: usize) -> Focus {
    let blocks = &article.blocks;
    let total = blocks.len();
    let query = query_terms(query);
    if query.is_empty() || blocks.is_empty() {
        return Focus {
            picked: Vec::new(),
            total,
        };
    }
    let docs: Vec<HashMap<String, u32>> = blocks.iter().map(|b| counts(&b.text)).collect();
    let lens: Vec<usize> = docs
        .iter()
        .map(|d| d.values().sum::<u32>() as usize)
        .collect();
    let avg = (lens.iter().sum::<usize>() as f64 / total as f64).max(1.0);
    let n = total as f64;
    let idf: HashMap<&str, f64> = query
        .iter()
        .map(|t| {
            let df = docs.iter().filter(|d| d.contains_key(t)).count() as f64;
            (t.as_str(), (1.0 + (n - df + 0.5) / (df + 0.5)).ln())
        })
        .collect();
    let bm25 = |doc: &HashMap<String, u32>, len: usize| -> f64 {
        query
            .iter()
            .map(|t| {
                let tf = *doc.get(t).unwrap_or(&0) as f64;
                if tf == 0.0 {
                    return 0.0;
                }
                idf[t.as_str()] * tf * (K1 + 1.0) / (tf + K1 * (1.0 - B + B * len as f64 / avg))
            })
            .sum()
    };
    // 小标题的分数（按小标题的字算，下面的段共用）
    let mut heading_scores: HashMap<&str, f64> = HashMap::new();
    for (i, b) in blocks.iter().enumerate() {
        if b.kind == BlockKind::Heading {
            heading_scores
                .entry(b.text.as_str())
                .or_insert_with(|| bm25(&docs[i], lens[i]));
        }
    }
    let heading_of = |h: &str| -> f64 { *heading_scores.get(h).unwrap_or(&0.0) };
    let mut scored: Vec<Picked> = blocks
        .iter()
        .enumerate()
        .filter(|(_, b)| b.kind != BlockKind::Heading)
        .map(|(i, b)| {
            let under = b
                .heading_path
                .iter()
                .map(|h| heading_of(h))
                .fold(0.0, f64::max);
            let weight = if b.heading_path.iter().any(|h| is_reference(h)) {
                REFERENCE_WEIGHT
            } else {
                1.0
            };
            Picked {
                index: i,
                score: weight * (bm25(&docs[i], lens[i]) + HEADING_WEIGHT * under),
            }
        })
        .filter(|p| p.score > 0.0)
        .collect();
    scored.sort_by(|a, b| b.score.total_cmp(&a.score).then(a.index.cmp(&b.index)));
    let best = scored.first().map_or(0.0, |p| p.score);
    scored.retain(|p| p.score >= best * FLOOR);
    scored.truncate(top);
    scored.sort_by_key(|p| p.index);
    Focus {
        picked: scored,
        total,
    }
}

/// 参考文献、注释、相关条目、外部链接这类小标题。
fn is_reference(heading: &str) -> bool {
    let h = normalize(heading).text;
    let h = h.trim().trim_end_matches([':', '：']);
    REFERENCE_HEADINGS.contains(&h)
}

const REFERENCE_HEADINGS: &[&str] = &[
    "references",
    "notes",
    "footnotes",
    "citations",
    "sources",
    "bibliography",
    "see also",
    "external links",
    "further reading",
    "notes and references",
    "references and notes",
    "works cited",
    "literature cited",
    "参考文献",
    "参考资料",
    "参考",
    "注释",
    "注解",
    "脚注",
    "参见",
    "相关条目",
    "外部链接",
    "延伸阅读",
    "扩展阅读",
    "参考书目",
    "引用",
];

/// 这一行所在表格的第一行（表头）。
fn table_start(blocks: &[Block], i: usize) -> usize {
    let mut s = i;
    while s > 0
        && blocks[s - 1].kind == BlockKind::TableRow
        && same_table(&blocks[s - 1], &blocks[i])
    {
        s -= 1;
    }
    s
}

/// 两行在同一个表格里（都是表格的行、同一页、同一个小标题下面）。
fn same_table(a: &Block, b: &Block) -> bool {
    b.kind == BlockKind::TableRow && a.page == b.page && a.heading_path == b.heading_path
}

/// 一段交给模型的写法：「〈票价〉第 12 段（相关）：……」。小标题写「（小标题）」，表格一行的格子用「 | 」隔开。
pub(crate) fn line(block: &Block, picked: bool) -> String {
    let tag = match (block.kind, picked) {
        (BlockKind::Heading, _) => "（小标题）",
        (_, true) => "（相关）",
        _ => "",
    };
    let text = if block.kind == BlockKind::TableRow {
        block.text.replace('\t', " | ")
    } else {
        block.text.clone()
    };
    let sep = if block.kind == BlockKind::Code {
        "：\n"
    } else {
        "："
    };
    format!("{}{tag}{sep}{text}", block.label())
}

/// 问题里的词（去重，问法的词去掉；全是问法的词就都留着）。
fn query_terms(query: &str) -> Vec<String> {
    let all = tokens(query);
    let kept: Vec<String> = all
        .iter()
        .filter(|t| !STOP.contains(&t.as_str()))
        .cloned()
        .collect();
    let chosen = if kept.is_empty() { all } else { kept };
    let mut seen = HashSet::new();
    chosen
        .into_iter()
        .filter(|t| seen.insert(t.clone()))
        .collect()
}

fn counts(text: &str) -> HashMap<String, u32> {
    let mut map = HashMap::new();
    for t in tokens(text) {
        *map.entry(t).or_insert(0) += 1;
    }
    map
}

/// 分词：先照 find 归一化；拉丁字母和数字连着的算一个词，中文、日文、韩文两字一组（单独一个字的就一个字）。
pub(crate) fn tokens(text: &str) -> Vec<String> {
    let folded = normalize(text).text;
    let mut out = Vec::new();
    let mut word = String::new();
    let mut cjk: Vec<char> = Vec::new();
    let flush_cjk = |cjk: &mut Vec<char>, out: &mut Vec<String>| {
        match cjk.len() {
            0 => {}
            1 => out.push(cjk[0].to_string()),
            _ => out.extend(cjk.windows(2).map(|w| w.iter().collect::<String>())),
        }
        cjk.clear();
    };
    for c in folded.chars() {
        if is_cjk(c) {
            if !word.is_empty() {
                out.push(stem(std::mem::take(&mut word)));
            }
            cjk.push(c);
        } else if c.is_alphanumeric() {
            flush_cjk(&mut cjk, &mut out);
            word.extend(c.to_lowercase());
        } else {
            flush_cjk(&mut cjk, &mut out);
            if !word.is_empty() {
                out.push(stem(std::mem::take(&mut word)));
            }
        }
    }
    flush_cjk(&mut cjk, &mut out);
    if !word.is_empty() {
        out.push(stem(word));
    }
    out
}

/// 英文词去掉最常见的词尾（复数、-ing、-ed），问「rules」也对得上「rule」。只动纯 ASCII 字母的词。
fn stem(word: String) -> String {
    if !word.bytes().all(|b| b.is_ascii_lowercase()) || word.len() <= 3 {
        return word;
    }
    let w = word.as_str();
    let cut = if let Some(base) = w.strip_suffix("ies").filter(|b| b.len() >= 3) {
        return format!("{base}y");
    } else if w.len() > 5 && w.ends_with("ing") {
        3
    } else if w.len() > 4 && w.ends_with("ed") && !w.ends_with("eed") {
        2
    } else if w.ends_with('s') && !w.ends_with("ss") && !w.ends_with("us") && !w.ends_with("is") {
        1
    } else {
        0
    };
    w[..w.len() - cut].to_string()
}

fn is_cjk(c: char) -> bool {
    matches!(c as u32,
        0x3040..=0x30ff      // 平假名、片假名
        | 0x3400..=0x4dbf    // 汉字扩展 A
        | 0x4e00..=0x9fff    // 汉字
        | 0xac00..=0xd7af    // 韩文
        | 0xf900..=0xfaff    // 兼容汉字
        | 0x20000..=0x3134f) // 汉字扩展 B–G
}

/// 问法的词：问题里有别的词时不算分（「起步多少钱」只看「起步」「少钱」……）。
const STOP: &[&str] = &[
    // 中文两字一组
    "什么", "多少", "怎么", "怎样", "如何", "哪些", "哪个", "哪里", "为什", "是否", "有没", "没有",
    "是不", "不是", "可以", "一下", "这个", "那个", "我们", "你们", "他们", "请问", "告诉", "知道",
    "的是", "是什", "么时", "有哪", "了吗", "是多", "有多", "几个", "一个", // 英文
    "a", "an", "the", "of", "to", "in", "on", "for", "and", "or", "is", "are", "was", "were", "be",
    "what", "which", "who", "how", "why", "when", "where", "does", "do", "did", "it", "its",
    "this", "that", "with", "by", "at", "as", "from", "about",
];

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ExtractOptions, extract};

    fn article(html: &str) -> Article {
        extract(
            html.as_bytes(),
            Some("text/html; charset=utf-8"),
            "https://news.example.com/a",
            &ExtractOptions {
                min_article_chars: 0,
                ..Default::default()
            },
        )
        .unwrap()
    }

    #[test]
    fn tokens_are_words_and_chinese_pairs() {
        assert_eq!(
            tokens("坐地鐵 Line-5 起步價"),
            ["坐地", "地铁", "line", "5", "起步", "步价"]
        );
        assert_eq!(tokens("钱"), ["钱"]);
        assert_eq!(
            tokens("rules started reading studies class bus"),
            ["rule", "start", "read", "study", "class", "bus"]
        );
        assert_eq!(tokens("ＧＤＰ增长"), ["gdp", "增长"]);
        assert!(tokens("，。！").is_empty());
    }

    #[test]
    fn question_words_do_not_count_unless_they_are_all_there_is() {
        assert_eq!(
            query_terms("坐地铁起步多少钱"),
            ["坐地", "地铁", "铁起", "起步", "步多", "少钱"]
        );
        assert_eq!(query_terms("What is the GDP"), ["gdp"]);
        assert_eq!(query_terms("多少"), ["多少"]);
    }

    #[test]
    fn the_paragraph_with_the_answer_comes_first_and_sections_help() {
        let a = article(
            "<html><body><article><h1>五号线</h1>\
             <p>五号线南延段今天开通，地铁公司说客流会很大。</p>\
             <h2>票价</h2><p>起步 2 元可乘 6 公里，之后每增加 10 公里加 1 元。</p>\
             <h2>方法</h2><p>记者走访了沿线车站。</p><p>采访了二十位乘客。</p>\
             <h2>其他</h2><p>明年春季完工。</p></article></body></html>",
        );
        let f = focus(&a, "坐地铁起步多少钱", TOP);
        let best = f
            .picked
            .iter()
            .max_by(|x, y| x.score.total_cmp(&y.score))
            .unwrap();
        assert!(a.blocks[best.index].text.starts_with("起步 2 元"));
        let f = focus(&a, "研究方法", TOP);
        let texts: Vec<&str> = f
            .picked
            .iter()
            .map(|p| a.blocks[p.index].text.as_str())
            .collect();
        assert_eq!(
            texts,
            ["记者走访了沿线车站。", "采访了二十位乘客。"],
            "小标题的分数给了下面的段"
        );
        assert!(focus(&a, "量子计算", TOP).picked.is_empty());
        assert!(focus(&a, "  ", TOP).picked.is_empty());
    }

    fn block(kind: BlockKind) -> Block {
        Block {
            heading_path: Vec::new(),
            paragraph: 1,
            kind,
            text: String::new(),
            page: None,
            key: String::new(),
        }
    }

    #[test]
    fn runs_take_one_block_either_side_and_merge() {
        let blocks = vec![block(BlockKind::Paragraph); 9];
        let f = Focus {
            picked: vec![
                Picked {
                    index: 0,
                    score: 1.0,
                },
                Picked {
                    index: 2,
                    score: 1.0,
                },
                Picked {
                    index: 7,
                    score: 1.0,
                },
            ],
            total: 9,
        };
        assert_eq!(f.runs(&blocks), vec![vec![0, 1, 2, 3], vec![6, 7, 8]]);
    }

    #[test]
    fn table_rows_bring_their_header_and_headers_their_rows() {
        let mut blocks = vec![block(BlockKind::Paragraph); 3];
        blocks.extend(vec![block(BlockKind::TableRow); 20]);
        blocks.push(block(BlockKind::Paragraph));
        let one = |index| Focus {
            picked: vec![Picked { index, score: 1.0 }],
            total: blocks.len(),
        };
        assert_eq!(
            one(9).runs(&blocks),
            vec![vec![3], vec![8, 9, 10]],
            "数据行带上表头"
        );
        assert_eq!(
            one(3).runs(&blocks),
            vec![(2..=15).collect::<Vec<_>>()],
            "表头带上下面 12 行"
        );
    }
}
