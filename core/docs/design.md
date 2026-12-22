# engine-core 设计稿

本库只给格式和骨架，具体工具在各引擎里；规矩见根 `CLAUDE.md`「一」「五」，为什么见 `docs/decisions.md`。各引擎升级要改什么见根 `CHANGELOG.md`。

```text
engine_core
├── tool       工具清单（读 tools/*.json）、自检、参数校验和默认值
├── call       Toolkit（报价、确认、执行、结果校验）、Ctx、Output、ToolError、用量
├── overrides  App 按工具名覆盖；导出成 Anthropic、OpenAI 的工具格式
├── command    `engine` 命令的骨架和调用方交的 context
├── runtime    App 这一头：找到 `engine`、读清单、调用
├── process    起帮手进程
├── office     借本机 Excel、Word 的槽位（只在 Mac）
├── find       归一化、问、找、命中
├── cancel     取消（根上也导出）
├── encoding   feature `encoding`：认文字编码
├── spend      花钱的规矩和共用账本
├── callers    工具开关（按调用方）和调用日志（§14）
├── clean      feature `clean`：清理开发目录（`engine-clean`）
└── stable_id  段落的稳定编号
```

示范引擎 `examples/demo`（四个工具：免费、本机、查找、计费）把全流程走一遍，接新引擎照它抄。

## 1. 工具清单

一个工具一份 JSON，放在引擎的 `tools/<名字>.json`，是唯一的定义。每项写什么见根 `CLAUDE.md`「一、3」；字段名和格式：

| 字段 | 规矩 |
| --- | --- |
| `name` | `<引擎短名>_<动作>`：小写字母开头，小写字母、数字、下划线，最多 64 字符，全家不重名 |
| `title` | 给人看的中文短名 |
| `summary` | 可选，目录说明，非空单行，最多 30 字 |
| `description` / `details` | 短说明和其余细节（§1.1） |
| `params` | JSON Schema 子集，最外层 `object`。类型：`object`、`string`、`integer`、`number`、`boolean`、`array`、`null`；关键字：`properties`、`items`、`enum`、`required`、`default`、`minimum`、`maximum`、`maxItems`、`additionalProperties`、`description`、`details`、`host_only`（见 `docs/tool-spec.md` §8） |
| `result` / `result_schema` | 交回什么（一两句）；`Output.data` 的 Schema（必填，同一个子集） |
| `errors` | 本工具特有的错误种类：`kind`、`message`（一句中文）、`hint`（给模型的下一步）、`retry`。通用种类（§2）不用列，也不能重名 |
| `cost` | `free`；`local`（可写 `typical_ms`）；`metered`（`service`、`unit`、`usd_per_unit`） |
| `rates` | 可选，计费工具的其他档位。每档写 `service`、`unit`、`usd_per_unit`；服务和单位非空，单价有限且非负，（服务、单位）在 `cost` 和 `rates` 中不重复 |
| `confirm` | `never`；`always`；`above_usd` |
| `effects` | `network`；`writes`：`none`（只看）或 `new_bytes`（改，§1.2） |
| `revises` | 可选，只给 `new_bytes` 的工具：交回的新文件是哪个参数那份文件改过的版本（参数名，要是 `string`，如 `"file"`）；新建的、拼出来的不写（§1.2） |
| `note` | 可选。`cost`、`effects` 按最坏情况写，随参数变的在这里说清 |
| `examples` | 参数 + 期望：`contains`（`text` 里有）、`data`（顶层字段的值）、`error`（种类），自检时逐个跑 |

**自检**（建 `Toolkit` 时跑）：名字合法、不重名；清单和实现一一对应；Schema 在子集内，默认值、枚举值合自己的约束；`revises` 指的参数在；错误种类不和通用种类冲突；每个例子有可核对的期望，非 `bad_args` 的例子参数能过校验。`<短名>_find` 另查问法和答法一致：必填 `query`、`max_hits`（默认 20）、`context`（默认 40）；结果必填 `hits`、`total`、`truncated`。

**参数校验**按 `properties` 递归，只给缺的字段补默认值；声明了 `properties` 的各层对象遇到未声明字段报 `bad_args` 并列出可用名称，显式写了 `additionalProperties: true` 的对象允许额外字段。这条只用于参数，结果仍允许额外字段；显式的 `null` 照字段类型校验；`2.0` 这样的整数值转成 `2`。

### 1.1 短说明和长说明

- **短版**去掉所有 `details`；**长版**是工具的 `description` 空一行接 `details`、参数的 `description` 后接一个空格和 `details`。交出去的两版都没有 `details` 这一项。
- **谁拿哪份**：`engine tools` 默认短版（App 启动时读它），`--full` 长版；`engine describe` 长版。`runtime` 里读短版、长版各一个入口。
- **怎么写**：短说明只写能做什么、什么时候用、和哪个工具分工；参数说明一句话说清是什么、怎么写，枚举、默认值、上限由 Schema 表达，不在字里重复；短版里看不到的规矩靠出错的 `hint` 说清。
- **覆盖**：App 覆盖了 `description` 就只用它那句，不再拼 `details`。
- **自检**：工具的 `description` 不超过 150 字、参数的不超过 60 字（按字符）；`details` 不能是空字符串。`engine` 的测试另算全家的总字数，短版不超过长版的 45%。

目录行写什么时候用这件工具，约 20 字，不超过 30 字。
`tool::index` 按传入顺序逐行输出「名字：summary」，旧清单用 title，分组由调用方决定。三家用 `tool::estimate` 粗估 token（非 ASCII 每字 1，ASCII 每 3 字 1，向上取整）。

### 1.2 只看和改

