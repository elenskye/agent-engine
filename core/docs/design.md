# engine-core 设计稿

本库只给格式和骨架，具体工具在各引擎里；规矩见根 `CLAUDE.md`「一」「五」，为什么见 `docs/decisions.md`。接新引擎照示范引擎 `examples/demo`（免费、本机、查找、计费四个工具）抄。

## 1. 工具清单

一个工具一份 JSON，放在引擎的 `tools/<名字>.json`，是唯一的定义。每项写什么见根 `CLAUDE.md`「一、3」，字段和格式见 `src/tool.rs` 的 `ToolSpec`，参数 Schema 认哪些关键字见 `src/schema.rs`；写错了建 `Toolkit` 时自检会报。看不出来的几条：

- `errors` 只列本工具特有的；通用种类（§2）不列、不能重名。
- `rates` 是其他价格档位，（服务、单位）不重复。
- `cost`、`effects` 按最坏情况写，随参数变的在 `note` 里说清。
- `<短名>_find` 的问法、答法全家一致，自检另查（§5）。
- 声明了 `properties` 的对象遇到未声明字段报 `bad_args`（写了 `additionalProperties: true` 的除外）；只管参数，结果允许额外字段。

### 1.1 短说明和长说明

- **短版**去掉所有 `details`；**长版**把 `details` 拼到 `description` 后面。交出去的两版都没有 `details` 这一项。
- `engine tools` 默认短版（App 启动时读），`--full` 长版；`engine describe` 长版。
- 怎么写、多长见 `docs/tool-spec.md` §1；另有一条测试卡全家短版总字数不超过长版的 45%。
- App 覆盖了 `description` 就只用它那句，不再拼 `details`。

### 1.2 只看和改

- `writes` 按「会不会交回用户某份文件的新版本或一份新文件」标。一个工具要么只看，要么改，不按参数混着来。
- 改的工具的预览（`check_only` 这类）仍标 `new_bytes`；顺带交回的附件（页图、下载到的原件、太长的全文）不算改，标 `none`。
- 写了 `revises` 的，调用方凭它做「写回原处、留副本、能撤销」，不用按工具名记；新建、拼接、拆分、对比、照模板填的不写，交回的是一份新文件，存哪由调用方定。
- **清单加新项只加在顶层**（根 `docs/decisions.md`「清单只在顶层加新项」）。

### 1.3 哪些参数是文件

- `files` 写参数的路径，主文件在最前：`file`、`files[]`、`ops[].path`、`doc.**.src`（`**` 是下面任意一层，后面只跟一个参数名）。
- 调用方用 `ToolSpec::file_args(&mut args)` 取出每一处，把自己的文件编号换成真路径、放进 context 的 `read`，不用按工具名记名单。参数可以还没校验。
- 自检管漏标：顶层的 `file`、`files` 和 `revises` 指的必须标，每条至少有一个例子用到；`check_examples` 另核对例子读到的文件都标了。

## 2. 调用

`Toolkit::call` 一次调完（要确认就问 `ctx.approve`）；或分两步：`prepare` 只报价 → `needs_confirm()` 时拿 `quote()` 问用户、`approve()` → `run` 执行同一份报价。

- **`Ctx`** 放每次调用会变的；每次都一样的设置（User-Agent、代理）放各引擎 `Toolkit` 的状态里。文件权限由 App 在 `Ctx` 里管，不许读报 `file`。
- **要不要确认**：先照花钱的规矩（§9），再照清单或覆盖（报价为零不问）。清单只能比规矩更严。
- **报价的单价**先取 App 的 `Prices`。`Handler::routed` 按参数和密钥名选档，必须在 `cost` 或 `rates` 里；`Handler::held` 的金额由引擎算好，不照清单乘。
- **执行**：要确认的没同意就报 `denied`、一个请求都不发；`data` 不合 `result_schema` 报 `internal` 并保留用量。
- **错误**：通用种类见 `src/call.rs` 开头。实现只交种类，说明、建议和能否重试由 Toolkit 照清单补。消息不带密钥、路径和服务原文。
- **用量**：花了钱就填，成功随结果、失败随错误；请求发出后失败按估算记。一次调用跨多家付费服务时，首条放 `usage`，其余放 `extra_usage`。
- **结果**：`text` 是给模型的 Markdown（位置写清）；`data` 给 App；临时文件附件的所有权随结果转移，释放即删；`next` 是没交完时接着取的参数。

## 3. 覆盖和导出

