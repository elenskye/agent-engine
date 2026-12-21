# 工具包接线说明

每个工具的参数、结果、错误、费用、确认和例子在 `tools/*.json`，总览见 [design §6](design.md#6-agent-工具包和-pdf_find)。页码一律是原文件的物理页码（从 1 起），页标签另给；坐标单位 pt、左下原点、含 CropBox 偏移。

## Rust

```rust
use engine_pdf::{mathpix, tools};

let kit = tools::toolkit_with_mathpix(mathpix::Options::default())
    .with_overrides(&app_overrides)?;      // 按工具名改说明、默认值、上限、确认，或关掉
let specs = kit.manifest();                // 交给模型：engine_core::overrides::to_anthropic / to_openai
let output = kit.call("pdf_read", &args, &ctx)?;
```

不注入 Mathpix 选项时直接用 `tools::manifest()`、`tools::call()`。阻塞调用放在工作线程；`Document` 在同一线程开、用、关。工具层的类型（`Ctx`、`ToolError`、`Quote`、`Usage`……）都在 `engine_pdf::tools` 下。

`Ctx` 每次调用由调用方交：

| 字段 | 交什么 |
| --- | --- |
| `files` | 文件标识 → 已授权的字节（`Files::read`），权限检查在调用方 |
| `keys` | 密码、Mathpix 密钥（`Zeroizing<String>`），键名见下 |
| `cancel` | 这次调用的 `Cancel`，长任务逐页检查 |
| `approve` | 要确认时 `call` 会问它。要先弹卡片的用 `prepare` → 显示报价 → 同意后 `run` 同一个 `Prepared` |
| `prices` | 改单价时填，Mathpix 是服务 `Mathpix`、单位 `page` |
| `progress` | 本机长任务按页报，Mathpix 按服务状态报 |

结果：`text` 是给模型的 Markdown，`data` 是结构化结果，`attachments` 是页图、新 PDF、识别件（存到哪由调用方定），`next` 原样作为下一次参数。`pdf_read`、`pdf_ocr`、`pdf_find` 的结果里可能有一句换工具的提示（design §2.4），原样交给模型。失败看 `ToolError` 的 `kind`、`message`、`hint`、`retry`，花了钱的失败带 `usage`。

**把查找结果画到页上**：`pdf_find` 的 `data` 是 `Found<find::Location>`（`Found` 来自 engine-core）：每处给物理页码、页标签、`rects`（PDF 坐标）。`rects` 可能为空（框核实不了），这时照样能跳到那一页。画到页图上用 `Document::page_box(page)?.on_image(&rect)`（左上原点、按比例）；PDF.js 里用 `convertToPdfPoint` 的同一坐标系。

## 密码和密钥

| 键名 | 用途 | 也认的键名（不带文件标识） |
| --- | --- | --- |
| `pdf_password:<文件标识>` | 打开密码或权限密码 | `pdf_password`（主文件）、`pdf_source_<n>_password`（`pdf_edit` 第 n 个附加来源） |
| `pdf_new_owner_password:<文件标识>`、`pdf_new_user_password:<文件标识>` | `pdf_edit` 设新密码 | `pdf_new_owner_password`、`pdf_new_user_password` |
| `mathpix_app_id`、`mathpix_app_key` | Mathpix | — |

后缀是这次调用参数里原样的文件标识。命令行里写进 context 的 `keys`、从标准输入交（`engine call … --context -`，`core/docs/design.md` §4.1），不读环境变量。参数里只写密码操作（`password_action`）和权限，不写密码。

## 费用和确认

| 工具 | 费用 | 默认确认 |
| --- | --- | --- |
| `pdf_info`、`pdf_read`、`pdf_render`、`pdf_ocr`、`pdf_find`、`pdf_outline`、`pdf_annotations`、`pdf_fields`、`pdf_objects` | 本机 | 不问 |
| `pdf_edit`、`pdf_searchable`、`pdf_compose_images`、`pdf_assemble`、`pdf_split` | 本机，交回新文件 | 不问 |
| `pdf_redact` | 本机，交回新文件 | 每次问 |
| `pdf_mathpix_quote` | 免费，只在本机报价 | 不问 |
| `pdf_mathpix` | 每个选中物理页 $0.005 | 照花钱的规矩（根 `CLAUDE.md`「五」） |

- `pdf_objects`、`pdf_redact` 要 `pdfium` feature；没开时照样列出，调用报 `pdfium_unavailable`。
- `pdf_redact` 只涂页面内容：文件信息、书签、附件可能另存了同一段内容，确认时告诉用户。改过的文件数字签名失效。
- `pdf_mathpix` 只上传确认过的那几页（升序去重）、不上传加密 PDF；报价和执行之间要保持同一份文件内容。
- **要不要问由引擎定**（engine-core `spend`，这里再导出成 `mathpix::spend`）：`call` 要问时经 `Ctx.approve` 问，不同意就一个请求都不发；先弹卡片的用 `prepare` 交回的 `needs_confirm()`、`why()`，同意后 `run(prepared.approve(), …)`，要确认却没 `approve` 的报 `denied`。`pdf_mathpix_quote` 的结果带 `ask`、`why`。
- **账本**：每次真正上传记一行进所有调用方共用的 `<底>/engine-pdf/mathpix-ledger.jsonl`（底默认 `~/Library/Application Support`，`ENGINE_LEDGER_DIR` 可改；模拟的传输不记）。`Options.app` 写调用方的名字，报告花了多少用 `Options::book().entries(起点)`；调用方不另记。开发版和测试设 `Options.ledger` 为 `Ledger::At(底)` 或 `Ledger::Off`；`toolkit_with_mathpix` 把同一份交给工具包。
- **日志**：引擎把 `log` 的编译期上限设成 DEBUG（`decisions.md`「Mathpix」），Cargo 统一 feature，同一构建里调用方自己的 TRACE 日志也没了。

## 不经工具包的 Mathpix 流程

自己排流程的调用方：`mathpix::quote_with_options` 报价 → `options.book().approval(Some(usd))`（页数算不出时传 `None`）定要不要问 → `submit` / `submit_file`，马上把 `Submitted` 存下（续跑任务不含密钥）→ `wait`（Word 在这里按服务报的页数补记账）→ `fetch`；`delete` 由调用方定什么时候调。`Submitted::uploaded` 接着跑引擎之外上传的。转格式用 `mathpix::convert`（不收费、不经账本，转不出来的格式引擎自己重试一次）。

## 命令行

站主在 Pith 设置里按调用方关掉的工具（core `docs/design.md` §14）不在清单里、调了报 `disabled`；App 读清单和调用时都在 context 里交 `caller`（`pith`、`pomelo`，或替哪家外部 Agent 代调）。默认值：§14.2。

```sh
engine describe pdf_find
engine call pdf_find '{"file":"samples/out/mixed.pdf","query":"quiet valley"}'
printf '{"keys":{"mathpix_app_id":"%s","mathpix_app_key":"%s"}}' "$ID" "$KEY" |
  engine call pdf_mathpix '{"file":"samples/out/mixed.pdf","pages":[8]}' --context -
```

照花钱的规矩要问的，不加 `--yes` 只交回报价和原因（退出码 3）；Agent 先在对话里问站主，同意了再加 `--yes`。命令行记账的名字是「命令行」。`--out` 指定附件目录，`--json` 交整个结果。

## PDFium、缓存和速度

- **开 `pdfium` 多了什么**：补 PDFKit 取丢的连字、收紧偏高的中文行框、读 PDFKit 读不出的早期 OCR 层和切碎的页，外加对象编辑和涂黑。
- **静态库**：调用方用 `cp -c` 把 `local/pdf/pdfium/` 克隆到自己不进 Git 的文件夹，`.cargo/config.toml` 的 `[env]` 里用 `PDFIUM_STATIC_LIB_PATH` 指过去（根 `CLAUDE.md`「三」，版本和下载见 `README.md`）。随 App 分发要带的通知见根上 `THIRD_PARTY.md`。
- **PDFium 一个进程只能绑定一次**：调用方自己别再绑，否则引擎当没有 PDFium。
- **缓存**：查找按文件内容记住每页文字、字框和识别结果（进程内），同一份文件再查很快；84 页杂志第一次约 3.6 秒，第二次 0.5 秒。
- **扫描件**：没有可搜索层的扫描页第一次查找要现做识别（每页约 0.5 秒；进程里第一次用识别模型要等 16–33 秒，可以启动时后台调 `ocr::warm_up()`）。常查的扫描书先用 `pdf_searchable` 存可搜索副本；只想查原文传 `ocr:false`。
- **本机识别一直少认几行**：macOS 给每个程序现编识别模型、缓存在 `~/Library/Caches/<程序名>/`，个别次编出来的会漏行，编好就一直用。引擎管不了；删掉那个缓存文件夹，下次识别重编。

## PDF 编辑参数

`pdf_edit` 顶层传 `pages`、`marks`、`fields`、`objects`、`outline`、`info`，各组可省。旧 `plan` 参数报 bad_args。标注用原 PDF 坐标（左下原点、pt、含 CropBox 偏移），rect 为 [x,y,宽,高]，颜色为 #RRGGBB 或 #RRGGBBAA（AA 省略为不透明）；高亮、下划线、删除线收 pdf_find 的 location.rects（rect 可省，取并集）；调用方仍可传 rect 和 quads（每项左上、右上、左下、右下八个数，不能与 rects 同传），image 的 format（png、jpeg）和 bytes 也由调用方传；删除用 kind=remove 和原页 index。表单用 name、text 或 checked，目录用 depth、title、target 的先序列表。模型写法见 `engine describe pdf_edit`；调用方专用属性见根 `docs/tool-spec.md` §8。
