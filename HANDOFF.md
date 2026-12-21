# HANDOFF

更新于 2026-12-21 晚。发着的是 **1.6.0**（tag `v1.6.0`，工具 76 个）。**在做 1.7.0**（图片引擎、音频引擎）：第 1 期（设计和清单）、**第 2 期（1.6.0 的遗留和重工具瘦身）做完**，等站主说开第 3 期（图片引擎）。

## 第 2 期做了什么

- **PPT 体检**：调整值把写字区压到不到 1pt 宽或高、框里有字时报「装不下」，框随字长高的也报（写字区按形状尺寸的比例算，长高救不回来）；框本身不到 1pt、会随字长高的不报。六种可调形状在极端调整值下和 PowerPoint 实测差 0.2pt 内；六边形的修复框是手写 `a:avLst` 只写 `adj` 没写 `vf`，引擎不写调整值，不用改（`engines/ppt/docs/design.md`）。
- **`word_pages`**：打开命令或等候停在对话框上时重开副本再试一次；仍不行报 `word_stuck`（可重试），别的错误不重试。
- **Word 两条站主定的**：`word_check` 改名 `word_count`（旧名报 `bad_args`、提示新名，开关里旧名的设置读成新名）；`word_compare` 的 `items` 默认最多 300 条，`truncated` + `next`，`after` 续取。
- **满载时 Excel 不回应**：原因是 macOS 的 App Nap。引擎自己启动的 Office 一律带 `-NSAppSleepDisabled YES`，空闲 90 秒后优先级仍是 46、回应 0.2 秒；用户自己开着的照旧（`ROADMAP.md`「已知局限」）。
- **Pomelo 第一遍失败的两条 PDF 测试**：Vision 的文字识别在整台机器上同时跑几份时，后来的大多报 `CRImageReaderError`。每页识别前锁系统临时目录的 `engine-pdf-ocr.lock`，十个进程同时识别全过（`engines/pdf/docs/decisions.md`）。
- **重工具瘦身**（只重排、不拆，Astra 审过方案）：`excel_edit` 1881→811、`excel_table` 1924→932、`excel_chart` 2245→950、`excel_image` 829→584、`excel_format` 2596→1478、`pdf_edit` 2798→1624、`word_ref` →818、`word_table` →879，另四件 Word 只删说明。豁免名单只剩 `excel_format`、`pdf_edit`。
  - Excel 五件改成 `ops`/`edits` + `action`（条件格式、下拉校验、透视表留独立数组），结果条目、预览、拒绝都照请求的先后排，独立数组排在后面。
  - `pdf_edit` 平铺；颜色写 `#RRGGBB(AA)`；高亮、下划线、删除线直接收 `pdf_find` 的 `location.rects`；只给 `file` 的空调用拒绝。
  - `core` 加 `"host_only": true`：调用照收、导出给模型时删掉（`docs/tool-spec.md` §8）；`pdf_edit` 的 `quads`、图片的 `format`、`bytes` 用上了。
  - 引擎只认新写法；旧名、旧卡片由两家第 11 期转（站主定，和补发的简报不同），转法写在 `docs/plans/1.7.0.md` 第 11 期那段，`docs/tool-spec.md` §6 跟着改了。
- **独立审核**（Codex Sol 只读，`local/runs/v1.7.0/p2/audit.report.md`）：没有整项遗漏；查出的几处都补了：上面 PPT 的 `Grow`、`word_pages` 打开本身卡住、Excel 结果顺序、`excel_chart` 结果 Schema 补 `shared`、图表四条反例的工具层测试、图片标注经工具入口的测试、Excel 报错和清单里的旧参数名、计划里旧卡片的转法。

## 测试

- `./scripts/check.sh`：**全部通过**（2026-12-21 晚，提交 `cd9cb9e` 之前最后一次）。
- 真 Excel：`cargo test -p engine-excel --features samples --test office* -- --ignored --test-threads=1` 八组全过；组合图新建、换数据、原位整换在真 Excel 里打开、重算、出页图都对。App Nap：冷启动的 Excel 空闲 90 秒后优先级 46。
- 两家指本机引擎、用新编的 `engine` 跑 Rust 测试（临时副本，没提交到两家）：**Pith** 1174 过、2 不过（工具快照；Excel 旧参数 `changes`）；**Pomelo** 859 过、15 不过（14 条 `drafts` 测试用旧的 `changes`、`plan`、`add`；工具快照）。都是第 11 期要改的；原来时有时无的两条 PDF 测试过了。

## 下一步

- 站主说开第 3 期后：建 `engines/image` 包骨架、接进 `engine` 和 `check.sh`、技能文档；`image_info`、`image_prep`（不含元数据搬运）、`image_crop`、`image_render_svg`；生成样本；依赖登记 `THIRD_PARTY.md`；`cli/tests/engine.rs` 里写死的引擎数和工具数跟着改。实现交 Sol High。
- 同时起本机模型的实测（先问站主装 CMake、下模型）。

## 等站主

- 说开第 3 期。
- **本机模型三路实测**（第 3–6 期穿插做，第 7 期前定主选）要先装 CMake、下模型（Whisper turbo、SenseVoice），装和下之前问站主。
- C2PA 的公开样本只有 JPEG 带凭证；第 4 期元数据前要别的格式的带凭证样本，可能要用官方的 `c2patool` 自己签，下载、运行之前问站主。
- `main` 上 tag `v1.6.0` 之后的提交还没推。
- **Pith 3.5.0 的会话要做的**：钉 `v1.6.0`、重装 `engine`、工具快照重写；`pith_report_readback` 的 `after` 加可选的 `files`；指纹前缀 `wfp2:` → `wfp3:`；接住预占被拒的 `denied`（`CHANGELOG.md` 1.6.0「App 升级要改什么」第 2–4 条）。
- 亲自看的在 `ROADMAP.md`「用户验收清单」。

## 要留意的

- **百炼的 Key 文件里有 `.`**：取 Key 只按空白切。Key 文件只许程序读，不看内容。百炼的 Key 是北京的，旧网关 `https://dashscope.aliyuncs.com` 就通。
- 这台 Mac 上装着的 `engine` 是 1.6.0。Pomelo 2.1.7 已钉 `v1.6.0`；Pith 正式版还钉着 1.5.2 的包。
- 编 release 的 `engine` 要 `PDFIUM_STATIC_LIB_PATH=local/pdf/pdfium/pdfium-mac-arm64/lib`（`install.sh` 会自己找）。
- **退 Excel 只用 `local/excel/checks/quit_if_idle.sh`**（只在开着的都是没存的新工作簿时退）；真机测试别和大编译同时跑；测借 Word 的脚本别中途掐断，先 `sh local/ppt/checks/word_reset.sh`。
- 会话压缩后开工钩子会清 `target/`（超过 3 GB 时）。
- Codex：任务书开头加「主会话主持、站主已同意」那段，不然会照 `CLAUDE.md`「只用 Claude Code 开发」拒做；`-o` 写绝对路径；沙箱里绑不了端口、没网、Vision OCR 会失败（在外面复跑）；任务书写「不 commit、别动 HANDOFF」；它会顺手加依赖，并之前看 `Cargo.toml`。AGY 周额度用完（12-22 / 12-23 重置）。
- 两家的副本放在本仓库 `local/` 下时，`Cargo.toml` 要加空的 `[workspace]`（Pith 的 `[patch]` 写在根 `Cargo.toml`），换本机包后 `cargo update -p engine-core …` 才真用上；两家第 11 期的改法在 `docs/plans/1.7.0.md` 第 11 期那段。
