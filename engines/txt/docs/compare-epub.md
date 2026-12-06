# EPUB：和 Pith concept-engine 的对照

> 1.2.0 注：`tests/compare.rs`、`examples/paged_epub.rs` 已删（代码在 1.1.1 及以前的 tag 里），下面是当时的做法和结果。

v0.3.0 Phase 3（2026-11-28），Phase 6 加了两本带页码表的中文书。结论：**Pith 的三份夹具、两本《国富论》、站主给的七本书、两本加了页码表的中文书，逐块一致**。只有书的标识取法不一样，这是故意的。

## 怎么比

1. 仓库根的 `local/txt/compare/`（不进 Git）是一个小程序，按路径依赖本机 Pith 的 `crates/concept-engine`（只读，不改 Pith）。它用 Pith 的 `epub::read` 读：
   - 三份夹具：Pith `fixture.rs` 现拼的 `wealth-en-epub3`、`wealth-en-epub2-split`、`wealth-zh-epub2`，把字节和结果一起存下；
   - `local/txt/epub/` 下的每一本书。Pith 只认压缩包，所以 Apple Books 的文件夹先在内存里打成压缩包再读。

   `Book` 原样存成 JSON，放在 `local/txt/compare/out/`，位置照 Pith 按字。
2. `tests/compare.rs` 读这些 JSON 来比。没设 `ENGINE_TXT_LOCAL`、或者 JSON 不在，就跳过。
   - **夹具**：Pith 拼的字节、本引擎照搬的样本，各读一遍，都和 Pith 的结果比。后者证明照搬的样本和 Pith 的夹具一样。
   - **真书**：本引擎直接读 `local/txt/epub/` 里的原件，文件夹形式的书直接读文件夹。
3. 比这些：
   - 元数据：书名、语言、作者、出版者、日期、标识；
   - 页码来源、提示；
   - **每一块**：文字、id、段内分页点、注释引用（位置、标记、指向），以及 HTML 线索（标签、外层标签、`epub:type` / `role`、整块粗体）。Pith 按字的位置换成字节再比；
   - **目录**：每一项的标题、层级、指到哪一块。指到的块照 Pith `text.rs` 的算法：先找 `#片段` 所在的块，没有块的正文落到下一份；再照本引擎的规矩，没有字的块往后取第一块有字的。
4. 不一样的归成几个种类。故意不一样的（`decisions/0007`）照样列出来，但不算错；其余任何一处都让测试失败。

```bash
cd ../../local/txt/compare && cargo run --release -- "$PWD/.."
```

```bash
ENGINE_TXT_LOCAL=$PWD/../../local/txt cargo test --release --features samples --test compare -- --nocapture
```

第一条在 `engines/txt/` 下跑：用 Pith 读一遍，存 JSON。第二条回到 `engines/txt/` 跑：比对。

## 结果

| 书 | 块 | id | 分页点 | 注释引用 | 目录项 | 不一样的 |
| --- | --- | --- | --- | --- | --- | --- |
| 夹具 wealth-en-epub3（Pith 拼的、引擎的样本） | 42 | 30 | 27 | 0 | 7 | — |
| 夹具 wealth-en-epub2-split（同上） | 42 | 30 | 27 | 0 | 7 | — |
| 夹具 wealth-zh-epub2（同上） | 50 | 17 | 0 | 3 | 7 | — |
| 企鹅英文版《国富论》 | 4387 | 2125 | 566 | 131 | 158 | — |
| 杨敬年译《国富论》 | 6333 | 2202 | 0 | 1835 | 116 | 标识 |
| 一九八四 | 1434 | 42 | 0 | 0 | 31 | 标识 |
| 仿生人会梦见电子羊吗 | 1846 | 56 | 0 | 0 | 27 | 标识 |
| 你一生的故事 | 2255 | 71 | 0 | 25 | 10 | — |
| 全球通史（Apple Books 文件夹） | 4594 | 703 | 0 | 0 | 288 | — |
| 动物农场 | 395 | 8 | 0 | 0 | 14 | — |
| 卡夫卡中短篇小说全集 | 1860 | 117 | 0 | 0 | 89 | — |
| 美丽新世界 | 2030 | 206 | 0 | 0 | 35 | 标识 |
| 动物农场（加了页码表，ncx 的 pageList） | 395 | 24 | 16 | 0 | 14 | — |
| 全球通史（加了页码表，EPUB 3 的 page-list） | 4594 | 719 | 16 | 0 | 288 | — |