- `writes` 按「会不会交回用户某份文件的新版本或一份新文件」标；从不改原文件。一个工具要么只看，要么改，不按参数混着来。
- 改的工具的预览（`check_only` 这类）仍标 `new_bytes`。
- 顺带交回的附件（页图、下载到的原件、太长的全文）不算改，标 `none`。
- `engine list` 每行注明「只看」或「改」。
- **改的是谁**：`revises` 写了参数名（如 `file`）的，交回的是那份文件改过的版本，调用方凭它就能做「写回原处、留副本、能撤销」，不用按工具名记；没写的（新建、拼接、拆分、对比、照模板填）交回的是一份新文件，存哪由调用方定。
- **清单加新项只加在顶层**：App 照编进去的类型严格读清单，顶层不认识的项会先去掉再读（§4.2），里面的结构多一项整个工具就读不了。

## 2. 调用

```rust
let toolkit = Toolkit::new(state, manifest, [
    ("demo_read", Handler::new(read)),                  // 免费、本机
    ("demo_meter", Handler::metered(meter, count)),     // 计费：count 本地数单位
])?.with_overrides(&app_overrides)?;

toolkit.call(name, &args, &ctx)?;                       // 一次调完，要确认就问 ctx.approve
let p = toolkit.prepare(name, &args, &ctx)?;            // 或者分两步：先报价
if p.needs_confirm() { /* App 弹确认，拿 p.quote() */ }
toolkit.run(p, &ctx)?;                                  // 同意（p.approve()）后执行同一份报价
```

- **`Ctx`**（每次调用会变的）：取消、密钥、文件（读字节；要交给系统程序的先问本机路径，App 在这里管权限，不许读报 `file`）、确认、App 改过的单价、进度。每次都一样的设置（User-Agent、代理）放各引擎 `Toolkit` 的状态里。
- **报价**：查取消 → 按生效的清单校验参数、补默认值（不合格 `bad_args`）→ 计费工具本地数单位，单价先取 `Prices` 里同服务同单位的 → 定要不要确认：先照花钱的规矩（§9），再照清单或覆盖（报价为零不问，`always` 每次问，`above_usd` 超过才问）。清单只能比规矩更严。
- **按服务报价**：`Handler::routed(run, route)` 的 `route` 根据参数和密钥名返回 `Units { service, unit, units }`，用 `Keys::contains` 查名。档位必须在 `cost` 或 `rates` 里，否则报 `internal`。报价按该档的单价或 `Prices` 覆盖计算。
- **执行**：要确认的没同意就报 `denied`、一个请求都不发 → 查取消 → 执行 → 按 `result_schema` 校验 `data`，不合格报 `internal` 并保留用量。
- **错误** `ToolError { kind, message, hint, retry, usage, extra_usage }`。通用种类：`bad_args`、`denied`、`disabled`（站主关掉的，§14.4）、`cancelled`、`unsupported`、`file`、`too_large`、`network`、`timeout`、`rate_limited`、`auth`、`quota`、`service`、`internal`。实现只交种类时，Toolkit 照清单的 `errors`（或通用种类，都没有按 `internal`）补齐说明、建议和能否重试；要具体的说明就自己写。消息不带密钥、路径和服务原文。
- **用量** `Usage { service, unit, units, usd, estimated }`：花了钱就填，成功随结果、失败随错误；请求发出后失败按估算记。一次调用跨多家付费服务时，首条放在 `usage`，其余放在 `extra_usage`。
- **结果** `Output { text, data, attachments, usage, extra_usage, next }`：`text` 是给模型的 Markdown（位置写清）；`data` 给 App；附件是字节或临时文件（所有权随结果转移，释放即删）；`next` 是没交完时接着取的参数。

## 3. 覆盖和导出

覆盖按工具名写：说明、默认值、上限、确认方式、关掉。应用后清单、导出、调用用的是同一份。站主在设置里关掉的工具（§14）不走覆盖：命令这一层照名单藏起来、拒掉；App 交的覆盖只能再关，打不开开关关掉的。上限按顶层参数名和关键字写，如 `{"max_hits":{"maximum":50}}`，只能收紧（提高 `minimum`、降低 `maximum` / `maxItems`、新增这几项）。拼错工具或参数名、放宽、默认值越界，整份拒绝。覆盖后只保留参数效果不变的例子。

导出：Anthropic 的 `{name, description, input_schema}`；OpenAI Chat Completions 的 `{type: "function", function: {name, description, parameters}}`。

只在导出给模型时用 `overrides::slim_params` 压 Schema（上述两个导出函数自动调用）：

- 去掉空数组、空字符串的 default。
- 去掉值 ≥ 16384 的 maximum、maxItems。
- 深度优先、属性名字典序遍历，每对属性名及相同 description 只留首次出现的说明。

清单、参数校验、示例仍用原 Schema。调用方专用属性的导出规则见 `docs/tool-spec.md` §8。

## 4. 命令行

### 4.1 `engine` 命令

仓库根的 `cli/`（包 `engine-cli`）把各引擎的工具包放在一起，骨架在 `command`；`cli/` 只管照 context 造工具包、Ctrl-C / SIGTERM 时取消、开关的默认值表（§14.2）。`engine` 只给本机的 App（Pith、Pomelo）用；外部 Agent 经 Pith 的 MCP 拿引擎工具，`engine skills` 1.3.0 起拿掉了。终端里直接跑 `engine` 照旧能用，算「其他」（§14.1）。各工具包的状态类型不同，经对象安全的 `Kit` 放在一起，按工具名找。装法见根 `CLAUDE.md`「一、3」。

| 命令 | 做什么 |
| --- | --- |
| `engine version` | `engine <版本>`；`--json` 带编进去的能力（`pdf`、`pdfium`、`render`） |
| `engine list` | 一行一个工具：名字、中文短名、「只看」或「改」，花钱的注明「要调用方给密钥」 |
| `engine tools` | 全部清单（JSON）：`{name, version, features, tools}`，每个工具另带所属引擎 `engine`；照覆盖后的。默认短版，`--full` 长版 |
| `engine tools --index` | 依调用方开关和覆盖，按引擎分段列目录；不可与 `--full` 同用 |
| `engine describe <工具>` | 一个工具的清单（长版） |
| `engine call <工具> '<JSON>'` | 调用；参数也可以写 `@文件`。默认打印文字，`--json` 打印 `{text, data, usage, next}`，有附件加 `attachments`（路径、类型），全文落了文件加 `text_file` |
| `engine callers …`、`engine usage` | 工具开关和用量，只给 App 用（§14.7） |
| `engine transcripts list`、`forget <录音>`、`clear [--older-than <天>]` | 音频引擎的逐字稿留底：列、清一份录音的、清全部或多少天前的；`clear` 不加 `--yes` 只列（1.7.0 第 7 期，engine-audio `docs/design.md` §5） |

