//! Canonical JSON encoding (sorted keys, no insignificant whitespace) used for
//! every content hash and deterministic id, and SQLite file URIs.

use crate::error::{DomainError, DomainResult};
use serde::Serialize;
use serde_json::{Map, Value};
use std::path::Path;

/// Build a SQLite `file:` URI that opens `path` read-only.
///
/// SQLite's URI parser does not accept Windows backslashes, so a naive
/// `file:C:\...` URI silently fails to open on Windows. Normalize `\` to `/`,
/// prefix a `/` for a Windows drive path, and percent-encode the characters
/// that would otherwise terminate or mis-parse the URI.
pub fn sqlite_file_uri(path: &Path) -> String {
    let raw = path.to_string_lossy();
    // Strip the Windows verbatim prefix (`\\?\` / `//?/`): SQLite would otherwise
    // parse `//?/...` as a URI authority and reject it.
    let stripped = raw
        .strip_prefix(r"\\?\")
        .or_else(|| raw.strip_prefix("//?/"))
        .unwrap_or(&raw);
    // Percent-encode reserved characters. `%` first so the others aren't
    // double-encoded.
    let s = stripped
        .replace('\\', "/")
        .replace('%', "%25")
        .replace('#', "%23")
        .replace('?', "%3F")
        .replace(' ', "%20");
    let body = if s.starts_with('/') {
        // Unix absolute (`/tmp/...`) or UNC (`//server/share/...`).
        s
    } else if s.as_bytes().get(1) == Some(&b':') {
        // Windows drive path (`C:/Users/...`) -> `file:/C:/Users/...`.
        format!("/{s}")
    } else {
        s
    };
    format!("file:{body}?mode=ro")
}

/// RFC 8785-inspired canonical JSON: object keys sorted recursively, no whitespace.
pub fn canonical_json_bytes<T: Serialize>(value: &T) -> DomainResult<Vec<u8>> {
    let v = serde_json::to_value(value).map_err(|e| DomainError::Encoding(e.to_string()))?;
    let sorted = sort_value(v);
    serde_json::to_vec(&sorted).map_err(|e| DomainError::Encoding(e.to_string()))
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
    fn sqlite_uri_is_windows_safe() {
        assert_eq!(
            sqlite_file_uri(Path::new("/tmp/a.db")),
            "file:/tmp/a.db?mode=ro"
        );
        assert_eq!(
            sqlite_file_uri(Path::new("C:\\Users\\me\\a.db")),
            "file:/C:/Users/me/a.db?mode=ro"
        );
        assert_eq!(
            sqlite_file_uri(Path::new("/tmp/a b#c?.db")),
            "file:/tmp/a%20b%23c%3F.db?mode=ro"
        );
        // The Windows verbatim prefix `\\?\` must be stripped, not turned into
        // a URI authority (`//?/...` -> "invalid uri authority").
        assert_eq!(
            sqlite_file_uri(Path::new(r"\\?\C:\Users\me\a.db")),
            "file:/C:/Users/me/a.db?mode=ro"
        );
    }

    #[test]
    fn key_order_independent() {
        let a = json!({"b": 1, "a": 2, "nested": {"z": 1, "y": {"d": 3, "c": 4}}});
        let b = json!({"nested": {"y": {"c": 4, "d": 3}, "z": 1}, "a": 2, "b": 1});
        let ca = canonical_json_bytes(&a).unwrap();
        let cb = canonical_json_bytes(&b).unwrap();
        assert_eq!(ca, cb);
        assert_eq!(
            std::str::from_utf8(&ca).unwrap(),
            r#"{"a":2,"b":1,"nested":{"y":{"c":4,"d":3},"z":1}}"#
        );
        assert_eq!(
            crate::hash::ContentHash::sha256_bytes(&ca),
            crate::hash::ContentHash::sha256_bytes(&cb)
        );
        let c = json!({"a": 2, "b": 2});
        assert_ne!(ca, canonical_json_bytes(&c).unwrap());
    }
}
