# engine-core 设计稿

本库只给格式和骨架，具体工具在各引擎里；规矩见根 `CLAUDE.md`「一」「五」，为什么见 `docs/decisions.md`。示范引擎 `examples/demo`（免费、本机、查找、计费四个工具）把全流程走一遍，接新引擎照它抄。

## 1. 工具清单

一个工具一份 JSON，放在引擎的 `tools/<名字>.json`，是唯一的定义。每项写什么见根 `CLAUDE.md`「一、3」；字段名和格式：

| 字段 | 规矩 |
| --- | --- |
| `name` | `<引擎短名>_<动作>`：小写字母开头，小写字母、数字、下划线，最多 64 字符，全家不重名 |
| `title` / `summary` | 给人看的中文短名；可选的目录行（单行，最多 30 字） |
| `description` / `details` | 短说明和其余细节（§1.1） |
| `params` | JSON Schema 子集，最外层 `object`。类型：`object`、`string`、`integer`、`number`、`boolean`、`array`、`null`；关键字：`properties`、`items`、`enum`、`required`、`default`、`minimum`、`maximum`、`maxItems`、`additionalProperties`、`description`、`details`、`host_only`（`docs/tool-spec.md` §8） |
| `result` / `result_schema` | 交回什么（一两句）；`Output.data` 的 Schema（必填，同一个子集） |
| `errors` | 本工具特有的错误种类：`kind`、`message`（一句中文）、`hint`（给模型的下一步）、`retry`。通用种类（§2）不列、不能重名 |
| `cost` / `rates` | `free`；`local`（可写 `typical_ms`）；`metered`（`service`、`unit`、`usd_per_unit`）。`rates` 是可选的其他档位，（服务、单位）不重复 |
| `confirm` | `never`；`always`；`above_usd` |
| `effects` | `network`；`writes`：`none`（只看）或 `new_bytes`（改，§1.2） |
| `revises` | 可选，只给 `new_bytes`：改的是哪个 `string` 参数那份文件（§1.2） |
| `note` | 可选。`cost`、`effects` 按最坏情况写，随参数变的在这里说清 |
| `examples` | 参数 + 期望（`contains` / `data` / `error`），自检时逐个跑 |

建 `Toolkit` 时自检。`<短名>_find` 另查问法和答法一致：必填 `query`、`max_hits`（默认 20）、`context`（默认 40）；结果必填 `hits`、`total`、`truncated`。

**参数校验**递归，只给缺的字段补默认值；声明了 `properties` 的对象遇到未声明字段报 `bad_args`（写了 `additionalProperties: true` 的除外）。只管参数，结果允许额外字段。

### 1.1 短说明和长说明

- **短版**去掉所有 `details`；**长版**把 `details` 拼到 `description` 后面。交出去的两版都没有 `details` 这一项。
- `engine tools` 默认短版（App 启动时读），`--full` 长版；`engine describe` 长版。
- **怎么写**：短说明只写能做什么、什么时候用、和哪个工具分工；参数说明一句话，枚举、默认值、上限由 Schema 表达；短版里看不到的规矩靠出错的 `hint` 说清。工具 `description` 不超过 150 字、参数的不超过 60 字，全家短版总字数不超过长版的 45%（测试卡）。
- App 覆盖了 `description` 就只用它那句，不再拼 `details`。
- 目录行写什么时候用这件工具；`tool::index` 按传入顺序输出「名字：summary」（旧清单用 title）。估算 token 用 `tool::estimate`（`docs/tool-spec.md` §2）。

### 1.2 只看和改

- `writes` 按「会不会交回用户某份文件的新版本或一份新文件」标；从不改原文件。一个工具要么只看，要么改，不按参数混着来。
- 改的工具的预览（`check_only` 这类）仍标 `new_bytes`；顺带交回的附件（页图、下载到的原件、太长的全文）不算改，标 `none`。
- 写了 `revises` 的，调用方凭它做「写回原处、留副本、能撤销」，不用按工具名记；新建、拼接、拆分、对比、照模板填的不写，交回的是一份新文件，存哪由调用方定。
- **清单加新项只加在顶层**（根 `docs/decisions.md`「清单只在顶层加新项」）。