覆盖按工具名写：说明、默认值、上限、确认方式、关掉；清单、导出、调用用的是同一份。上限按顶层参数名写，如 `{"max_hits":{"maximum":50}}`，只能收紧。拼错名字、放宽、默认值越界，整份拒绝。App 的覆盖只能再关，打不开开关（§14）关掉的。

导出给模型时自动用 `schema::slim` 压 Schema（自己导出的调 `overrides::slim_params`）；清单、参数校验、示例仍用原 Schema。`host_only` 见 `docs/tool-spec.md` §8。

## 4. 命令行

### 4.1 `engine` 命令

骨架在 `command`；仓库根的 `cli/` 只管照 context 造工具包、Ctrl-C / SIGTERM 时取消、开关的默认值表（§14.2）。`engine` 给本机的 App（Pith、Pomelo）用；外部 Agent 经 Pith 的 MCP 拿工具；终端里直接跑算「其他」（§14.1）。命令和选项见 `engine --help`，调用方要知道的：

- `--quote-only` 只报价不执行，退出码 0，不能和 `--yes` 同用。
- `--max-usd <美元>`：重新报价超过它就不执行，带不带 `--yes` 都按退出码 3 交回报价；执行中换用别的付费服务，加起来超过它也不换。
- `--out <文件夹>` 里同名不覆盖，加 `-2`、`-3`；不给就新建 `engine-cli-` 临时文件夹。
- `--max-inline` 默认 25000 字，因为 Claude Code 的命令输出过 3 万字会截掉；超过的全文写成附件。
- `engine transcripts` 管音频逐字稿留底（engine-audio `docs/design.md` §5）。

退出码：0 成功；1 工具出错（含 `disabled`）；2 参数、命令或 context 不对；3 要先问用户。第一下 Ctrl-C / SIGTERM 取消（下一个检查点停、交回 `cancelled`），第二下直接退出（130）。

**context**（都可以不写；多出的字段报错；类型见 `command::Context`）：

| 字段 | 是什么 | 不写时 |
| --- | --- | --- |
| `app` | 记进账本的名字 | 「命令行」 |
| `caller` | 替谁调：开关和调用日志按它算（§14.1） | 看 `app`，认不出算 `other` |
| `keys` | 密钥，名字见各引擎 `docs/toolkit.md` | 花钱的工具报 `auth` |
| `read` | 允许读的文件和文件夹（绝对路径），按真实路径比，`..`、链接绕不出去 | 不限 |
| `names` | 名字 → 真路径：参数里的文件写成名字时读映射到的那份，不用另进 `read`；结果和附件名里只有名字。名字要带真实的扩展名 | 参数里写路径 |
| `out` | 附件放哪（`--out` 优先） | 临时文件夹 |
| `ledger` | `"off"`，或底（文件夹），见 §14.5 | 共用的那份 |
| `prices` | App 改过的单价：`{"Mathpix":{"page":0.005}}` | 清单里的 |
| `overrides` | 清单的覆盖（§3） | 不覆盖 |
| `web` | 网页引擎的设置，见 engine-web `docs/toolkit.md` | |
| `audio` | `{"bailian_region": "beijing" \| "singapore"}`，引擎按地域选写死的端点和单价档，不收网址 | `beijing` |

**密钥只从 context 来，不读环境变量**：App 从标准输入交，密钥不进命令行参数、不落文件。

### 4.2 App 怎么调（`runtime`）

App 给模型用的工具不编进去，而是起装好的 `engine`：

- 装着的 `engine` 比 App 编进去的 core 新、某个工具读不懂时只跳过那一个。
- App 套自己的覆盖，调用时把同一份放进 context。
- 工具出错、要先问都是正常结果；起不来、输出读不懂才是 `Err`。
- **`read` 总是交过去**：App 这一头空着就是一份都不让读（命令那一头不写 `read` 才是不限）。

### 4.3 context 只有一份格式

`command::Context` 是唯一的格式；`runtime::Context`（`read` 必填）交给 `engine` 前换成它，不另写序列化。

### 4.4 测试和示范

各引擎的命令行测试和示范引擎走同一个骨架（`run_kit`）：只装一个工具包，不套开关、不记日志。

## 5. find

问法和答法的规矩见根 `CLAUDE.md`「一、5」，这里是做法。

### 5.1 问

引擎可以把参数直接反序列化成 `Query`（其他参数忽略），范围由各引擎在自己的参数里加。

