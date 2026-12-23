//! AIGC 的每一处原文保留；报告截断、字段按 JSON 对象比较。

use serde_json::{Value, json};

const FIELDS: [&str; 7] = [
    "Label",
    "ContentProducer",
    "ProduceID",
    "ReservedCode1",
    "ContentPropagator",
    "PropagateID",
    "ReservedCode2",
];

#[derive(Debug, Clone, PartialEq)]
pub struct Mark {
    pub place: &'static str,
    pub raw: String,
    pub fields: Value,
}

impl Mark {
    pub fn parse(place: &'static str, raw: String) -> Option<Self> {
        let data: Value = serde_json::from_str(&raw).ok()?;
        let obj = data.get("AIGC").unwrap_or(&data).as_object()?;
        obj.get("Label")?;
        let fields = FIELDS
            .into_iter()
            .map(|key| {
                let value = match obj.get(key) {
                    Some(Value::String(s)) => json!(s),
                    None | Some(Value::Null) => Value::Null,
                    Some(other) => json!(other.to_string()),
                };
                (key.to_string(), value)
            })
            .collect();
        Some(Self {
            place,
            raw,
            fields: Value::Object(fields),
        })
    }

    pub fn explicit(place: &'static str, raw: String, notes: &mut Vec<String>) -> Self {
        if let Some(mark) = Self::parse(place, raw.clone()) {
            return mark;
        }
        notes.push(
            if serde_json::from_str::<Value>(&raw).is_ok() {
                "AIGC 标识的字段没认出，原文照搬"
            } else {
                "AIGC 标识不是合法 JSON，原文照搬"
            }
            .into(),
        );
        Self {
            place,
            raw,
            fields: Value::Object(
                FIELDS
                    .into_iter()
                    .map(|k| (k.into(), Value::Null))
                    .collect(),
            ),
        }
    }

    fn report(&self) -> Value {
        let mut n = self.raw.len().min(4096);
        while !self.raw.is_char_boundary(n) {
            n -= 1;
        }
        json!({"place": self.place, "raw": &self.raw[..n],
            "truncated": n < self.raw.len(), "fields": self.fields})
    }
}

/// EXIF 注释里写的是什么。
pub(crate) enum Comment {
    Mark(Mark),
    Ordinary,
    /// 提到 AIGC，又说不准是不是标识。
    Suspicious,
}

/// 注释什么都可能写：有 `AIGC` 这个键（或就是标识本身）的才是标识，只在某个值里提到的不是。
pub(crate) fn comment(place: &'static str, raw: String, notes: &mut Vec<String>) -> Comment {
    if let Some(mark) = Mark::parse(place, raw.clone()) {
        return Comment::Mark(mark);
    }
    let marked = match serde_json::from_str::<Value>(&raw) {
        Ok(value) => has_key(&value),
        // 写坏的 JSON：`"AIGC":` 还在就当标识
        Err(_) => {
            let keyed = raw
                .match_indices("\"AIGC\"")
                .any(|(i, k)| raw[i + k.len()..].trim_start().starts_with(':'));
            if !keyed && super::extract::possible_marker(raw.as_bytes()) {
                return Comment::Suspicious;
            }
            keyed
        }
    };
    if marked {
        Comment::Mark(Mark::explicit(place, raw, notes))
    } else {
        Comment::Ordinary
    }
}

/// 哪一层有 `AIGC` 键都算，包在字符串里的 JSON 也看。
fn has_key(value: &Value) -> bool {
    match value {
        Value::Object(map) => map
            .iter()
            .any(|(k, v)| k.eq_ignore_ascii_case("AIGC") || has_key(v)),
        Value::Array(list) => list.iter().any(has_key),
        Value::String(s) if s.trim_start().starts_with(['{', '[']) => {
            serde_json::from_str(s).is_ok_and(|v| has_key(&v))
        }
        _ => false,
    }
}

/// 整块要删的东西（不解里面的各种容器）里有没有写法像标识的：带引号的键 `"AIGC":`，`"Label":` 和另一个标识字段的键
/// 同时在，或 TC260 命名空间下有值的 `AIGC` 属性、元素。正文里提到 AIGC 的不算。
pub(crate) fn shaped(raw: &[u8]) -> bool {
    // UTF-16 的去掉 0；各种写法的引号都换成 `"`
    let mut text: String = raw
        .iter()
        .filter(|&&c| c != 0 && c != b'\\')
        .map(|&c| char::from(c).to_ascii_lowercase())
        .collect();
    for (from, to) in [
        ("&amp;", "&"),
        ("&quot;", "\""),
        ("&apos;", "\""),
        ("&#34;", "\""),
        ("&#39;", "\""),
        ("&#x22;", "\""),
        ("&#x27;", "\""),
        ("u0022", "\""),
        ("u0027", "\""),
        ("'", "\""),
    ] {
        if text.contains(from) {
            text = text.replace(from, to);
        }
    }
    let key = |name: &str| {
        let name = name.to_ascii_lowercase();
        text.match_indices(&name).any(|(at, _)| {
            text[..at].ends_with('"')
                && text[at + name.len()..]
                    .strip_prefix('"')
                    .is_some_and(|rest| rest.trim_start().starts_with(':'))
        })
    };
    key("AIGC")
        || key(FIELDS[0]) && FIELDS[1..].iter().any(|name| key(name))
        || text.contains("tc260.org.cn") && property(&text)
}

/// 有值的 `AIGC` 元素，或带前缀的 `AIGC` 属性。
fn property(text: &str) -> bool {
    let word = "aigc";
    text.match_indices(word).any(|(at, _)| {
        let before = &text[..at];
        let name = before.trim_end_matches(|c: char| {
            c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | ':') || c >= '\u{80}'
        });
        let prefix = &before[name.len()..];
        if !prefix.is_empty() && !prefix.ends_with(':') || prefix.starts_with("xmlns") {
            return false;
        }
        let after = &text[at + word.len()..];
        let rest = after.trim_start();
        if name.ends_with('<') {
            let ends = after.starts_with(|c: char| c.is_whitespace() || matches!(c, '>' | '/'));
            let empty = rest.starts_with("/>")
                || rest
                    .strip_prefix('>')
                    .is_some_and(|value| value.trim_start().starts_with("</"));
            return ends && !empty;
        }
        let value = rest.strip_prefix('=').map(str::trim_start);
        !prefix.is_empty()
            && name.ends_with(char::is_whitespace)
            && value.is_some_and(|value| {
                let empty = value.strip_prefix("\"\"").is_some_and(|end| {
                    end.starts_with(|c: char| c.is_whitespace() || matches!(c, '>' | '/'))
                });
                value.starts_with('"') && !empty
            })
    })
}

pub fn report(marks: &[Mark]) -> Value {
    json!({"marks": marks.iter().map(Mark::report).collect::<Vec<_>>(),
        "consistent": marks.windows(2).all(|w| w[0].fields == w[1].fields)})
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_report_truncates_at_character_boundary() {
        let raw =
            json!({"AIGC":{"Label":1,"ProduceID":"中文".repeat(2000),"ReservedCode1":{"a":true}}})
                .to_string();
        let mark = Mark::parse("png_text", raw.clone()).unwrap();
        let report = report(&[mark]);
        let mark = &report["marks"][0];
        assert_eq!(mark["truncated"], true);
        assert!(mark["raw"].as_str().unwrap().len() <= 4096);
        assert_eq!(mark["fields"]["Label"], "1");
        assert_eq!(mark["fields"]["ReservedCode1"], r#"{"a":true}"#);
        assert!(raw.starts_with(mark["raw"].as_str().unwrap()));
    }
}
