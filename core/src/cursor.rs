//! 分页位置绑定本次读到的内容。标记只用来认版本。

use crate::call::ToolError;
use serde_json::Value;

pub fn stale() -> ToolError {
    ToolError::new(
        "stale_cursor",
        "续取位置已失效。",
        "去掉续取参数，从头读取。",
        true,
    )
}

pub fn check<T: PartialEq>(given: Option<T>, expected: T) -> Result<(), ToolError> {
    if given.is_some_and(|v| v != expected) {
        return Err(stale());
    }
    Ok(())
}

/// 旧游标保留原来的分隔符和字段次序，末尾是数字位置。
pub fn encode(version: &str, separator: char, offset: impl std::fmt::Display) -> String {
    format!("{version}{separator}{offset}")
}

pub fn decode<T: std::str::FromStr>(cursor: &str, separator: char) -> Option<(&str, T)> {
    let (version, offset) = cursor.rsplit_once(separator)?;
    Some((version, offset.parse().ok()?))
}

/// 将一条分节位置放进可直接并入参数的对象。
pub fn after(cursor: impl serde::Serialize) -> Value {
    serde_json::json!({"after":cursor})
}

/// 只绑定读到的字节，原有位置参数仍可独立使用。
pub struct Stamp(String);

impl Stamp {
    pub fn new(args: &Value, bytes: &[u8]) -> Result<Self, ToolError> {
        let tag = format!("{:016x}", crate::stable_id::fnv1a64(bytes));
        if let Some(given) = args.get("stamp")
            && given.as_str() != Some(tag.as_str())
        {
            return Err(stale());
        }
        Ok(Self(tag))
    }

    pub fn bind(&self, mut position: Value) -> Value {
        position["stamp"] = Value::String(self.0.clone());
        position
    }
}

#[test]
fn changed_bytes_invalidate_old_position() {
    let args = serde_json::json!({});
    let next = Stamp::new(&args, b"abc")
        .unwrap()
        .bind(serde_json::json!({"offset":3}));
    assert_eq!(next["offset"], 3);
    Stamp::new(&next, b"abc").unwrap();
    let old = encode("doc.2", '.', 3);
    assert_eq!(decode::<usize>(&old, '.'), Some(("doc.2", 3)));
    assert_eq!(decode::<usize>("doc.x", '.'), None);
    assert_eq!(
        Stamp::new(&next, b"abd").err().unwrap().kind,
        "stale_cursor"
    );
}
