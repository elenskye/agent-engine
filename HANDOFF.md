# HANDOFF

更新于 2026-12-10。**1.2.0 发版了**：`main` 和 tag `v1.2.0` 站主已推；`engine` 重装成 1.2.0；Pith（2.0.5）、Pomelo（2.1.0）都改钉 `v1.2.0`、装了正式版，两家的提交还没推。三个仓库都只有 `main`，没有别的分支和 worktree。

## 第 16 期做了什么

细目见 `CHANGELOG.md`「1.2.0」第 16 期。主会话统筹，四个只读的摸底和审核、四个动手的，都是 Opus 子代理（引擎的在 worktree 里做、拣回 `main`）。

- **引擎**：修发版前值得修的已知问题（清稿按 Word 的异或算隐藏，不再误删看得见的字；枚举报错列出允许的值；删掉还被引用的书签时所有写工具统一提醒；同一批先加题注再引用的报错说清；字没变的改动也出 `items` 条目；转义去掉 XML 写不进去的控制字符；条件格式悬空的 `dxfId` 先补齐）。整个仓库的文档整理成发版的样子（`CHANGELOG.md`「1.2.0」可直接当发版说明，`ROADMAP.md` 压短）。版本号 1.2.0。
- **Pith**（2.0.5）：界面上的排版 Agent、知识库和抓取读 Word 都换成编进去的 `engine-word`；39 份输入（合成样本、真实论文副本、排版存档）新旧逐字节一样；`crates/docx-engine` 删掉约 7300 行，引文、宏、模板留在新包 `crates/pith-word`。
- **Pomelo**（并进 2.1.0，P6；站主 12-10 定）：没开着的 Word、Excel、文字文件柚子直接改，回答结束时一次写进去，卡片上一键撤销（快照留 30 天）；开着的那份、受保护的地方照旧先出确认卡片；新建的默认存桌面，对话里指定了文件夹先问一次再存；定时任务和对话一样直接改。

## 测试

都在发版的那个提交上跑（2026-12-10，版本号已是 1.2.0），串行：

- `./scripts/check.sh`：全部通过（17 种配置）。别和别的大编译挤在一起跑：内存吃紧时测试进程会被系统杀掉、本机识别会超时，不是断言失败。
- 真实副本全量核对（`ENGINE_WORD_REAL=<主目录的 local/word> cargo test --release -p engine-word --features samples --test real -- --ignored --test-threads 1`）：18 项全过。
- 借本机 Word（`--test word_app --test word_review --test toc -- --ignored --test-threads 1`，`ENGINE_WORD_CHECK_DIR` 指主目录的 `local/word/word-check/`）：27 项全过（22 + 4 + 1）。新加的一条验了「批注部件补上关系以后 Word 看得到新批注」。这条第一次写的时候拿没挂关系的那份去问 Word，Word 打不开它、停在一个对话框上，后面的测试都问不到文档；结束 Word 进程（里面没有开着的文档）、对照改成原样本后全过。**别拿故意弄坏的文件去问 Word。**
- Pith：`pnpm check` 全过（Rust 933 个、前端 112 个、Word 插件 29 个），`cargo clippy --workspace --all-targets` 0 警告。Pomelo：`pnpm check` 全过（Rust 823 个）。两家都带 `ENGINE_BIN` 指这次编的 1.2.0 的 `engine`，Excel、Word 卡片的测试真调引擎。
- 没跑：真 Excel 的验收（这一期 Excel 只改了条件格式补 `<dxf/>`，有生成样本的测试，没借 Excel 打开看）。
- **改钉以后**（12-10，两家删掉 `[patch]`、钉推上去的 `v1.2.0`，`ENGINE_BIN` 指装好的 `engine`）：Pith `pnpm check`、clippy 全过（数字不变）；Pomelo `pnpm check` 全过（Rust 821 个；引擎清单换成 1.2.0 后重写了工具快照、模拟窗口调到 64K）。Pomelo 装之前做了升级测试（临时目录里 `youzi.db` 55 → 57，留了升级前备份）；装好的 Pomelo 配临时数据目录、模拟模型，在真窗口里点过「存成 Excel」和卡片上的撤销（文件进了那个目录的「桌面」，撤销后进「废纸篓」）。改已有文件再撤销、Word 开着的卡片没在真窗口点（站主不在，整屏控制没批下来）；Pith 的正式版装完没打开。

## 等站主

- **推两家的 `main`**（本仓库已推）：Pomelo、Pith 各有这一期的提交没推。
- **打开一次 Pomelo**：安装脚本把自动启动的那个退掉了，新版要你自己开（第一次会给 `youzi.db` 升级、先自动备份）。Pith 重装过，下次打开钥匙串会再问一次，设置 › Word 与引文 点一次「更新」。
- 亲自看的：`ROADMAP.md`「用户验收清单」第 7、15、16 期三条，和两家 `HANDOFF.md` 里列的（Pomelo「没做完的」第 1 条是没在真窗口点完的那几样）。
- 过目替站主选的：`engines/word/docs/decisions/0031`、`engines/excel/docs/decisions/0018` 的「替站主选的」「没做的、留给站主定的」；这一期的见两家 `HANDOFF.md`（Pomelo：受保护的地方只出卡片、「开着」要锁文件加 App 在运行、快照 30 天、指定文件夹用「问我」问一次；Pith：只迁移、不开放引擎新补的排版能力）。

## 已知问题

- **engine-pdf 的本机识别有不确定的地方**：把 `zip` 从 4 升到 9（和 word、excel 同一个大版本）以后，`tests/tools.rs` 的 `read_says_when_the_text_layer_is_fragmented` 稳定少认出第一行，退回就过；只换依赖版本识别结果就变，像是渲染给识别的位图里有没初始化的内容。`zip` 没升（两家现在编两份 `zip`），发版后查 `engines/pdf/src/sys/` 的渲染。
- **Word**：`word_math_edit` 新公式的编号是字，不进 `SEQ` 计数，和 `SEQ` 编号的公式混着会重号（只提醒，改法见 `engines/word/docs/design.md` §11）；同一批里先 `add_caption` 再交叉引用它要分两次调；清稿里段落样式带隐藏、整段删不了的段落标记只提醒；`word_compare` 的格式差别只列清单、`items` 不封顶；目录域 `\t` 的样式名在英文界面的 Word 上没验；大写中文数字 10 起、天干超过 10 的目录编号引擎不写。
- **Excel**：没有备注部件、只有 `legacyDrawing` 的 VML 读不懂的表，概况不标，改的时候拒绝。
- 没做的代码整理（发版后再做，行为不变）：`engines/word/src/verify_*` 搬成目录、拆 `tools.rs`、「全部接受 / 拒绝」三套看法并一套、样本生成器去重。
- 两个接口缺口没做：清单里给改文件的工具一个统一标记；图片像 `file` 一样按名字走调用方的清单（core 的 `Context` 加 `names`）。
- 别的局限（不是 Bug）在 `ROADMAP.md`「已知局限」。

## 下一步

- 下一版候选：「已知问题」里的 pdf 识别和代码整理；工具说明瘦身（两家每次请求带的引擎工具说明都长：Pomelo 带表格的一问整套工具约 2.7 万 token，Pith 约 2.9 万以上）；`docs/plans/` 里还没做的引擎和功能。先问站主属于哪种程度。
