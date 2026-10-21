use crate::providers::{
    ClaudeCodeAdapter, CodexAdapter, DshAdapter, GooseAdapter, GrokAdapter, HermesAdapter,
    OpenClawAdapter, OpenCodeAdapter, PiAdapter, PiDurableAdapter, PrimeAdapter,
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
    m.insert("goose".into(), Box::new(GooseAdapter));
    m.insert("prime".into(), Box::new(PrimeAdapter));
    m.insert("pi-durable".into(), Box::new(PiDurableAdapter));
    m.insert("dsh".into(), Box::new(DshAdapter));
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

#[cfg(test)]
mod tests {
    use super::{get, list_manifests};

    #[test]
    fn capability_flags_match_emitted_rows() {
        let manifests = list_manifests();
        let flag = |name: &str| {
            let m = manifests
                .iter()
                .find(|m| m.provider == name)
                .unwrap_or_else(|| panic!("missing {name}"));
            (
                m.supports_branches,
                m.supports_subagents,
                m.supports_tool_pairing,
            )
        };
        assert_eq!(flag("pi"), (true, false, true));
        assert_eq!(flag("claude-code"), (true, false, true));
        assert_eq!(flag("codex"), (false, false, true));
        assert_eq!(flag("grok"), (false, false, true));
        assert_eq!(flag("opencode"), (true, false, false));
        assert!(get("startrace").is_none());
        assert!(get("generic").is_none());
        assert_eq!(flag("hermes"), (true, false, false));
        assert_eq!(flag("openclaw"), (true, true, false));
        assert_eq!(flag("goose"), (false, false, true));
        assert_eq!(flag("prime"), (true, false, true));
        assert_eq!(flag("pi-durable"), (true, false, true));
        assert_eq!(flag("dsh"), (false, false, true));
    }
}