成功和出错都沿用首条 `usage`，其余用量放在非空时才交回的 `extra_usage`；调用日志和按工具、调用方的用量统计合计所有服务的费用。

`call` 的选项：`--yes`（同意执行；要问的不加就只报价）；`--out <文件夹>`（附件放哪；已有同名的不覆盖，名字后加 `-2`、`-3`；不给就是新建的 `engine-cli-` 临时文件夹）；`--json`；`--context <文件>` 或 `--context -`（标准输入）；`--progress`（进度一行一个 JSON 写到标准错误）；`--max-inline <字数>`（文字模式默认 25000，因为 Claude Code 的命令输出过 3 万字会截掉；超过的全文写成附件，只印开头）。

文字模式：先印 `text`；没读完时一行「接着取（<工具> 的 next）：{…}」；每个附件一行；花了钱一行用量。报价印为什么要问、报价，和「用户同意了再加 --yes 调一次」；出错印种类、说明和建议。

退出码：0 成功；1 工具出错（含站主关掉的 `disabled`）；2 参数、命令或 context 不对；3 要先问用户。第一下 Ctrl-C / SIGTERM 取消（工具在下一个检查点停、交回 `cancelled`），第二下直接退出（130）。

**context**（都可以不写；多出的字段报错）：

| 字段 | 是什么 | 不写时 |
| --- | --- | --- |
| `app` | 记进账本的名字 | 「命令行」 |
| `caller` | 替谁调：开关和调用日志按它算（§14.1） | 看 `app`，认不出算 `other` |
| `keys` | 密钥，名字见各引擎 `docs/toolkit.md` | 没有：花钱的工具报 `auth` |
| `read` | 允许读的文件和文件夹（绝对路径），按真实路径比，`..`、链接绕不出去 | 不限 |
| `names` | 名字 → 真路径：参数里的文件（`file`、图片的 `path`、模板这些）写成这里的名字时，读映射到的那份，不用另写进 `read`；结果和附件名里也只有名字。名字要带真实的扩展名（引擎按它认格式、给新文件起名） | 没有：参数里写路径 |
| `out` | 附件放哪（`--out` 优先） | 临时文件夹 |
| `ledger` | `"off"`，或底（文件夹）：账本、开关、调用日志都在它下面（§14.5） | 共用的那份 |
| `prices` | App 改过的单价：`{"Mathpix":{"page":0.005}}` | 清单里的 |
| `overrides` | 清单的覆盖（§3）；工具名不认得报错 | 不覆盖 |
| `web` | 网页引擎的设置，见 engine-web `docs/toolkit.md` | |
| `audio` | 音频引擎的设置：`{"bailian_region": "beijing" \| "singapore"}`，引擎按地域选写死的端点和单价档，不收网址（1.7.0 第 9 期） | `beijing` |

**密钥只从 context 来，不读环境变量**：外面的 Agent 不交 context，就只能用不花钱的工具；App 从标准输入交，密钥不进命令行参数、不落文件。

### 4.2 App 怎么调（`runtime`）

App 给模型用的工具不编进去，而是起装好的 `engine`，两个 App 共用 `runtime` 这一份：

- **找**：`ENGINE_BIN`，再 `~/.local/bin/engine`，再 `PATH`（App 从访达打开时 PATH 很短）。能问版本、比版本。
- **读清单**：`engine tools --context -`。装着的 `engine` 比 App 编进去的 core 新、某个工具读不懂时只跳过那一个，名字记下来。问版本、读清单 15 秒没回应就结束它、报错。App 在自己这边套上覆盖，调用时把同一份覆盖放进 context。
- **调用**：参数写进临时文件交 `@文件`，context 从标准输入交；每次一个自己的附件文件夹，结果丢掉时一起删。退出码 3 交回报价（问过用户再带 `yes` 调），工具出错交回错误，起不来、输出读不懂才是 `Err`。取消或超时先 SIGTERM，5 秒还没退就杀掉。
- **`read` 总是交过去**：App 这一头空着就是一份都不让读；命令那一头不写 `read` 才是不限（给终端里的 Agent）。

### 4.3 context 只有一份格式

`command` 里的 `Context` 是唯一的格式（读写都是它，`read` 不写为不限）。`runtime` 的 `Context` 给 App 用（`read` 总是有），交给 `engine` 前换成前者，不另写序列化。

### 4.4 测试和示范

各引擎的命令行测试和示范引擎走同一个 `command` 骨架，只装一个工具包、不读标准输入（context 用 `--context <文件>` 交）。`call` 另有一个只给测试和示范用的本机宿主（本机文件、环境变量里的密钥、一律同意）。

## 5. find

问法和答法的规矩见根 `CLAUDE.md`「一、5」，这里是做法。

### 5.1 问

`Query { text, max_hits, context }`，默认 20 处、前后各 40 字。JSON 里 `text` 叫 `query`，和 `<短名>_find` 的参数同名，引擎可以把参数直接反序列化成 `Query`（其他参数忽略）。范围由各引擎在自己的参数里加。

**按正则找**（feature `regex`，现在只有 engine-txt 开）：`text` 是一条 Rust `regex`，直接在**原文**上找，不归一化、不按词退；大小写照写的算（`(?i)` 不分），`.` 不跨行，空的匹配跳过，命中的 `how` 是 `regex`。编译后超过 1 MB、写错了报 `bad_args`，建议里说哪里不对。

### 5.2 归一化

