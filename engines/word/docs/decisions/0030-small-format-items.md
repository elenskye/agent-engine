# 0030 排版小项：四线表合计线的粗细、脚注接续分隔线、摘要字数的两种数法

2026-12-09，agent-engine 1.2.0 第 14 期（C 块）。范围是 `0013` 定的 v0.4 已知问题里的三小项，设计稿 §6.1。代码在 `src/spec.rs`（新字段）、
`src/structure.rs`（排）、`src/verify_structure.rs`、`src/verify_extras.rs`（核对）、`src/checks.rs`（摘要字数），测试在 `tests/format_rules.rs`。

## 站主定的

- 三样都做（`0013`）：四线表合计线粗细能写进规范；脚注接续分隔线跟着改；摘要字数可选 Word 的算法，默认照旧（排版报告和 Pith 一样），v0.6 接 Pith 时再定用哪种。
- 规范、计划只加可选字段；规范没写新字段时和原来逐字节一样（`format_baseline`、`real_format` 照过）。

## 做法

- **合计线**：`structure.four_line_rule_pt`（磅，可选，默认 0.75）。合计行上边、倒数第二行下边都写这个粗细（`w:sz` = 磅 × 8，夹在 2–96）；
  栏目线、顶线、底线不变。写 0.75 和不写排出的文件逐字节一样，报告只在写了时多记一笔（`StructReport.four_line_rule_pt`），Markdown 写「加了一条 N 磅的线」。
  核对（`check_table`）分开认：栏目线还得是 0.75，合计线得是规范的粗细，合计行上边同样粗；合计行紧挨表头时栏目线就是那条线、按 0.75 认。
- **接续分隔线**：`footnote_separator.continuation`（可选，不写是改，`false` 不动）。和分隔线同一个办法：去掉 Word 画的那条（`w:continuationSeparator`），
  段落改下边框（实线、规范的粗细），线长照 Word 默认的版心全宽（左右缩进 0）。只改脚注部件；尾注的不动。报告 `StructReport.footnote_continuation`，
  Markdown 写「接续分隔线同样粗、版心全宽」（没改时照旧写「接续分隔线没动」）。
  核对多一项「脚注接续分隔线」（排版前有接续分隔符才查）：Word 的线不在了、有下边框、实线、粗细对、左缩进 0、线长 = 版心宽（±2 twips）；分隔线那项照旧。
- **摘要字数**：`checks::Method`（`pith` 默认 / `word`）。`word_check` 每项可加 `method`；`checks::run_with` 收它，`run`、`run_in` 照旧（就是 `pith`）。
  `word` 用同一批段落（「摘要」标题后、关键词前有字的段，和 `pith` 一样认），每段按 `wordcount::paragraphs`（Word「字数统计」的算法：连自动编号、
  看 run 上的东亚提示、破折号当空白）加起来，等于在 Word 里选中这几段数的字。规范顶层加 `abstract_zh_chars_method`，同样可选。

## 本机 Claude 定的

- **字段名和位置**：合计线粗细放在 `structure` 下、和 `four_line_tables` 挨着（设计稿原来定的名字）；接续分隔线的开关放在 `footnote_separator` 里叫 `continuation`；
  规范里的数法叫 `abstract_zh_chars_method`、放在规范顶层（规范里没有「只检查」的清单，放顶层最短），**排版不看它**，是给调用方（Pith）照规范数摘要时用的。
- **`four_line_rule_pt` 没开 `four_line_tables` 时报 `bad_spec`**，和「四线表要和三线表一起开」一个规矩；粗细要在 0–6 磅（Word 边框的上限）。
- **接续分隔线默认跟着改**（设计稿原来就定「写了 `footnote_separator` 时也改」）：写过 `footnote_separator` 的旧规范排出来，脚注部件会多改这一条；
  这类规范是 v0.4 新补的字段，不在 Pith 的对照里，`format_baseline` 不受影响。
- **`method` 写在别的项上不看**，不报错（清单里写了只对 `abstract_zh_chars`）；写了不认的值报 `bad_args`。
- **`word` 数法的范围**照 `pith` 的认法，不另认段落：两种数法只差在怎么数，报告里的段数一样。

## 没做的

- 尾注的分隔线、接续分隔线（规范没有尾注分隔线的写法）。
- 接续分隔线的长度另设（照 Word 默认的版心全宽，不收 `length_*`）。
- 「接续标记」（`w:continuationNotice`，脚注跨页时的「接下页」字样）不动。
- 默认数法不改（v0.6 接 Pith 时再定）。

## 验收

- `tests/format_rules.rs` 9 个：不写和写 0.75 排出的文件一样；1 磅的合计线排对、核对认；合计线写成 0.75、合计行上边粗细不对、栏目线写粗了，核对都拦下；
  `four_line_rule_pt` 没开四线表、0、7 磅都报 `bad_spec`；接续分隔线跟着改（全宽、同样粗、尾注的不动）、`continuation: false` 不动；
  接续分隔线粗细不对、不是全宽、Word 的线回来了、下边框没了，核对都只报「脚注接续分隔线」；摘要两种数法（合成样本 `build_abstract`：
  破折号、带东亚提示的弯引号、编号「（1）」，pith 19、word 21）；规范的 `abstract_zh_chars_method` 读写、不认的值不收。`tests/extras.rs` 的旧断言
  「接续分隔线不动」改成跟着改。`tools/word_check.json` 多一个例子（`method: word`，21 字 ✓）。
- 真实副本：`real_tools` 两份论文的摘要两种数法都数得出（终稿 497 / 497、完整稿 481 / 481，这两份里没有让两种数法不同的字）；
  `real_extras` 14 份全过，有脚注的 13 份接续分隔线都跟着改、核对全符合（没脚注的 1 份没动），公开样本里三份有合计行（默认 0.75）；
  `real_format`（和 Pith 逐字节一样）、`real_word_count` 照过。
- 借本机 Word（`word_draws_total_rules_and_separators`，走 core 的槽位）：合计线 1.5 磅的四线表、跨页的长脚注各导出 PDF 看页图——合计线和顶线、底线一样粗，
  栏目线细；分隔线四分之一版心、1.5 磅。**Mac 版 Word 导出 PDF 时，接着排到下一页的脚注上面画的也是分隔符那条**（没排的原样也这样），
  接续分隔线在页图上看不出；所以再让 Word 另存一遍、读它写回的 XML：跟着改的那份接续分隔符是 1.5 磅下边框、没有 Word 的线（Word 认、原样留着），
  `continuation: false` 和没排的还是 Word 的线。
