# engine-core 设计稿

依据引擎开发准则（`CLAUDE.md`「一」）。本库只给格式和骨架，具体工具在各引擎里。1.2.0 第 1 期改的：§1.1、§1.2、§4.3、§4.4、§5.1 的正则、§12、§13。v0.2.0 的接口就是本文；各引擎升级要改什么见 `CHANGELOG.md`。

```text
engine_core
├── tool       工具清单 ToolSpec（读 tools/*.json）、自检 check_all、参数校验和默认值
├── call       Toolkit（prepare / run / call / check_examples）、Ctx、Output、ToolError、Quote、Usage
├── overrides  App 按工具名覆盖；导出成 Anthropic、OpenAI 的工具格式
├── command    `engine` 命令的骨架、调用方交的 Context（1.2.0 起旧的单引擎骨架 `cli` 去掉）
├── runtime    App 这一头：找到 `engine`、读清单、调用
├── process    起帮手进程、喂输入、收输出、轮询取消和时限（1.2.0，§12）
├── office     借本机 Excel、Word 的槽位（1.2.0，只在 Mac，§13）
├── find       normalize、Query、Finder、Hit<L>、Found<L>
├── cancel     Cancel、Cancelled（根上也导出）
├── encoding   feature `encoding`：decode、Decoded、Encoding、DetectedBy、Newline、DecodeError、declared（v0.3.0）
├── spend      花钱的规矩和共用账本（v0.4.0，§9）；clean 是 feature `clean`（§10）
└── stable_id  段落的稳定编号：normalized、of、assign（v0.5.0，§11）
```

引用：`engine-core = { git = "https://github.com/elenskye/agent-engine", tag = "v<版本>" }`（Cargo 在仓库里按包名找）。示范引擎 `examples/demo`（四个工具：免费、本机、查找、计费）把全流程走一遍，接新引擎照它抄。

## 1. 工具清单

一个工具一份 JSON，放在引擎的 `tools/<名字>.json`，是唯一的定义：Rust 用 `include_str!` 编进去，App、命令行、TS 都读它。例子见 `examples/demo/tools/demo_find.json`。

| 字段 | 规矩 |
| --- | --- |
| `name` | `<引擎短名>_<动作>`：小写字母开头，小写字母、数字，下划线分隔，最多 64 字符，全家不重名 |
| `title` | 给人看的中文短名 |
| `description` | 给模型看的**短说明**（1.2.0）：一两句，能做什么、什么时候用、去哪个别的工具。不超过 150 字。默认中文，App 可覆盖 |
| `details` | 可选，**长说明的其余部分**：做不到什么、找不到时怎么办、容易用错的地方（§1.1） |
| `params` | JSON Schema 子集，最外层 `object`。类型：`object`、`string`、`integer`、`number`、`boolean`、`array`、`null`；关键字：`properties`、`items`、`enum`、`required`、`default`、`minimum`、`maximum`、`maxItems`、`description`（一句，不超过 60 字）、`details`（可选，这个参数的细节，§1.1） |
| `result` | 交回什么，一两句 |
| `result_schema` | 必填，同一个子集，描述 `Output.data` |
| `errors` | 本工具特有的错误种类：`kind`、`message`（一句中文）、`hint`（给模型的下一步）、`retry`。通用种类（§2）不用列，也不能重名 |
| `cost` | `free`；`local`（可写 `typical_ms`）；`metered`（`service`、`unit`、`usd_per_unit`） |
| `confirm` | `never`；`always`；`above_usd`（超过多少美元才问） |
| `effects` | `network`；`writes`：`none`（只看）或 `new_bytes`（改：交回用户某份文件的新版本、或新建一份文件，从不改原文件）。只是顺带交回的附件（页图、太长的全文、下载到的原件）不算改（§1.2） |
| `note` | 可选。`cost`、`effects` 按最坏情况写，随参数变的在这里说清 |
| `examples` | 参数 + 期望：`contains`（`text` 里有）、`data`（顶层字段的值）、`error`（种类）。`check_examples` 逐个跑 |

**自检** `check_all(清单, 实现名)`（`Toolkit::new` 会调）：名字合法、不重名；每个工具都有实现、每个实现都有清单；Schema 在子集内，默认值、枚举值符合自己的约束；错误种类不和通用种类冲突；每个例子有可核对的期望，非 `bad_args` 例子的参数能过校验。`<短名>_find` 另查问法和答法一致：必填 `query`（string）、`max_hits`（integer，默认 20）、`context`（integer，默认 40）；结果必填 `hits`（array）、`total`（integer）、`truncated`（boolean）。

### 1.1 短说明和长说明（1.2.0）

两家 App 每次请求都带上全部工具的说明，占大头的是参数里的说明。所以清单写两层：`description` 是短的，一定发；`details` 是其余的细节，只在要长版时拼上。