比的是归一化后的文字，交回的是原样的文字。归一化交回文字和映射：归一化后的每个字对应原文的字节区间，能换回原文区间（中间被去掉的断词符、换行也包在里面）。查询和原文走同一套。

| 项 | 做法 | 例 |
| --- | --- | --- |
| 连字、全角半角、兼容字符 | NFKC | `ﬀ` → `ff`，`１２３` → `123`，康熙部首 → 常用字 |
| 看不见的字符 | Unicode Default_Ignorable（软连字符、零宽字符、BOM 等）去掉 | `arti\u{ad}cle` → `article` |
| 英文的横线和断词 | 拉丁字母之间的连字符、横线去掉，中间可有一次换行；后面只有空格、没有换行的不拼 | `infor-\nmation` → `information`；`self-\nattention`、`self-attention` → `selfattention` |
| 中日文旁的空白 | 汉字、假名、全角或中文标点任一侧的空白去掉 | `认\n知` → `认知`；`使用 Python` → `使用python` |
| 其余空白 | 连续空白收成一个空格，去掉首尾 | |
| 简繁 | 逐字按 OpenCC 表折到稳定的简体 | `認知` ↔ `认知` |
| 大小写 | 小写 | `Theory` ↔ `theory` |
| 引号、横线 | 弯引号 → 直引号；其余横线、减号 → `-` | `1–5` ↔ `1-5` |
| 重音 | 只去拉丁字母的重音 | `é` ↔ `e` |

全角字母、数字之间的空格保留。

### 5.3 找

```rust
let query: Query = serde_json::from_value(args.clone())?;
let mut finder = Finder::new(&query);
for unit in units {                    // PDF 一页、Word 一段、Excel 一格……
    ctx.cancel.check()?;
    finder.scan(&unit.text, unit.source, |range| locate(&unit, range));  // range：单元原文里的字节区间
}
let found: Found<Loc> = finder.finish();   // 序列化就是 find 工具的 data
```

- **先整句**：归一化文字里的子串（不要求词边界），不重叠，按单元和原文顺序计数；连字展开后指向同一原文的只算一处。
- **整句两头的横线**：查询开头或结尾是紧挨拉丁字母的横线时（`-MM`、`self-`），不带这头的横线去比，比上了再看原文那一侧（隔着空白、软连字符也算）是不是横线：是就连横线一起交回，不是就不算（`-mm` 不中 `comma`）。
- **所有单元都没有整句命中时按词找**：按空白和标点切词。英文和数字按整词，汉字可以是子串；重复的词要有对应次数的不重叠出现。一个单元里所有词都在才算找到：取覆盖它们的最短原文范围（一样长取靠前的），其中每个词各算一处，按原文顺序交回。
- **命中** `Hit { location, before, matched, after, how, source }`：`matched` 是原文原样，前后文按原文的字截取、不切断字；`how` 是 `phrase` / `words` / `regex`；`source` 是 `text` / `ocr` / `asr`（转写出来的，1.7.0 第 7 期加；`Source` 是公开枚举，加的那一期查两家 App 有没有穷举匹配）。
- **答** `Found { hits, total, truncated }`：`total` 是所选方式的全部命中数，`hits` 最多 `max_hits` 处，超过时 `truncated` 为真；`max_hits = 0` 只计数；空查询没有命中。
- 位置类型由引擎定，要能序列化；`text` 里给模型的写法也由引擎定（如「第 4 页（印 iv）」）。按词的命中同一单元的几处是挨着的，引擎可以合并着写。

## 6. 取消

`Cancel` 可克隆、跨线程；`check()` 取消了就交 `Cancelled`，`ToolError` 能从它转来。各引擎逐单元检查。

## 7. 平台和验收

- 纯 Rust，macOS、Linux 都要编译和测试（本库 `CLAUDE.md`）。依赖见根 `THIRD_PARTY.md`。
- **自动测**：清单自检、参数、覆盖、导出、调用流程；示范引擎的例子和命令行；归一化的正反例和映射；find 的整句、按词、简繁、断词、中文换行、全角，含 engine-pdf 样本和真实论文的短片段（`tests/fixtures/find/`）。
- **真实文件批量核对**（不进 Git）：用 engine-pdf 取真实论文、杂志和扫描件（OCR）的每页文字，从原文随机截片段，按原样和「模型照着打」的写法去找，看能否在原处整句命中。上次的结果见 `docs/decisions.md`「find」。

## 8. 文字编码（feature `encoding`）

```rust
use engine_core::encoding::{decode, Decoded, DecodeError};

let d: Decoded = decode(&bytes, None)?;        // 或 Some("gbk")：WHATWG 的编码名，另认 HZ-GB-2312
d.text;                                        // 统一成 \n、去掉开头的 BOM，别的一个字不改
d.encoding;                                    // 名字、怎么认出来的、有没有 BOM、替换了几个字；.label() 给人看
d.newline;                                     // 原文用的换行
engine_core::encoding::declared(&bytes);       // XML 开头、HTML meta 声明的编码（EPUB 正文用）
```

- **顺序**：指定 → BOM → 没有 BOM 的 UTF-16（看换行、空格、英文、常见中文标点这些「锚点」）→ 二进制（前 16 KB 里 NUL 超过 1%）→ 合法 UTF-8（7 位、带 ESC 的认 ISO-2022-JP，带 `~{` 的认 HZ）→ XML 声明的 → chardetng 猜（喂前 1 MB）。
- **出错**：二进制、认不出（自己认的解出来替换符超过 1% 或含 NUL）、指定的名字不认识，三种；各引擎映射成自己的种类。指定的编码解不出的字照样交回，记着替换了几个。
- 模块再导出 `encoding_rs`，`declared` 交回的编码调用方用同一份。

## 9. 花钱（`spend`）

门槛、按服务分开、谁记账、账本放哪见根 `CLAUDE.md`「五」「花钱的规矩」。门槛只在本库改。