## 2. 调用

`Toolkit::call` 一次调完（要确认就问 `ctx.approve`）；或分两步：`prepare` 只报价 → `needs_confirm()` 时拿 `quote()` 问用户、`approve()` → `run` 执行同一份报价。

- **`Ctx`**（每次调用会变的）：取消、密钥、文件（读字节；要交给系统程序的先问本机路径，App 在这里管权限，不许读报 `file`）、确认、App 改过的单价、进度。每次都一样的设置（User-Agent、代理）放各引擎 `Toolkit` 的状态里。
- **报价**：查取消 → 校验参数、补默认值 → 计费工具本地数单位，单价先取 `Prices` 里同服务同单位的 → 定要不要确认：先照花钱的规矩（§9），再照清单或覆盖（报价为零不问）。清单只能比规矩更严。
- **按服务报价**：`Handler::routed(run, route)` 按参数和密钥名返回档位，必须在 `cost` 或 `rates` 里。
- **执行**：要确认的没同意就报 `denied`、一个请求都不发 → 查取消 → 执行 → 按 `result_schema` 校验 `data`，不合格报 `internal` 并保留用量。
- **错误** `ToolError { kind, message, hint, retry, usage, extra_usage }`。通用种类：`bad_args`、`denied`、`disabled`（站主关掉的，§14.4）、`cancelled`、`unsupported`、`file`、`too_large`、`network`、`timeout`、`rate_limited`、`auth`、`quota`、`service`、`internal`。实现只交种类时 Toolkit 照清单补说明、建议和能否重试。消息不带密钥、路径和服务原文。
- **用量** `Usage { service, unit, units, usd, estimated }`：花了钱就填，成功随结果、失败随错误；请求发出后失败按估算记。一次调用跨多家付费服务时，首条放 `usage`，其余放 `extra_usage`。
- **结果** `Output { text, data, attachments, usage, extra_usage, next }`：`text` 是给模型的 Markdown（位置写清）；`data` 给 App；附件是字节或临时文件（所有权随结果转移，释放即删）；`next` 是没交完时接着取的参数。

## 3. 覆盖和导出

覆盖按工具名写：说明、默认值、上限、确认方式、关掉。清单、导出、调用用的是同一份。App 的覆盖只能再关，打不开开关（§14）关掉的。上限按顶层参数名写，如 `{"max_hits":{"maximum":50}}`，只能收紧。拼错名字、放宽、默认值越界，整份拒绝。

导出成 Anthropic、OpenAI Chat Completions 两种工具格式，导出时自动用 `overrides::slim_params`（即 `schema::slim`）压 Schema；清单、参数校验、示例仍用原 Schema。`host_only` 见 `docs/tool-spec.md` §8。

## 4. 命令行

### 4.1 `engine` 命令

仓库根的 `cli/`（包 `engine-cli`）把各引擎的工具包放在一起，骨架在 `command`；`cli/` 只管照 context 造工具包、Ctrl-C / SIGTERM 时取消、开关的默认值表（§14.2）。`engine` 给本机的 App（Pith、Pomelo）用；外部 Agent 经 Pith 的 MCP 拿工具；终端里直接跑算「其他」（§14.1）。

