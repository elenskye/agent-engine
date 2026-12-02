# 0010 v0.3.1 之后怎么排

2026-11-29 站主定（对话和提问），依据 `docs/txt-capabilities.md`「四」。排出来的版本表在 `ROADMAP.md`。

## 定了什么

- **先补两个补丁版，再接 App**：
  - v0.3.2 txt 小说的章回目录；
  - v0.3.3 段落的稳定编号。
  - 版本号是站主定的补丁号，不分 Phase，做完就发。
- **稳定编号的算法放进 engine-core**（照「改用到的引擎」，出新的次版本 v0.5.0，只加不改）。engine-web 的候选里也有同一件事（它的 `docs/web-capabilities.md`），两边用同一个函数，网页重抓、文件重读都认得出同一段。已经钉 engine-core v0.4.1 的引擎不受影响，用到时再升。
- **Pith 先接，并进 Pith 1.3.0「进知识库的路」**。Pith 不再自己写独立的 crate、以后再搬。
  - engine-web 也在这一版接（一个网址进知识库）：照「两个引擎刚好同时要接同一个 App，就并进同一版」。
  - Pith 自己的计划还写着「engine-txt 不等，Pith 先写成独立的 crate」，在三处：`ROADMAP.md`、`docs/requirements.md` 第 58 行、`docs/decisions/0034` 第 64 行。站主定 Pith 1.3.0 开工时由 Pith 的会话改，这一轮不动 Pith 仓库。
- **Pomelo、Peck 都排在各自接 engine-web 之后**：
  - Pomelo：engine-pdf ✓ → engine-web → engine-txt → engine-excel → engine-word；
  - Peck：engine-pdf → engine-web → engine-txt。
- **引擎的候选跟着用它的那一版做**（`docs/txt-capabilities.md`「四」）：
  - 切块、Obsidian 写法、注释配对和页码跨度、书的全部标识（ISBN）跟 Pith；
  - 照原编码写回、正则跟 Peck；
  - 缓存、MOBI / AZW3、EPUB 插图不排。

## 为什么

- **章回目录、稳定编号先做**：两样都不靠哪家 App，三家接的时候都用得上。先做好，接 App 时不用边接边改位置的写法。
- **稳定编号放 engine-core**：engine-txt 和 engine-web 各算一套，同一段在两边编号不同，Pith 的引用回跳要认两套。放进 engine-core，以后 engine-word、engine-pdf 要也是同一个。
- **Pith 先**：要得最全，时间也最近（1.3.0 紧跟 1.2.0）；它的 EPUB 读法本来就是 engine-txt 搬过去的，逐块对照的程序是现成的。
- **两家排在 engine-web 后**：原来排好的顺序不动；engine-excel 还要先做 v0.3.0，engine-txt 已经备好，正好排在它前面。

## 没选的

- 现在就改 Pith 的计划文档：引擎会话里 App 仓库只读，Pith 工作区里还有 1.2.0 第 3 期没提交的代码。风险是 Pith 的会话只看自己的计划，开 1.3.0 时可能照旧自己写，所以总仓库「等站主」里记一笔，开工时提醒。
- Pith 1.3.0 只接 engine-txt：engine-web 排在还没做好的 engine-word 后面，网址导入得先用 Pith 自己的代码，以后再换一次。
- Pomelo、Peck 下一个就接 engine-txt：要把已经排好的 engine-web 往后挪。