**按正则找**（feature `regex`，现在只有 engine-txt 开）：直接在**原文**上找，不归一化、不按词退；`.` 不跨行，空匹配跳过，`how` 是 `regex`；范围从一行中间起时用 `scan_regex`，前面的字只当上文。写错或编译后太大报 `bad_args`。

### 5.2 归一化

归一化交回文字和到原文字节区间的映射（被去掉的断词符、换行包在区间里）。查询和原文走同一套。

| 项 | 做法 | 例 |
| --- | --- | --- |
| 连字、全角半角、兼容字符 | NFKC | `ﬀ` → `ff`，`１２３` → `123`，康熙部首 → 常用字 |
| 看不见的字符 | Unicode Default_Ignorable（软连字符、零宽字符、BOM 等）去掉 | `arti\u{ad}cle` → `article` |
| 英文的横线和断词 | 拉丁字母之间的连字符、横线去掉，中间可有一次换行；后面只有空格、没有换行的不拼 | `infor-\nmation` → `information`；`self-attention` → `selfattention` |
| 中日文旁的空白 | 汉字、假名、全角或中文标点任一侧的空白去掉 | `认\n知` → `认知`；`使用 Python` → `使用python` |
| 其余空白 | 连续空白收成一个空格，去掉首尾；全角字母、数字之间的空格保留 | |
| 简繁、大小写 | 逐字按 OpenCC 表折到稳定的简体；小写 | `認知` ↔ `认知` |
| 引号、横线、重音 | 弯引号 → 直引号；横线、减号 → `-`；只去拉丁字母的重音 | `1–5` ↔ `1-5`，`é` ↔ `e` |

### 5.3 找

引擎逐单元（PDF 一页、Word 一段、Excel 一格……）查取消、`Finder::scan`，`finish()` 交回的 `Found` 序列化就是 find 工具的 `data`。

- **先整句**：归一化文字里的子串（不要求词边界），不重叠；连字展开后指向同一原文的只算一处。
- **整句两头的横线**：查询开头或结尾是紧挨拉丁字母的横线时（`-MM`、`self-`），去掉这头的横线比，再看原文那一侧是不是横线：是就连横线一起交回，不是就不算（`-mm` 不中 `comma`）。
- **所有单元都没有整句命中时按词找**：按空白和标点切词。英文和数字按整词，汉字可以是子串；重复的词要有对应次数的出现。一个单元里所有词都在才算：取覆盖它们的最短范围，其中每个词各算一处。
- `matched` 是原文原样；`source` 是 `text` / `ocr` / `asr`（语音转写的稿）。
- `total` 是所选方式的全部命中数；`max_hits = 0` 只计数；空查询没有命中。
- 单元有稳定编号的引擎用 `Found<(位置, 编号)>`，`keyed_data()` 把编号写进每处命中的 `key`。
- 位置类型和在 `text` 里的写法由引擎定。按词的命中同一单元的几处是挨着的，引擎可以合并着写。

## 6. 取消

`Cancel` 可克隆、跨线程，各引擎逐单元检查。

## 7. 平台和验收

- 平台见本库 `CLAUDE.md`。
- 改归一化或 find 后，做一遍真实文件批量核对（不进 Git）：用 engine-pdf 取真实论文、杂志和扫描件的每页文字，从原文随机截片段，按原样和「模型照着打」的写法找，看能否在原处整句命中。基线见 `docs/decisions.md`「find」。

## 8. 文字编码（feature `encoding`）

认的顺序和门槛见 `src/encoding.rs`。解出来的文字统一成 `\n`、去掉开头 BOM，别的一个字不改。自己认的编码替换符太多就算认不出；指定的编码解不出的字照样交回，记着替换了几个。

## 9. 花钱（`spend`）

门槛、按服务分开、谁记账、账本放哪见根 `CLAUDE.md`「五」「花钱的规矩」。门槛只在本库改。

