//! Shared black-box adapter conformance suite.

use crate::providers::{
    ClaudeCodeAdapter, CodexAdapter, DshAdapter, GooseAdapter, GrokAdapter, HermesAdapter,
    OpenClawAdapter, OpenCodeAdapter, PiAdapter, PiDurableAdapter, PrimeAdapter,
};
use crate::reference::ReferenceJsonlAdapter;
use crate::registry;
use crate::sdk::{Adapter, AdapterContext, JsonlLine};
use serde::Serialize;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use tv_domain::hash::ContentHash;
use tv_domain::raw::ParseState;
use tv_domain::source::{SourceCursor, SourceKind, SourceObject};

#[derive(Debug, Serialize)]
pub struct ConformanceReport {
    pub adapter: String,
    pub parser_version: String,
    pub passed: bool,
    pub cases: Vec<CaseResult>,
}

#[derive(Debug, Serialize)]
pub struct CaseResult {
    pub name: String,
    pub ok: bool,
    pub detail: String,
}

#[derive(Debug, Serialize)]
pub struct MultiConformanceReport {
    pub passed: bool,
    pub reports: Vec<ConformanceReport>,
    pub matrix: serde_json::Value,
}

/// The committed SQLite fixtures, embedded so an installed binary can run
/// the suite without the source tree.
const SQLITE_FIXTURES: &[(&str, &[u8])] = &[
    (
        "opencode/opencode.db",
        include_bytes!("../../../fixtures/providers/opencode/opencode.db"),
    ),
    (
        "hermes/state.db",
        include_bytes!("../../../fixtures/providers/hermes/state.db"),
    ),
    (
        "openclaw/openclaw.sqlite",
        include_bytes!("../../../fixtures/providers/openclaw/openclaw.sqlite"),
    ),
    (
        "goose/sessions.db",
        include_bytes!("../../../fixtures/providers/goose/sessions.db"),
    ),
    (
        "pi-durable/hr-fixture.sqlite",
        include_bytes!("../../../fixtures/providers/pi-durable/hr-fixture.sqlite"),
    ),
];

/// An owner-only temporary directory holding fixture copies, removed on drop.
struct FixtureDir(PathBuf);

impl FixtureDir {
    fn create() -> std::io::Result<Self> {
        static NEXT: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "trace-vault-conformance-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        #[cfg_attr(not(unix), allow(unused_mut))]
        let mut builder = std::fs::DirBuilder::new();
        #[cfg(unix)]
        {
            use std::os::unix::fs::DirBuilderExt;
            builder.mode(0o700);
        }
        builder.create(&dir)?;
        Ok(Self(dir))
    }

    /// Write the embedded fixture `rel` and return its path.
    fn write(&self, rel: &str) -> std::io::Result<PathBuf> {
        let bytes = SQLITE_FIXTURES
            .iter()
            .find(|(name, _)| *name == rel)
            .map(|(_, bytes)| *bytes)
            .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::NotFound, rel.to_string()))?;
        let path = self.0.join(rel.replace('/', "-"));
        std::fs::write(&path, bytes)?;
        Ok(path)
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for FixtureDir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn run_reference_suite() -> ConformanceReport {
    run_jsonl_adapter_suite(&ReferenceJsonlAdapter, "reference")
}

pub fn run_all_suites() -> MultiConformanceReport {
    let mut reports = vec![
        run_reference_suite(),
        run_jsonl_adapter_suite(&PiAdapter, "pi"),
        run_jsonl_adapter_suite(&ClaudeCodeAdapter, "claude-code"),
        run_jsonl_adapter_suite(&CodexAdapter, "codex"),
        run_jsonl_adapter_suite(&GrokAdapter, "grok"),
        run_sqlite_fixture_suite(&OpenCodeAdapter, "opencode", "opencode/opencode.db"),
        run_sqlite_fixture_suite(&HermesAdapter, "hermes", "hermes/state.db"),
        run_sqlite_fixture_suite(&OpenClawAdapter, "openclaw", "openclaw/openclaw.sqlite"),
        run_jsonl_adapter_suite(&PrimeAdapter, "prime"),
        run_jsonl_adapter_suite(&DshAdapter, "dsh"),
        run_sqlite_fixture_suite(&GooseAdapter, "goose", "goose/sessions.db"),
        run_sqlite_fixture_suite(
            &PiDurableAdapter,
            "pi-durable",
            "pi-durable/hr-fixture.sqlite",
        ),
    ];
    // registry smoke
    let mut cases = vec![];
    for name in [
        "pi",
        "claude-code",
        "codex",
        "grok",
        "opencode",
        "hermes",
        "openclaw",
        "goose",
        "prime",
        "pi-durable",
        "dsh",
    ] {
        cases.push(CaseResult {
            name: format!("registry_has_{name}"),
            ok: registry::get(name).is_some(),
            detail: name.into(),
        });
    }
    let passed = cases.iter().all(|c| c.ok);
    reports.push(ConformanceReport {
        adapter: "registry".into(),
        parser_version: tv_domain::ADAPTER_API_VERSION.into(),
        passed,
        cases,
    });
    let all_passed = reports.iter().all(|r| r.passed);
    MultiConformanceReport {
        passed: all_passed,
        reports,
        matrix: registry::support_matrix(),
    }
}

