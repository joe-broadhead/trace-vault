//! Shared black-box adapter conformance suite.

use crate::reference::ReferenceJsonlAdapter;
use crate::sdk::{Adapter, AdapterContext, JsonlLine};
use serde::Serialize;
use std::path::PathBuf;
use tv_domain::hash::ContentHash;
use tv_domain::raw::ParseState;
use tv_domain::source::{SourceKind, SourceObject};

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

pub fn run_reference_suite() -> ConformanceReport {
    let adapter = ReferenceJsonlAdapter;
    let mut cases = Vec::new();

    // capability present
    let caps = adapter.capabilities();
    cases.push(CaseResult {
        name: "capability_manifest".into(),
        ok: !caps.name.is_empty() && caps.adapter_api_version == tv_domain::ADAPTER_API_VERSION,
        detail: format!("api={}", caps.adapter_api_version),
    });

    let ctx = AdapterContext {
        installation_id: "inst_test".into(),
        source: SourceObject {
            id: "src_test".into(),
            installation_id: "inst_test".into(),
            provider: "reference".into(),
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

    // normal event
    let line_bytes = br#"{"type":"message","id":"a1","session_id":"s1","seq":1}"#.to_vec();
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
                detail: format!("emissions={}", ems.len()),
            });
            cases.push(CaseResult {
                name: "provenance_mandatory".into(),
                ok: !raw.coordinate.parser_version.is_empty()
                    && !raw.content_hash.hex.is_empty()
                    && !raw.native_type.is_empty(),
                detail: "hash+parser+type present".into(),
            });
        }
        Err(e) => cases.push(CaseResult {
            name: "normalize_complete".into(),
            ok: false,
            detail: e.to_string(),
        }),
    }

    // unknown / malformed retained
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
            detail: format!("must not throw away: {e}"),
        }),
    }

    // idempotent identity
    let line_bytes = br#"{"type":"x","id":"1"}"#.to_vec();
    let h = ContentHash::sha256_bytes(&line_bytes);
    let line = JsonlLine {
        byte_start: 10,
        byte_end: 10 + line_bytes.len() as u64,
        content_hash: h.clone(),
        line_bytes: line_bytes.clone(),
    };
    let a = adapter.normalize_jsonl(&ctx, &line).unwrap();
    let line2 = JsonlLine {
        byte_start: 10,
        byte_end: 10 + line_bytes.len() as u64,
        content_hash: h,
        line_bytes,
    };
    let b = adapter.normalize_jsonl(&ctx, &line2).unwrap();
    cases.push(CaseResult {
        name: "stable_content_hash".into(),
        ok: a.0.content_hash == b.0.content_hash,
        detail: a.0.content_hash.hex,
    });

    // broken adapter fails
    let broken = crate::reference::BrokenDroppingAdapter;
    let line_bytes = br#"{"type":"message"}"#.to_vec();
    let line = JsonlLine {
        byte_start: 0,
        byte_end: line_bytes.len() as u64,
        content_hash: ContentHash::sha256_bytes(&line_bytes),
        line_bytes,
    };
    cases.push(CaseResult {
        name: "broken_adapter_fails".into(),
        ok: broken.normalize_jsonl(&ctx, &line).is_err(),
        detail: "expected error".into(),
    });

    let passed = cases.iter().all(|c| c.ok);
    ConformanceReport {
        adapter: adapter.name().into(),
        parser_version: adapter.parser_version().into(),
        passed,
        cases,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reference_passes() {
        let r = run_reference_suite();
        assert!(r.passed, "{:?}", r.cases);
    }
}