- **判断**：一个服务一本账（`Book`）。算不出（没有、负数、非有限）→ 要问，原因「算不出」；为零 → 不问；超过单次门槛 → 要问；这个服务最近 24 小时所有 App 已花的、连别的调用正占着的，加这一次超过日门槛 → 要问，带已花多少；账本在、但读不了 → 要问（`Why::NoLedger`，不当成没花过）。原因的 `Display` 是给人看的一句中文。
- **账本**：`Ledger` 是共用（默认）、指定的底或关掉。文件名里的引擎短名和服务名转小写，别的字换成 `-`。共用的底先看 `ENGINE_LEDGER_DIR`。一行一个记录（时间、App、服务、单位、数量、美元、是否估算），追加整行写（几个 App 同时写不写坏），读时跳过坏行（写了一半的、不是 UTF-8 的只丢那一行）；花了钱才记。
- **预占**：几个进程同时调同一个服务，各自按调用前的账本算会一起越过日门槛。所以 `Toolkit::run` 真去执行之前先 `Book::hold`：在账本旁边的 `<服务>-holds.jsonl` 记一笔正在路上的，调用结束（成没成都算）划掉，全划掉了就清空；占和划都在这份文件的锁里做。问过用户的只占；没问过的在锁里连别人占着的再判一次，这时才发现要问的报 `denied`、不执行，调用方重新 `prepare`（这回要确认）、问过再来；`Toolkit::call` 自己接着问。进程被杀没划掉的，15 分钟（`HOLD_FOR`）后不算。预占文件用不了（目录不可写）时照常放行。账本的格式没变：钉着旧版本的 App 照旧读写同一份账本，只是不占、也看不到别人占的。
- **长任务的预占**（1.7.0 第 9 期做；音频的长转写、流式会话要）：一笔预占能**续期**、能**按已结算的扣减**。续期和扣减都在锁里写两行：**先**用新编号记剩下的钱（报价减去已结算的，最低为零）、时间是现在，写成功了**再**把旧编号划掉，`Hold` 换成新编号；两行之间被杀，最多暂时多占一笔，15 分钟后自己失效。新编号而不是同一编号再写一行，是因为钉着旧版本的 App 读到同一编号的两行会重复算。续期写不进去（目录不可写、锁拿不到）时交回错误，工具就不再发新的付费请求。`held()` 读的时候也拿同一把锁。工具拿到预占的办法：`Toolkit::run` 给交给工具的 `Ctx` 带一个预占的把手（`renew()`、`settle(已花的美元)`），工具不碰账本文件；不经 `Toolkit` 的流式会话自己 `Book::hold` 拿 `Hold` 调同样两个方法。长任务每做完一片或每次轮询（至少每 5 分钟）续一次，所以 15 分钟的失效不变。跨调用的异步任务（百炼长文件）不靠预占：交任务成功就按报价记一笔估算的账（engine-audio `docs/design.md` §7）。`Ctx` 现在怎么建、加字段会不会破坏两家 App 的写法，第 9 期先查再定。
- **「算不出」**：规矩说算不出要问；`Toolkit` 里报价不是有限非负数时仍报 `internal`（那是工具写错了）。1.7.0 的计费工具都能报出上界（音频按时长，读不出时解码数一遍），这一版不补「报价未知」的路。
- **`Toolkit` 只判断不记账**：计费工具按「工具名下划线前的短名 + 报价的服务」找账本判断；要确认是「规矩要问」或「清单要问」，所以覆盖把确认改成 `never` 也放不宽。
- **运行中换服务**：发请求前按后备服务的报价和账本（连别人占着的）再判断一次，后备的这一笔自己不占。需要确认时停在前一个服务的结果，说明原因。用量记到实际花钱的服务。

## 10. 清理（feature `clean`，`engine-clean`）

三档清什么见根 `CLAUDE.md`「五」「清理」。开发用的工具，App 不开这个 feature。

- **只列不动**是默认：先出清单（每项路径、类别、删还是进废纸篓、占用），加 `--yes` 才照单动手；另列系统临时目录里 `engine-` 开头、超过一天没动的。进废纸篓的改名挪进 `~/.Trash`，名字带引擎目录、路径和时间。
- **档**：`--start`（`target/` 超过上限整份清，默认 3 GB，`ENGINE_TARGET_LIMIT_GB` 可改）、`--round`（`local/tmp/` 进废纸篓；`local/` 下的 `swift-cache`、`__pycache__`、`.pytest_cache`、`.build` 删）、`--release`（加：`local/runs/v<版本>/` 里有 tag 的进废纸篓；`target/` 里 `debug`、`tmp` 以外的删；`node_modules`、`web/node_modules`、`web/dist`、`samples/out`、`output/playwright`、`.playwright-cli` 删）、`--all`（`--release` 加整个 `target/`，不加档时就是它）。
- **安全**：`target/` 以外的每一项都要 `git check-ignore` 认是 Git 不收的；有程序从 `target/` 里跑着就不清；`local/runs/` 下不是版本号的、没发版的只写进备注。大小按占用的块算，硬链接只算一次。
- **命令行** `engine-clean [档] [--yes] [--quiet] [<目录>…]`，目录省略是当前目录。根上的 `scripts/clean.sh` 按需 `cargo install` 一份：engine-core 的版本和源码指纹没变就不重装。

## 11. 段落的稳定编号（`stable_id`）

engine-txt、engine-web 用。为什么这样定见 `docs/decisions.md`「段落的稳定编号」。

- **编号**：8 个字母和数字（Crockford base32 小写，40 位）。只看这一段自己的字。
- **统一字**：去掉所有空白（Rust 的 `char::is_whitespace`），全角 ASCII（U+FF01–U+FF5E）换成半角。换编码、换行、缩进、重新折行、全角半角不影响编号；大小写、简繁、引号样子算不同的字。
- **算法**：统一后的字的 UTF-8 字节 → FNV-1a 64 位 → MurmurHash3 的 `fmix64` → 取高 40 位，每 5 位一个字母，高位在前。
- **一份文件**：依次给每段编号，同一个编号第二次出现起加 `-2`、`-3`，一份文件之内不重。
- **不变量**：测试写死了几组字和编号（另用一份独立实现算过），改了规矩或算法测试就过不了，编号一旦给出去不能变。二十万段不同的字撞号不超过 2 对。

