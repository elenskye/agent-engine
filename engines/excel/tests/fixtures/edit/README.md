# Pomelo 写入对照

样本来自 Pomelo `b35b3f6` 的 `src-tauri/src/youzi/excel.rs`。从该文件的原实现单独运行生成，沿用引擎锁定的 zip 9.9.0、quick-xml 0.42.0 和 calamine 0.38.0，未调用引擎写入器。所有数据均为生成样本。

- `edit-input.xlsx` 是原来的 `tests::sample_xlsx()`。
- `edit-output.xlsx` 是原 `excel_samples` 操作序列产生的工作簿。编辑包含共享公式、添加日期样式、重写引用和删除计算链。
- `create-output.xlsx` 是原 `excel_samples` 的「十月开销」新建输出。

`ooxml_edit::tests::pomelo_byte_baseline` 逐字节比较两个输出。原样本先修改再删除同一行，编辑对照直接调用写入器重放该序列。公开编辑入口会在预览中拒绝这样的冲突。

`public-edit-output.xlsx` 由原实现对同一输入改 `B3=3200`、`F3=2026-12-25`，在第 5 行后插入「物业费、150」，再删除原第 4 行生成。公开编辑入口完成独立核对后与它逐字节比较。