- **长版**（`ToolSpec::full()`）：工具的 `description` 后空一行接 `details`；参数的 `description` 后接一个空格和 `details`。**短版**（`ToolSpec::brief()`）：去掉所有 `details`。两种交出去的都没有 `details` 这一项，和 1.1 的清单同一个格式（旧版 App 照样读得懂）。
- **谁拿哪份**：`engine tools` 默认交短版（App 启动时读的就是它，站主 2026-12-06 定），`engine tools --full` 交长版；`engine describe <工具>` 交长版（给终端里的 Agent 看细节）。Rust 里 `Toolkit::manifest()` 是带 `details` 的原样，`manifest_for(Detail::Brief | Detail::Full)` 交拼好的；`to_anthropic`、`to_openai` 照交进来的导出。`runtime::Engine::manifest` 读短版，`manifest_full` 读长版。
- **怎么写**：短说明只写「能做什么、什么时候用、和哪个工具分工」，不写例外和细节；出错时的 `hint` 要能把模型带回正路（短版里看不到的规矩，靠出错时说清）。参数的 `description` 一句话说清是什么、怎么写；枚举、默认值、上限由 Schema 本身表达，不在字里重复。
- **覆盖**：App 覆盖了 `description` 就用它那句、不再拼 `details`（App 写的就是全部）。
- **自检**：工具的 `description` 不超过 150 字、参数的不超过 60 字（按字符数）；`details` 不能是空字符串。测试里另算一遍全家短版和长版的总字数，短版不超过长版的 45%。

### 1.2 只看和改（1.2.0）

`effects.writes` 按「这个工具会不会交回用户某份文件的新版本或新文件」标，App 按它决定给不给、调之前要不要拿项目的笔：

- 一个工具要么只看，要么改；不在一个工具里按参数混着来。1.1 里混着的 `excel_chart`（只给 `file` 是列出）拆开：列出并进 `excel_outline`，`excel_chart` 只管建、改、删。
- `check_only` 是改的工具的预览，工具仍标 `new_bytes`。
- 只是顺带交回的附件不算改：`web_fetch` 带回下载到的原件、`pdf_render` 的页图、太长的全文都标 `none`。
- `engine list` 每行注明「只看」或「改」，花钱的另注「要调用方给密钥」。

**参数校验**按 `properties` 递归，只给缺的字段补默认值；清单外的字段原样保留；显式的 `null` 照字段类型校验；`2.0` 这样的整数值转成 `2`。

## 2. 调用

```rust
let toolkit = Toolkit::new(state, manifest, [
    ("demo_read", Handler::new(read)),                  // 免费、本机
    ("demo_meter", Handler::metered(meter, count)),     // 计费：count 本地数单位
])?.with_overrides(&app_overrides)?;

toolkit.call(name, &args, &ctx)?;                       // 一次调完，要确认就问 ctx.approve
let p = toolkit.prepare(name, &args, &ctx)?;            // 或者分两步：先报价
if p.needs_confirm() { /* App 弹确认，拿 p.quote() */ }
toolkit.run(p, &ctx)?;                                  // 用户同意后执行同一份报价
```

- **`Ctx`**（每次调用会变的）：`cancel`、`keys`（`get(名字) -> Option<Zeroizing<String>>`）、`files`（`read(路径) -> 字节`；`local_path(路径)` 默认 `None`，要交给系统程序的先问它，App 在这里管权限，不许读就报 `file`）、`approve`（`ask(工具, 报价) -> bool`）、`prices`（App 改过的单价）、`progress`。User-Agent、代理这类每次都一样的设置放各引擎 `Toolkit` 的状态里，不进 `Ctx`。
- **`prepare`**：查取消 → 按生效的清单校验参数、补默认值（不合格报 `bad_args`）→ 计费工具调本地 `count` 数单位，单价取 `Prices` 里同服务同单位的，否则用清单的 → 定要不要确认：先照花钱的规矩（§9，按 `Toolkit` 的账本），要问就问；再照清单（或 App 的覆盖）：报价为零不问，`always` 每次问（免费工具问时报价为 `None`），`above_usd` 超过才问——清单只能比规矩更严。交回 `Prepared`（工具名、补过默认值的参数、报价、要不要确认、规矩为什么要问；字段只读）。
- **`run`**：要确认的（`needs_confirm`）没 `approve()` 就报 `denied`、不执行（v0.4.0 起：不同意就一个请求都不发，由引擎保证）→ 查取消 → 执行 → 按 `result_schema` 校验 `data`，不合格报 `internal` 并保留用量。App 先弹自己的卡片的：用户同意后 `prepared.approve()` 再 `run`；`call` 问过 `ctx.approve` 会自己 `approve`。
- **错误** `ToolError { kind, message, hint, retry, usage }`。通用种类：`bad_args`、`denied`、`cancelled`、`unsupported`、`file`、`too_large`、`network`、`timeout`、`rate_limited`、`auth`、`quota`、`service`、`internal`，各带默认的说明、建议和能否重试。实现只交种类时用 `ToolError::of(种类)`，经 Toolkit 交出时照这个工具清单的 `errors`（或通用种类）补齐——说明只写在清单里一处；要具体的说明就用 `ToolError::new`。清单和通用种类里都没有的种类按 `internal` 的说明补。消息不带密钥、路径和服务原文。
- **用量** `Usage { service, unit, units, usd, estimated }`：花了钱就填。成功随 `Output.usage`，失败随 `ToolError::with_usage`；请求发出后失败按估算记。`Quote::usage(estimated)` 照报价生成。
- **结果** `Output { text, data, attachments, usage, next }`：`text` 是给模型的 Markdown（位置写清）；`data` 给 App 和界面；附件是 `Attachment { filename, mime_type, content }`，内容为 `Bytes` 或 `TempFile`（所有权随结果转移，释放即删）；`next` 是没交完时接着取的参数。