## 12. 起帮手进程（`process`）

引擎借系统程序做事（`textutil`、`osascript`、渲染器、App 起的 `engine`）都用这一份：喂标准输入、收标准输出和标准错误、轮询取消和时限。

```rust
let done = process::run(Command::new("/usr/bin/textutil").args([...]), &Run {
    input: Some(&bytes),              // 写进标准输入后关上
    cancel: Some(&cancel),
    limit: Some(Duration::from_secs(60)),
    grace: None,                      // Some(5 秒)：先 SIGTERM，过了还没退再杀
    ..Run::default()
})?;
```

- 标准输出、标准错误各一条线程读完，不会因为管道满了卡住。
- 停下（取消、超时、起不来）时把进程结束掉、等它退出（不留僵尸），已读到的输出一起交回（排错用）。各引擎映射成 `cancelled`、`timeout`。
- 起的进程自成一个进程组：停下时信号发给整组；正常退出后组里还留着的后台孙进程也结束掉，免得它们拿着管道让读输出一直等。收调用方起好的进程时不动它的组。
- **嵌套时管不全**：App 起的 `engine` 里再起的帮手在另一个组，`engine` 被强行杀掉时它们收不到信号，跑到自己结束或自己的时限。现在的帮手都有时限、不留后台进程，所以不另处理。
- 只用标准库；SIGTERM 借 `/bin/kill`（不引 libc）。非 Unix 上没有宽限，直接杀。

## 13. 借本机 Office 的槽位（`office`，只在 Mac）

算公式的值、出页图、更新目录页码这些引擎自己做不到的，借本机装着的 Excel、Word、PowerPoint、Keynote。只让 Office 打开**槽位目录里的副本**（为什么见 `docs/decisions.md`「借本机 Office」）。

```rust
let mut slot = office::Slot::take(office::App::Excel, &cancel)?;   // 排队拿槽位
let path = slot.put("xlsx", &bytes)?;                               // 放一份副本，名字唯一
slot.open(&path)?;                                                  // 交给 Excel 打开（不抢前台）
let out = slot.script(SCRIPT, &[slot.name(&path)], Duration::from_secs(60))?;  // 跑一段 AppleScript
let bytes = slot.read(&path)?;                                      // 读回 Excel 存过的
drop(slot);                                                         // 关掉打开过的、删副本、放开锁
```

- **目录**：`~/Library/Application Support/engine-office/<excel|word|powerpoint|keynote>/`（`ENGINE_OFFICE_DIR` 能换，测试用）。副本用完就删，包目录用 put_dir 复制，不跟符号链接；拿槽位时顺手删掉一小时前留下的。
- **上回留下的**：拿槽位时目录里还有 `engine-` 开头的副本（上回被杀掉、关不成），先让 Office 按路径认出还开着的这几份、按名字不保存关掉，都关成了才照上一条删一小时前留下的；认不出、关不成的留着，下次再试。目录里没有副本就不问 Office。
- **一次一个**：每个 Office 程序一把文件锁，所有调用方、所有进程共用。拿不到就等，边等边看取消；默认等 2 分钟报 `Busy`。
- **打开**：`open -g -b <bundle id> <副本>`，经系统的「打开文件」交给 Office、不抢前台。之后的 AppleScript 按唯一的文件名找这份文档，从不碰用户自己开着的文档：存、关都在一句话里直接按名字取，不先按序号认再按序号动手（中间有文稿关掉，序号会落到用户的上）。首次借用时以不启动软件的方式查运行状态；冷启动经 `open -g -b <bundle id> --args -NSAppSleepDisabled YES` 并等待脚本回应（60 秒），防止后台空闲后 App Nap 降优先级。PowerPoint、Keynote 记原运行状态，原来没跑且副本关完无文稿才退出（`saving ask`，这一瞬间用户新开的也不会被丢掉），等退出完成再放锁；Excel、Word 从不退出。
- **宏和外部链接**：打开前把 Office 的宏设置改成「强制禁用宏」，先把原值记在槽位目录里再改，用完改回再删记录；改回没成功时记录留着，下次拿槽位先照它改回去。Keynote 无宏设置，PowerPoint 读不出原值时记 by_ui。不更新外部链接。
- **不去取外面的东西**：Office 打开、导出时会自己去取文件里外链的图片、远程模板，不问（取了对方就知道文件被打开了）。`office::without_remote(关系部件的文字)` 把超链接、Excel 外部工作簿以外的外部关系改指一个不存在的本机路径（`NOWHERE`），没有要改的交 `None`；各引擎在交副本之前对每个 `*.rels` 用一遍，原件不动。目标按解码后的值判（`&#x68;ttp…` 这类写法照样认）；UTF-16 的关系部件用 `without_remote_bytes` 按原编码读、按原编码写回。图的位置是空框。旧的二进制格式（.doc、.xls、.ppt）和 .rtf 改不了，原样交。
- **带宏的副本**：引擎先去掉宏部件再交（为什么见 `docs/decisions.md`「借本机 Office」）。
- **时限和对话框**：每段脚本带时限。Office 停在对话框上（修复、密码、只读提示）时脚本会超时：只试一次不保存关掉这份，再报 `Stuck`（请用户到 Office 里关掉对话框再试）。
- **取消**：每段脚本之间、等锁时都看；脚本跑着时杀掉 `osascript`，PowerPoint、Keynote 先等输出大小稳定（最多 10 秒），再不保存关掉这份。交出去了、还没露面就取消的，从交出去算起等 12 秒，露面就关；没关成的名字留着，丢掉槽位时再关一次。
- **丢掉槽位时关副本**：每份文稿各自确认（原名和另存后的名字算一份）。关成了，或 Office 的文稿名单里已经没有它（脚本自己关过）就算完，不等；刚交出去还没露面、名单取不到的，几份一起重试到同一个 12 秒的截止时间，到点还没关成的留着名字和副本给下次恢复，不删。
- **出错**（`Display` 是一句中文）：`Unsupported`（不在 Mac）、`NotInstalled`、`Busy`、`Stuck`、`Cancelled`、`Script`、`Io`。各引擎映射成自己的种类。没装、不在 Mac 时照实说算不了，别的工具照常。
- **Office 自己写的文件**（导出 PDF、另存）：先在槽位里要一个新名字（PowerPoint、Keynote 用 reserve_empty 先建空文件，避免授予访问权限的对话框），让 Office 另存到那里，随槽位一起删；另存会把打开着的文档改名，记下新名字，出错时也按它关掉。读回来之前先看大小（`read_within`），超过调用方给的上限报错、不读进内存。
- **自动化权限**：第一次由某个程序去控制 Office 时系统会问一次；拒绝过的报 `Script`，建议里写到「系统设置 → 隐私与安全性 → 自动化」打开。
- **测试**：锁、时限、取消、清旧副本用一段 shell 脚本假装 `open`、`osascript` 自动测；真借 Excel 的在 engine-excel，标 `#[ignore]`，串行跑。

