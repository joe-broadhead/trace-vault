use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CapabilityManifest {
    pub adapter_api_version: String,
    pub name: String,
    pub provider: String,
    pub parser_version: String,
    pub source_kinds: Vec<String>,
    pub supports_branches: bool,
    pub supports_subagents: bool,
    pub supports_tool_pairing: bool,
    pub supports_native_ids: bool,
    pub privacy_classes: Vec<String>,
    pub max_record_bytes: u64,
    pub schema_fingerprints: Vec<String>,
}

impl CapabilityManifest {
    pub fn reference_jsonl() -> Self {
        Self {
            adapter_api_version: tv_domain::ADAPTER_API_VERSION.into(),
            name: "reference".into(),
            provider: "reference".into(),
            parser_version: "0.1.0".into(),
            source_kinds: vec!["jsonl_file".into()],
            supports_branches: false,
            supports_subagents: false,
            supports_tool_pairing: false,
            supports_native_ids: true,
            privacy_classes: vec!["raw".into(), "metadata".into()],
            max_record_bytes: 16 * 1024 * 1024,
            schema_fingerprints: vec!["reference-jsonl-v1".into()],
        }
    }

    pub fn reference_sqlite() -> Self {
        Self {
            adapter_api_version: tv_domain::ADAPTER_API_VERSION.into(),
            name: "reference-sqlite".into(),
            provider: "reference-sqlite".into(),
            parser_version: "0.1.0".into(),
            source_kinds: vec!["sqlite_db".into()],
            supports_branches: false,
            supports_subagents: false,
            supports_tool_pairing: false,
            supports_native_ids: true,
            privacy_classes: vec!["raw".into(), "metadata".into()],
            max_record_bytes: 16 * 1024 * 1024,
            schema_fingerprints: vec!["reference-sqlite-v1".into()],
        }
    }
}