## 3. 覆盖和导出

```rust
pub type Overrides = BTreeMap<String, Override>;   // 按工具名
pub struct Override { description, defaults, limits, confirm, disabled }
```

`Toolkit::with_overrides` 应用后，清单、导出、调用用的是同一份。`limits` 按顶层参数名和关键字写，如 `{"max_hits":{"maximum":50}}`，只能收紧（提高 `minimum`、降低 `maximum` / `maxItems`、新增这几项）。拼错工具或参数名、放宽、默认值越界，整份拒绝。覆盖后只保留参数效果不变的例子。

`to_anthropic(manifest)` → `{name, description, input_schema}`；`to_openai(manifest)` → Chat Completions 的 `{type: "function", function: {name, description, parameters}}`。

## 4. 命令行

### 4.1 `engine` 命令（`command`，1.0.0）

仓库根的 `cli/`（包 `engine-cli`，程序名 `engine`）把各引擎的工具包放在一起；骨架在 `command::run(程序, 参数, 标准输入, 标准输出, 标准错误, 取消)`，`cli/` 只管照 context 造工具包（`Program::kits`）、收到 Ctrl-C / SIGTERM 时取消、`engine skills`。几个工具包各有各的状态类型，经 `call::Kit`（对象安全的 `manifest`、`prepare`、`run`）放在一起，按工具名找。装法：仓库根 `./scripts/install.sh`，装到 `~/.local/bin/engine`。

| 命令 | 做什么 |
| --- | --- |
| `engine version` | `engine 1.0.0`；加 `--json` 带编进去的能力（`pdf`、`pdfium`、`render`） |
| `engine list` | 一行一个工具：名字、短名、「只看」或「改」，花钱的注明「要调用方给密钥」（给 Agent 看） |
| `engine tools` | 全部清单（JSON）：`{name, version, features, tools}`，每个工具是整份清单另加 `engine`（短名）；覆盖过的照覆盖后的（App 启动时读一次）。默认短版，`--full` 长版（§1.1） |
| `engine describe <工具>` | 一个工具的整份清单（长版） |
| `engine call <工具> '<JSON>'` | 调用；参数也可以写 `@文件`。默认打印给人和 Agent 看的文字（见下），`--json` 打印 `{text, data, usage, next}`，有附件加 `attachments`（路径、类型），全文落了文件加 `text_file` |
| `engine skills <文件夹>` | 把给 Agent 的说明写进 `<文件夹>/.claude/skills/engine-<引擎>/SKILL.md`（`.claude/skills` 是链接就写进链到的地方），只动这几个文件夹 |

`call` 的选项：`--yes`（同意执行：要问的不加就只报价、退出码 3）；`--out <文件夹>`（附件放哪；文件夹里已有同名的不覆盖，这一次的名字后面加 `-2`、`-3`；不给就是新建的 `engine-cli-` 临时文件夹，`engine-clean` 过一天清）；`--json`；`--context <文件>` 或 `--context -`（从标准输入读）；`--progress`（进度一行一个 JSON 写到标准错误：`{"progress":{completed,total,message}}`）；`--max-inline <字数>`（文字模式默认 25000：Claude Code 的命令输出过 3 万字会截掉；超过的全文写成附件 `<工具>-全文.md`，只印开头）。

文字模式：先印 `text`；没读完时一行「接着取（<工具> 的 next）：{…}」；每个附件一行「附件：路径（类型）」；花了钱一行用量。报价印「<工具> 要先问用户：<为什么>报价 $…。用户同意了再加 --yes 调一次。」；出错印「出错（种类）：说明」和「建议：…」。

退出码：0 成功；1 工具出错；2 参数、命令或 context 不对；3 要先问用户。第一下 Ctrl-C / SIGTERM 取消（工具在下一个检查点停、交回 `cancelled`），第二下直接退出（130）。不起常驻进程。

**context**（`command::Context`，都可以不写；多出的字段报错）：