## 14. 工具开关和调用日志（`callers`，1.3.0）

站主在 Pith 设置的「引擎工具」页按调用方逐个开关工具；开关存在引擎自己的一份文件里，`engine` 每次照它挑工具。为什么这样分见根 `docs/decisions.md`「工具开关」。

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

固定八个，编号写进 context 的 `caller`、开关文件和日志：

| 编号 | 名字 | 是谁 |
| --- | --- | --- |
| `pith` | Pith | Pith 自己的 Agent |
| `pomelo` | Pomelo | 柚子 |
| `claude`、`chatgpt`、`gemini`、`agy`、`muse` | Claude、ChatGPT、Gemini、AGY、Muse | 外部 Agent，经 Pith 的 MCP 来，Pith 按客户端认是哪家后代调 |
| `other` | 其他 | 认不出的外部 Agent；终端里直接跑 `engine`、不交 context 的也算这里 |

- **怎么认**：context 写了 `caller` 就照它（不认得的编号报 `bad_args`）；没写时看 `app`：`Pith` 开头的算 `pith`，`Pomelo` 开头的算 `pomelo`（钉旧 tag 的 App 不交 `caller` 也认得出），别的、不交 context 的算 `other`。
- `app` 照旧只管记账的名字。Pith 替 Claude 代调时交 `app: "Pith"`、`caller: "claude"`：钱记在 Pith 名下，开关和日志算 Claude 的。
- 加一家外部 Agent 要发一版引擎（编号和 Pith 的 MCP 认家的词表对齐）。

### 14.2 默认值

每个调用方从「全开」起，照下表从上到下套，后面的盖前面的。表写在 `cli/`（只有它认得全部引擎），新工具照规则自动归位。「照现在给的」= 把 Pith `engines.rs`、Pomelo `enginekit.rs` 里写死的「给不给」原样换算过来，站主看到的行为不变。

| 调用方 | 规则（从上到下） | 换算自 |
| --- | --- | --- |
| `pith` | `web_tavily`、`web_crawl`、`web_map` 关 | 简报「开关默认值」：Tavily 那几个只给 Pomelo；新搜索、OpenAlex、本机取页给 Pith（1.5.0 起，站主 12-12、12-13 定） |
| `pomelo` | 改文件的（`writes = new_bytes`）全关 → Excel 的全开 → `word_edit`、`word_create`、`word_table`、`word_comment`、`word_revise`、`word_fill`、`word_image`、`word_update` 开 → `word_readback`、`web_search`、`web_paper`、`web_papers`、`web_citations`、`web_paper_pdf` 关 | `carded`、`WORD_WRITES`；`word_readback` 只给 Pith 的报告用（站主 2026-12-14 定）；新搜索、OpenAlex Pomelo 默认不用、用 `web_tavily`（站主 2026-12-12 定） |
| 外部五家和 `other` | 花钱的全关 → `web_fetch` 开 | 简报「开关默认值」：花钱的默认不给、可按家授权；`web_fetch` 默认在本机取、不花钱，只有调用方交了付费取页的密钥（Tavily、Parallel、DeepSeek）、写了别的 `via` 才花 |

> **代调方的密钥隔离**：替外部 Agent 代调时（如 Pith MCP），应按**本次调用的具体工具**决定交不交付费密钥，不要把整组付费密钥无差别塞进 `context.keys`。例如站主只给某家外部 Agent 开了 `web_search` 而没授权付费取页时，调用默认开着的 `web_fetch` 不应传入 `parallel`/`deepseek`/`tavily` 密钥（或把 `via` 收紧为 `local`），免得借 `web_fetch` 触发付费取页。

照当前清单算出来默认关掉的工具：

| 调用方 | 默认关掉的 |
| --- | --- |
| Pith | `web_tavily`、`web_crawl`、`web_map` |
| Pomelo | `pdf_edit`、`pdf_redact`、`pdf_searchable`、`pdf_compose_images`、`pdf_assemble`、`pdf_split`、`txt_edit`、`word_format`、`word_style`、`word_math_edit`、`word_clean`、`word_compare`、`word_note`、`word_ref`、`word_readback`、`web_search`、`web_paper`、`web_papers`、`web_citations`、`web_paper_pdf`、`ppt_template_info`、`ppt_create`、`ppt_edit`、`ppt_object`、`ppt_chart`、`ppt_pages`、`ppt_readback`、`image_prep`、`image_render_svg` |
| 外部五家、其他 | `pdf_mathpix`、`web_search`、`web_tavily`、`web_crawl`、`web_map`、`web_paper`、`web_papers`、`web_citations`、`web_paper_pdf` |

`image_ocr`、`image_find` 为本机只读工具，所有调用方默认开启。

