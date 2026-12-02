# 0007 EPUB 怎么读成单元

2026-11-28 本机 Claude 定（v0.3.0 Phase 2；读法和数据结构是实现细节，不用问站主）。读法照搬 Pith concept-engine 的 `epub.rs`，下面是搬过来时定的事和故意和 Pith 不一样的地方。用生成样本和站主给的九本书核对过（`tests/epub.rs`、`tests/real_files.rs`）。

## 块和单元一一对应

Pith 的一块就是本引擎的一个单元，**没有字的块也留着**：只剩分页点的块（`html.tag` 是 `#page`）、只带 id 的空块（calibre 每章末尾的分页 `div`、`<li id="n1"><p>…</p></li>` 里的 `li`、带 id 的 `body`）。

- 为什么：Pith 接入时要能逐块对出不变；目录项和注释的 `#id` 落在这些空块上，丢了就对不上；分页点也在上面。
- 代价：单元里有没有字的（九本真书里大多不到 2%，《国富论》杨敬年译本 4%）。find 不会命中它们；`txt_read` 在 Phase 4 跳过它们。
- 段号：标题和空块的 `paragraph` 是 0，不占号。

## 位置

- 按字节（Pith 按字）。换算：Pith 的第 n 个字 = 本引擎文字里第 n 个字的字节位置。
- `spine`：书脊里第几项（从 1 起，`linear="no"` 和不是 HTML 的不算）；读不到的正文跳过，号照留。
- `chapter`：单元之前最近的目录项，**带上级的路径**（「第一部 › 一」「Book One › CHAPTER II」），写法和 Markdown 的标题路径一样。原定只写目录项的标题，但《一九八四》三部里各有「一」到「八」，只写「一」分不清是哪一部。目录之前的单元 `chapter` 是空的，`label()` 换成文件名。
- `page`：单元开头所在的纸书页码：单元开头有分页点就是它，否则是前面的单元带过来的最后一个分页点。不做 Pith `text` 里「隔太远就不算」的判断（那是 Pith 的事）。
- 目录项（`outline`）的位置：指到的那一块；是没有字的锚点块时，取同一份正文里后面第一块有字的（企鹅版「Contents」指到第 1 页的空块，标题在第 2 页）。

## 和 Pith 不一样的地方

| | Pith | engine-txt | 为什么 |
| --- | --- | --- | --- |
| `pre` | 空白合并成一个空格 | 换行和缩进照留（只去掉开头的空行、结尾的空白） | 代码读不了；Pith 的两本《国富论》里没有 `pre`，不影响对照 |
| 加密的正文 | 读成乱码 | `encryption.xml` 里加密了正文、目录、OPF 的报 `drm`；只混淆字体（IDPF、Adobe）的照读；加密了别的（图片）的照读、进 `warnings`。Phase 6 加：正文本身像密文（去掉 BOM 和空白后不是 `<` 起头，开头 1 KB 有 NUL 或不是 UTF-8）也报 `drm`，认 Kobo 这类不写 `encryption.xml` 的 | 设计稿 §3.3 |
| 解压 | 不限 | 一个文件解压后最多 64 MB（`ENTRY_MAX`），总量不超过 `Options::max_bytes`（默认 200 MB），超了报 `too_large` | 防压缩炸弹 |
| 取消 | 没有 | 每份正文前查一次 | 准则「五」 |
| 坏文件 | 一句中文的 `Err(String)` | `damaged`（不是压缩包、没有 container、OPF 读不到、书脊是空的） | 错误分种类 |
| Apple Books 的文件夹 | 不认 | `open` 一个有 `META-INF/container.xml` 的文件夹，按 EPUB 读；不跟随符号链接 | 站主给的《全球通史》就是这样存的 |
| 文件名 | 照原样找 | 照原样找不到再不分大小写找一次 | 只会多读到 Pith 跳过的文件 |
| 目录指到拆分前的文件名 | 跳过 | 照页码表的办法对上拆分后的第一份 | 同上 |
| 正文不是 UTF-8 | 坏字节换成替换符 | 照 XML 声明或 `<meta charset>` 解，没声明的用调用方给的 `encoding` | 九本真书都是 UTF-8，没用上 |
| 书的标识 | 全部 `identifier` | 先取 `unique-identifier` 指的那一个 | `Meta.identifier` 只有一个 |
| `page-map.xml` 没登记在清单里时 | 压缩包里随便哪一份 | 按名字排序后的第一份 | 结果确定 |

## 依赖和 Rust 版本

`zip` 9.x（和 Pith 同一个大版本），只开 `deflate-flate2-zlib-rs`。9.x 要 Rust 1.88，`rust-version` 从 1.85 升到 1.88；从 Pith 搬来的代码也用了 let 链和 `as_chunks`。
