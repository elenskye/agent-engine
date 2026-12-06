# 网页：已知局限和以后

## 已知局限

确认修不了、又不影响用的。能修的写在下面「以后」。

| 局限 | 为什么 | 怎么办 |
| --- | --- | --- |
| 公众号时不时回验证页（同一篇文章这次能抓、下次回「环境异常」） | 微信挡程序；引擎不绕过网站的防护 | 照实报 `bot_check`，模型改用 Tavily 或请用户在浏览器里打开 |
| 知网、万方、维普、PubMed 的文献页 | 程序拿不到真实页（证书、验证码、脚本外壳、cookie 验证，`engines/web/docs/decisions/0008`） | 站主从浏览器存下来，或 App 渲染后交给 `web_extract`；PubMed 的文献走 PMC |
| `focus` 认不出换了说法的（问「start」，原文写「established」） | 按词打分（BM25），不调模型、不认同义词 | 挑中的段前后各带一段，答案常在里面；对不上就换个说法再问，或去掉 `focus` 读全文 |
| Tavily 取页没有标题、代码块被拍成一行；站内地图在有的站上很浅 | Tavily 交回的就是这样（取页只有网址和正文） | 要标题、要代码就本机抓 |
| 门户页退回整个 `<body>` 后，`<div>` 写的导航还在 | 门户页不是文章，Readability 抽不出正文，通用的办法分不清导航和内容 | 门户页本来不该当文章读；要内容就读它链到的文章 |
| `full` 模式把页面外框的 `<h*>` 当小标题 | `full` 是全部文字，和 Pith 旧的 `html_text` 逐字一致（`engines/web/docs/decisions/0003`） | 要正文用 `article` 模式 |
| 只有一行的表照旧带一行空表头 | 只有一行的表多半是排版用的，改了会动 Readability 的判断（v0.4 Phase 5 试过，丢过脚注） | 不影响读：字都在 |
| 维基百科信息框开头只有一格的行（「Location」这类）成了表前加粗的一段 | Markdown 的表头不能空，这是有意的写法 | — |
| 标题末尾的站名只在网页写了站名（`og:site_name`）或就是域名时去掉 | 不猜站名，免得把标题本身切掉 | — |
| 带站名的作者照网页写（@IT 的「村上純一（PwC），＠IT」） | 网页的 meta 就这么写 | — |
| 渲染只在 Mac 上、要 App 开 feature `render` 并交渲染器 | WebKit 是系统的，引擎用 `osascript` 子进程开它（`engines/web/docs/decisions/0009`） | 别的平台报 `render_failed`，换 `via: tavily` |
| 渲染等页面安静 750 ms、最多 5 s 就取：滚动才加载的列表只有第一屏（YC 公司目录只读到筛选栏） | 不点、不滚动（只为让字显示出来，`engines/web/docs/decisions/0009`） | 要全的换 `via: tavily`，或请用户从浏览器存网页再 `web_extract` |
| App 给了代理（`FetchOptions::proxy`）时不渲染 | 渲染里的连接走引擎自己的代理，不经过 App 的；宁可不渲染也不绕开它 | 两个 App 现在都不给代理；以后要再接上游代理 |
| 网页太薄、网站又不给 Markdown 版时，多花一次请求（再要一次 Markdown） | 先要网页拿元数据，太薄才问 Markdown（站主 2026-11-29 定） | 给了缓存时这一格也存，接着读不再要 |
| 缓存不按 Cookie、User-Agent 分开存 | 一份缓存对一套请求头（`engines/web/docs/decisions/0010`） | App 换了请求头另建一份或 `clear()` |
| robots.txt 不认 `Crawl-delay` | RFC 9309 没有它 | 间隔由 App 的 `HostPacer` 管 |
| 模型可能把资料写进搜索词 | 已出现的网址限制只管网页抓取 | 站主接受此局限 |

## 以后（没排版本）

- 知网、万方、维普的文献页，PubMed：程序拿不到真实页（`engines/web/docs/decisions/0008`）。可以试：站主从浏览器存网页交给 `web_extract`。
- 渲染接上 App 的上游代理（App 真要给代理时再做）。
- 排进 1.2.0 第 1 期的（根 `ROADMAP.md`）：经 `engine` 命令调时页面缓存（`PageCache`）、站点间隔（`HostPacer`）跨调用有效（现在只在一次调用里有效，接着读、先抓再找会重抓一次）；`web_fetch` 取到超过上限的原件报错，不交半截。App 的后备（Claude 的 `web_fetch`）接不上，由 App 在 `via: auto` 没取到时自己接着做。
