//! 在终端里看「读」的结果，只要给模型的文字（命令行 `engine-word call word_read` 交回整份 JSON）：
//!
//!   cargo run --example read -- <文件.docx> [从第几段起] [最多几段]
//!
//! 列正文、脚注和尾注、页眉页脚、批注，写法和给模型的一样。

use engine_word::read::Parts;
use engine_word::{Document, ReadOptions};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = std::env::args().skip(1);
    let path = args
        .next()
        .ok_or("用法：cargo run --example read -- <文件.docx> [从第几段起] [最多几段]")?;
    let mut opts = ReadOptions {
        parts: Parts::ALL,
        ..Default::default()
    };
    if let Some(from) = args.next() {
        opts.from = from.parse()?;
    }
    if let Some(limit) = args.next() {
        opts.limit = limit.parse()?;
    }
    let doc = Document::open(&std::fs::read(&path)?)?;
    print!("{}", doc.read(&opts)?.to_text());
    Ok(())
}
