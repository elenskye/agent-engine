# HANDOFF

更新于 2026-12-15。当前发布版为 **1.4.0**。这轮按任务书完成 1.5.0 第 4 期之一的 Word 遗留和 core 参数校验，改动留在工作区。

## 这一轮

- Word 可以读取 Strict Open XML，简单文档写回为常规 .docx，复杂文档报 `unsupported`。核心改动在 `engines/word/src/{document,package,xml}.rs`。
- `word_compare` 真稿对比交回 862 条修订。拒绝修订后保留分节符的两处空段已经逐处列出。改动在 `engines/word/src/compare/`。
- `word_read` 按编号排批注，修订列上下文和可见空白。批注工具支持插入修订中的锚点，批量有失败时整批不交附件。连续插入保留原文空格。读回内容相同只报告结果。改动在 `engines/word/src/` 的批注、读取、修订、编辑和读回模块。
- core 的未知参数校验递归到声明了 `properties` 的对象。同轮补齐 core 测试夹具，更新 Word 和 PDF 对未知参数的测试。改动在 `core/src/schema.rs`、`core/tests/` 和相应引擎的测试。
- 更新 Word 工具清单、设计和 skill。具体改动、实现选择、测试命令和真稿核对见 `local/tmp/p4-report.md`。

## 验收与下一步

- 真稿对比附件在 `local/tmp/p4-acceptance/p4-compared.docx`。两份原稿只用副本测试。
- Strict 的复杂写法以及删除修订里的批注，请在 Word 内处理。还未用 Word 界面检查输出的显示和修复提示。
- core 77 条、PDF fake 40 条通过。过滤环境相关用例后，Word 全特性 767 条、工作区除 PDF 768 条通过。Clippy、格式和差异检查通过。
- 沙箱拦住本机端口、`textutil` 帮手及 PDF OCR 相关测试。沙箱外复跑申请被自动审批拒绝。全量 `./scripts/check.sh` 留给站主在沙箱外跑。
- 下一轮从第 4 期剩余验收开始。发布用构建、标签和 App 版本顺序见 `ROADMAP.md`。本轮没有安装 CLI、修改 App 或推送。
