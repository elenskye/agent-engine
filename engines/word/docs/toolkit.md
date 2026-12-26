# 工具包接线说明

清单格式见 core `docs/design.md` §1。参数、结果的字段（`result_schema`）、出错、例子以 `tools/*.json` 为准，用 `engine describe <工具>` 看；这里只写 App 接线要知道、清单里看不到的。各工具怎么做见 `docs/design.md`。

## 有哪些工具

各做什么看清单的 `summary`。

- **只读**：`word_outline`、`word_read`、`word_find`、`word_math`、`word_count`、`word_pages`、`word_readback`（比两份文件）。
- **交回新字节**（15 个，不改原文件，写回原处还是另存由 App 定）：`word_create`、`word_fill`、`word_edit`、`word_comment`、`word_revise`、`word_compare`、`word_clean`、`word_table`、`word_image`、`word_note`、`word_ref`、`word_math_edit`、`word_style`、`word_format`、`word_update`（`what: []` 不交）。

都不花钱、没有账本，不用确认；除 `word_pages`（Word 把文档传给微软的在线服务转 PDF，标成联网，见 `decisions.md`）都不联网。`word_pages`、`word_update` 要几秒到几十秒。读的三个（`word_read`、`word_outline`、`word_find`）也收 .doc、.rtf、.odt（借系统 `textutil`，只有文字）和 Pages 文稿（借 Pages 导出，约 2 秒、会开关一个 Pages 窗口，第一次要用户允许控制 Pages）；`word_pages`、`word_update` 也收 .doc、.rtf、.odt；别的只收 .docx（.docm、.dotx、.dotm 也行，交回同一种）。调用方要放进 `spawn_blocking`。

## App 要交什么

```rust
let toolkit = engine_word::tools::toolkit()           // Toolkit<()>，App 启动时建一次
    .with_overrides(&app_overrides)?;                  // 可选：按工具名覆盖
let out = toolkit.call("word_read", &args, &ctx)?;
```

| `Ctx` | 用来 |
| --- | --- |
| `files` | 读 `file` 指的文件（交回字节），App 在这里管能读哪些路径，不许读的报 `file`。另读：`word_create` 中性文档里图片的 `src` 和 `template`，`word_image` 的 `src`，`word_compare` 的 `old`、`new`，`word_readback` 的 `original`。图片不用先转格式：HEIC、AVIF（只在 Mac 上）、TIFF、WebP、BMP、SVG 引擎自己转，EMF、WMF、PDF 不收；转了什么在 `data.warnings`。文件夹式的 Pages 包读不成字节，这时问 `local_path`：交回本机路径就从那里导出，交 `None` 报 `file` |
| `cancel` | 读、找每 256 段查一次；借 textutil、Pages 时取消就杀掉进程；借 Word 时等槽位、跑脚本都看 |
| `keys`、`approve`、`prices`、`progress` | 不用 |

新文件都在 `Output.attachments`（名字默认和原文件同名，`name` 可改；`word_update` 转格式的换成 .docx），`word_pages` 的页图也在那里。

## 借本机 Word（`word_pages`、`word_update`）

- 走 engine-core 的槽位（`engine_core::office`，core `docs/design.md` §13）：后台打开引擎目录里的副本、做完不存关掉，不碰用户开着的文档、不退出 Word；别人借着时排队，等 2 分钟报 `word_busy`。`word_stuck` 多半是 Word 弹了对话框（页图打开超时会再试一次，导出时限 300 秒、更新 600 秒）；打不开、没导出来报 `word_failed`。第一次用时系统问要不要允许 App 控制 Word，不给报 `automation_denied`。
- 没装 Word：`word_pages` 出快速查看的第一页缩略图（`via: quicklook`，不知道一共几页）；`word_update` 报 `app_missing`。非 Mac 报 `unsupported`。
- **测试、模拟模式里不开真 Word**：开 feature `samples`，进程启动时调 `engine_word::pages::use_for_tools(Box::new(pages::Fake::word(页数)))`（只能换一次）和 `engine_word::update::use_fake_word(true)`，或不给模型这两个工具。工具包没有 Excel 那样从设置里交「假 Office」的口子。

## App 能覆盖什么

工具开关、`caller`、`disabled` 见 core `docs/design.md` §14（默认里 Pomelo 不给 `word_readback`）；能覆盖哪几样见 core `Overrides`。结果的格式不改，要别的样子在 App 里转。常见的：

- **作者名**：`word_edit`、`word_comment`、`word_compare` 的 `author` 默认 `Agent`，App 把默认值覆盖成自己的名字。`word_revise` 的 `only_author` 是「只处理这个人的修订」，不覆盖。
- 只给模型读：关掉交回新字节的 15 个。不想在后台开 Word：关掉 `word_pages`、`word_update`。
- 先预览再写：把写工具的 `check_only` 默认值改为 `true`；预览过了真写也过。

## 结果

