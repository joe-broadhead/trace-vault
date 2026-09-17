//! Pins the cross-repo Context Pack contract.
//!
//! The schema file in `docs/contracts/` is the single source of truth shared
//! with harness-relay. This test keeps the Rust-side version constant and the
//! schema's own version/required-key set from drifting apart silently.

use std::path::PathBuf;
use tv_domain::CONTEXT_PACK_VERSION;

fn schema_path() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../../docs/contracts/context-pack.v1.schema.json")
}

#[test]
fn schema_file_exists_and_parses() {
    let path = schema_path();
    let raw =
        std::fs::read_to_string(&path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    let v: serde_json::Value =
        serde_json::from_str(&raw).unwrap_or_else(|e| panic!("parse {}: {e}", path.display()));
    assert_eq!(v["$schema"], "https://json-schema.org/draft/2020-12/schema");
}

#[test]
fn schema_version_matches_rust_constant() {
    let raw = std::fs::read_to_string(schema_path()).expect("read schema");
    let v: serde_json::Value = serde_json::from_str(&raw).expect("parse schema");
    assert_eq!(
        v["properties"]["pack_version"]["const"], CONTEXT_PACK_VERSION,
        "docs/contracts/context-pack.v1.schema.json pack_version must match CONTEXT_PACK_VERSION"
    );
    assert_eq!(v["title"], "trace-vault Context Pack v1");
}

#[test]
fn schema_requires_the_frozen_top_level_keys() {
    let raw = std::fs::read_to_string(schema_path()).expect("read schema");
    let v: serde_json::Value = serde_json::from_str(&raw).expect("parse schema");
    let required: Vec<&str> = v["required"]
        .as_array()
        .expect("required array")
        .iter()
        .map(|x| x.as_str().expect("string"))
        .collect();
    for key in [
        "pack_version",
        "pack_id",
        "generated_at",
        "budget",
        "origin",
        "turns",
        "redaction",
        "integrity",
    ] {
        assert!(
            required.contains(&key),
            "Context Pack v1 must require `{key}`; required = {required:?}"
        );
    }
}

#[test]
fn schema_is_closed_at_top_level() {
    let raw = std::fs::read_to_string(schema_path()).expect("read schema");
    let v: serde_json::Value = serde_json::from_str(&raw).expect("parse schema");
    assert_eq!(
        v["additionalProperties"], false,
        "top-level additionalProperties must be false so a future field is a deliberate contract change"
    );
}