App 自己「在哪给、怎么确认」的规矩不进开关，照旧在 App 里再叠一层，两边都允许才给：Pith 改文件的只在项目主对话、花钱的只在正式版且过月上限、看不了图的模型不给出页图的；Pomelo 插件库按技能组开关、花钱的看有没有钥匙串里的 Key、借本机 Office 的只在正式版。

### 14.3 开关文件

`<底>/engine/callers.json`（底见 §14.5）。只存站主改过、和默认值不一样的格子：

```json
{ "version": 1, "callers": { "pomelo": { "word_compare": true }, "claude": { "pdf_mathpix": true, "word_edit": false } } }
```

- 某格改回和默认一样就从文件里删掉；「恢复默认」= 删掉那个调用方（或全部）。没有文件 = 全用默认值。
- 这样存而不是存整份 `Overrides`：以后加的工具照默认值归位（比如 1.5.0 的新 `web_search` 对 Pomelo 默认关），不会因为文件里没写就成了开着；`Overrides` 也写不出「打开默认关着的」。
- 已改名工具的开关读入时迁移到新名（新名已有设置则优先），下一次写开关时存新名；旧名调用提示已改名，日志、用量里的旧名原样留着。改名表在 `tool::RENAMED`。
- 文件里有这版没有的工具名（别的平台、以后删掉的）照留、不用；版本号认不得、JSON 坏了：照默认值，`engine callers` 报一句「开关文件读不了，现在用的是默认值」，写的时候整份重写。
- 只有 `engine callers` 写它：先写临时文件再改名，几个进程同时读不会读到半截。
- **只能关、不能放宽**：开关只管给不给。花钱的门槛、确认方式只在 `spend` 和清单里；密钥只从 App 交的 context 来，打开外部 Agent 的花钱工具 = 允许 Pith 拿自己的 context 代调，引擎不存密钥。

### 14.4 怎么套上

- `command::run` 照 context 认出调用方，先照原来的办法造工具包（App 的覆盖照旧，§3），再读开关、算出这个调用方关掉的名单，在命令这一层藏起来、拒掉。不并进覆盖：App 交的覆盖碰到被关的工具也不会把整份清单弄坏。App 交的覆盖只能再关，不能把开关关掉的打开。
- `list`、`tools`、`describe` 看不到关掉的；`call` 调关掉的交回新的通用错误种类 **`disabled`**：「站主在设置里关掉了这个工具。」，建议「别换别的工具或办法去做同一件事；要用就告诉站主，请他在 Pith 设置 › 引擎工具里打开。」，不能重试，退出码 1（和别的工具出错一样，App 照常交给模型）。App 自己在 context 里关掉的照旧当不认得的工具。
- 只有 `engine` 程序套开关、记日志；`run_kit`（各引擎的命令行测试、示范引擎）和 App 直接链进去的 Rust 库不套、不记。

### 14.5 底：账本、开关、日志放一起

三样东西放在同一个底下，跟着同一个设置走：

| context 的 `ledger` | 账本 | 开关 | 调用日志 |
| --- | --- | --- | --- |
| 不写（共用） | `<底>/engine-<短名>/` | `<底>/engine/callers.json` | `<底>/engine/calls/` |
| 一个文件夹 | 在那个文件夹下，同上 | 同上 | 同上 |
| `"off"` | 不记 | 只用默认值，`engine callers set` 拒绝 | 不记 |

共用的底照旧：`$ENGINE_LEDGER_DIR`，否则 `~/Library/Application Support`。`check.sh` 已经把它指到临时目录，测试碰不到站主的开关和日志。开发版的 App 交 `"off"`（开关用默认值）或自己的开发目录（开关页在开发版里能试）。

### 14.6 调用日志

`engine call` 每次（不管成没成）在 `<底>/engine/calls/<UTC 日期>.jsonl` 追加一行：

```json
{"t":"2026-12-13T08:01:02Z","caller":"pomelo","app":"Pomelo","tool":"pdf_read","outcome":"ok","ms":312,"usd":0}
```

- `outcome`：`ok`；`quote`（只交回报价、等问用户）；`disabled`；别的是出错的种类（`file`、`bad_args`……）。不认得的工具名不记。`usd` 是这次的用量（失败也照实），没花钱是 0。
- 参数、结果、文件名、路径都不记。
- 整行追加写（几个进程同时写不坏），读时跳过坏行；写不进去不影响这次调用。
- 留 32 天：写某天第一行时删掉 32 天以前的文件（页上要 30 天的次数）。
- 次数从这里读；钱照旧以账本为准（页头每个服务的 24 小时合计读账本，所有 App 合计），日志里的 `usd` 只用来按调用方、按工具分。

### 14.7 `engine callers`、`engine usage`

都可以带 `--context`（只用它的 `ledger` 定底）；`--json` 给 App，不带印一张给人看的表。

| 命令 | 做什么 |
| --- | --- |
| `engine callers` | 八个调用方（编号、名字、是 App 还是外部 Agent）和全部工具（不管关没关）：名字、所属引擎、中文短名、只看还是改、费用、联不联网，每个调用方一格 `{on, default}` |
| `engine callers set <调用方> <目标> on\|off` | 改一格或一组。目标是工具名、引擎短名（`pdf`，整组）或 `all`。交回改过以后的全部（同 `engine callers`） |
| `engine callers reset [<调用方>]` | 恢复默认：一个调用方，或不写就全部。交回同上 |
| `engine usage` | 每个工具、每个调用方最近 24 小时和 30 天的次数、出错次数、花费（从日志）；每个花钱的服务最近 24 小时所有 App 合计花了多少、单次和 24 小时的门槛（从账本） |

- 退出码：0 成功；2 调用方、目标、`on|off` 写错，或底是 `"off"` 时要改。
- `engine callers` 只给 App 用（Pith 的设置页）。开关是站主的偏好，不是安全边界：终端里的 Agent 也跑得动这条命令，所以清单说明、`disabled` 的建议、`skills/` 都写明别碰（为什么不做成锁见根 `docs/decisions.md`「工具开关」）。
