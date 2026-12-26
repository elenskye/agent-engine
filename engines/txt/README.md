# engine-txt

纯文本引擎（Rust 库）：读 txt（自己认 GBK、Big5、UTF-16 等编码，认出小说的章回）、Markdown（含 Pomelo 见字如面、Obsidian 的写法）、EPUB（目录、纸书页码、注释）、字幕 srt / vtt、RTF（只在 Mac），交回带位置的文字、目录和元数据；`txt_find` 找原话或按正则找；`txt_edit` 改纯文本、Markdown、字幕里的几处字，照原编码、BOM、换行交回新文件。本机的 HTML 文件交给 engine-web。

```rust
use engine_txt::Options;

let doc = engine_txt::open("国富论.epub", &Options::default())?;
for unit in &doc.units {
    println!("{}：{}", unit.loc.label(), unit.text);   // Book One › CHAPTER I，第 3 段，第 102 页：……
}
for chunk in doc.chunks(1500) {                       // 切成每块不超过 1500 字（知识库用）
    println!("{}", chunk.label());
}
```

```bash
engine call txt_find '{"file":"国富论.epub","query":"pin-maker","pages":"102"}'
```

- 工具：`txt_info`、`txt_outline`、`txt_read`、`txt_find`、`txt_edit`，清单在 `tools/`。
- 设计 `docs/design.md`，接线 `docs/toolkit.md`，为什么这样做 `docs/decisions.md`。

## 引用

```toml
engine-txt = { git = "https://github.com/elenskye/agent-engine", tag = "v<版本>" }
```

## 开发

```bash
./scripts/check.sh txt                       # 在仓库根跑
cd engines/txt                               # 下面两条在这里跑
cargo run --example samples --features samples   # 生成样本写进 samples/out/
ENGINE_TXT_LOCAL=$PWD/../../local/txt cargo test --release --features samples --test real_files --test pomelo --test baseline -- --nocapture
```

最后一条读仓库根 `local/txt/` 下的真实文件（不进 Git），没有就跳过。规则见根上的 `CLAUDE.md` 和本目录的 `CLAUDE.md`。
