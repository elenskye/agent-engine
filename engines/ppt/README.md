# engine-ppt

给 Agent 用的演示文稿引擎。读 .pptx、.pptm、.potx、.ppsx（含 Strict），给全篇概览、按页正文、表格、图表缓存、图片、备注和批注；统一按词句查找，含替代文字、图表缓存、超链接地址、节名和自定义放映名。隐藏页计入物理页码，元素用文件里的编号定位。照模板新建整份（自带一份十二个版式的默认模板），写完独立核对并体检。改已有 .pptx：加、删、挪、复制、隐藏页，换版式，换字、格子、备注，增改表格、图片、形状和原生图表，只动点到的地方，节、放映、批注跟着走。对照原样副本读回用户修改、检查内容指纹、报告统一候选。全部在本机。借 PowerPoint、Keynote 只读 .ppt 和 .key（含包目录），也可出页图、缩略总览；只做体检不用借软件。.ppt 内外链的图可能由 PowerPoint 自己去取。

## 引用

开发中用工作区路径；1.6.0 发版后可钉 tag。

```toml
engine-ppt = { git = "https://github.com/elenskye/agent-engine", tag = "v1.6.0" }
```

给 Agent 的工具见 `docs/toolkit.md`，Rust 入口是 `Document::open`、`Document::read`、`Document::find`、`template::info`、`edit::create`、`edit::edit`、`edit::change`、`edit::chart`、`check::check`、`readback::{run, fingerprint, same_content}`。

## 样本

```sh
cargo run -p engine-ppt --features samples --example ppt_samples
cargo test -p engine-ppt --features samples
```

代码生成样本在 `samples/out/`，真实文稿副本在仓库根的 `local/ppt/`。
