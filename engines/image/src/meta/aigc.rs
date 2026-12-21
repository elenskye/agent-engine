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
        notes.push("AIGC 标识不是合法 JSON，原文照搬".into());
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