fn run_jsonl_adapter_suite(adapter: &dyn Adapter, label: &str) -> ConformanceReport {
    let mut cases = Vec::new();
    let caps = adapter.capabilities();
    cases.push(CaseResult {
        name: "capability_manifest".into(),
        ok: caps.provider == label || label == "reference",
        detail: format!("provider={}", caps.provider),
    });
    let ctx = AdapterContext {
        installation_id: "inst_test".into(),
        source: SourceObject {
            id: "src_test".into(),
            installation_id: "inst_test".into(),
            provider: label.into(),
            kind: SourceKind::JsonlFile,
            path: PathBuf::from("fixture.jsonl"),
            portable_path: "fixture.jsonl".into(),
            schema_fingerprint: None,
            generation: 1,
            size_bytes: None,
            mtime_ms: None,
        },
        ingest_run_id: "run_test".into(),
        parser_version: adapter.parser_version().into(),
        read_path: PathBuf::from("fixture.jsonl"),
    };
    let line_bytes = match label {
        "claude-code" => {
            br#"{"type":"user","uuid":"u1","sessionId":"s1","timestamp":"2026-07-01T00:00:00Z","message":{"role":"user","content":"hi"}}"#.to_vec()
        }
        "codex" => {
            br#"{"timestamp":"2026-07-01T00:00:00Z","type":"response_item","payload":{"type":"message","role":"user","content":[{"type":"input_text","text":"hi"}]}}"#.to_vec()
        }
        "grok" => {
            br#"{"type":"message","id":"g1","session_id":"s1","role":"user","content":"hi","timestamp":"2026-07-01T00:00:00Z"}"#.to_vec()
        }
        "prime" => {
            br#"{"type":"session","id":"s1","timestamp":"2026-10-20T00:00:00Z"}"#.to_vec()
        }
        "dsh" => {
            br#"{"type":"user/message","seq":1,"time":1710000000000,"data":{"message":{"role":"user","content":"hi"}}}"#.to_vec()
        }
        _ => {
            br#"{"type":"message","id":"a1","session_id":"s1","sessionId":"s1","uuid":"u1","role":"user","content":"hi"}"#.to_vec()
        }
    };
    let line = JsonlLine {
        byte_start: 0,
        byte_end: line_bytes.len() as u64,
        content_hash: ContentHash::sha256_bytes(&line_bytes),
        line_bytes,
    };
    match adapter.normalize_jsonl(&ctx, &line) {
        Ok((raw, ems)) => {
            cases.push(CaseResult {
                name: "normalize_complete".into(),
                ok: raw.parse_state == ParseState::Complete && !ems.is_empty(),
                detail: format!("state={:?} emissions={}", raw.parse_state, ems.len()),
            });
            cases.push(CaseResult {
                name: "provenance_mandatory".into(),
                ok: !raw.coordinate.parser_version.is_empty() && !raw.content_hash.hex.is_empty(),
                detail: "ok".into(),
            });
        }
        Err(e) => cases.push(CaseResult {
            name: "normalize_complete".into(),
            ok: false,
            detail: e.to_string(),
        }),
    }
    let bad = br#"not-json{"#.to_vec();
    let line = JsonlLine {
        byte_start: 0,
        byte_end: bad.len() as u64,
        content_hash: ContentHash::sha256_bytes(&bad),
        line_bytes: bad,
    };
    match adapter.normalize_jsonl(&ctx, &line) {
        Ok((raw, _)) => cases.push(CaseResult {
            name: "malformed_quarantine".into(),
            ok: matches!(
                raw.parse_state,
                ParseState::Quarantined | ParseState::Failed | ParseState::Partial
            ),
            detail: format!("{:?}", raw.parse_state),
        }),
        Err(e) => cases.push(CaseResult {
            name: "malformed_quarantine".into(),
            ok: false,
            detail: e.to_string(),
        }),
    }
    let passed = cases.iter().all(|c| c.ok);
    ConformanceReport {
        adapter: adapter.name().into(),
        parser_version: adapter.parser_version().into(),
        passed,
        cases,
    }
}

