use crate::error::{DomainError, DomainResult};
use serde::Serialize;
use serde_json::{Map, Value};

/// RFC 8785-inspired canonical JSON: object keys sorted recursively, no whitespace.
pub fn canonical_json_bytes<T: Serialize>(value: &T) -> DomainResult<Vec<u8>> {
    let v = serde_json::to_value(value).map_err(|e| DomainError::Encoding(e.to_string()))?;
    let sorted = sort_value(v);
    serde_json::to_vec(&sorted).map_err(|e| DomainError::Encoding(e.to_string()))
}

pub fn canonical_json_string<T: Serialize>(value: &T) -> DomainResult<String> {
    let bytes = canonical_json_bytes(value)?;
    String::from_utf8(bytes).map_err(|e| DomainError::Encoding(e.to_string()))
}

fn sort_value(v: Value) -> Value {
    match v {
        Value::Object(map) => {
            let mut keys: Vec<_> = map.keys().cloned().collect();
            keys.sort();
            let mut out = Map::new();
            for k in keys {
                if let Some(val) = map.get(&k) {
                    out.insert(k, sort_value(val.clone()));
                }
            }
            Value::Object(out)
        }
        Value::Array(items) => Value::Array(items.into_iter().map(sort_value).collect()),
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn key_order_independent() {
        let a = json!({"b": 1, "a": 2});
        let b = json!({"a": 2, "b": 1});
        assert_eq!(
            canonical_json_bytes(&a).unwrap(),
            canonical_json_bytes(&b).unwrap()
        );
    }
}
