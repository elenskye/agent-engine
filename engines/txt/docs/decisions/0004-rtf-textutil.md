# 0004 RTF 用系统的 textutil，不用 AppKit

2026-11-27 本机 Claude 定（设计稿 §8 留到 v0.2 Phase 4 实测再定的事；不加依赖，不用问站主）。

## 实测（M3 Pro，release）

| 文件 | `textutil`（子进程，从标准输入读） | `NSAttributedString(data:options:.rtf)`（进程内，Swift） |
| --- | --- | --- |
| 154 字节的手写 RTF | 约 54 ms / 次（几乎全是起进程） | 不到 1 ms |
| 3.3 MB 的 RTF（62 万字，textutil 从 txt 转出来的） | 199 ms | 109 ms |

## 定

- 用 `/usr/bin/textutil -stdin -format rtf -convert txt -encoding UTF-8 -stdout`：字节从标准输入交，不写临时文件；输入、输出各一条线程免得管道卡住；等的时候每 5 ms 查一次取消，取消就杀掉子进程。
- 差几十毫秒，对模型调一次工具无所谓；换来的是不加 `objc2-app-kit`、不写 `unsafe`，非 macOS 照样编得过（交 `unsupported`）。
- textutil 读坏文件时退出码也是 0，只在 stderr 写「Error reading stdin」：没有输出、stderr 有话就报 `damaged`。
- 只交文字，粗体、颜色、表格线不留；位置是转出来的文字的行号。

## 以后

要是哪个 App 一次读成百上千个 RTF（知识库批量导入），再考虑进程内的 AppKit，写新决定。