| 命令 | 做什么 |
| --- | --- |
| `engine version` | `engine <版本>`；`--json` 带编进去的能力（`pdf`、`pdfium`、`render`） |
| `engine list` | 一行一个工具：名字、中文短名、「只看」或「改」，花钱的注明要密钥 |
| `engine tools` | 全部清单（JSON）`{name, version, features, tools}`，每个工具另带所属引擎 `engine`；默认短版，`--full` 长版 |
| `engine tools --index` | 依开关和覆盖，按引擎分段列目录；不可与 `--full` 同用 |
| `engine describe <工具>` | 一个工具的清单（长版） |
| `engine call <工具> '<JSON>'` | 调用；参数也可以写 `@文件`。默认打印文字，`--json` 打印 `{text, data, usage, next}`，按需加 `extra_usage`、`attachments`（路径、类型）、`text_file` |
| `engine callers …`、`engine usage` | 工具开关和用量（§14.7） |
| `engine transcripts list` / `forget <录音>` / `clear [--older-than <天>]` | **未做（1.7.0 第 7 期）**：音频逐字稿留底的列和清，`clear` 不加 `--yes` 只列（engine-audio `docs/design.md` §5） |

`call` 的选项：`--yes`（同意执行；要问的不加就只报价）；`--out <文件夹>`（附件放哪；同名不覆盖，加 `-2`、`-3`；不给就新建 `engine-cli-` 临时文件夹）；`--json`；`--context <文件>` 或 `--context -`（标准输入）；`--progress`（进度一行一个 JSON 写到标准错误）；`--max-inline <字数>`（文字模式默认 25000，因为 Claude Code 的命令输出过 3 万字会截掉；超过的全文写成附件）。

退出码：0 成功；1 工具出错（含 `disabled`）；2 参数、命令或 context 不对；3 要先问用户。第一下 Ctrl-C / SIGTERM 取消（下一个检查点停、交回 `cancelled`），第二下直接退出（130）。

**context**（都可以不写；多出的字段报错）：

| 字段 | 是什么 | 不写时 |
| --- | --- | --- |
| `app` | 记进账本的名字 | 「命令行」 |
| `caller` | 替谁调：开关和调用日志按它算（§14.1） | 看 `app`，认不出算 `other` |
| `keys` | 密钥，名字见各引擎 `docs/toolkit.md` | 花钱的工具报 `auth` |
| `read` | 允许读的文件和文件夹（绝对路径），按真实路径比，`..`、链接绕不出去 | 不限 |
| `names` | 名字 → 真路径：参数里的文件（`file`、图片的 `path`、模板）写成名字时读映射到的那份，不用另进 `read`；结果和附件名里只有名字。名字要带真实的扩展名 | 参数里写路径 |
| `out` | 附件放哪（`--out` 优先） | 临时文件夹 |
| `ledger` | `"off"`，或底（文件夹），见 §14.5 | 共用的那份 |
| `prices` | App 改过的单价：`{"Mathpix":{"page":0.005}}` | 清单里的 |
| `overrides` | 清单的覆盖（§3） | 不覆盖 |
| `web` | 网页引擎的设置，见 engine-web `docs/toolkit.md` | |
| `audio` | **未做（1.7.0 第 9 期）**：`{"bailian_region": "beijing" \| "singapore"}`，引擎按地域选写死的端点和单价档，不收网址 | `beijing` |

**密钥只从 context 来，不读环境变量**：不交 context 就只能用不花钱的工具；App 从标准输入交，密钥不进命令行参数、不落文件。

### 4.2 App 怎么调（`runtime`）

App 给模型用的工具不编进去，而是起装好的 `engine`：

- **找**：`ENGINE_BIN`，再 `~/.local/bin/engine`，再 `PATH`（App 从访达打开时 PATH 很短）。
- **读清单**：装着的 `engine` 比 App 编进去的 core 新、某个工具读不懂时只跳过那一个。问版本、读清单 15 秒没回应就结束、报错。App 套自己的覆盖，调用时把同一份放进 context。
- **调用**：参数写临时文件交 `@文件`，context 从标准输入交。退出码 3 交回报价（问过用户再带 `yes` 调），工具出错交回错误，起不来、输出读不懂才是 `Err`。取消或超时先 SIGTERM，5 秒没退就杀。
- **`read` 总是交过去**：App 这一头空着就是一份都不让读（命令那一头不写 `read` 才是不限）。

### 4.3 context 只有一份格式

