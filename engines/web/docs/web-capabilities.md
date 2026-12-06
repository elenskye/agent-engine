# 网页能力对比：别家 Harness、三家 App、engine-web

2026-11-28，engine-web v0.4.0 发版时写；v0.5.0 发版（2026-11-29）时改了 engine-web 那一列和结论。别家的做法是网上查的（来源在文末），三家 App 是读它们的代码和计划文档（只读）。以后排版本时先看这一份，过时了就重写，不追加。

> 2026-12-06 注：这是当时的调研和排期记录。之后 Peck 退场了；Pith、Pomelo 的模型工具从 agent-engine 1.0.0 起都经命令行 `engine` 用本引擎。文中「三家 App」「接入 App 的先后」是当时的样子，现在的计划见仓库根的 `ROADMAP.md`。

## 先说结论

- **engine-web 在「准、能核对」上已经比别家走得远**：段落位置（「第 2 页〈方法〉第 3 段」）、多页合并、站点规则、认出验证页、图的清单、带位置的页内查找，查到的几家 Harness 一家都没有。
- **别家强在两样 engine-web 没有的**：一是**按问题挑内容**（Claude Code 让小模型读完网页回答问题，Tavily 按问题挑段落），省 token；二是**真浏览器**（Claude in Chrome、Cursor、Copilot、Playwright），能跑 JavaScript、能登录。
- **三家 App 现在都还是自己写的一套**，计划文档里都还没写什么时候换成 engine-web。Pith 的 1.3.0「一个网址进知识库」正好要 engine-web 现在交得出的东西（干净正文、小标题、位置、文献信息）。
- **v0.5.0 补上了**第四节建议的 1–4、6、7：缓存、按问题挑段落、段落的稳定编号、网址规则（出现过的、名单、robots.txt）、一次几个网址、离屏 WebKit 渲染（从 Peck 搬进引擎）、App 的后备、arXiv 网页版的公式。还没有的：别家搜索（站主定留在 App）、能点能登录的浏览器（不做）。

## 一、别家 Harness 怎么让模型上网

| 谁 | 有什么工具 | 模型拿到的是什么 | 能核对吗 | 特别的 |
| --- | --- | --- | --- | --- |
| Claude Code | WebSearch、WebFetch；Chrome 插件、桌面版自带浏览器 | WebFetch 多数是**另一个小模型读完网页写的回答**，不是原文；前 10 万字，可以接着读 | 没有位置 | 15 分钟缓存；跳到别的网站不跟、交回新网址；按域名设允许 / 禁止；先问 Anthropic 这个域名在不在黑名单 |
| Claude API | 服务端的 `web_search`、`web_fetch` | 整篇原文（或 PDF），可选让模型写代码过滤 | 有：字符在原文里的起止 | 只能取对话里出现过的网址（防外泄）；守 robots.txt |
| Codex | 只有托管的搜索（search、open_page、find_in_page） | 在 OpenAI 那边读，交回来是加密的 | 只指回答里的位置 | 默认用 OpenAI 的缓存索引，不现抓；沙盒默认断网 |
| Gemini CLI（6 月起换成 Antigravity） | `google_web_search`、`web_fetch` | Gemini 读完写的回答 | 每段 [n] | 一次最多 20 个网址、按字数分配；内网拦截、钉地址；每站每分钟 10 次 |
| Copilot、Cursor、Cline | 真浏览器 | 截图、页面文字、控制台 | 没有 | 能跑 JS、能点、能登录（共用标签页时） |
| OpenCode、Aider | 抓取 | 原样 Markdown | 没有 | 搜索可以换家（Exa、Tavily……） |
| 常用 MCP | 官方 fetch、Playwright、Firecrawl、Jina Reader、Tavily、Exa、Brave | 大多是 Markdown | 没有 | Jina 能给 CSS 选择器、图和链接清单；Firecrawl 能爬站；官方 fetch 守 robots.txt |

**值得学的几样**：

1. 两种交法：原样的干净正文，加上「按问题挑相关的几段」。别只交摘要：Claude Code 的文档自己承认摘要会漏掉没问到的。
2. 长的分段读：告诉模型一共多长、下一段从哪起。engine-web 已经这样做。
3. 位置指向原文（Anthropic），不是指向回答。engine-web 的段落位置更好用：网页改了字数也对得上。
4. 防外泄、防乱抓：只取出现过的网址（这得 App 做）、拒带密码的网址、钉住检查过的地址（engine-web 已做）、跨站跳转交回模型（已做）、robots.txt（还没做）。
5. 缓存有明确时长，也能绕过。
6. 一次取几个网址时按字数分配（Gemini）。

**别家都做得不好、engine-web 做了的**：稳定的段落位置、多页合并、站点规则（别家只有 Gemini 把 GitHub 文件页改成原始文件）、认出验证页、图的清单（别家都丢图，只有 Tavily、Jina 有）、带位置的页内查找。

