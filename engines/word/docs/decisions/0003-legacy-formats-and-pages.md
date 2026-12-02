# 0003 旧格式和 Pages 怎么读

2026-11-28，v0.2.0 Phase 4。Pages 借装着的 Pages 导出是站主定的（提问时站主装好了 Pages，说「直接用」）；其余是本机 Claude 定的。

## 定下的

| 格式 | 怎么读 | 没有时 |
| --- | --- | --- |
| .docx（含 .docm、.dotx、.dotm） | 本引擎（`Document::text`） | — |
| .doc、.rtf、.odt | 系统的 `/usr/bin/textutil -convert txt -encoding UTF-8`，输出写进临时文件 | 非 macOS 报 `unsupported` |
| Pages | 借装着的 Pages（bundle id `com.apple.Pages`，装成「Pages Creator Studio」也认）用 AppleScript 导出成 .docx，再用本引擎读 | 没装报 `app_missing`；没给控制 Pages 的权限报 `automation_denied`；非 macOS 报 `unsupported` |

- 接口：`legacy::text(&bytes)`、`legacy::text_at(&path)`、`legacy::pages_to_docx(&bytes)`、`legacy::pages_to_docx_at(&path)`。字节接口先写进临时目录（`engine-word-<进程>-<时间>-<序号>`，用完删掉）。`*_at` 用 App 给的本机路径，对应 engine-core 的 `Files::local_path`：textutil 直接读原文件；Pages 仍先复制一份，Pages 不碰原文件。文件夹式的 Pages 包只能走 `*_at`。
- 只读：都不改、不写原文件。Pages 打开的是临时副本，导完 `close saving no`；Pages 原来没开就让它退出。路径从 `osascript` 的参数进去，不拼进脚本。找 Pages 用 LaunchServices（JXA 的 `NSWorkspace`），没装也不会弹「Pages 在哪」。
- 时限：textutil 60 秒，Pages 导出 120 秒，超过就杀掉进程、报 `timeout`。输出都写文件，不会因为管道满了卡住。
- 新的错误种类：`app_missing`（原来设计稿里的 `office_missing` 并进来，v0.6 借 Word 导页图也用它）、`automation_denied`、`timeout`、`file`（读不了 App 给的本机文件）。

## 试出来的

- Pages 第一次被控制时，系统弹一次权限框，要用户点；点过以后，新的临时文件也不再问（2026-11-28 试过）。在 App 里接入时，这个框归 App 的进程，第一次用由用户点。
- 别存着 Pages 的文稿引用跨过「存储」：存成新名字以后旧引用会卡住（和 Excel 一样）。导出不改名，没这个问题。
- textutil 读坏了的 .doc 不报错，交回乱字，认不出来。RTF 坏了不写输出、只在 stderr 说格式不对，这种报 `damaged`。
- Pith `local/real-thesis/req/*.txt` 是以前用 textutil 从 `src/*.doc` 转的；引擎读这 3 份 .doc，结果和它们逐字一样。
- 文件引用要在 `tell application "Pages"` 外面建（`set src to POSIX file …`），系统才把这份文件的访问权交给沙盒里的 Pages；在 `tell` 里面建，Pages 弹「can't be opened right now. Operation not permitted」（2026-11-28 试过，引擎一直是在外面建的）。
- Pages 弹出的对话框没人关时，之后每次导出都卡到时限、报 `timeout`；关掉以后照常。
- `cancel` 了就杀掉 `osascript`；Pages 那时可能还开着那份临时副本（Phase 5 加的）。