`command::Context` 是唯一的格式；`runtime::Context` 给 App 用（`read` 总是有），交给 `engine` 前换成前者，不另写序列化。

### 4.4 测试和示范

各引擎的命令行测试和示范引擎走同一个 `command` 骨架（`run_kit`）：只装一个工具包、context 用 `--context <文件>` 交、不套开关不记日志。

## 5. find

问法和答法的规矩见根 `CLAUDE.md`「一、5」，这里是做法。

### 5.1 问

`Query { text, max_hits, context }`。JSON 里 `text` 叫 `query`，引擎可以把参数直接反序列化成 `Query`（其他参数忽略）。范围由各引擎在自己的参数里加。

**按正则找**（feature `regex`，现在只有 engine-txt 开）：直接在**原文**上找，不归一化、不按词退；`.` 不跨行，空匹配跳过，`how` 是 `regex`。编译后超过 1 MB 或写错报 `bad_args`。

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
- **命中** `Hit { location, before, matched, after, how, source }`：`matched` 是原文原样；`how` 是 `phrase` / `words` / `regex`；`source` 是 `text` / `ocr`。1.7.0 第 7 期加 `asr`（未做；`Source` 是公开枚举，加时查两家 App 有没有穷举匹配）。
- **答** `Found { hits, total, truncated }`：`total` 是所选方式的全部命中数；`max_hits = 0` 只计数；空查询没有命中。
- 位置类型和在 `text` 里的写法由引擎定。按词的命中同一单元的几处是挨着的，引擎可以合并着写。

## 6. 取消

`Cancel` 可克隆、跨线程；`check()` 取消了就交 `Cancelled`。各引擎逐单元检查。

## 7. 平台和验收

- 纯 Rust，macOS、Linux 都要编译和测试（本库 `CLAUDE.md`）。
- 改归一化或 find 后，做一遍真实文件批量核对（不进 Git）：用 engine-pdf 取真实论文、杂志和扫描件的每页文字，从原文随机截片段，按原样和「模型照着打」的写法找，看能否在原处整句命中。基线见 `docs/decisions.md`「find」。

## 8. 文字编码（feature `encoding`）

`encoding::decode(&bytes, 指定编码)`：文字统一成 `\n`、去掉开头 BOM，别的一个字不改，另交回编码和原文换行。指定名用 WHATWG 的编码名，另认 `HZ-GB-2312`；`declared` 读 XML 开头、HTML meta 声明的编码。

- **顺序**：指定 → BOM → 没有 BOM 的 UTF-16（看换行、空格、英文、常见中文标点这些锚点）→ 二进制（前 16 KB 里 NUL 超过 1%）→ 合法 UTF-8（7 位、带 ESC 的认 ISO-2022-JP，带 `~{` 的认 HZ）→ XML 声明的 → chardetng 猜（喂前 1 MB）。
- **出错**三种：二进制、认不出（自己认的解出来替换符超过 1% 或含 NUL）、指定的名字不认识。指定的编码解不出的字照样交回，记着替换了几个。

## 9. 花钱（`spend`）

门槛、按服务分开、谁记账、账本放哪见根 `CLAUDE.md`「五」「花钱的规矩」。门槛只在本库改。

