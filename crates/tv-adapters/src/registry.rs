use crate::providers::{
    ClaudeCodeAdapter, CodexAdapter, GrokAdapter, HermesAdapter, OpenClawAdapter, OpenCodeAdapter,
    PiAdapter, StarTraceAdapter,
};
use crate::reference::{ReferenceJsonlAdapter, ReferenceSqliteAdapter};
use crate::sdk::Adapter;
use std::collections::HashMap;
use std::sync::OnceLock;

static REGISTRY: OnceLock<HashMap<String, Box<dyn Adapter>>> = OnceLock::new();

fn build() -> HashMap<String, Box<dyn Adapter>> {
    let mut m: HashMap<String, Box<dyn Adapter>> = HashMap::new();
    m.insert("reference".into(), Box::new(ReferenceJsonlAdapter));
    m.insert("reference-sqlite".into(), Box::new(ReferenceSqliteAdapter));
    m.insert("pi".into(), Box::new(PiAdapter));
    m.insert("claude-code".into(), Box::new(ClaudeCodeAdapter));
    m.insert("codex".into(), Box::new(CodexAdapter));
    m.insert("grok".into(), Box::new(GrokAdapter));
    m.insert("opencode".into(), Box::new(OpenCodeAdapter));
    m.insert("hermes".into(), Box::new(HermesAdapter));
    m.insert("openclaw".into(), Box::new(OpenClawAdapter));
    m.insert(
        "startrace".into(),
        Box::new(StarTraceAdapter {
            include_evaluator: true,
        }),
    );
    m
}

pub fn get(name: &str) -> Option<&'static dyn Adapter> {
    let reg = REGISTRY.get_or_init(build);
    reg.get(name).map(|b| b.as_ref())
}

pub fn list_manifests() -> Vec<crate::capability::CapabilityManifest> {
    let reg = REGISTRY.get_or_init(build);
    let mut names: Vec<_> = reg.keys().cloned().collect();
    names.sort();
    names
        .into_iter()
        .filter_map(|n| reg.get(&n).map(|a| a.capabilities()))
        .collect()
}

/// Machine-readable provider support matrix for docs/CI.
pub fn support_matrix() -> serde_json::Value {
    let manifests = list_manifests();
    serde_json::json!({
        "contract": tv_domain::ADAPTER_API_VERSION,
        "generated_by": "tv-adapters::registry::support_matrix",
        "providers": manifests,
    })
}