| 字段 | 是什么 | 不写时 |
| --- | --- | --- |
| `app` | 记进账本的名字（Pith、Pomelo） | 「命令行」 |
| `keys` | 密钥：`tavily`、`mathpix_app_id`、`mathpix_app_key`、`pdf_password:<文件>` 等（各引擎 `docs/toolkit.md`） | 没有密钥：花钱的工具报 `auth` |
| `read` | 允许读的文件和文件夹（绝对路径）；按真实路径比，`..`、链接绕不出去 | 任何本机路径 |
| `out` | 附件放哪（`--out` 优先） | 临时文件夹 |
| `ledger` | 花钱的账本：`"off"`，或账本的底（文件夹） | 所有 App 共用的那份（`ENGINE_LEDGER_DIR` 照旧能换） |
| `prices` | App 改过的单价：`{"Mathpix":{"page":0.005}}` | 清单里的 |
| `overrides` | 清单的覆盖（§3），按工具名；名字不认得报错 | 不覆盖 |
| `web` | 网页引擎的设置：`seen_urls`（对话里出现过的网址，只取这些）、`article`（`web_fetch` 另带整篇正文和原件）、`cache`（`false` 关掉跨调用的磁盘缓存，1.2.0，engine-web `docs/design.md` §11） | 不查网址、不带、缓存开着 |

**密钥只从 context 来，不读环境变量**：外面的 Agent（Claude Code 这类）不交 context，就只能用不花钱的工具；App 从标准输入交，密钥不进命令行参数、不落文件，读完清零。

### 4.2 App 怎么调（`runtime`）

App 不把引擎编进去给模型用，而是起装好的 `engine`（`engine_core::runtime`，两个 App 共用这一份）：

- `Engine::find()`：`ENGINE_BIN`，再 `~/.local/bin/engine`，再 `PATH`。`version()` 看版本和能力，`at_least(版本, 最低)` 比版本。
- `Context.read` 总是交过去：空着就是一份文件都不让读（命令那一头不写 `read` 才是不限，那是给终端里的 Agent 的）。
- `manifest(&Context)`：`engine tools --context -`，清单里每个工具带它属于哪个引擎（`RemoteSpec.engine`）。装着的 `engine` 比 App 编进来的 `core` 新、某个工具多了这边不认识的项：只跳过那个工具，名字记在 `Manifest.skipped`。问版本、读清单 15 秒没回应就结束它、交回 `Err`。App 用 `overrides::apply` 在自己这边套上覆盖，调用时把同一份覆盖放进 context。
- `call(工具, 参数, &Context, &Options)`：参数写进临时文件交 `@文件`，context 从标准输入交（密钥不进命令行）；每次调用一个自己的附件文件夹，结果 `Done` 丢掉时一起删。退出码 3 → `Called::Quote`（问过用户再 `Options.yes`），工具报错 → `Called::Failed`，起不来、输出读不懂 → `Err`。`Options.cancelled` 返回 true（或过了 `Options.timeout`）时先 SIGTERM，5 秒还没退就杀掉；叫停以后没交回结果的算 `Called::Failed`（`cancelled`）。

### 4.3 context 只有一份格式（1.2.0）

1.1 里有两份 `Context`：命令那一头的（`command::Context`，读）和 App 这一头的（`runtime::Context`，写），字段靠测试对齐。1.2.0 起格式只写一份：

- `command::Context` 是唯一的格式（`Serialize` + `Deserialize`，多出的字段报错），`read` 是 `Option`：不写是不限（终端里的 Agent）。
- `runtime::Context` 留着给 App 用（名字、字段不变，Pith、Pomelo 不用改），`read` 照旧是 `Vec`、总是交过去；交给 `engine` 前换成 `command::Context`（`From`），不再自己写一份序列化。

### 4.4 单个工具包的旧骨架去掉（1.2.0）

1.0 以前每个引擎有自己的命令行，骨架是 `cli::run` / `run_with`（输出 JSON）。`engine` 命令早就换成了 `command`，1.2.0 起 `cli` 去掉：示范引擎和各引擎的命令行测试改走 `command::run`（造一个只装这一个工具包的 `Program`）；测试用的本机宿主 `LocalHost`（本机文件、环境变量里的密钥、`yes`）挪到 `call::LocalHost`，注明只给测试和示范用；`write_attachments` 并进 `command`。

## 5. find

### 5.1 问

`Query { text, max_hits, context }`，默认 20 处、前后各 40 字（`DEFAULT_MAX_HITS`、`DEFAULT_CONTEXT`）。JSON 里 `text` 叫 `query`，和 `<短名>_find` 的参数同名，引擎可以把参数直接反序列化成 `Query`（其他参数忽略）。范围（哪几页、哪张表）由各引擎在自己的参数里加。

**按正则找**（1.2.0，feature `regex`）：`Query.regex = true` 时 `text` 是一条正则（Rust `regex` 的写法），直接在**原文**上找，不归一化、不按词退；大小写照写的算（要不分就写 `(?i)`），`.` 不跨行，空的匹配跳过。命中的 `how` 是 `regex`。正则编译后超过 1 MB、写错了都报 `bad_args`，建议里说哪里不对。先给 txt 用（`txt_find` 的 `regex` 参数），别的引擎要用时开这个 feature。

### 5.2 归一化