- **判断**：一个服务一本账（`Book`）。算不出（没有、负数、非有限）要问；为零不问；超单次门槛要问；这个服务最近 24 小时所有 App 已花的、连别的调用正占着的，加这一次超过日门槛要问；账本在但读不了要问（`Why::NoLedger`，不当成没花过）。
- **账本**：`Ledger` 是共用（默认，先看 `ENGINE_LEDGER_DIR`）、指定的底或关掉。一行一条记录，整行追加（几个 App 同时写不坏），读时跳过坏行。
- **预占**：几个进程同时调同一个服务会一起越过日门槛，所以 `Toolkit::run` 执行前先 `Book::hold`，在账本旁的 `<服务>-holds.jsonl` 记一笔，调用结束划掉。没问过用户的在锁里连别人占着的再判一次，这时才发现要问的报 `denied`，调用方重新 `prepare`（`Toolkit::call` 自己接着问）。进程被杀没划掉的 15 分钟（`HOLD_FOR`）后不算。预占文件用不了时照常放行。账本格式不变，钉旧版本的 App 照旧读写，只是不占、看不到别人占的。
- **长任务的花钱（未做，1.7.0 第 9 期）**：给一次调用里要发很多个付费请求的工具（engine-audio 的云端转写）和流式会话。谁什么时候调见 engine-audio `docs/design.md` §7、§9。接口草案：

  ```rust
  impl Hold {
      pub fn state(&self) -> HoldState;                 // Held / Off（账本关掉、不花钱）/ Failed（该占却写不进去）
      pub fn renew(&mut self) -> Result<(), HoldError>; // 等于 settle(现在的数)
      pub fn settle(&mut self, remaining_usd: f64) -> Result<(), HoldError>;
  }
  pub enum HoldError { Io(io::Error), Ask(Why) }

  impl Book {
      pub fn begin_request(&self, id: &str, estimate: &Entry) -> io::Result<()>;
      pub fn finish_request(&self, id: &str, actual: Option<&Entry>) -> io::Result<()>; // None：确定没被受理，撤销
  }

  pub type RunHeld<S> = fn(&S, &Value, &Ctx<'_>, Option<&Quote>, Option<&mut Hold>) -> Result<Output, ToolError>;
  impl<S> Handler<S> { pub fn held(run: RunHeld<S>, route: Route<S>) -> Self }
  ```

  - **预占**：`settle` 收的是**剩余**要花的上界，只能减不能加，重复调用不会多扣，顺带续期。锁里先用新编号记剩下的钱，写成功了再划掉旧编号（同一编号写两行，旧版本 App 会重复算）。已经过期的，没问过用户的连别人占着的重新判一次，要问就交回 `Ask`。出错后调用方不再发新的付费请求。
  - 现在占不上时交回空把手、照常放行，短工具照旧；长任务看 `state()`，`Failed` 就不开始。
  - **待结算的请求**：`begin_request` 在发出前往**账本**追加一行估值（多一个 `request` 编号，`estimated`），刷盘；`finish_request` 在锁里追加同编号、`done` 的一行，金额和用量写「实际减估值」的差（可以是负数），这个编号结过了就什么都不做。记进账本不记进预占文件，是因为预占 15 分钟后不算、没人占时会清空，存不住强杀留下的。
  - **读账本**（`entries`、`spent`、门槛）先按编号并成一行再按时间筛，时间取 `begin_request` 那行；撤销的不列。旧版本 App 照样读得了：逐行相加的净额是对的，算门槛时负数不计、只会偏多。没有编号的旧行照旧。
  - **顺序**：先 `begin_request`、再 `settle` 掉这一笔，中间短暂重复算，只会早问不会漏。
  - **给工具把手**：新增 `Handler::held` 这种注册方式，`run_held` 把自己的 `Hold` 借给它。不加进 `Ctx`：App 直接构造 `Ctx`，加字段就编译不过。原来的 `Handler::{new, metered, routed}` 不变。
  - 跨调用的异步任务不靠预占，靠账本里没结清的那一行。
- **`Toolkit` 只判断不记账**：按「工具名下划线前的短名 + 报价的服务」找账本。覆盖把确认改成 `never` 也放不宽规矩。`Toolkit` 里报价不是有限非负数报 `internal`（工具写错了），「报价未知」的路没做，计费工具都要报得出上界。
- **运行中换服务**：发请求前按后备服务的报价和账本再判一次（后备这一笔不占）。需要确认时停在前一个服务的结果、说明原因。用量记到实际花钱的服务。

## 10. 清理（feature `clean`，`engine-clean`）