- **判断**：算不出（没有、负数、非有限）要问；账本在但读不了要问（`Why::NoLedger`，不当成没花过）；时间在现在之后的行也算（系统时间拨回过，宁可多算）；别的调用正占着的也算。
- **账本**一行一条记录，整行追加（几个 App 同时写不坏），读时跳过坏行。
- **预占**：几个进程同时调同一个服务会一起越过日门槛，所以 `Toolkit::run` 执行前先 `Book::hold`，在账本旁的 `<服务>-holds.jsonl` 记一笔，调用结束划掉。没问过用户的在锁里连别人占着的再判一次，这时才发现要问的报 `denied`，调用方重新 `prepare`（`Toolkit::call` 自己接着问）。进程被杀没划掉的过 `HOLD_FOR` 不算。预占文件用不了时照常放行。账本格式不变，钉旧版本的 App 照旧读写，只是不占、看不到别人占的。
- **长任务的花钱**：给一次发多个付费请求的工具（`Handler::held` 借出 `Hold`，不加进 `Ctx` 免得破坏 App 直接构造；报价时可以把录音指纹、计划这类东西绑在 `Prepared` 上，执行时原样拿回）和流式会话。
  - **预占**：`Hold::settle` 收剩余上界，锁里先写新编号再划掉旧编号，旧版本任何时刻读到的占额都不会少于真实剩余。已过期且没问过用户的连别人占着的一起重新判，要问交回 `Ask` 且不改文件。短工具占不上照常放行，长任务见 `HoldState::Failed` 就不开始；`settle` 出错后不再发新请求。
  - **待结算的请求**：`begin_request` 发出前写估值行并刷盘，`finish_request` 追加同编号的差额行（`at`、`app` 沿用 begin 行）。记进账本而不是预占文件，免得过期或清空时丢失。读账本先按编号合并再按时间筛；旧版本逐行相加净额不变，算门槛只多不少。顺序是先 `begin_request` 再 `settle`，跨调用的异步任务靠未结清行留底。
  - 账本和预占文件写入前若末尾无换行先补换行，免得强退留下的半行吞掉后续记录。等不到锁就报错、不发请求；不能久等的用带 `_within` 的入口自己给时限，等不到报 `WouldBlock`、什么都没改。当前时间在拿到锁以后才取，免得把刚占的一笔当成未来的、清掉。
- **`Toolkit` 只判断不记账**：按「工具名下划线前的短名 + 报价的服务」找账本。覆盖把确认改成 `never` 也放不宽规矩。计费工具都要报得出上界，报价不是有限非负数报 `internal`（工具写错了）。
- **运行中换服务**：发请求前用 `fallback_hold` 按后备服务的报价和账本再判一次，不用问就占住，留到那家记完账；首选那家已由 `Toolkit` 占着，不重复占。需要确认时停在前一个服务的结果、说明原因。用量记到实际花钱的服务。

## 10. 清理（feature `clean`，`engine-clean`）

三档清什么见根 `CLAUDE.md`「五」「清理」，逐类的目录名见 `src/clean.rs` 开头。App 不开这个 feature。根上的 `scripts/clean.sh` 按版本和源码指纹决定要不要重装 `engine-clean`。

## 11. 段落的稳定编号（`stable_id`）

engine-txt、engine-web 用。算法和统一字的规矩见 `src/stable_id.rs`，为什么见 `docs/decisions.md`「段落的稳定编号」。

- 只看这一段自己的字：换编码、换行、缩进、折行、全角半角不影响编号；大小写、简繁、引号样子算不同的字。
- 一份文件之内同一编号第二次起加 `-2`、`-3`。
- **编号给出去就不能变**：测试写死了几组字和编号。

## 12. 起帮手进程（`process`）

引擎借系统程序（`textutil`、`osascript`、渲染器、`engine`）都用 `process::run`。

- 进程自成一个进程组：停下时信号发给整组；不管怎么结束的，组里留着的孙进程都结束掉，免得拿着管道让读输出一直等。
- **嵌套管不全**：App 起的 `engine` 里再起的帮手在另一个组，`engine` 被强杀时收不到信号。现在的帮手都有时限、不留后台进程。

## 13. 借本机 Office 的槽位（`office`，只在 Mac）

算公式值、出页图、更新目录页码借本机的 Excel、Word、PowerPoint、Keynote。只让 Office 打开**槽位目录里的副本**（为什么见 `docs/decisions.md`「借本机 Office」）。用法见 `src/office.rs` 开头，各种时限是那里的常量；丢掉槽位时关副本、删副本、放锁。