- 位置见 `docs/design.md` §4。
- **读回指纹**：Pith 排版前用 `readback::fingerprint(doc, &cancel)`，`.value` 与 `data.fingerprint` 里那一份的（`original` 或 `file`）一致。存着的指纹前缀和当前（`wfp3:`）不同时从留底的原样副本重算基准。图片显示尺寸、裁切和表格列宽不进指纹，要知道这些得调读回看 `same_content`。
- 读不完时 `Output.next` 是接着要的参数，并进原参数再调一次。
- 多数写工具是「一处不行别的照做」：做了的在 `data.changed`，没做的在 `data.rejected`（`op` 是请求项的下标、`what` 是 op 名、`kind`、`why`；`word_edit` 用 `edit` 记下标），只要有一处做成就交文件；全都不行时报第一处的错误种类。**例外：`word_comment` 在工具层整批生效**——任一项失败时整批不交附件；非 `check_only` 时统一返回 `Err(ToolError)`（`kind`、`retry` 取首条真失败项，`message` 先列全部真失败项、再说明「另有 N 项本可执行，随整批取消」），`check_only` 时交回 `Ok` 并把真失败项排在 `data.rejected` 最前（Rust 直接调 `comments::apply` 仍逐条）。`shifts` 写正文的段落编号怎么挪了，脚注、页眉这些各自的写在 `container_shifts`（有才给），接着改之前要重读。
- Strict Open XML 能读能改，交回的是常规 .docx（`docs/design.md` §4）；转不准的写工具会借本机 Word 另存，`check_only` 不借。
- 动了题注、脚注、公式编号的写工具会对全文重算域：别处的编号、交叉引用跟着变，手改过的域结果被改回，列在 `data.fields`、也进 `items`（`follow: true`）。页码、目录不算，提醒用 `word_update`。
- 顶层值为 `null` 的字段不给。

### 确认卡片（`items`）

交回新字节的 15 个工具都收 `check_only`（照样生成、核对，不交附件；`data` 没有 `bytes`、有 `check_only: true`），结果都带逐段对照 `data.items`，最多 200 条（多了 `items_more`），文字末尾列前 20 条。每条：

```json
{ "op": "add_caption", "index": 0, "follow": true,
  "kind": "changed", "para": 10, "old_para": 9, "container": {…},
  "label": "第 10 段", "before": "…", "after": "…", "note": "…" }
```

- `kind` 是 `changed`、`added`、`deleted`；`para` 是新文件的段号（删的写旧段号），`old_para` 旧段号，`container` 照 `word_read` 的写法（正文不写），`before`、`after` 带格式标记、各截到 400 字。
- `op`、`index`：属于请求里哪一项。有 `ops` 的工具（`word_comment`、`word_math_edit`、`word_image`、`word_note`、`word_ref`、`word_table`）是那一项的 op 和它在 `ops` 里的下标；`word_edit` 是 `edit` 和 `edits` 的下标；`word_revise` 是 `accept`、`reject`（在那个数组里的下标）或 `all`（0）；整次一项的（`word_create`、`word_format`、`word_style`、`word_clean`、`word_fill`、`word_update`、`word_compare`）是固定的词、`index` 都是 0。
- 每一项说到它真正动的地方（位置都按改之前的文档）：改格子是那几格，加行是加在哪一行后面，删行是那几行，加删列、删整张表是整张表；改脚注、标已解决只是那一条；同一段加的几条批注、脚注按字各认各的，回复认回的那一串和字。同一张表上的几项、同一段上的几条批注各认各的条。
- `shared`（只在不止一项时有）：`[{ "op", "index" }…]`，这条是这几项一起改出来的、分不开（同一段里一条修订接受一条拒绝、同一段换两个公式、加的行紧挨着改了字数的格子）；`op`、`index` 填其中第一项。卡片上这样的条去勾就把这几项一起去掉（连带：去掉的项又出现在别的条的 `shared` 里，那几项也去掉）。
- `follow: true`（只在 true 时有）：不是那一项点名改的，是跟着变的（重算的题注编号、交叉引用、脚注号；几项各加了批注、脚注的那一段正文，只多了标记），挂在文档里前一条点名的那项上（前面没有就挂后一条的），不能单独勾。
- 和 Excel 的不同：条目按**文档顺序**（不按请求顺序）；一项可能几条；字没变的改动（换图、加删书签、只改格式这类）也有一条，`before`、`after` 一样、`note` 写它干了什么；没做的项在 `rejected`、不出条目。
- 只做其中几项：把没勾的项从存着的请求里拿掉、整批从原文件再调一次（位置照旧按改之前写）。存工具参数原样、重放时再调工具就行；重放前先确认原文件没变过（比如比 SHA-256）。
- 例外：`word_compare` 的 `items` 是改动清单本身，每次最多 `limit` 条（默认 300，1–3000），`counts` 是全量，没写成修订的（`unmarked`）一共几处、是不是在后面几页，第一页的文字里就说；`truncated` 为 true 时将 `data.next` 原样传给 `after` 续取；续取只交清单及总数，不出文件。绑定值不符报 `stale_cursor`，去掉 `after` 从头比。没有 `items_more`，`kind` 多 `format`（格式差别）、`unmarked`（没写成修订的不同）。
- `preview::diff`（Rust 接口）单独用时 `op` 是空的、`index` 是 0：对不了请求。

## 出错

错误种类、建议和能否重试见清单的 `errors`；`message` 用引擎自己的（带细节、不带路径），`hint` 取被调的那个工具清单里的。借 Word 的四种见上面「借本机 Word」；`timeout` 只给 textutil、Pages 导出、快速查看。

## 命令行

见根 `README.md`「命令行」。改文件的工具加 `--out <目录>` 写出附件。规范、计划长，先写成 JSON 文件再用 `@文件` 交：

```bash
engine call word_edit '{"file":"/某处/论文.docx","edits":[{"para":12,"starts_with":"政治效能感","text":"……"}]}' --out local/tmp
engine call word_format @/某处/args.json --out local/tmp
```
