# HANDOFF

更新于 2026-12-21 傍晚。发着的是 **1.6.0**（tag `v1.6.0`，工具 76 个）。**在做 1.7.0**（图片引擎、音频引擎）：第 1 期（设计和清单）做完；**第 2 期（1.6.0 的遗留和重工具瘦身）快做完，只剩 `pdf_edit` 的三处再瘦（Sol 在做）和收尾**。站主晚上回来说继续再接着做。

## 第 2 期做了什么（都已提交）

- **PPT 体检**：写字区不到 1pt 宽或高、框里有字时报「装不下」。六种可调形状在极端调整值下和 PowerPoint 实测差 0.2pt 内；六边形的修复框是手写 `a:avLst` 只写了 `adj` 没写 `vf`（PowerPoint 两个都要），引擎从不写调整值，不用改，写进了 `engines/ppt/docs/design.md`。
- **`word_pages`**：等不到 Word 时重开副本再试一次；仍不行报 `word_stuck`（可重试）。
- **Word 两条站主定的**：`word_check` 改名 `word_count`（旧名报 `bad_args`、提示新名，开关里旧名的设置读成新名）；`word_compare` 的 `items` 默认最多 300 条，`truncated` + `next`，`after` 续取。
- **满载时 Excel 不回应**：原因是 macOS 的 App Nap（后台空闲约 40 秒降到优先级 4，满载时每条脚本十几秒）。引擎自己启动的 Office 一律带 `-NSAppSleepDisabled YES`，空闲 90 秒后仍是 46、回应 0.2 秒；用户自己开着的照旧（写进 `ROADMAP.md`「已知局限」）。
- **Pomelo 第一遍失败的两条 PDF 测试**：原因是 Vision 的文字识别在整台机器上同时跑几份时后来的大多报 `CRImageReaderError`。每页识别前锁系统临时目录的 `engine-pdf-ocr.lock`，十个进程同时识别全过（`engines/pdf/docs/decisions.md`）。
- **重工具瘦身**（只重排、不拆，Astra 审过方案）：`excel_edit` 1881→811、`excel_table` 1924→932、`excel_chart` 2245→950、`excel_image` 829→584、`excel_format` 2596→1478、`pdf_edit` 2798→1679、`word_ref` →818、`word_table` →879，另外四件 Word 只删说明。豁免名单只剩 `excel_format`、`pdf_edit`。Excel 五件改成 `ops`/`edits` + `action`；`pdf_edit` 平铺。空的 `pdf_edit`（只给 `file`）拒绝。真 Excel 的 `office*` 测试全过，建组合图、换数据、原位整换在真 Excel 里打开、重算、出页图都对。
- **对过站主补发的简报**（`engine-tool-improve-brief.md`）：`excel_chart` 的几条（轴写成列表、单个系列的标签保留、重复轴和既删又改拒绝、新建缺 `type` 说清）都已满足。旧写法站主定**照现在：引擎不认旧参数，第 11 期两家把旧卡片转成新写法**（和简报不同）。

## 正在做（没提交）

- **`pdf_edit` 再瘦三处**（站主 2026-12-21 定照简报做）：颜色写 `#RRGGBB(AA)`；高亮、下划线、删除线收和 `pdf_find` 一样的 `rects`，外框自己推，`quads` 照收但不给模型看；image 的 `format`、`bytes` 不给模型看。为此 `core` 加通用的 `"host_only": true`（校验照收、导出给模型时删掉）。Codex Sol High 在 clone `local/tmp/p2-pdf/` 里**做完了、还没并**（任务书 `local/tmp/p2-pdf-task.md`，回报 `local/tmp/p2-pdf-last.md`）：13 个文件，`pdf_edit` 1679 → 1631（只省 48，`rects` 的对象写法和颜色的 `pattern` 吃掉了大半），`pdf_find` 的 rects 原样填进高亮、读回误差 0.5pt 内的集成测试过了，沙箱里 Vision 的测试照例失败要在外面复跑。
  - **并之前要改一处**：为了支持 Schema 的 `pattern`，Sol 把 `regex` 改成 `core` 的必选依赖（原来是 txt 才开的 feature），所有用 `core` 的包和两家 App 都会多编一份。打算改回：`core` 不加 `pattern`，颜色在 `pdf_edit` 的工具层自己核对（说明里写「#RRGGBB 或 #RRGGBBAA」），顺带少几个 token；`core/Cargo.toml`、`THIRD_PARTY.md` 不动。

## 测试

- 最近一次：`./scripts/check.sh pdf`、`./scripts/check.sh core`、`./scripts/check.sh excel`（Sol 报）全过；真 Excel `office*` 八组全过。**整份 `./scripts/check.sh` 这一期还没跑**，收尾时跑。
- 两家指本机引擎编过、跑过（临时副本 `local/tmp/p2-apps/`，没提交到两家）：**Pomelo** 859 过、15 不过（14 条 `drafts` 测试用的旧 Excel 参数、`tools::tests::offers_as_before` 快照），原来时有时无的两条 PDF 测试过了；**Pith** 1173 过、3 不过（工具快照、Excel 旧参数 `changes`、`pdf_edit` 空调用那条已在引擎修）。前两类是第 11 期要改的，清单在 `docs/plans/1.7.0.md` 第 11 期那段。

## 下一步（晚上接着做）

1. 照上面那条改掉 `regex`，再看 Sol 的 diff（`cd local/tmp/p2-pdf && git add -N . && git diff --binary`），复核后打成补丁并进 `main`；沙箱外复跑 OCR 相关测试。
2. 量 `pdf_edit` 的 token，`./scripts/check.sh` 整份跑过；重编 release `engine`，Pith 的 `pdf/tests.rs`、`reader/tests.rs` 用本机引擎再跑一次（阅读器用 Rust 类型，应不受影响）。
3. `docs/plans/1.7.0.md` 第 11 期那段补 `pdf_edit` 的新写法；`ROADMAP.md` 把第 2 期标做完、改「现在」那行；本文件改成第 2 期做完。
4. 提交，`./scripts/clean.sh --round --yes`（会清掉 `local/tmp/`，要的先挪走），向站主汇报，等说开第 3 期（图片引擎）。

## 等站主

- 晚上说「继续」。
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
- Codex：任务书开头加「主会话主持、站主已同意」那段，不然会照 `CLAUDE.md`「只用 Claude Code 开发」拒做；`-o` 写绝对路径；沙箱里绑不了端口、没网、Vision OCR 会失败；任务书写「不 commit、别动 HANDOFF」。AGY 周额度用完（12-22 / 12-23 重置）。
- 两家的副本放在本仓库 `local/` 下时，`Cargo.toml` 要加空的 `[workspace]`（Pith 的 `[patch]` 写在根 `Cargo.toml`），换本机包后 `cargo update -p engine-core …` 才真用上。