- **目录**：`~/Library/Application Support/engine-office/<程序>/`（`ENGINE_OFFICE_DIR` 能换，测试用）。
- **上回留下的**：目录里还有 `engine-` 开头的副本时，先让 Office 按路径认出还开着的、按名字不保存关掉；认不出、关不成的留着下次再试。没有副本就不问 Office。
- **一次一个**：每个 Office 程序一把跨进程文件锁，等不到报 `Busy`。
- **打开**：`open -g -b <bundle id> <副本>`，不抢前台。之后按唯一的文件名找这份文档，存、关都在一句话里直接按名字取，不先按序号认再按序号动手（中间有文稿关掉，序号会落到用户的上）。
- **启动和退出**：查运行状态不能顺带启动软件；冷启动带 `-NSAppSleepDisabled YES` 并等脚本回应，防 App Nap 降优先级。PowerPoint、Keynote 原来没跑且副本关完无文稿才退出（`saving ask`，这一瞬间用户新开的不会被丢掉），等退完再放锁；Excel、Word 从不退出。
- **宏和外部链接**：打开前把宏设置改成「强制禁用宏」，原值先记在槽位目录，用完改回；没改回成功的下次先照记录改回。Keynote 无宏设置，PowerPoint 读不出原值时记 by_ui。不更新外部链接。带宏的副本引擎先去掉宏部件再交。
- **Word 的提示**：`Slot::quiet_word` 关掉脚本运行时的提示，原值也记在槽位目录；改回的规矩和宏一样（自己计时、不看取消、不为它启动 Word，没改成的下次先改回）。
- **不去取外面的东西**：各引擎交副本前对每个 `*.rels` 用 `office::without_remote`（UTF-16 的用 `without_remote_bytes`），把超链接、Excel 外部工作簿以外的外部关系改指不存在的本机路径，目标按解码后的值判。旧二进制格式和 .rtf 改不了，原样交。
- **对话框和超时**：超时多半停在修复、密码、只读提示上，只试一次不保存关掉，再报 `Stuck`。
- **取消**：脚本跑着时杀掉 `osascript`，PowerPoint、Keynote 先等输出大小稳定再关。刚交出去还没露面的等它露面就关；到时限关不成的留着名字和副本给下次，不删。
- **Office 自己写的文件**（导出、另存）：先在槽位里要个新名字（PowerPoint、Keynote 用 `reserve_empty` 先建空文件，免得弹授予访问权限）；另存会把打开着的文档改名，记下新名字；读回前用 `read_within` 查大小。
- **自动化权限**：第一次控制 Office 时系统问一次；拒绝过的报 `Script`，建议到「系统设置 → 隐私与安全性 → 自动化」打开。
- **测试**：用 shell 脚本假装 `open`、`osascript` 自动测；真借 Office 的标 `#[ignore]`、串行跑。

## 14. 工具开关和调用日志（`callers`）

站主在 Pith 设置的「引擎工具」页按调用方开关工具；开关存在引擎自己的文件里，`engine` 每次照它挑工具。为什么这样分见根 `docs/decisions.md`「工具开关」。

```text
 Pith 设置页 ──engine callers set──▶ <底>/engine/callers.json ◀── 每次 engine 都读
                                         │
 Pith 的 Agent ─┐                        ▼
 Pomelo ────────┼─ engine tools / call ─▶ 默认值 ＋ 站主改过的 ＝ 这个调用方关掉哪些
 外部 Agent ────┘   （context.caller）     │
   （经 Pith 的 MCP，或终端里不交 context = 「其他」）
                                         ▼
                              list/tools/describe 看不到，call 报 disabled
                              每次 call 记一行 <底>/engine/calls/<日期>.jsonl
```

### 14.1 调用方

固定八个（context 的 `caller`）：`pith`、`pomelo`、`claude`、`chatgpt`、`gemini`、`agy`、`muse`、`other`（认不出的，以及终端里不交 context 的）。

- context 写了 `caller` 就照它（不认得报 `bad_args`）；没写看 `app`：`Pith`、`Pomelo` 开头的算对应那家，别的算 `other`。
- `app` 只管记账的名字。Pith 替 Claude 代调时交 `app: "Pith"`、`caller: "claude"`：钱记 Pith，开关和日志算 Claude。
- 加一家外部 Agent 要发一版引擎（编号和 Pith 的 MCP 认家的词表对齐）。

### 14.2 默认值

每个调用方从「全开」起套规则，后面的盖前面的。表在 `cli/src/defaults.rs`（只有它认得全部引擎），新工具照规则自动归位。定这张表的决定：