## 二、三家 App 现在有什么、以后要什么

| | Pith | Pomelo | Peck |
| --- | --- | --- | --- |
| **抓取** | 自己写的：单页、每跳重查、内网拦截（没钉地址）、每站隔 1.5 s；本机取不到就让 Claude 的 `web_fetch` 代取 | 自己写的：**没有内网检查、不认编码、跳转不查同站** | 最完整：钉地址、同站跳转、10 MB、先要 Markdown |
| **取正文** | **不是 Readability**：导航留着、小标题没有 `#`、纯文本 | Readability（dom_smoothie） | Readability；字太少就用 WebKit 渲染再抽 |
| **JS 页** | 报错 | 报「可能要登录或脚本生成」 | 离屏 WebKit，沙盒里跑 |
| **搜索** | Tavily + Claude / OpenAI / Gemini 自带的搜索，按模型选，有后备 | Tavily；Pub2MD 用各家模型自带的搜索 | 没有自带搜索的模型用 DeepSeek → Tavily；有的用模型自带的 |
| **给模型的位置** | 全局块号 `[W12]`；本机抓的网页小标题是空的 | 按小标题切段 | 没有，长的存成文件 |
| **缓存** | 没有按时间的缓存，每次重下（快照去重） | 没有 | 一个任务内 15 分钟 |
| **花费** | 月上限 + 记账 | Tavily 不记 | 每次搜索的单价计进任务和月上限 |
| **「网页是资料不是指令」** | 提示词里有；聊天工具结果没包 | 搜索结果里没有 | 有，正文包在标签里 |
| **以后要的** | 1.3.0 一个网址进知识库（网页剪藏）；1.4.0 /调查变插件；1.6.0「搜」子代理（搜、取页、存快照、后台）；1.10.0 文献综述。不做未授权爬取 | 路线图里没有网页的新计划；不做浏览器剪藏 | 路线图里没有；自定义子代理以后可能有新的搜索员 |
| **计划里写没写接 engine-web** | 没写 | 没写 | 没写 |

Pith 是要得最全的：搜索（几家）、抓取、干净正文带小标题和位置、文献信息、PDF（交给 engine-pdf）、快照（原件字节）、花费、取不到时的后备、多页、图（知识库阅读）、页内查找。

## 三、engine-web 能做到什么、还缺什么

✓ 已有；◐ 有一部分；✗ 没有；— 不归引擎（App 或模型那一层）

| 能力 | engine-web v0.4.0 | 别家 | 谁要 |
| --- | --- | --- | --- |
| 安全抓取（内网拦截、钉地址、同站跳转、上限、拒带密码的网址） | ✓ | Claude Code、Gemini、官方 fetch 都有 | 三家都要；Pomelo 现在缺 |
| 编码识别（GBK、Big5、Shift_JIS） | ✓ | 少有人提 | Pith、Pomelo |
| 干净的 Markdown 正文（表格、代码、链接不丢） | ✓（v0.4 表格整理过） | 都有 | 三家 |
| 段落位置「〈小标题〉第 N 段」、多页带页 | ✓ | 都没有 | Pith（引用）、Pomelo（知识库） |
| 页内查找带位置（`web_find`） | ✓ | 只有 OpenAI，不回位置 | Pith、Pomelo |
| 文献信息（作者、刊名、DOI、PDF 网址） | ✓ | 没有 | Pith（进文献库）、Pomelo |
| 站点规则（arXiv、期刊、维基、GitHub、公众号） | ✓ | 只有 Gemini 改 GitHub 文件页 | 三家 |
| 多页合并 | ✓ | 没有 | Pith |
| 认出验证页 | ✓ | 没有 | 三家（Pith 好切到后备） |
| 图的清单 | ✓ | Tavily、Jina | Pith（知识库）、Pomelo |
| 不是网页的认出来交回（PDF、Office） | ✓（交原件，App 交给别的引擎） | Claude Code 存盘 | Pith、Peck |
| Tavily 搜索、取页、爬站、地图 + 报价记账 | ✓ | — | 三家 |
| 别家搜索（DeepSeek、Brave、Exa） | ✗ | OpenCode 能换家 | Peck、Pomelo 在用 DeepSeek |
| 模型自带的搜索（Claude、OpenAI、Gemini） | — | — | 三家都用；留在模型那一层 |
| 缓存 | ✓（v0.5，App 持有的 `PageCache`） | Claude Code 15 分钟 | Peck 有自己的；Pith 没有 |
| 按问题挑段落 | ✓（v0.5 `focus`，本机 BM25，不认同义词） | Claude Code、Tavily、Anthropic | Pith 的 /调查、省 token |
| 段落的稳定编号（重抓后不变） | ✓（v0.5，和 engine-txt 同一套） | 没有 | Pith 的 `[W12]` |
| 网址规则（允许 / 禁止、robots.txt） | ✓（v0.5，另有「只取出现过的网址」） | Claude Code、Anthropic、官方 fetch | 三家 App 的设置、模型发起的取页 |
| 一次取几个网址 | ✓（v0.5 `urls`，最多 10 个） | Gemini | Pith 的 /调查 |
| 取不到时的后备 | ✓（v0.5：本机 → 渲染 → Tavily → App 的 `Fallback`） | — | Pith 用 Claude 的 `web_fetch` |
| JS 渲染 | ✓（v0.5，Mac 上离屏 WebKit；不点、不滚动） | 真浏览器 | Peck 有自己的 WebKit（接 v0.8 时换成引擎的）；Pith、Pomelo 接了就有 |
| 登录、Cookie | ◐（App 能交请求头） | 真浏览器 | 计划里都没有 |
| 知网等中文库 | ✗（拿不到真实页） | — | 计划里没有 |

