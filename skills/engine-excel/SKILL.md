---
name: engine-excel
description: 用本机命令 `engine` 的 excel_* 工具读、查、找表格，编辑 .xlsx、.xlsm、CSV、TSV 或新建 .xlsx。按物理行号读写、按条件查询、找文字的格子地址。修改可预览，生成的文件作为附件返回。公式交给 Excel 重算。
---

# 表格：engine 的 excel_* 工具

## 有哪些

| 要做什么 | 工具 | 常用参数 |
| --- | --- | --- |
| 先看概况：每张表多大、猜的表头和列名、隐藏、合并、公式、图表 | `excel_outline` | `file` |
| 按行读，或按条件查 | `excel_read` | `file`、`sheet`、`rows`（如 `"3-200"`）、`columns`（`"A-E"` 或列名）、`where`（条件）、`view`（`cells` 带地址和公式，`table` 只写值） |
| 找一个词、一个数在哪个格子 | `excel_find` | `file`、`query`、`within`（`formulas` 找公式的文字） |
| 改格子、增删行 | `excel_edit` | `file`、`changes`（表名、格子、新值）、`add_rows`、`delete_rows`、`check_only` |
| 新建 .xlsx 文件 | `excel_create` | `name`（文件名）、`sheets`（每张表的名称和行，第一行是表头） |

## 注意

- 格子写 Excel 的地址（`B3`），行号是文件里的物理行号：表头占号，隐藏的行也占号。
- 公式交给 Excel：引擎从不算公式，读到的是公式和 Excel 上次存下的结果。
- 要改先用 `excel_outline` 看工作表，再用 `excel_read` 核对地址。增删行用修改前的行号，`after: 0` 表示在第一行前插入。
- `check_only: true` 只给预览。任何一项被拒绝，整批不生成附件，按 `rejected` 修订后重新提交。
- .xls、.xlsb、.ods、Excel 2003 XML 和 Numbers 只读；需要修改时请用户先另存为 .xlsx。
- 只有一张表时 `sheet` 可以不写。CSV 的编码自己认，乱码再用 `encoding`。

## 怎么调

```bash
engine describe <工具>                         # 参数（JSON Schema）、默认值和例子：第一次用一个工具先看
engine call <工具> '<JSON 参数>'               # 调用；文件一律写绝对路径
engine call <工具> @/某处/args.json            # 参数长（几百字以上）时先写进文件
```

- 打印的是给你看的文字。页图、新文件写进一个临时文件夹，打印「附件：路径（类型）」；要放到指定的地方加 `--out <文件夹>`。图片可以直接用读文件的工具看。
- 结果太长只印开头，最后一行写着全文在哪个文件。没读完时打印「接着取（… 的 next）：{…}」：把这几项并进这次的参数再调一次。
- 退出码：0 成功；1 工具出错（「出错（种类）：…」加一行建议，照建议改）；2 参数或命令写错；3 要先问用户（只报价，用户同意了加 `--yes` 再调一次）。
- 改文件的工具从不动原文件：交回新文件（附件）。要不要覆盖原文件、存到哪，问用户。
- 花钱的工具（Mathpix、Tavily）在这里用不了：调用方没给密钥，会报 `auth`。不要找密钥、不要设环境变量绕过，换不花钱的做法或告诉用户。
- 命令找不到（`command -v engine` 没有结果）：告诉用户在 agent-engine 仓库里跑 `./scripts/install.sh` 装上。