| 调用方 | 默认 | 为什么 |
| --- | --- | --- |
| `pith` | 只关 `web_tavily`、`web_crawl`、`web_map` | Tavily 那几个只给 Pomelo；新搜索、OpenAlex、本机取页给 Pith |
| `pomelo` | 改文件的全关，再开 Excel 全部和 Word 的几个写工具；另关 `word_readback`、PPT 除读和找以外的、新搜索和 OpenAlex | 读回只给 Pith 的报告用；PPT 只开读和找；搜索用 `web_tavily` |
| 外部五家和 `other` | 花钱的全关，`web_fetch` 开 | 花钱的默认不给、可按家授权；`web_fetch` 默认本机取、不花钱，交了付费密钥、写了别的 `via` 才花 |

> **代调方的密钥隔离**：替外部 Agent 代调时（Pith MCP），按**本次调用的具体工具**决定交不交付费密钥，不要整组塞进 `context.keys`。例如只开了 `web_search` 没授权付费取页时，调默认开着的 `web_fetch` 不传 `parallel` / `deepseek` / `tavily`（或把 `via` 收紧为 `local`）。

App 自己「在哪给、怎么确认」的规矩不进开关，在 App 里再叠一层，两边都允许才给。

### 14.3 开关文件

`<底>/engine/callers.json`，只存和默认值不一样的格子，没有文件 = 全用默认值：

```json
{ "version": 1, "callers": { "pomelo": { "word_compare": true }, "claude": { "pdf_mathpix": true, "word_edit": false } } }
```

- 改名的工具读入时迁到新名（`tool::RENAMED`，新名已有设置则优先），写时只写旧名（两家 App 错开升级时，旧版 `engine` 只认旧名、重开时也只删旧名，存两份会互相盖掉）；不认得的工具名照留不用；版本号认不得、JSON 坏了照默认值并提示，写时整份重写。
- 只有 `engine callers` 写它。
- 开关只管给不给：花钱的门槛、确认方式只在 `spend` 和清单里；引擎不存密钥，打开外部 Agent 的花钱工具 = 允许 Pith 拿自己的 context 代调。

### 14.4 怎么套上

- 开关在命令这一层藏起来、拒掉，不并进覆盖，免得 App 的覆盖碰到被关的工具时整份清单坏掉。
- `call` 调关掉的交回 `disabled`（不能重试）。App 自己在 context 里关掉的照旧当不认得的工具。
- 只有 `engine` 程序套开关、记日志；`run_kit` 和 App 直接链进去的 Rust 库不套、不记。

### 14.5 底：账本、开关、日志放一起

底由 context 的 `ledger` 定：不写是共用的（`$ENGINE_LEDGER_DIR`，否则 `~/Library/Application Support`），写文件夹就都放那里，`"off"` 时不记账、不记日志、开关只用默认值（`callers set` 拒绝）。账本在 `<底>/engine-<短名>/`，开关和日志在 `<底>/engine/`。`check.sh` 把底指到临时目录。开发版的 App 交 `"off"` 或自己的开发目录。

### 14.6 调用日志

`engine call` 每次（不管成没成）在 `<底>/engine/calls/<UTC 日期>.jsonl` 追加一行：

```json
{"t":"2026-12-13T08:01:02Z","caller":"pomelo","app":"Pomelo","tool":"pdf_read","outcome":"ok","ms":312,"usd":0}
```

`outcome`：`ok`、`quote`（只交回报价）、`disabled` 或出错种类；不认得的工具名不记。参数、结果、文件名、路径都不记。写不进去不影响调用。留 32 天。钱照旧以账本为准，日志里的 `usd` 只用来按调用方、按工具分。

### 14.7 `engine callers`、`engine usage`

用法见 `engine --help`；`--context` 只用它的 `ledger` 定底，`--json` 给 App。`callers` 列全部工具，不管关没关。底是 `"off"` 时要改，退出码 2。开关是站主的偏好，不是安全边界，所以清单说明、`disabled` 的建议、`skills/` 都写明别碰。

## 15. OPC 包（feature `opc`）

Word、Excel、PPT 读写 zip 包的底层，接口见 `src/opc.rs`。只给读入和写入用，独立核对不许用；哪些没并、为什么见 `docs/decisions.md`「OPC 底层」。写出的条目不带时间，同样的内容逐字节一样。

## 续取约定（cursor）

`next` 是可原样并入原参数的对象。页、行、序号、范围可独立指定，随 `next` 发可选 `stamp`，传回才核对。动态查询只交页码。
`Stamp` 按文件内容算 16 位十六进制标记，路径和时间不参与。旧游标在 `after` 内按原格式绑定文件或版本，双文件按顺序。内容或条件对不上报 `stale_cursor`，提示「去掉续取参数，从头读取。」
