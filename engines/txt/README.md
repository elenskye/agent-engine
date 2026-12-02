# engine-txt

纯文本引擎（Rust 库）：读 txt（猜编码，GBK、Big5 不乱码）、Markdown（Pomelo 见字如面的写法）、EPUB、RTF、字幕 srt / vtt，交回带位置的文字、目录和元数据，并提供统一的 `txt_find`。只读不写；本机的 HTML 文件交给 engine-web。

## 能做什么

```rust
use engine_txt::{Options, Span, READ_CHARS};

let doc = engine_txt::open("国富论.epub", &Options::default())?;
doc.meta.page_source;         // 纸书页码从哪来：EPUB 3 的 page-list、ncx 的 pageList……
doc.outline;                  // 目录树
for unit in &doc.units {
    println!("{}：{}", unit.loc.label(), unit.text);   // Book One › CHAPTER I，第 3 段，第 102 页：……
}
let e = doc.read(Some(&Span::pages("110-115")?), READ_CHARS)?;   // 读几页；e.next 是接着读的范围
let note = engine_txt::open("夜航西飞读后.md", &Options::default())?;
note.meta.tags;               // ["读书", "读书/小说"]
note.units[2].links;          // 柚子链接、嵌入、链接、图片
```

- **txt 和别的文字文件**（`.log`、`.json`、代码……）：编码识别（指定 → BOM → 没有 BOM 的 UTF-16 → UTF-8 → XML 声明 → 猜 GBK、Big5、Shift_JIS 等，在 engine-core），空行或段首缩进分段；位置是行号。小说认得出单独一行的章回标题（「第X回」「第X章」「Chapter N」……）就有目录，能按章读，位置是章回 + 第几段 + 行号。
- **Markdown**：最外层的块各一个单元，位置是标题路径 + 本节第几段 + 起止行；front matter 放元数据。见字如面的写法：`#标签`、柚子链接 `[[…]]`、嵌入 `![[…]]`、`==高亮==`、`> [!NOTE]` 提示框、公式；find 去掉这些记号再比。
- **EPUB**：目录、页码表（四种来源）、段内分页点、注释引用、HTML 线索；位置是章、第几段、纸书页码。按目录、按纸书页码读，接着读不重不漏。有版权保护的报 `drm`；Apple Books 存成文件夹的书也能读。
- **字幕** srt、vtt：一条一个单元，位置是第几条 + 起止时间。**RTF**（macOS）：借系统 `textutil`。
- **转交**：HTML、PDF、Word、表格、幻灯片、图片报 `other_engine`，指到对应引擎的工具。
- **段落的稳定编号**：每个单元一个 8 位的 `key`，按它自己的字算（engine-core 的 `stable_id`），文件别处改了、重读以后不变。
- **find**：engine-core 的统一 find（简繁、全角半角、断词、换行拆开的中文词都能找到，整句找不到按词找）。
- **工具包**：`txt_info`、`txt_outline`、`txt_read`、`txt_find`（清单在 `tools/`，`engine_txt::tools::toolkit()`），接线见 `docs/toolkit.md`；命令行 `engine-txt tools | describe | call`。

```bash
cargo run --bin engine-txt -- call txt_find '{"file":"国富论.epub","query":"pin-maker","pages":"102"}'
```

## App 怎么引用

```toml
[dependencies]
engine-txt = { git = "https://github.com/elenskye/agent-engine", tag = "v1.0.0" }
```

升级改 tag，回退改回上一个 tag。要 Rust 1.88 以上。

## 开发

```bash
./scripts/check.sh txt   # 在仓库根跑
```

```bash
cargo run --example samples --features samples
```

```bash
ENGINE_TXT_LOCAL=$PWD/../../local/txt cargo test --release --features samples --test real_files --test legacy --test pomelo --test baseline --test compare -- --nocapture
```

第二条把生成样本写进 `samples/out/`；第三条读仓库根 `local/txt/` 下的真实副本（不进 Git，来源见 `local/txt/SOURCES.md`），没有就跳过。和 Pith 对照要先跑 `cd ../../local/txt/compare && cargo run --release -- "$PWD/.."`（`docs/compare-epub.md`）。

规则见根上的 `CLAUDE.md` 和本目录的 `CLAUDE.md`。