比的是归一化后的文字，交回的是原样的文字。`normalize(text) -> Normalized { text, map }`：`map` 按归一化后的每个字给出原文的 UTF-8 字节区间；`original_range(归一化区间)` 换回原文区间，中间被去掉的字（断词符、换行）也包在里面。查询和原文走同一套。

| 项 | 做法 | 例 |
| --- | --- | --- |
| 连字、全角半角、兼容字符 | NFKC | `ﬀ` → `ff`，`１２３` → `123`，康熙部首 → 常用字 |
| 看不见的字符 | 软连字符、零宽字符、BOM 等（Unicode Default_Ignorable）去掉 | `arti\u{ad}cle` → `article` |
| 英文的横线和断词 | 拉丁字母之间的连字符、横线去掉，中间可有一次换行；后面只有空格、没有换行的不拼（`all\u{ad} the`、`pre- and post-`） | `infor-\nmation` → `information`；`self-\nattention`、`self-attention` → `selfattention` |
| 中日文旁的空白 | 汉字、假名、全角或中文标点任一侧的空白去掉 | `认\n知` → `认知`；`模型，\n认知` → `模型,认知`；`使用 Python` → `使用python` |
| 其余空白 | 连续空白收成一个空格，去掉首尾 | |
| 简繁 | 逐字按 OpenCC 表折到稳定的简体 | `認知` ↔ `认知` |
| 大小写 | 小写 | `Theory` ↔ `theory` |
| 引号、横线 | 弯引号 → 直引号；其余横线、减号 → `-` | `“a”` ↔ `"a"`，`1–5` ↔ `1-5` |
| 重音 | 只去拉丁字母的重音 | `é` ↔ `e` |

不做容错的近似匹配。全角字母、数字之间的空格照旧保留。

### 5.3 找

```rust
let query: Query = serde_json::from_value(args.clone())?;
let mut finder = Finder::new(&query);
for unit in units {                    // PDF 一页、Word 一段、Excel 一格……
    ctx.cancel.check()?;
    finder.scan(&unit.text, unit.source, |range| locate(&unit, range));  // range：单元原文里的字节区间
}
let found: Found<Loc> = finder.finish();   // serde_json::to_value(&found) 就是 find 工具的 data
```

- **先整句**：归一化文字里的子串（不要求词边界，和阅读器的查找一样），不重叠，按单元和原文顺序计数；连字展开后指向同一原文的只算一处。
- **整句两头的横线**（v0.5.1）：查询开头或结尾是横线、紧挨着拉丁字母时（`-MM`、`self-`），原文里夹在两个字母中间的横线已被去掉，所以整句不带这头的横线去比，比上了再看原文那一侧（隔着空白、软连字符也算）是不是横线：是就连横线一起交回，不是就不算（`-mm` 不中 `comma`）。
- **所有单元都没有整句命中时按词找**：查询按空白和标点切词（`self-attention` 归一化后是一个词）。英文和数字按整词，汉字可以是子串；重复的词要有对应次数的不重叠出现。一个单元里所有词都在，才算找到：取覆盖它们的最短原文范围（按原文字数，一样长取靠前的），其中每个词各算一处，按原文顺序交回。
- `Hit<L> { location, before, matched, after, how, source }`：`matched` 是原文原样（`text[range]`），前后文按原文的字截取，不切断字；`how` 是 `phrase` / `words` / `regex`；`source` 是 `text` / `ocr`。
- `Found<L> { hits, total, truncated }`：`total` 是所选方式的全部命中数，`hits` 最多 `max_hits` 处，超过时 `truncated` 为真；`max_hits = 0` 只计数；空查询没有命中。
- 位置类型 `L` 由引擎定，要能序列化；`text` 里给模型的写法也由引擎定（如「第 4 页（印 iv）」）。按词的命中，同一单元的几处是挨着的，引擎可以按单元合并着写。

## 6. 取消

`Cancel`：`Arc<AtomicBool>`，可克隆、跨线程；`cancel()`、`is_cancelled()`、`check() -> Result<(), Cancelled>`。`ToolError` 实现了 `From<Cancelled>`。各引擎逐单元检查，engine-pdf、engine-txt 再导出它，对外名字不变。

## 7. 依赖、平台、验收

- 纯 Rust，macOS、Linux 都要编译和测试（`cargo check --target aarch64-unknown-linux-gnu --all-targets`）。不引 HTTP、异步运行时、Mac 框架。依赖见 `THIRD_PARTY.md`，简繁表见 `decisions/0006`。
- 自动测：清单自检、参数、覆盖、导出、调用流程（`tests/`）；demo 的例子和命令行（`examples/demo/tests.rs`，`run_with` 比对 JSON）；归一化正反例和映射；find 的整句、按词、简繁、断词、中文换行、全角，含 engine-pdf 样本和真实论文的短片段（`tests/fixtures/find/`）。
- 真实文件批量核对（不进 Git）：用 engine-pdf 取 38 份真实论文和杂志、8 页扫描件（OCR）的每页文字，从原文随机截片段，按原样和「模型照着打」的写法去找，看能否在原处整句命中。结果记在 `HANDOFF.md`。