fn run_sqlite_fixture_suite(
    adapter: &dyn Adapter,
    label: &str,
    fixture_rel: &str,
) -> ConformanceReport {
    let mut cases = Vec::new();
    let written = FixtureDir::create().and_then(|dir| {
        let path = dir.write(fixture_rel)?;
        Ok((dir, path))
    });
    let (dir, path) = match written {
        Ok(written) => written,
        Err(e) => {
            return ConformanceReport {
                adapter: label.into(),
                parser_version: adapter.parser_version().into(),
                passed: false,
                cases: vec![CaseResult {
                    name: "fixture_written".into(),
                    ok: false,
                    detail: format!("{fixture_rel}: {e}"),
                }],
            };
        }
    };
    cases.push(CaseResult {
        name: "fixture_written".into(),
        ok: true,
        detail: format!("embedded {fixture_rel} at {}", dir.path().display()),
    });
    let ctx = AdapterContext {
        installation_id: "inst".into(),
        source: SourceObject {
            id: format!("src_{label}"),
            installation_id: "inst".into(),
            provider: label.into(),
            kind: SourceKind::SqliteDb,
            path: path.clone(),
            portable_path: fixture_rel.into(),
            schema_fingerprint: None,
            generation: 1,
            size_bytes: None,
            mtime_ms: None,
        },
        ingest_run_id: "run".into(),
        parser_version: adapter.parser_version().into(),
        read_path: path,
    };
    cases.push(CaseResult {
        name: "schema_fingerprint".into(),
        ok: adapter.schema_fingerprint(&ctx).ok().is_some(),
        detail: format!("{:?}", adapter.schema_fingerprint(&ctx)),
    });
    match adapter.read_sqlite_batch(&ctx, &SourceCursor::start(), 200) {
        Ok((raws, _ems, _)) => {
            cases.push(CaseResult {
                name: "read_batch".into(),
                ok: !raws.is_empty(),
                detail: format!("raw={}", raws.len()),
            });
            cases.push(CaseResult {
                name: "provenance".into(),
                ok: raws.iter().all(|r| !r.content_hash.hex.is_empty()),
                detail: "ok".into(),
            });
        }
        Err(e) => cases.push(CaseResult {
            name: "read_batch".into(),
            ok: false,
            detail: e.to_string(),
        }),
    }
    let passed = cases.iter().all(|c| c.ok);
    ConformanceReport {
        adapter: label.into(),
        parser_version: adapter.parser_version().into(),
        passed,
        cases,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_suites_pass() {
        let r = run_all_suites();
        assert!(r.passed, "{:?}", r.reports);
    }

    /// An installed binary has no source tree: the SQLite cases read embedded
    /// copies from a temporary directory that is removed afterwards.
    #[test]
    fn sqlite_suites_read_embedded_fixtures_not_the_source_tree() {
        let r = run_all_suites();
        let source_tree = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .and_then(|p| p.parent())
            .unwrap()
            .display()
            .to_string();
        let written: Vec<&CaseResult> = r
            .reports
            .iter()
            .flat_map(|report| &report.cases)
            .filter(|case| case.name == "fixture_written")
            .collect();
        assert_eq!(written.len(), SQLITE_FIXTURES.len());
        for case in written {
            assert!(case.ok, "{}", case.detail);
            assert!(!case.detail.contains(&source_tree), "{}", case.detail);
            let dir = case.detail.rsplit(" at ").next().unwrap();
            assert!(!std::path::Path::new(dir).exists(), "{dir} was left behind");
        }
    }
}
