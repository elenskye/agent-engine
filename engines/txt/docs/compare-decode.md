# 和 Pith、Pomelo 旧 `decode` 的对照（v0.2 Phase 2）

> 1.2.0 注：对照程序 `tests/legacy.rs` 已删（只为当时对照，代码在 1.1.1 及以前的 tag 里），下面是当时的结果。

2026-11-27，本机 Claude。`tests/legacy.rs` 照抄两个 App 的函数（只读，不改一个字），和 `engine_txt::decode` 比统一换行、去掉 BOM 后的文字：

- **Pith** `src-tauri/src/research/content.rs::decode`：BOM → 文件里 `charset=` 声明的 → UTF-8 → 其余一律当 GB18030。
- **Pomelo** `src-tauri/src/youzi/files.rs::decode`：带 BOM 的 UTF-16 → UTF-8；别的都拒收（「请将文本另存为 UTF-8」）；含 NUL 拒收。

跑法：

```bash
ENGINE_TXT_LOCAL=$PWD/local cargo test --features samples --test legacy -- --nocapture
```

## 结果

「一致」= 和 engine-txt 解出的文字逐字一样；「不同」= 解出来的不一样（下面每种都核过，是旧实现错）；「拒收」= Pomelo 报错。

| 文件 | engine-txt | Pith | Pomelo |
| --- | --- | --- | --- |
| UTF-8（含 `\r\n`、`\r`、混合换行、空文件、没扩展名、`.log`、`.json`、`.md`、`.srt`、`.vtt`） | UTF-8 | 一致 | 一致 |
| 带 BOM 的 UTF-8 / UTF-16 LE / UTF-16 BE | 照 BOM | 一致 | 一致 |
| GBK、GB18030（四字节的字、欧元符号）、GBK 字幕 | GBK（猜的） | 一致 | 拒收 |
| XML 里声明 `gb2312` 的 | GBK（文件里声明的） | 一致 | 拒收 |
| Big5 | Big5（猜的） | 不同：当 GB18030 解，乱码 | 拒收 |
| Shift_JIS、Windows-1252 | 猜对 | 不同：乱码 | 拒收 |
| 没有 BOM 的 UTF-16（纯中文、英文） | UTF-16LE / BE（猜的） | 不同：英文的留着一串 NUL，中文的乱码 | 拒收 |

真实文件（`local/txt/chardet/` 的 26 份，chardet 测试集）：

| 编码（份数） | engine-txt | Pith | Pomelo |
| --- | --- | --- | --- |
| Big5（6，含 2 份 XML 声明的） | 全对 | 全不同（乱码） | 全拒收 |
| GB18030 / GBK / GB2312（9，含 1 份 XML 声明的、1 份 270 KB 的 .po） | 全对 | 全一致 | 全拒收 |
| Shift_JIS / CP932（3） | 全对 | 全不同 | 全拒收 |
| 没有 BOM 的 UTF-16 LE / BE（4，其中 2 份是纯中文） | 全对 | 全不同 | 全拒收 |
| 带 BOM 的 UTF-16、UTF-8；不带 BOM 的 UTF-8（3） | 全对 | 全一致 | 全一致 |
| HZ（1） | 对（和 Python 的 `hz` 解码逐字一样） | 原样交回 `~{…~}` | 一样原样交回 |

「全对」= 和按目录名的编码强制解出来的逐字一样（`tests/real_files.rs`）。

## 结论

- 和 Pith：UTF-8、带 BOM 的、GBK 系的结果一致，接入 Pith 不会让这些文件的文字变；Big5、日文、没有 BOM 的 UTF-16 从乱码变对。Pith 认 HTTP 头的 `charset`，那是网页的事，归 engine-web。
- 和 Pomelo：它收的（UTF-8、带 BOM 的 UTF-16）结果一致；它拒收的 GBK、Big5 等现在能读，接入时要站主点头（知识库会多收这些文件）。
- HZ：两个 App 都原样交回 `~{…~}`，本引擎能解（v0.2 Phase 3 前补的）。
