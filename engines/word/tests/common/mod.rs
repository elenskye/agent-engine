//! 测试共用的小函数（各测试文件 `mod common;`，用哪几个取哪几个）

#![allow(dead_code)]

use engine_core::Cancel;
use engine_core::call::{LocalHost, Output, ToolError};
use engine_word::Document;
use engine_word::package::Package;
use serde_json::Value;
use sha2::{Digest, Sha256};

/// SHA-256 的十六进制
pub fn hex(b: &[u8]) -> String {
    Sha256::digest(b)
        .iter()
        .map(|x| format!("{x:02x}"))
        .collect()
}

/// .docx 字节里一个部件的 XML
pub fn part(bytes: &[u8], name: &str) -> String {
    Package::read(bytes).unwrap().get_str(name).unwrap()
}

/// 打开的文档里一个部件的 XML
pub fn doc_part(doc: &Document, name: &str) -> String {
    doc.package().get_str(name).unwrap()
}

/// 正文部件的 XML
pub fn main_xml(doc: &Document) -> String {
    doc.package().get_str(doc.main_part()).unwrap()
}

/// 经工具包调一个工具（不问确认、不取消）
pub fn call(name: &str, args: Value) -> Result<Output, ToolError> {
    let host = LocalHost { yes: false };
    let cancel = Cancel::new();
    engine_word::tools::call(name, &args, &host.ctx(&cancel))
}

/// 最小的 `[Content_Types].xml`（只有正文）
pub const MIN_CT: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="xml" ContentType="application/xml"/><Override PartName="/word/document.xml" ContentType="application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml"/></Types>"#;

/// 最小的 `_rels/.rels`（指向 `word/document.xml`）
pub const MIN_RELS: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Id="rId1" Type="http://schemas.openxmlformats.org/officeDocument/2006/relationships/officeDocument" Target="word/document.xml"/></Relationships>"#;

/// 只有正文的 .docx：`document` 是整份 `word/document.xml`
pub fn docx_of(document: &str) -> Vec<u8> {
    let mut pkg = Package::new();
    pkg.set("[Content_Types].xml", MIN_CT.as_bytes().to_vec());
    pkg.set("_rels/.rels", MIN_RELS.as_bytes().to_vec());
    pkg.set("word/document.xml", document.as_bytes().to_vec());
    pkg.write().unwrap()
}

/// 把代码生成的文档交给工具，沿用调用方的文件接口。
pub fn call_docx(name: &str, args: Value, bytes: &[u8]) -> Result<Output, ToolError> {
    struct Input<'a>(&'a [u8]);
    impl engine_core::call::Files for Input<'_> {
        fn read(&self, _: &str) -> Result<Vec<u8>, ToolError> {
            Ok(self.0.to_vec())
        }
    }
    let host = LocalHost::default();
    let cancel = Cancel::new();
    let mut ctx = host.ctx(&cancel);
    let input = Input(bytes);
    ctx.files = &input;
    engine_word::tools::call(name, &args, &ctx)
}