## 8. 文字编码（feature `encoding`，v0.3.0）

engine-txt 的 txt、Markdown、字幕和 engine-excel 的 CSV 都要从字节认编码，一份放在这里（`decisions/0008`）。要用的引擎开 `features = ["encoding"]`，不用的不带 `encoding_rs`、`chardetng`。

```rust
use engine_core::encoding::{decode, Decoded, DecodeError};

let d: Decoded = decode(&bytes, None)?;        // 或 Some("gbk")：WHATWG 的编码名，另认 HZ-GB-2312
d.text;                                        // 统一成 \n、去掉开头的 BOM，别的一个字不改
d.encoding;                                    // Encoding { name, by: DetectedBy, bom, replaced }；.label() 给人看
d.newline;                                     // Option<Newline>：原文用的换行
engine_core::encoding::declared(&bytes);       // XML 开头、HTML meta 声明的编码（EPUB 正文用）
```

- **顺序**：指定 → BOM → 没有 BOM 的 UTF-16（看换行、空格、英文、常见中文标点这些「锚点」）→ 二进制（前 16 KB 里 NUL 超过 1%）→ 合法 UTF-8（7 位、带 ESC 的认 ISO-2022-JP，带 `~{` 的认 HZ）→ XML 声明的 → chardetng 猜（喂前 1 MB）。
- **出错**：`DecodeError::NotText`（二进制）、`UnknownEncoding`（自己认的解出来替换符超过 1% 或含 NUL）、`BadEncodingName`（指定的名字不认识）。指定的编码解不出的字照样交回，`replaced` 记着几个。各引擎映射成自己的错误种类。
- `Encoding`、`DetectedBy`、`Newline` 的 JSON 和 engine-txt v0.2 的一样（engine-txt 改成再导出这几个类型）。
- 测试：各种编码、没有 BOM 的 UTF-16 两种字节序、GBK / Big5 / Windows-1252 / Shift_JIS 不被当成 UTF-16、二进制、XML 声明、ISO-2022-JP、HZ、换行、给人看的写法（`src/encoding.rs`）；engine-txt 的编码测试照样过。

## 9. 花钱的规矩（`spend`，v0.4.0）

站主 2026-11-28 定（引擎家族当时的决定），所有引擎、所有 App 一样。从 engine-pdf v0.8 的 `mathpix/spend.rs` 搬来、按服务分开。

- **门槛**：`ASK_ABOVE_USD`（$0.5）、`DAY_LIMIT_USD`（$5）、`WINDOW`（往回滚动 24 小时）。`Book::approval(usd)`：算不出（`None`、负数、非有限）→ `Why::UnknownCost`；为零 → 不问；超过单次 → `Why::Over`；这个服务最近 24 小时所有 App 已花的加上这一次超过 $5 → `Why::Day { spent, usd }`。`Why` 的 `Display` 是给人看的一句中文。
- **账本**：`Ledger`（`Shared` 默认、`At(底)`、`Off`）定放在哪；`ledger.book(引擎短名, 服务)` 交回一个服务的 `Book`，文件 `<底>/engine-<引擎>/<服务>-ledger.jsonl`（名字转小写，别的字换成 `-`）。`Shared` 的底是 `$ENGINE_LEDGER_DIR`，否则 `~/Library/Application Support`。一行一个 `Entry { at, app, service, unit, units, usd, estimated }`，追加整行写（几个 App 同时写不写坏），读时跳过坏行。`record_usage(app, &Usage)` 花了钱才记。`entries(起点)` 给 App 报告用。
- **谁记**：引擎的服务客户端在真花了钱的那一刻记（Mathpix 拿到任务编号、Tavily 回了 200），模拟的服务不记。`Toolkit` 不记账，只判断。
- **`Toolkit`**：`with_ledger(ledger)` 设账本（默认 `Shared`），`prepare` 对计费工具按 `ledger.book(工具名下划线前的短名, 报价的服务)` 判断，`Prepared::why()` 交回原因，`needs_confirm()` 是「规矩要问」或「清单要问」。所以覆盖把确认改成 `never` 也放不宽。
- **测试**：各引擎 `check.sh` 设 `ENGINE_LEDGER_DIR` 到临时目录；单元测试用 `Ledger::At(临时目录)`。

## 10. 清理（feature `clean`，`engine-clean`，v0.4.0）

站主 2026-11-28 定（引擎家族当时的决定）。开发用的工具，App 不开这个 feature。

