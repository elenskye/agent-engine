//! 将代码生成的样本写到 samples/out。
fn main() -> std::io::Result<()> {
    let out = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("samples/out");
    std::fs::create_dir_all(&out)?;
    for (name, bytes) in engine_ppt::samples::all() {
        std::fs::write(out.join(name), bytes)?;
        println!("{name}");
    }
    std::fs::write(out.join("tidal.png"), engine_ppt::samples::picture())?;
    Ok(())
}