## 四、之后怎么开发（建议）

> **站主 2026-11-29 定了**（计划在 `ROADMAP.md`「v0.5.0」「接三家 App」）：下面引擎这边的 1–4、6、7 全做，并成 v0.5.0，全在本机；渲染不只留接口，**把 Peck 的离屏 WebKit 搬进引擎**，三家共用；网址规则加上「只取对话里出现过的网址」（防外泄，学 Claude API）和 robots.txt（模型发起的守）；另加「跳转时临时收 cookie」（修 Nature 那类跳转）、「先要 Markdown」。**不做**：5（DeepSeek 等别家搜索留在 App）、能点能登录的浏览器。接入顺序改成 Pith（并进 Pith 1.3.0）→ Pomelo → Peck。下面是当时的建议，留着对照。

**引擎这边**（每样不大，可以挑几样并成一版；做什么、哪一版由站主定）：

1. **缓存**：像 `HostPacer` 一样由 App 持有的 `PageCache`（按网址、有时长）。`offset` 接着读、多页接着读都不重抓。Peck 可以换成它，Pith 也能用上。
2. **按问题挑段落**：`web_fetch` 加 `focus`（一句话），本机给各段打分（BM25 这类，不调模型、免费），只交最相关的几段，带位置和前后文。学的是 Claude Code 和 Tavily，但交原文、带位置。
3. **段落的稳定编号**：每段加一个按内容算的短编号，网页改版、重抓后不变的段编号不变。Pith 的 `[W12]` 可以直接用。
4. **网址规则**：`FetchOptions` 加允许 / 禁止的域名和网址前缀（App 的设置）；模型发起的抓取可选守 robots.txt。
5. **搜索多一家**：DeepSeek 的搜索接口（Peck、Pomelo 在用，一次约 $0.00075），照 Tavily 那样报价记账。模型自带的搜索照旧留在模型那一层。
6. **后备和渲染的接口**：`via` 的后备、JS 渲染都做成 App 交进来的函数（Pith 交 Claude 的 `web_fetch`，Peck 交 WebKit），工具清单不变。把 Peck 的 WebKit 搬进引擎会改「渲染归 App」的分工，要站主定。
7. **小的**：arXiv 网页版论文的公式写了两遍（MathML 的字加 TeX）；一次取几个网址。

**接入 App**：站主 2026-11-29 改成 v0.6 Pith、v0.7 Pomelo、v0.8 Peck。

- Pith 的 1.3.0「一个网址进知识库」正好用得上 engine-web 现在的正文、小标题、位置、文献信息、图。接 Pith 可以和它的 1.3.0 并成一版。Pith 1.2.0 在接 engine-pdf，照「一个 App 一次只接一个引擎」，engine-web 排在它后面。
- Pomelo 的「添加网页」现在没有内网检查、不认编码，换成 engine-web 收益最直接。
- Peck 自己那套最完整，接它主要是统一代码、少维护一份。

## 来源（2026-11-28 查）

- Claude Code：<https://code.claude.com/docs/en/tools-reference>、<https://code.claude.com/docs/en/data-usage>、<https://code.claude.com/docs/en/chrome>
- Claude API：<https://platform.claude.com/docs/en/agents-and-tools/tool-use/web-fetch-tool>、<https://platform.claude.com/docs/en/agents-and-tools/tool-use/web-search-tool>
- Codex、OpenAI：<https://learn.chatgpt.com/docs/web-search>、<https://developers.openai.com/api/docs/guides/tools-web-search>
- Gemini CLI：<https://www.geminicli.com/docs/tools/web-fetch>、<https://developers.googleblog.com/an-important-update-transitioning-gemini-cli-to-antigravity-cli/>
- 别的：<https://code.visualstudio.com/docs/agents/run/browser-tools>、<https://cursor.com/docs/agent/browser>、<https://docs.cline.bot/tools-reference/browser-automation>、<https://opencode.ai/docs/tools/>、<https://github.com/modelcontextprotocol/servers/tree/main/src/fetch>、<https://github.com/jina-ai/reader>、<https://docs.tavily.com/documentation/api-reference/endpoint/extract>