- **标识**：`Meta.identifier` 只有一个，先取 OPF `unique-identifier` 指的那个；Pith 存的是全部标识，第一个是什么就是什么。四本书的第一个标识不是 `unique-identifier` 指的那个（例：杨敬年译本，Pith 的第一个是 ISBN `9787224094282`，`unique-identifier` 指的是 UUID）。本引擎取的那个在 Pith 的列表里。Pith 接入时如果要 ISBN，再加一个 `identifiers` 字段。
- 速度：九本书本引擎 release 下一共 0.4 秒（Pith 差不多）。
- **加了页码表的两本**（Phase 6，站主手头没有带纸书页码的中文书）：`examples/paged_epub.rs` 拿站主的《动物农场》（EPUB 2）、《全球通史》（EPUB 3，Apple Books 的文件夹）造副本，在 16 个段落里插分页锚点（单数页在段首、双数页在段中间），页码表塞进 `toc.ncx` 的 `pageList`，或加一份只有 `page-list` 的 nav（目录照旧从 ncx 来）。第 21–36 页。副本放 `local/txt/epub/`，不进 Git：

  ```bash
  cargo run --example paged_epub -- ../../local/txt/epub/动物农场.epub "../../local/txt/epub/动物农场（加了页码表）.epub" ncx
  ```

## 故意不一样的（`decisions/0007`）

这几样在真书和夹具里**一处也没碰到**：九本书里没有 `pre`，没有指到拆分前文件名的目录项，没有大小写对不上的文件名，没有非 UTF-8 的正文，也没有加密的书。差别只在生成样本里测（`tests/epub.rs`；版权保护照几种 DRM 的样子拼了样本，`drm_in_its_several_shapes`）。

| | Pith | engine-txt | 对照测试里的种类 |
| --- | --- | --- | --- |
| 位置 | 按字 | 按字节 | 换算后比 |
| `pre` 里的空白 | 合并 | 照留 | `pre` |
| 目录指到拆分前的文件名 | 跳过 | 对上拆分后的第一份 | `split-toc` |
| 文件名大小写对不上 | 读不到 | 不分大小写再找 | `more-files` |
| 不是 UTF-8 的正文 | 替换符 | 照声明的编码 | 文字不一样，会被测试报出来 |
| 加密的正文 | 读成乱码 | `drm` | 读不了，会被测试报出来 |
| 书的标识 | 全部 | `unique-identifier` 那一个 | `identifier` |
| 引擎多出的提示 | — | 目录项跳过、加密了别的文件 | `warning` |

## 两边都这样，引擎照旧（Phase 2 看到的，Phase 3 定了）

- **id 落在没有字的块上**：容器元素自己带 id、里面第一个就是块元素时（`<li id="n1"><p>…`、带 id 的 `body`、`aside`），id 落在一个没有字的块上，不在第一块上（Pith 的注释写的是「记在第一块上」）。**不改**，原因有三：
  - Pith `text.rs` 是照这个行为认注释的，改了 Pith 接入时就对不上；
  - 目录项已经往后取第一块有字的；
  - 用注释引用的 `target` 找注释正文的 App，找到没有字的单元就往后看一个。这条写进 `docs/toolkit.md`。
- 九本书里**没有一份正文是没有块、只有 id 的**（Pith 的 `loose_ids` 全是空的）。本引擎遇到这种正文不交出那些 id；对照测试会把它报成 `loose-id`。
- 《美丽新世界》OPF 里的作者写成了 `&amp;#183;`（转义了两次），读出来是「奥尔德斯&#183;赫胥黎」。这是书本身的问题。
- 目录的标题用 `markup` 的 `text()` 取，全角空格也被当成空白，合并成一个半角空格（「第一章　河水」→「第一章 河水」）。正文里的全角空格照留。
