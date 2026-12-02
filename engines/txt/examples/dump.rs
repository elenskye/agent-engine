//! 打印一份文件读出来的样子，给人核对：元数据、目录、每个单元的位置、种类、HTML 线索、分页点和文字开头。
//! `cargo run --example dump -- <文件> [最多几个单元，默认 80]`

fn main() {
    let mut args = std::env::args().skip(1);
    let Some(path) = args.next() else {
        eprintln!("用法：cargo run --example dump -- <文件> [最多几个单元]");
        return;
    };
    let max: usize = args.next().and_then(|n| n.parse().ok()).unwrap_or(80);
    let doc = match engine_txt::open(&path, &engine_txt::Options::default()) {
        Ok(d) => d,
        Err(e) => {
            println!("读不了：{e}（{}）", e.kind());
            return;
        }
    };
    let m = &doc.meta;
    println!(
        "{}｜书名 {:?}｜作者 {:?}｜出版 {:?}｜语言 {:?}｜标识 {:?}｜页码 {:?}｜{} 个单元",
        doc.format.label(),
        m.title,
        m.creators,
        m.publisher,
        m.language,
        m.identifier,
        m.page_source,
        doc.units.len()
    );
    for w in &m.warnings {
        println!("提示：{w}");
    }
    if !m.tags.is_empty() {
        println!("标签：{}", m.tags.join("、"));
    }
    fn tree(items: &[engine_txt::OutlineItem], depth: usize) {
        for it in items {
            println!("{}- {}（{}）", "  ".repeat(depth), it.title, it.loc.label());
            tree(&it.children, depth + 1);
        }
    }
    println!("目录：");
    tree(&doc.outline, 1);
    for (i, u) in doc.units.iter().take(max).enumerate() {
        let head: String = u
            .text
            .chars()
            .take(60)
            .collect::<String>()
            .replace('\n', "⏎");
        let html = u
            .html
            .as_ref()
            .map(|h| {
                format!(
                    " <{}{}{}>",
                    h.tag,
                    if h.semantics.is_empty() {
                        String::new()
                    } else {
                        format!(" {}", h.semantics.join(","))
                    },
                    if h.emphatic { " 粗" } else { "" }
                )
            })
            .unwrap_or_default();
        let breaks: Vec<String> = u
            .breaks
            .iter()
            .map(|b| format!("{}@{}", b.page, b.at))
            .collect();
        let notes: Vec<String> = u
            .noterefs
            .iter()
            .map(|n| format!("[{}]→{}", n.marker, n.target))
            .collect();
        println!(
            "{i:>4} {:?}{html} 〔{}〕{}{} {head}",
            u.kind,
            u.loc.label(),
            if breaks.is_empty() {
                String::new()
            } else {
                format!(" 页{}", breaks.join(","))
            },
            if notes.is_empty() {
                String::new()
            } else {
                format!(" 注{}", notes.join(","))
            },
        );
    }
}
