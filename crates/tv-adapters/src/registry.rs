use crate::reference::{ReferenceJsonlAdapter, ReferenceSqliteAdapter};
use crate::sdk::Adapter;
use std::collections::HashMap;
use std::sync::OnceLock;

static REGISTRY: OnceLock<HashMap<String, Box<dyn Adapter>>> = OnceLock::new();

fn build() -> HashMap<String, Box<dyn Adapter>> {
    let mut m: HashMap<String, Box<dyn Adapter>> = HashMap::new();
    m.insert("reference".into(), Box::new(ReferenceJsonlAdapter));
    m.insert("reference-sqlite".into(), Box::new(ReferenceSqliteAdapter));
    // Provider names map to reference until M2 real adapters
    for p in [
        "pi",
        "claude-code",
        "codex",
        "grok",
        "startrace",
        "opencode",
        "hermes",
        "openclaw",
    ] {
        // placeholder: jsonl providers use reference until specialized
        if matches!(p, "opencode" | "hermes" | "openclaw" | "startrace") {
            m.insert(p.into(), Box::new(ReferenceSqliteAdapter));
        } else {
            m.insert(p.into(), Box::new(ReferenceJsonlAdapter));
        }
    }
    m
}

pub fn get(name: &str) -> Option<&'static dyn Adapter> {
    let reg = REGISTRY.get_or_init(build);
    reg.get(name).map(|b| b.as_ref())
}

pub fn list_manifests() -> Vec<crate::capability::CapabilityManifest> {
    let reg = REGISTRY.get_or_init(build);
    let mut v: Vec<_> = reg.values().map(|a| a.capabilities()).collect();
    v.sort_by(|a, b| a.name.cmp(&b.name));
    v.dedup_by(|a, b| a.name == b.name);
    // only unique by name
    let mut seen = std::collections::HashSet::new();
    v.retain(|m| seen.insert(m.name.clone()));
    v
}
