//! The registered adapters, looked up by provider id.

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

/// Provider id stored on a session.
///
/// `claude` is the historical gateway selector and is `claude-code` in the
/// vault. `opencode2` is a removed selector for the same OpenCode store.
/// Any other name, including `reference` and `reference-sqlite`, is unchanged.
pub fn canonical_provider(name: &str) -> &str {
    match name {
        "claude" => "claude-code",
        "opencode2" => "opencode",
        other => other,
    }
}

/// The adapter for a provider id or one of its aliases (`claude`,
/// `opencode2`).
pub fn get(name: &str) -> Option<&'static dyn Adapter> {
    let reg = REGISTRY.get_or_init(build);
    reg.get(canonical_provider(name)).map(|b| b.as_ref())
}

/// Every registered adapter's capability manifest.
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
    use super::{canonical_provider, get, list_manifests};

    /// Pins each manifest's declared flags and the alias lookups. It does
    /// not run fixtures, so it cannot catch a flag that disagrees with what
    /// the adapter emits.
    #[test]
    fn manifest_flags_and_provider_aliases_are_pinned() {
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
        assert_eq!(flag("claude-code"), (true, true, true));
        assert_eq!(flag("codex"), (false, false, true));
        assert_eq!(flag("grok"), (false, false, true));
        assert_eq!(flag("opencode"), (true, false, false));
        assert!(get("startrace").is_none());
        assert!(get("generic").is_none());
        assert_eq!(get("claude").unwrap().name(), "claude-code");
        assert_eq!(get("claude-code").unwrap().name(), "claude-code");
        assert_eq!(get("opencode2").unwrap().name(), "opencode");
        assert_eq!(canonical_provider("pi"), "pi");
        assert_eq!(
            manifests
                .iter()
                .filter(|m| m.provider == "claude-code")
                .count(),
            1
        );
        assert!(manifests.iter().all(|m| m.provider != "claude"));
        assert_eq!(flag("hermes"), (true, false, false));
        assert_eq!(flag("openclaw"), (true, true, false));
        assert_eq!(flag("goose"), (false, false, true));
        assert_eq!(flag("prime"), (true, false, true));
        assert_eq!(flag("pi-durable"), (true, false, true));
        assert_eq!(flag("dsh"), (false, false, true));
    }
}