- **`clean::plan(引擎目录, 档, 设置)`** 只列不动：`Plan { root, items, notes }`，每项 `Item { path, kind, action, bytes }`。**`plan_temp`** 列系统临时目录里 `engine-` 开头、超过一天没动的。**`apply`** 照单动手：`Delete` 直接删，`Trash` 改名挪进 `~/.Trash/<引擎目录名>-<路径>-<时间>`。
- **档**：`Start`（`target/` 超过上限整份，默认 3 GB，`ENGINE_TARGET_LIMIT_GB` 可改）、`Round`（`local/tmp/` 进废纸篓；`local/` 下的 `swift-cache`、`__pycache__`、`.pytest_cache`、`.build` 删）、`Release`（加 `local/runs/v<版本>/` 里有 tag 的进废纸篓，`target/` 里 `debug`、`tmp` 以外的删，`node_modules`、`web/node_modules`、`web/dist`、`samples/out`、`output/playwright`、`.playwright-cli` 删）、`All`（`Release` 加整个 `target/`）。
- **安全**：`target/` 以外的每一项都要 `git check-ignore` 认是 Git 不收的；`target/` 有程序从里面跑着（`ps` 的命令行里有它的路径）就不清；`local/runs/` 下不是版本号的、没发版的只写进 `notes`。大小按占用的块算，硬链接只算一次。
- **命令行** `engine-clean [--start|--round|--release|--all] [--yes] [--quiet] [<目录>…]`：不加档按 `--all`，不加 `--yes` 只列；目录省略时是当前目录。各引擎的 `scripts/clean.sh` 按需 `cargo install` 一份到 `~/.cargo/bin`：本机 engine-core 的版本和源码指纹（`Cargo.toml`、`src/` 的 shasum）和 `~/.cargo/engine-clean.stamp` 里记的一样就不装（v0.4.1 起；v0.4.0 只比版本号，同一个版本里改了源码不会重装）。

## 11. 段落的稳定编号（`stable_id`，v0.5.0）

engine-txt v0.3.3 提（站主 2026-11-29 定，计划在 engine-txt 的 `ROADMAP.md`，来由见本库 `decisions/0009`）；engine-web 的候选里是同一件事，以后用同一个。

- **`of(字)`**：一段字的编号，8 个字母和数字（Crockford base32 小写 `0123456789abcdefghjkmnpqrstvwxyz`，40 位）。只看这一段自己的字：文件别处增、删、改、挪，编号不变；这一段的字改了，编号就变，App 按内容再去找。
- **统一字**（`normalized`）：去掉所有空白（`char::is_whitespace`），全角的 ASCII（U+FF01–U+FF5E）换成半角。换编码、换行、段首缩进、重新折行、全角半角不影响编号；大小写、简繁、标点的样子（直引号和弯引号）算不同的字。**不借 find 的归一化**：find 以后还会改，编号一旦给出去就不能变。
- **算法**：FNV-1a 64 位（统一后的字的 UTF-8 字节）→ MurmurHash3 的 `fmix64` 收尾 → 取高 40 位，每 5 位一个字母，高位在前。不用标准库的 `DefaultHasher`（它换 Rust 版本可能变）。
- **`assign(一串字)`**：一份文件依次每段的编号；同一个编号（同样的字，或撞了号）第二次出现起加 `-2`、`-3`，一份文件之内不重。重复的那几段在前面插进一样的字时后缀会挪，别的段不受影响。
- **测试**：写死了几组字和编号（另用 Python 照同一算法算过）；改了规矩或算法测试就过不了。二十万段不同的字，撞号的不超过 2 对（期望约 0.02 对）。


## 12. 起帮手进程（`process`，1.2.0）

引擎借系统的程序做事（`textutil`、`osascript`、`sandbox-exec` 起的渲染器、App 起的 `engine`），1.1 里五处各写了一份「起进程、喂输入、收输出、轮询取消」。1.2.0 起都用这一份：

```rust
let done = process::run(Command::new("/usr/bin/textutil").args([...]), &Run {
    input: Some(&bytes),              // 写进标准输入后关上；None 是不给
    cancel: Some(&cancel),            // 每次轮询看一眼
    limit: Some(Duration::from_secs(60)),
    grace: None,                      // Some(5 秒)：先 SIGTERM，过了还没退再杀（App 起 engine 用）
    ..Run::default()
})?;
done.status; done.stdout; done.stderr;  // Vec<u8>
```

- 标准输出、标准错误各一条线程读完，不会因为管道满了卡住；轮询间隔默认 20 毫秒。
- 交回 `Err(Stopped)`：`Cancelled`、`TimedOut`、`Spawn(io::Error)`。停下时把进程结束掉、等它退出（不留僵尸），已读到的输出随 `Stopped` 交回（排错用）。
- `run` 起的进程自成一个进程组：停下时信号发给整组；正常退出后组里还留着的（后台的孙进程）也结束掉，免得它们拿着管道让读输出一直等。`wait` 收的是调用方起好的进程，不动它的组。
- 嵌套时管不全：App 起的 `engine` 里再经 `run` 起的帮手在另一个组，`engine` 被强行杀掉（宽限期过了）时它们收不到信号，跑到自己结束或自己的时限。现在的帮手（`textutil`、`osascript`、渲染器）都有时限、不留后台进程，所以不另处理。
- 只用标准库；SIGTERM 借 `/bin/kill`（不引 libc）。非 Unix 上 `grace` 当没有，直接杀。
- 各引擎把 `Stopped` 映射成自己的错误种类（`cancelled`、`timeout`）。

