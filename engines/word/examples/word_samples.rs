//! 写出样本文档，拿去 Word 里看或给别的工具用。
//!
//!   cargo run --example word_samples --features samples [输出目录]
//!
//! 输出目录默认是本仓库的 `samples/out/`（不进 Git）。写出 `sample.docx`、`real-like.docx`、
//! `thesis-like.docx`、`polish.docx`（润色样本）、`created-*.docx`（中性文档用素净、App 交的样子、两种模板生成的）
//! `v05-*.docx`（v0.5 专用样本）、`v10-*.docx`（对比样本）和合成规范 `thesis-sample.spec.json`；同名文件直接覆盖。

use std::path::PathBuf;

use engine_word::samples;

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let dir = match std::env::args().nth(1) {
        Some(d) => PathBuf::from(d),
        None => std::env::var_os("CARGO_MANIFEST_DIR")
            .map(PathBuf::from)
            .unwrap_or_default()
            .join("samples/out"),
    };
    std::fs::create_dir_all(&dir)?;
    for (name, pkg) in samples::all().into_iter().chain(samples::more()) {
        let path = dir.join(format!("{name}.docx"));
        std::fs::write(&path, pkg.write()?)?;
        println!("{}", path.display());
    }
    for (name, pkg) in samples::v05() {
        let path = dir.join(format!("v05-{name}.docx"));
        std::fs::write(&path, pkg.write()?)?;
        println!("{}", path.display());
    }
    // 清稿用的脏样本
    let path = dir.join("v10-dirty.docx");
    std::fs::write(&path, samples::build_dirty().write()?)?;
    println!("{}", path.display());
    for (name, pkg) in samples::v10() {
        let path = dir.join(format!("v10-{name}.docx"));
        std::fs::write(&path, pkg.write()?)?;
        println!("{}", path.display());
    }
    for (name, pkg) in samples::v14_readback() {
        let path = dir.join(format!("v14-{name}.docx"));
        std::fs::write(&path, pkg.write()?)?;
        println!("{}", path.display());
    }
    // 图片
    for (name, pkg) in samples::v11_images() {
        let path = dir.join(format!("v11-{name}.docx"));
        std::fs::write(&path, pkg.write()?)?;
        println!("{}", path.display());
    }
    // 脚注、尾注
    for (name, pkg) in samples::v12_notes() {
        let path = dir.join(format!("v12-{name}.docx"));
        std::fs::write(&path, pkg.write()?)?;
        println!("{}", path.display());
    }
    // 域（存着的是旧结果）
    let path = dir.join("v12-fields.docx");
    std::fs::write(&path, samples::build_fields().write()?)?;
    println!("{}", path.display());
    // 生成：同一份中性文档，素净、App 交的样子、两种模板（Pith 的合成论文、润色样本）
    let doc = samples::neutral_doc();
    let media = samples::neutral_media();
    let made = |look: Option<engine_word::neutral::Look>, template: Option<Vec<u8>>| {
        let mut d = doc.clone();
        if let Some(l) = look {
            d.look = l;
        }
        let opts = engine_word::create::Options {
            media: media.clone(),
            template,
            ..Default::default()
        };
        engine_word::create::docx(&d, &opts)
    };
    for (name, created) in [
        ("created-plain", made(None, None)?),
        ("created-look", made(Some(samples::neutral_look()), None)?),
        (
            "created-template",
            made(None, Some(samples::build().write()?))?,
        ),
        (
            "created-template-polish",
            made(None, Some(samples::build_polish().write()?))?,
        ),
    ] {
        let path = dir.join(format!("{name}.docx"));
        std::fs::write(&path, &created.bytes)?;
        println!("{}", path.display());
    }
    let spec = dir.join("thesis-sample.spec.json");
    std::fs::write(&spec, samples::THESIS_SPEC)?;
    println!("{}", spec.display());
    Ok(())
}
