//! 把生成样本写进 `samples/out/`（或第一个参数给的目录）：
//! `cargo run --example samples --features samples`

fn main() -> std::io::Result<()> {
    let dir = std::env::args()
        .nth(1)
        .unwrap_or_else(|| "samples/out".into());
    let paths = engine_image::samples::write_all(std::path::Path::new(&dir))?;
    println!("写了 {} 份样本到 {dir}", paths.len());
    Ok(())
}
