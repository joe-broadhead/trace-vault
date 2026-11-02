//! Deterministic ids: each is a kind prefix plus a SHA-256 over the canonical
//! encoding of the parts that identify the entity.

use crate::encoding::canonical_json_bytes;
use crate::hash::ContentHash;
use serde::{Deserialize, Serialize};
use serde_json::json;

/// Deterministic ID derived from a stable input material.
#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct DeterministicId(String);

impl DeterministicId {
    pub fn from_parts(kind: &str, parts: &[&str]) -> Self {
        let material = json!({
            "kind": kind,
            "parts": parts,
        });
        let bytes = canonical_json_bytes(&material).expect("json object");
        let hash = ContentHash::sha256_bytes(&bytes);
        Self(format!("{kind}_{}", &hash.hex[..32]))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    pub fn into_string(self) -> String {
        self.0
    }
}

/// Raw record identity: installation + source + coordinate + content hash.
pub fn raw_record_id(
    installation_id: &str,
    source_id: &str,
    coordinate: &str,
    content_hash: &ContentHash,
) -> DeterministicId {
    DeterministicId::from_parts(
        "raw",
        &[
            installation_id,
            source_id,
            coordinate,
            content_hash.hex.as_str(),
        ],
    )
}

/// Installation identity from stable machine+user+roots fingerprint.
pub fn installation_id(fingerprint_parts: &[&str]) -> DeterministicId {
    DeterministicId::from_parts("inst", fingerprint_parts)
}

/// Source object identity.
pub fn source_id(installation_id: &str, provider: &str, path: &str, kind: &str) -> DeterministicId {
    DeterministicId::from_parts("src", &[installation_id, provider, kind, path])
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hash::ContentHash;

    #[test]
    fn deterministic() {
        let h = ContentHash::sha256_bytes(b"x");
        let a = raw_record_id("i", "s", "off:0", &h);
        let b = raw_record_id("i", "s", "off:0", &h);
        assert_eq!(a, b);
        let c = raw_record_id("i", "s", "off:1", &h);
        assert_ne!(a, c);

        let id1 = DeterministicId::from_parts("evt", &["sess", "provider", "native-1"]);
        let id2 = DeterministicId::from_parts("evt", &["sess", "provider", "native-1"]);
        let id3 = DeterministicId::from_parts("evt", &["sess", "provider", "native-2"]);
        assert_eq!(id1, id2);
        assert_ne!(id1, id3);
    }

    #[test]
    fn ids_are_short_and_never_empty() {
        for i in 0..50 {
            let id = DeterministicId::from_parts("t", &[&i.to_string(), "x"]);
            assert!(!id.as_str().is_empty());
            assert!(id.as_str().len() < 128, "{}", id.as_str());
        }
    }
}
