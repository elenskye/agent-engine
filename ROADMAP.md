# ROADMAP

现在：**1.0.1**（2026-12-03，已发版并推送）。修正了 App 调 `engine` 的运行时和相关文档，见 `CHANGELOG.md`。1.0.0 的三期做完了。

## 1.0.0

| 期 | 做什么 | 做完站主能 | 状态 |
| --- | --- | --- | --- |
| 1 合并 | 一个仓库、干净的第一笔、MIT；Cargo 工作区 `core/`、`engines/{pdf,web,word,txt,excel}/`，引擎之间改成本地路径依赖，一个版本号；准则重写进 `CLAUDE.md`；公开前过一遍私人内容；真实样本搬进 `local/` | 一个仓库里一条命令跑完所有引擎的检查（`./scripts/check.sh`） | 完成 |
| 2 命令行 | 一个 `engine` 命令（`cli/`）：`engine tools`（全部清单，带版本）、`engine call <工具> '<JSON>'`；调用方怎么交东西（允许读写的文件、密钥、取消、名字）；大结果和页图落到文件、交回路径；没带密钥时花钱的工具不可用；安装命令装到 `~/.local/bin/engine`；`skills/<引擎>/SKILL.md` 和给外面 Agent 看的说明；核实 Claude Work 能不能跑本机命令行（没留下结果，用到时再核） | 在 Claude Code 里打开本仓库，让它读一份 PDF、找一句话，不用写一行接线 | 完成 |
| 3 两个 App 改钉 | 站主建 GitHub 仓库、推 `v1.0.0`；Pomelo 改钉、接上运行时的工具清单；Pith 2.0.0 第 1 期同一轮做，PDF 阅读器网页套件存进 Pith；都过了以后给站主看清单、删旧的引擎文件夹 | 重装一次 `engine`，Pith 和 Pomelo 下一段对话里就有新工具 | 完成 |

## 1.0.0 之后（先后到时问站主）

- Word：LaTeX 写成公式、批注、表格、图片、页图、排版的遗留问题（`docs/plans/word.md`）
- Excel（1.1.0 开发中）：Phase 1 改与建已实现，待 Claude Code 审核；Phase 2 列、表与格式，Phase 3 图表和表格对象（`docs/plans/excel.md`）。
- PPT 引擎（`docs/plans/ppt.md`）、图片引擎（`docs/plans/image.md`）
- 网页的已知局限和以后（`docs/plans/web.md`）

## 用户验收清单

要站主亲自看、亲自做的，不挡开发：

- [ ] 第 1 期：在仓库根跑 `./scripts/check.sh`，最后一行是「全部通过」。
- [ ] 第 2 期：在本仓库里打开 Claude Code，说「读一下 <某份 PDF 的路径> 第 3 页，再找一下 <一句话> 在哪页」：它用 `engine` 读和找，不写代码；终端里 `engine list` 列出全部工具。
- [ ] 第 3 期：GitHub 上 `elenskye/agent-engine` 是公开的、有 `v1.0.0` 标签、首页认出 MIT；Pith「设置 → API 接口 → 其他」里 engine 那行是绿点、写着版本和工具数；Pomelo 里带一份 Word 问柚子，「查了」里有 `word_*`。