## 13. 借本机 Office 的槽位（`office`，1.2.0，只在 Mac）

算公式的值、出页图、更新目录页码这些引擎自己做不到的，借本机装着的 Excel、Word（1.2.0 第 2、13 期用）。范围见根上 `docs/decisions/0001`。Office 是沙盒程序：让它打开用户原路径上的文件会弹「授予访问权限」，还会改那份文件的最近打开记录。所以引擎只让它打开**自己固定目录里的副本**。

```rust
let mut slot = office::Slot::take(office::App::Excel, &cancel)?;   // 排队拿槽位
let path = slot.put("xlsx", &bytes)?;                               // 放一份副本，名字是唯一的
slot.open(&path)?;                                                  // 交给 Excel 打开（不抢前台）
let out = slot.script(SCRIPT, &[slot.name(&path)], Duration::from_secs(60))?;  // 跑一段 AppleScript
let bytes = slot.read(&path)?;                                      // 读回 Excel 存过的
drop(slot);                                                         // 关掉打开过的、删副本、放开锁
```

- **目录**：`~/Library/Application Support/engine-office/<excel|word>/`（`ENGINE_OFFICE_DIR` 能换，测试用）。每次的副本名字是 `engine-<随机>.<扩展名>`，用完就删；`Slot::take` 时顺手删掉一小时前留下的。
- **一次一个**：每个 App 一把锁（目录里的 `lock` 文件，`File::lock`，所有调用方、所有进程共用）。拿不到就等，边等边看取消；等过 `Slot::take_within` 给的时限（默认 2 分钟）报 `Busy`。
- **打开**：`/usr/bin/open -g -b <bundle id> <副本>`：经系统的「打开文件」交给 Office，沙盒自然放行这一份，不弹授权；`-g` 不抢前台。之后的 AppleScript 按**唯一的文件名**找这份文档，从不碰用户自己开着的文档，从不退出、不杀 Office。
- **宏和外部链接**：打开前把 Office 的 `automation security` 设成「强制禁用宏」，原值记进目录里的 `macro-setting`，用完改回原值再删掉它；改回没成功（脚本出错、进程被杀）时文件留着，下一次 `Slot::take` 先照它改回去。不更新外部链接。文件是数据（根 `CLAUDE.md`「五」）。`open -g` 打开的文件不受这个设置管，所以带宏的副本由引擎先去掉宏部件再交出去（engine-excel 的 `docs/decisions/0013`）。
- **时限和对话框**：每段脚本带时限（AppleScript 的 `with timeout` 加 `process::run` 的 `limit`）。Office 停在对话框上（修复、密码、只读提示）时脚本会超时：这时只试一次「不保存关掉这份」，再报 `Stuck`：「Excel 没在时限内做完（多半停在一个对话框上），请到 Excel 里看看，有对话框就关掉再试。」对话框留在用户屏幕上，要用户自己答。不借辅助功能权限去点对话框。
- **取消**：每段脚本之间、等锁时都看；脚本跑着时杀掉 `osascript`，再不保存关掉这份。
- **出错**（`office::Error`，`Display` 是一句中文）：`Unsupported`（不在 Mac）、`NotInstalled`、`Busy`、`Stuck`、`Cancelled`、`Script(一句话)`、`Io`。引擎各自映射成自己的种类（engine-excel：`no_excel`、`excel_busy`、`excel_stuck`、`cancelled`、`excel_failed`）。没装、不在 Mac 上时照实说「算不了」，别的工具照常。
- **Office 自己写的文件**：`Slot::reserve(扩展名)` 给一个槽位里的新名字（不建文件），让 Office 另存到那里（如导出 PDF、另存成 .xlsx），随槽位一起删；另存会把打开着的文档改名，`Slot::renamed(路径)` 记下新名字，出错时也按它关掉。
- **自动化权限**：第一次由某个程序（终端、Pith、Pomelo）去控制 Excel 时，系统会问一次「允许控制 Microsoft Excel」；拒绝过的报 `Script`，建议里写到「系统设置 → 隐私与安全性 → 自动化」打开。
- **测试**：锁、时限、取消、清旧副本用假的「App」（一段 shell 脚本代替 `open`、`osascript`）自动测；真借 Excel 的打开 → 重算 → 存 → 读回在 engine-excel 的 `tests/office_slot.rs`，标 `#[ignore]`，串行跑（几个测试同时开 Excel 会互相卡住）。
- **验过的**（1.2.0 第 2 期，真 Excel）：沙盒里的 Excel 能往槽位目录写（POSIX 路径直接用）；`open -g` 打开的带宏副本不受「强制禁用宏」管，假的 VBA 部件会让 Excel 卡住，所以带宏的先去掉宏再交；Excel 启动时这个设置的默认值是「低」（允许）。AppleScript 里另存成 .xlsx 的常量是 `workbook normal file format`；表要按序号取（`worksheet i of b`），`repeat with s in …` 拿到的引用在 `calculate`、设 `visible` 时报 -50；`visible` 是枚举（`sheet visible` / `sheet hidden`）。
