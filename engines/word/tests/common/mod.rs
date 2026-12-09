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
