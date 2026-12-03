# 0001 范围、版本、分工和 Git

> 2026-12-02：引擎合并进 agent-engine 以后，谁开发、版本号、怎么引用、接哪些 App 一律以仓库根的 `CLAUDE.md` 为准；下面这几项里和它不一样的（各引擎各自的仓库和版本、Codex 的分工、Peck、接入 App 的先后）只是当时的记录。

2026-11-26、27 站主定（引擎家族的问卷和提问，这里抄成自足的一份）。

## 范围

- **engine-txt 管所有纯文本**（站主把原来的 engine-epub 改成这个）：txt（猜编码：UTF-8、UTF-16、GBK、Big5）、Markdown（标题层级、front matter、代码块、表格，按标题切块）、EPUB（目录、页码表、段落和段内分页点，从 Pith concept-engine 的 `epub`、`markup` 抽）、RTF（借系统读文字）、字幕 srt / vtt（带时间点）、本机 HTML 文件（交给 engine-web 的取正文）。
- 只读不写。界面、文件权限、业务数据归 App。
- 守引擎开发准则（`CLAUDE.md`「一」到「五」）：Agent First、给 Agent 的工具包、App 只管接线、统一的 find。工具清单格式、find 的归一化和命中格式、命令行骨架用共用小库 engine-core。

## 版本

- 从 0.1.0 起，规矩见 `CLAUDE.md`「三」。1.0.0 = 引擎完成 + Pith、Pomelo、Peck 都接上、删掉各自的重复实现、通过验收。
- 大纲：v0.2 txt、Markdown、字幕、RTF + 工具包和 find → v0.3 EPUB → v0.4–v0.6 逐个接 App → v1.0。**先接哪家开 v0.4 前问站主**。
- 2026-11-27 站主定：engine-core、engine-web、engine-word、engine-txt 同时开发，顺序不定死；依赖 engine-core 的工作（工具包、find）等它发出相应的 tag，之前先做不依赖它的部分。
- 同一个 App 一次只接一个引擎；两个引擎刚好同时要接同一个 App，就并进 App 的同一个版本。

## 分工和 Git

- 本机 Claude Code 设计、审核、commit、打 tag；Codex 在本机实施。云端 Claude 只做 engine-web 的非 Mac 部分，**不做本引擎**。
- 提交说明 `v<版本>: <description>`，不署名；`main` 和 tag 只由站主推。详见 `CLAUDE.md`「四」。
