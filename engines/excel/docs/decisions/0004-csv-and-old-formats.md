# 0004 CSV 和旧格式（v0.2 Phase 4）

> 状态：有效。

2026-11-28。站主定的（本机 Claude 开工时提问）：编码识别收进 engine-core、Numbers 借本机 Numbers 导出、Excel 2003 的 XML 自己读而网页说清楚；下面别的是本机 Claude 定的。

## CSV

- **编码**（站主定）：engine-txt v0.2 那套（BOM → 没有 BOM 的 UTF-16 → 二进制 → 合法 UTF-8 → XML 声明 → chardetng 猜，替换符超过 1% 报认不出）搬进 engine-core v0.3.0 的 feature `encoding`（engine-core `decisions/0008`），本引擎和 engine-txt 共用，不复制、格式引擎之间不互相依赖。站主同意这次一起把 engine-txt 换过去。`Open.encoding` 能指定；编码名写错报 `bad_args`，二进制冒充 CSV 报 `not_spreadsheet`，认不出报 `unknown_encoding`。
- **分隔符和引号**照 Pith `csv_rows`：看前 6 行，逗号、制表符、分号里出现最多的（一样多取后面的），`.tsv` 直接用制表符；格子开头的引号才算引号，两个引号是一个。换行先由解码统一成 `\n`，所以只用 `\r` 换行的文件、引号里的 `\r\n` 都对（Pith 不认只用 `\r` 的，引号里留 `\r\n`）。
- **值**都是文字（设计稿 §6），查询时数、日期、百分比按看起来的样子比。行号是第几条记录（引号里的换行不另算；空行照样占号），表名是文件名。整份解好的文字留在内存里，读的时候一条一条解析，读到要的那行就停。`text()` 不写表名那一行（照 Pith 读 CSV 的样子）。`Book.csv` / `Outline.csv` 给编码、分隔符、原文的换行。
- 真实文件上：两份文件名说是 GB2312 的，一份其实是合法的 UTF-8（`2_MDC_to_ADRG_GB2312.csv`），一份是 GBK；证交所的三份是 Big5（按 GB18030 也解得开，但是乱码，Pith 原来就这样错）。

## .xls、.xlsb、.ods

- 经 calamine 整份读进内存（旧格式，calamine 也只能整张读）。给值、按格式认出的日期（1904 年起算的用 `ExcelDateTime` 比出来、换成 1900 年起算的序号）、表的种类和隐藏、.xls 的合并格。
- **公式只给 .ods 的**：.ods 里是原样的 OpenFormula 文字，换成 Excel 的写法（`of:=SUM([.B6:.B7];1)` → `SUM(B6:B7,1)`，`['表'.B2]` → `'表'!B2`，去掉 `COM.MICROSOFT.`）。calamine 解 .xls、.xlsb 的公式会解错（样本里 `B6>100` 解成 `B6>=100`，跨表引用解成别的格子，.xlsb 里还有 `$BTRN$6` 这样超出列数的），错的公式比没有更糟，所以只给结果；outline 写明「只读得到公式的结果，读不到公式本身」。
- 读不到的（calamine 不给）：百分比格式（写成 0.125）、隐藏的行列、保护、.xlsb 和 .ods 的合并格、.xlsb 公式的错误结果；.ods 没有「很隐藏」（读成隐藏）、注音拼在字后面。只读，改要先另存成 .xlsx（v0.3 报 `read_only_format`）。
- 核对：`samples/fixed/` 里借 Excel 转的 .xls、.xlsb、.ods 和 Excel 存的 .xlsx 逐格比值（百分比按数比），438 格里不一样的只有上面说的 3 格（`tests/old_formats.rs` 的 `OLD_EXPECTED`）。

## Excel 2003 的 XML、网页

- 国内不少网站下载的「.xls」其实是 Excel 2003 的 XML 表格（SpreadsheetML）或网页。**XML 的自己读**（站主定）：按内容认（`urn:schemas-microsoft-com:office:spreadsheet` 或 `progid="Excel.Sheet"`），开头声明的编码（gb2312 这类）由 engine-core 认；`ss:Type` 认值，样式里的日期、百分比格式认得出，R1C1 的公式换成 A1 的写法，合并、隐藏的行列和表、保护都读；Excel 把只有时间的写成 `1899-12-31T06:00`，1900 年 3 月以前的照 Excel 的算法。只读。
- **网页报 `web_page`**（站主定）：`<html>`、`<!DOCTYPE html>`、开头就是 `<table>` 这类标签的，和存成「单个文件网页」（`.mht`）的，说「这其实是网页」，App 交给 engine-web。不自己解析 HTML 表格。

## Numbers

- 站主装了 Numbers（2026-11-28）。数据在 Apple 的 IWA 格式里，不自己解析：macOS 上把字节写进临时目录，`osascript` 让 Numbers 打开、导出成 Excel、关掉不存（原来没开着的就退出），读导出的 .xlsx（流式，`format` 仍是 `numbers`），删掉临时目录；最多等两分钟，`Cancel` 能停。别的系统交 `Unsupported`。
- **按 bundle id 找**：新版的 .app 叫「Numbers Creator Studio」（bundle id `com.apple.Numbers`，版本 16），按名字 `application "Numbers"` 找不到；旧版是 `com.apple.iWork.Numbers`。在 `/Applications`、`~/Applications` 里找名字带 Numbers 的 .app、看 Info.plist。没装报 `numbers_missing`，导不出报 `numbers_failed`（不带路径的一句原因：没允许控制 Numbers、Numbers 打不开、超时）。
- **导出时不要摘要表**：多张表的文档，Numbers 导出 Excel 时会在最前面加一张「This document was exported from Numbers…」的摘要工作表，用 `with properties {exclude summary worksheet:true}` 去掉。一张 Numbers 表里有好几个表格的，导出成「表名 - 表格名」几张工作表。
- **核对**（2026-11-28，站主点掉了 Numbers 第一次控制时要点的窗口以后）：`scripts/numbers-samples.sh` 借 Numbers 把 Excel 存的 `platform`、`structure`、`date1904` 另存成 .numbers（`samples/fixed/`），再经本引擎读回，每张表的值和 .xlsx 原件一样（按表名对：Numbers 导入 .xlsx 时丢掉了很隐藏的表、表的保护，这是 Numbers 的，不是读法的）；公开样本 `test-1.numbers`（一张表里两个表格）、`test-formats.numbers` 读得出。一份约 1.7 秒（开 Numbers、导出、读）。第一次让 Numbers 打开文件时卡住过：要先点掉 Numbers 第一次被控制时弹的窗口。
