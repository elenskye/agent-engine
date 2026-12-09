# 0002 读 .xlsx 的做法（v0.2 Phase 1–2）

> 状态：有效。

2026-11-27 本机 Claude 定（站主说「直接开始 Phase 1、2，决策点用提问问我」；下面「站主定」的几条是那次提问的回答）。

## 读法

- **流式读**：Phase 3 起格子要用时才读（`0003`），下面「读法」说的读格子的规矩不变。
- **只读的一套，改文件另走一套**：`src/xlsx.rs` 只为读：读进来就把每格换成值（`Value`）、公式写法、是否待重算，不留原 XML。v0.3 改文件时照搬 Pomelo 的 `parse_sheet` / `apply`（留原 XML、按原字节写回），那套自己从字节重读；两套都用 calamine 独立核对。原因：读要快、省内存（真实的 AdventureWorks 两百四十多万格，release 下 1.3 秒），改要保原样，两件事放一套结构里会互相拖累。
- **按关系找部件**：工作簿从 `_rels/.rels` 找，共享字符串、样式、各表从工作簿的关系找，找不到再退回默认路径；名字大小写不同、带 `%20` 的也认。
- **格式按内容认**（`sniff`）：zip 里看 `mimetype`、`[Content_Types].xml`、`workbook.bin`、`Index/*.iwa`；OLE 里有 `EncryptedPackage` 是加了密码的 .xlsx（报 `locked`），有 `Workbook` 是 .xls。扩展名只在认 CSV 时参考。.xls、.xlsb、.ods、CSV、Numbers 在 Phase 4 之前报 `unsupported`。
- **值**：`Value = Empty | Text | Number | Date { serial, time_only } | Percent | Bool | Error`。日期一律换成 1900 年起算的序号（1904 年起算的加 1462），比较、显示都不用再看工作簿；格式只有时分秒的标 `time_only`，只写时间。写给模型的样子照 Excel 显示（1900 年的闰年错、序号 0 是 `1900-01-00`），和 Pomelo 的差别见 `tests/fixtures/baseline/DIFF.md`。
- **数字格式只认 `<numFmts>` 里的**：`<dxfs>`（条件格式、表格样式的差异格式）里也有 `numFmt`，真实文件里见过把 14 号（日期）重定义成 `0.00%` 的，算进去日期就成了百分比。
- **XML 的行尾**：元素里原样的 `\r\n`、`\r` 先统一成 `\n` 再反转义（Excel 会把格子里的换行原样写成 `\r\n`）；`_xHHHH_` 换回字。
- **表头的猜法**：前 10 行有内容的里，跳过只有一格的标题行，取第一行文字格过半的；只有一列的表，第一行是文字就是它。真实文件上看过（17 份），表头在第 1–8 行的都猜对；猜不出的（只有数字、两格一半是文字）就说「猜不出表头」，Phase 3 的 `header_row` 参数可以指定。「只有一列」Phase 3 起看前 10 行有内容的（`0003`）。

## 样本和核对

- **公开的真实样本**（站主定）：站主问能不能联网抓样本，同意下载约 40 份、47 MB 的公开文件（Apache POI、calamine 等的测试文件，微软示例，英国、台湾、巴黎等政府开放数据，中金所的 GBK CSV），放 `local/`，不进 Git，来源和许可记在 `local/excel/SOURCES.md`。站主自己的副本以后照样放 `local/`。
- **固定样本带着 Excel 写的作者名**（站主定）：Excel 另存的文件里有 Office 的用户名，站主说原样提交。
- **借 Excel 转固定样本**：`scripts/fixed-samples.sh`。Pomelo 的 `budget` 不转（Excel 要修复才打得开）；.ods 也由 Excel 转（格式号 60）。Excel 的沙盒对每份文件要一次「Grant Access」，由站主点。
- **核对**：每份样本、每份真实 .xlsx 都和 calamine 逐格对值和公式（`verify::against_calamine`），2026-11-27 全部 0 处对不上；和 Pomelo 的旧读法逐字段对，差别全是 DIFF.md 里列的。
