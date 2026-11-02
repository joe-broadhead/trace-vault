//! Capability manifests: what each adapter reads and which rows it emits.

use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct CapabilityManifest {
    pub adapter_api_version: String,
    pub name: String,
    pub provider: String,
    pub parser_version: String,
    pub source_kinds: Vec<String>,
    /// Native parent or branch link recorded by this adapter.
    pub supports_branches: bool,
    /// Subagent relationship emitted by this adapter.
    pub supports_subagents: bool,
    /// Paired tool-call and tool-result rows emitted by this adapter.
    pub supports_tool_pairing: bool,
    pub supports_native_ids: bool,
    pub privacy_classes: Vec<String>,
    pub max_record_bytes: u64,
    pub schema_fingerprints: Vec<String>,
}

impl CapabilityManifest {
    #[allow(clippy::too_many_arguments)]
    pub fn new(
        name: &str,
        parser_version: &str,
        source_kinds: Vec<String>,
        supports_branches: bool,
        supports_subagents: bool,
        supports_tool_pairing: bool,
        max_record_bytes: u64,
        schema_fingerprints: Vec<String>,
    ) -> Self {
        Self {
            adapter_api_version: tv_domain::ADAPTER_API_VERSION.into(),
            name: name.into(),
            provider: name.into(),
            parser_version: parser_version.into(),
            source_kinds,
            supports_branches,
            supports_subagents,
            supports_tool_pairing,
            supports_native_ids: true,
            privacy_classes: vec!["raw".into(), "metadata".into()],
            max_record_bytes,
            schema_fingerprints,
        }
    }

    pub fn reference_jsonl() -> Self {
        Self::new(
            "reference",
            "0.1.0",
            vec!["jsonl_file".into()],
            false,
            false,
            false,
            16 * 1024 * 1024,
            vec!["reference-jsonl-v1".into()],
        )
    }

    pub fn reference_sqlite() -> Self {
        Self::new(
            "reference-sqlite",
            "0.1.0",
            vec!["sqlite_db".into()],
            false,
            false,
            false,
            16 * 1024 * 1024,
            vec!["reference-sqlite-v1".into()],
        )
    }
}
