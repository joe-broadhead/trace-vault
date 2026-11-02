//! Unit-test fixture that drives the production commit path
//! (`Vault::commit_batch_with_opts`) with JSONL-shaped records.

use crate::vault::Vault;
use serde_json::{json, Value};
use tempfile::TempDir;
use tv_domain::canonical::{
    CanonicalEmission, CanonicalEntity, EventEntity, SessionEntity, ToolExecutionEntity,
};
use tv_domain::hash::ContentHash;
use tv_domain::raw::{ParseState, ProvenanceCoordinate, RawPayload, RawRecordEnvelope};
use tv_domain::source::{SourceCursor, SourceKind, SourceObject};
use tv_domain::time::now_utc;

pub(crate) const SESSION_ID: &str = "sess_fixture";

pub(crate) struct Fixture {
    pub dir: TempDir,
    pub v: Vault,
    pub inst: String,
    pub src: String,
    pub run: String,
    batch: u32,
    pos: u64,
    committed_pos: u64,
}

/// One committed line.
pub(crate) struct Committed {
    pub raw_id: String,
    pub event_id: String,
    pub hash: ContentHash,
    pub envelope: RawRecordEnvelope,
    pub emissions: Vec<CanonicalEmission>,
}

impl Fixture {
    pub fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let v = Vault::init(dir.path()).unwrap();
        Self::with_vault(dir, v)
    }

    pub fn with_vault(dir: TempDir, v: Vault) -> Self {
        let inst = tv_domain::source::make_installation(vec![dir.path().to_path_buf()]);
        v.upsert_installation(&inst).unwrap();
        let src = SourceObject {
            id: "src_fixture".into(),
            installation_id: inst.id.clone(),
            provider: "claude-code".into(),
            kind: SourceKind::JsonlFile,
            path: dir.path().join("session.jsonl"),
            portable_path: "session.jsonl".into(),
            schema_fingerprint: None,
            generation: 1,
            size_bytes: None,
            mtime_ms: None,
        };
        v.upsert_source(&src).unwrap();
        let run = v.begin_run("{}").unwrap();
        v.record_source_observation_manifest(
            &src.id,
            1,
            "jsonl",
            &json!({"kind": "jsonl", "generation": 1, "coordinates_truncated": true}),
        )
        .unwrap();
        Self {
            dir,
            v,
            inst: inst.id,
            src: src.id,
            run,
            batch: 0,
            pos: 0,
            committed_pos: 0,
        }
    }

    /// Build (but do not commit) the next line: a session, a message event
    /// whose payload is the line, and a tool row whose metadata is `tool`.
    pub fn line(&mut self, line: &Value, tool: Option<&Value>) -> Committed {
        let len = serde_json::to_vec(line).unwrap().len() as u64;
        let start = self.pos;
        self.pos += len;
        let coordinate = format!("byte:{start}-{}:g1", self.pos);
        self.build(start, coordinate, line, tool)
    }

    /// Different content at an already-committed coordinate: a JSONL mid-file
    /// rewrite.
    pub fn rewrite(&self, of: &Committed, line: &Value) -> Committed {
        let start = of.event_id.trim_start_matches("evt_").parse().unwrap();
        self.build(start, of.envelope.coordinate.coordinate.clone(), line, None)
    }

    fn build(
        &self,
        start: u64,
        coordinate: String,
        line: &Value,
        tool: Option<&Value>,
    ) -> Committed {
        let bytes = serde_json::to_vec(line).unwrap();
        let hash = ContentHash::sha256_bytes(&bytes);
        let raw_id =
            tv_domain::ids::raw_record_id(&self.inst, &self.src, &coordinate, &hash).into_string();
        let event_id = format!("evt_{start}");
        let envelope = RawRecordEnvelope {
            content_hash: hash.clone(),
            payload: RawPayload::inline_utf8(&bytes),
            native_type: "user".into(),
            observed_at: now_utc().to_rfc3339(),
            coordinate: ProvenanceCoordinate {
                installation_id: self.inst.clone(),
                source_id: self.src.clone(),
                coordinate,
                snapshot_id: None,
                native_id: None,
                schema_fingerprint: None,
                parser_version: "0.1.0".into(),
                ingest_run_id: self.run.clone(),
            },
            parse_state: ParseState::Complete,
            parse_reason: None,
            native_json: Some(line.clone()),
        };
        let mut emissions = vec![
            CanonicalEmission {
                raw_record_id: raw_id.clone(),
                confidence: 1.0,
                entity: CanonicalEntity::Session(SessionEntity {
                    id: SESSION_ID.into(),
                    provider: "claude-code".into(),
                    native_session_id: Some("native".into()),
                    parent_session_id: None,
                    started_at: None,
                    ended_at: None,
                    metadata: json!({}),
                }),
            },
            CanonicalEmission {
                raw_record_id: raw_id.clone(),
                confidence: 1.0,
                entity: CanonicalEntity::Event(EventEntity {
                    id: event_id.clone(),
                    session_id: SESSION_ID.into(),
                    sequence: Some(start as i64),
                    event_type: "message".into(),
                    native_type: "user".into(),
                    occurred_at: None,
                    content_hash: hash.clone(),
                    payload: line.clone(),
                    parent_event_id: None,
                }),
            },
        ];
        if let Some(meta) = tool {
            emissions.push(CanonicalEmission {
                raw_record_id: raw_id.clone(),
                confidence: 1.0,
                entity: CanonicalEntity::ToolExecution(ToolExecutionEntity {
                    id: format!("tool_{start}"),
                    session_id: SESSION_ID.into(),
                    call_event_id: Some(event_id.clone()),
                    result_event_id: Some(event_id.clone()),
                    tool_name: Some("Bash".into()),
                    status: "ok".into(),
                    metadata: meta.clone(),
                }),
            });
        }
        Committed {
            raw_id,
            event_id,
            hash,
            envelope,
            emissions,
        }
    }

    /// Commit lines through the production path.
    pub fn commit(
        &mut self,
        lines: &[&Committed],
        inline_threshold: usize,
        force_rescan: bool,
    ) -> Result<tv_domain::source::IngestStats, crate::vault::StoreError> {
        let records: Vec<RawRecordEnvelope> = lines.iter().map(|c| c.envelope.clone()).collect();
        let emissions: Vec<CanonicalEmission> =
            lines.iter().flat_map(|c| c.emissions.clone()).collect();
        let before = if self.batch == 0 {
            SourceCursor::start()
        } else {
            SourceCursor {
                position: self.committed_pos.to_string(),
                generation: 1,
                content_fingerprint: None,
            }
        };
        let after = SourceCursor {
            position: self.pos.to_string(),
            generation: 1,
            content_fingerprint: None,
        };
        let stats = self.v.commit_batch_with_opts(
            &self.run,
            &self.src,
            self.batch,
            &before,
            &after,
            &records,
            &emissions,
            inline_threshold,
            force_rescan,
        )?;
        self.batch += 1;
        self.committed_pos = self.pos;
        Ok(stats)
    }

    /// Every TEXT/BLOB cell of every table, plus the raw database files.
    pub fn db_contains(&self, needle: &str) -> Vec<String> {
        let mut hits = Vec::new();
        let _ = self
            .v
            .conn()
            .query_row("PRAGMA wal_checkpoint(PASSIVE)", [], |_| Ok(()));
        for name in ["vault.sqlite3", "vault.sqlite3-wal"] {
            if let Ok(bytes) = std::fs::read(self.dir.path().join(name)) {
                if bytes.windows(needle.len()).any(|w| w == needle.as_bytes()) {
                    hits.push(format!("file:{name}"));
                }
            }
        }
        let tables: Vec<String> = {
            let mut stmt = self
                .v
                .conn()
                .prepare("SELECT name FROM sqlite_master WHERE type='table'")
                .unwrap();
            let rows = stmt.query_map([], |r| r.get::<_, String>(0)).unwrap();
            rows.map(|r| r.unwrap()).collect()
        };
        for t in tables {
            let mut stmt = self
                .v
                .conn()
                .prepare(&format!("SELECT * FROM \"{t}\""))
                .unwrap();
            let cols = stmt.column_count();
            let mut rows = stmt.query([]).unwrap();
            while let Some(row) = rows.next().unwrap() {
                for i in 0..cols {
                    let cell = match row.get_ref(i).unwrap() {
                        rusqlite::types::ValueRef::Text(b) | rusqlite::types::ValueRef::Blob(b) => {
                            String::from_utf8_lossy(b).into_owned()
                        }
                        _ => continue,
                    };
                    if cell.contains(needle) {
                        hits.push(format!("table:{t}"));
                    }
                }
            }
        }
        hits.sort();
        hits.dedup();
        hits
    }
}