三档清什么见根 `CLAUDE.md`「五」「清理」，逐类的目录名见 `core/src/clean.rs` 开头。开发用的工具，App 不开这个 feature。默认只列，`--yes` 才动手；`--all` 是 `--release` 加整个 `target/`。`target/` 以外的每一项都要 `git check-ignore` 认是 Git 不收的；有程序从 `target/` 里跑着就不清。根上的 `scripts/clean.sh` 按版本和源码指纹决定要不要重装 `engine-clean`。

## 11. 段落的稳定编号（`stable_id`）

engine-txt、engine-web 用。为什么这样定见 `docs/decisions.md`「段落的稳定编号」。

- **编号**：8 个字母和数字（Crockford base32 小写，40 位），只看这一段自己的字。
- **统一字**：去掉所有空白（`char::is_whitespace`），全角 ASCII（U+FF01–U+FF5E）换半角。换编码、换行、缩进、折行、全角半角不影响编号；大小写、简繁、引号样子算不同的字。
- **算法**：UTF-8 字节 → FNV-1a 64 位 → MurmurHash3 的 `fmix64` → 高 40 位，每 5 位一个字母，高位在前。
- 一份文件之内同一编号第二次起加 `-2`、`-3`。
- **编号给出去就不能变**：测试写死了几组字和编号。

## 12. 起帮手进程（`process`）

引擎借系统程序（`textutil`、`osascript`、渲染器、`engine`）都用 `process::run`：喂标准输入、收输出、轮询取消和时限，停下时结束进程并交回已读到的输出。

- 进程自成一个进程组：停下时信号发给整组；正常退出后组里留着的后台孙进程也结束掉，免得拿着管道让读输出一直等。收调用方起好的进程时不动它的组。
- **嵌套管不全**：App 起的 `engine` 里再起的帮手在另一个组，`engine` 被强杀时收不到信号。现在的帮手都有时限、不留后台进程。
- 只用标准库，SIGTERM 借 `/bin/kill`（不引 libc）。

## 13. 借本机 Office 的槽位（`office`，只在 Mac）

算公式值、出页图、更新目录页码借本机的 Excel、Word、PowerPoint、Keynote。只让 Office 打开**槽位目录里的副本**（为什么见 `docs/decisions.md`「借本机 Office」）。用法：`Slot::take` → `put` → `open` → `script` → `read`，丢掉槽位时关副本、删副本、放锁。

- **目录**：`~/Library/Application Support/engine-office/<程序>/`（`ENGINE_OFFICE_DIR` 能换，测试用）。副本用完就删，拿槽位时顺手删一小时前留下的。
- **上回留下的**：目录里还有 `engine-` 开头的副本时，先让 Office 按路径认出还开着的、按名字不保存关掉；认不出、关不成的留着下次再试。没有副本就不问 Office。
- **一次一个**：每个 Office 程序一把跨进程文件锁，默认等 2 分钟报 `Busy`。
- **打开**：`open -g -b <bundle id> <副本>`，不抢前台。之后按唯一的文件名找这份文档，存、关都在一句话里直接按名字取，不先按序号认再按序号动手（中间有文稿关掉，序号会落到用户的上）。
- **启动和退出**：查运行状态不能顺带启动软件；冷启动经 `open -g -b <bundle id> --args -NSAppSleepDisabled YES` 并等脚本回应（60 秒），防 App Nap 降优先级。PowerPoint、Keynote 原来没跑且副本关完无文稿才退出（`saving ask`，这一瞬间用户新开的不会被丢掉），等退完再放锁；Excel、Word 从不退出。
- **宏和外部链接**：打开前把宏设置改成「强制禁用宏」，原值先记在槽位目录，用完改回；没改回成功的下次先照记录改回。Keynote 无宏设置，PowerPoint 读不出原值时记 by_ui。不更新外部链接。带宏的副本引擎先去掉宏部件再交。
- **不去取外面的东西**：各引擎交副本前对每个 `*.rels` 用 `office::without_remote`（UTF-16 的用 `without_remote_bytes`），把超链接、Excel 外部工作簿以外的外部关系改指不存在的本机路径，目标按解码后的值判。旧二进制格式和 .rtf 改不了，原样交。
- **对话框和超时**：每段脚本带时限。超时（多半停在修复、密码、只读提示上）只试一次不保存关掉，再报 `Stuck`。
- **取消**：脚本之间、等锁时都看；脚本跑着时杀掉 `osascript`，PowerPoint、Keynote 先等输出大小稳定（最多 10 秒）再关。刚交出去还没露面的，从交出去算起等 12 秒，露面就关；丢掉槽位时关不成的留着名字和副本给下次，不删。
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
| `pith` | 只关 `web_tavily`、`web_crawl`、`web_map` | Tavily 那几个只给 Pomelo；新搜索、OpenAlex、本机取页给 Pith（站主 2026-12-12、12-13 定） |
| `pomelo` | 改文件的全关，再开 Excel 全部和 Word 的几个写工具；另关 `word_readback`、PPT 除读和找以外的、新搜索和 OpenAlex | 读回只给 Pith 的报告用（站主 12-14）；PPT 只开读和找（站主 12-19）；Pomelo 用 `web_tavily`（站主 12-12） |
| 外部五家和 `other` | 花钱的全关，`web_fetch` 开 | 花钱的默认不给、可按家授权；`web_fetch` 默认本机取、不花钱，交了付费密钥、写了别的 `via` 才花 |

