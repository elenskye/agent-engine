# PPT 代码生成样本

运行 `cargo run -p engine-ppt --features samples --example ppt_samples` 生成到本目录的 `out/`。

| 文件 | 核对内容 |
| --- | --- |
| report.pptx | 十二页课题汇报、六版式、表格、组合图和饼图、图片、备注、新式批注、节、放映 |
| shows.pptx | 八页：两个节、自定义放映、页间跳转、两页共用一张图、图表和工作簿、身份号；改页用它 |
| groups.pptx | 组合编号、组合嵌套、旋转、翻转 |
| masters.pptx | 多套母版和主题、重名版式、同类占位符、颜色映射 |
| legacy-comments.pptx | 两位作者的老式批注 |
| alternate.pptx | AlternateContent、公式、瀑布图、回退图片、SmartArt |
| strict.pptx | Strict 命名空间与关系 |
| long.pptx | 六十页、两万字文本框、40×8 表格 |
| wide43.pptx | 4:3、英文正文、继承母版项目符号 |
| template.potx | 4:3 模板主部件类型 |
| default.pptx | 自带的默认模板（`template::builtin()`），十二个版式各一页示例 |

样本全部由 Rust 生成，ZIP 顺序和时间固定。真 PowerPoint 打开及另存核对需在沙箱外完成。