> **代调方的密钥隔离**：替外部 Agent 代调时（Pith MCP），按**本次调用的具体工具**决定交不交付费密钥，不要整组塞进 `context.keys`。例如只开了 `web_search` 没授权付费取页时，调默认开着的 `web_fetch` 不传 `parallel` / `deepseek` / `tavily`（或把 `via` 收紧为 `local`）。

App 自己「在哪给、怎么确认」的规矩不进开关，在 App 里再叠一层，两边都允许才给。

### 14.3 开关文件

`<底>/engine/callers.json`，只存和默认值不一样的格子：

```json
{ "version": 1, "callers": { "pomelo": { "word_compare": true }, "claude": { "pdf_mathpix": true, "word_edit": false } } }
```

- 改回默认就从文件里删掉；没有文件 = 全用默认值。
- 改名的工具读入时迁到新名（`tool::RENAMED`，新名已有设置则优先）；不认得的工具名照留不用；版本号认不得、JSON 坏了照默认值并提示，写时整份重写。
- 只有 `engine callers` 写它（临时文件再改名）。
- 开关只管给不给：花钱的门槛、确认方式只在 `spend` 和清单里；引擎不存密钥，打开外部 Agent 的花钱工具 = 允许 Pith 拿自己的 context 代调。

### 14.4 怎么套上

- `command::run` 先照原办法造工具包（App 的覆盖照旧），再读开关、在命令这一层藏起来、拒掉。不并进覆盖，免得 App 的覆盖碰到被关的工具时整份清单坏掉。
- `call` 调关掉的交回 `disabled`（不能重试，退出码 1）。App 自己在 context 里关掉的照旧当不认得的工具。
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

可带 `--context`（只用它的 `ledger` 定底）；`--json` 给 App。

| 命令 | 做什么 |
| --- | --- |
| `engine callers` | 八个调用方和全部工具（不管关没关），每个调用方一格 `{on, default}` |
| `engine callers set <调用方> <目标> on\|off` | 目标是工具名、引擎短名（整组）或 `all` |
| `engine callers reset [<调用方>]` | 恢复默认：一个调用方，或全部 |
| `engine usage` | 每个工具、调用方最近 24 小时和 30 天的次数、出错、花费；每个花钱服务 24 小时已花的和门槛 |

退出码：0 成功；2 写错了，或底是 `"off"` 时要改。开关是站主的偏好，不是安全边界，所以清单说明、`disabled` 的建议、`skills/` 都写明别碰。
