use crate::capability::CapabilityManifest;
use crate::sdk::{Adapter, AdapterContext, AdapterError, JsonlLine};
use serde_json::{json, Value};
use tv_domain::canonical::{CanonicalEmission, CanonicalEntity, EventEntity, SessionEntity};
use tv_domain::hash::ContentHash;
use tv_domain::ids::DeterministicId;
use tv_domain::raw::{ParseState, ProvenanceCoordinate, RawPayload, RawRecordEnvelope};
use tv_domain::source::SourceCursor;
use tv_domain::time::now_utc;

pub struct ReferenceJsonlAdapter;
pub struct ReferenceSqliteAdapter;

impl Adapter for ReferenceJsonlAdapter {
    fn name(&self) -> &str {
        "reference"
    }
    fn parser_version(&self) -> &str {
        "0.1.0"
    }
    fn capabilities(&self) -> CapabilityManifest {
        CapabilityManifest::reference_jsonl()
    }
    fn schema_fingerprint(&self, _ctx: &AdapterContext) -> Result<String, AdapterError> {
        Ok("reference-jsonl-v1".into())
    }

    fn normalize_jsonl(
        &self,
        ctx: &AdapterContext,
        line: &JsonlLine,
    ) -> Result<(RawRecordEnvelope, Vec<CanonicalEmission>), AdapterError> {
        let coord = format!("byte:{}-{}", line.byte_start, line.byte_end);
        let json: Result<Value, _> = serde_json::from_slice(&line.line_bytes);
        let (parse_state, reason, native_type, native_id, value) = match json {
            Ok(v) => {
                let t = v
                    .get("type")
                    .or_else(|| v.get("role"))
                    .and_then(|x| x.as_str())
                    .unwrap_or("unknown")
                    .to_string();
                let id = v.get("id").and_then(|x| {
                    x.as_str()
                        .map(|s| s.to_string())
                        .or_else(|| x.as_i64().map(|n| n.to_string()))
                });
                if t == "unknown" && !v.is_object() {
                    (
                        ParseState::Unknown,
                        Some("non-object".into()),
                        t,
                        id,
                        Some(v),
                    )
                } else {
                    (ParseState::Complete, None, t, id, Some(v))
                }
            }
            Err(e) => (
                ParseState::Quarantined,
                Some(e.to_string()),
                "malformed".into(),
                None,
                None,
            ),
        };

        let raw_id = tv_domain::ids::raw_record_id(
            &ctx.installation_id,
            &ctx.source.id,
            &coord,
            &line.content_hash,
        )
        .into_string();

        let envelope = RawRecordEnvelope {
            content_hash: line.content_hash.clone(),
            payload: RawPayload::inline_utf8(&line.line_bytes),
            native_type: native_type.clone(),
            observed_at: now_utc().to_rfc3339(),
            coordinate: ProvenanceCoordinate {
                installation_id: ctx.installation_id.clone(),
                source_id: ctx.source.id.clone(),
                coordinate: coord,
                snapshot_id: None,
                native_id: native_id.clone(),
                schema_fingerprint: Some("reference-jsonl-v1".into()),
                parser_version: self.parser_version().into(),
                ingest_run_id: ctx.ingest_run_id.clone(),
            },
            parse_state: parse_state.clone(),
            parse_reason: reason,
            native_json: value.clone(),
        };

        let mut emissions = Vec::new();
        if parse_state == ParseState::Complete {
            if let Some(v) = &value {
                let session_native = v
                    .get("session_id")
                    .and_then(|x| x.as_str())
                    .unwrap_or("default");
                let session_id =
                    DeterministicId::from_parts("sess", &[&ctx.source.provider, session_native])
                        .into_string();
                emissions.push(CanonicalEmission {
                    raw_record_id: raw_id.clone(),
                    confidence: 1.0,
                    entity: CanonicalEntity::Session(SessionEntity {
                        id: session_id.clone(),
                        provider: ctx.source.provider.clone(),
                        native_session_id: Some(session_native.into()),
                        parent_session_id: None,
                        started_at: None,
                        ended_at: None,
                        metadata: json!({}),
                    }),
                });
                let event_id =
                    DeterministicId::from_parts("evt", &[&session_id, &line.content_hash.hex])
                        .into_string();
                emissions.push(CanonicalEmission {
                    raw_record_id: raw_id,
                    confidence: 1.0,
                    entity: CanonicalEntity::Event(EventEntity {
                        id: event_id,
                        session_id,
                        sequence: v.get("seq").and_then(|x| x.as_i64()),
                        event_type: native_type,
                        native_type: envelope.native_type.clone(),
                        occurred_at: v
                            .get("timestamp")
                            .and_then(|x| x.as_str())
                            .map(|s| s.to_string()),
                        content_hash: line.content_hash.clone(),
                        payload: v.clone(),
                        parent_event_id: None,
                    }),
                });
            }
        }
        Ok((envelope, emissions))
    }

    fn read_sqlite_batch(
        &self,
        _ctx: &AdapterContext,
        cursor: &SourceCursor,
        _limit: usize,
    ) -> Result<(Vec<RawRecordEnvelope>, Vec<CanonicalEmission>, SourceCursor), AdapterError> {
        Ok((vec![], vec![], cursor.clone()))
    }
}

impl Adapter for ReferenceSqliteAdapter {
    fn name(&self) -> &str {
        "reference-sqlite"
    }
    fn parser_version(&self) -> &str {
        "0.1.0"
    }
    fn capabilities(&self) -> CapabilityManifest {
        CapabilityManifest::reference_sqlite()
    }
    fn schema_fingerprint(&self, ctx: &AdapterContext) -> Result<String, AdapterError> {
        let conn = rusqlite::Connection::open_with_flags(
            &ctx.read_path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?;
        let tables: Vec<String> = {
            let mut stmt =
                conn.prepare("SELECT name FROM sqlite_master WHERE type='table' ORDER BY name")?;
            let rows = stmt.query_map([], |r| r.get(0))?;
            rows.filter_map(|x| x.ok()).collect()
        };
        let material = tables.join(",");
        Ok(format!(
            "reference-sqlite-v1:{}",
            &ContentHash::sha256_bytes(material.as_bytes()).hex[..16]
        ))
    }

    fn normalize_jsonl(
        &self,
        _ctx: &AdapterContext,
        _line: &JsonlLine,
    ) -> Result<(RawRecordEnvelope, Vec<CanonicalEmission>), AdapterError> {
        Err(AdapterError::Message(
            "reference-sqlite does not read jsonl".into(),
        ))
    }

    fn read_sqlite_batch(
        &self,
        ctx: &AdapterContext,
        cursor: &SourceCursor,
        limit: usize,
    ) -> Result<(Vec<RawRecordEnvelope>, Vec<CanonicalEmission>, SourceCursor), AdapterError> {
        let conn = rusqlite::Connection::open_with_flags(
            &ctx.read_path,
            rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY,
        )?;
        // Generic: if table `events` exists (id, type, payload), read by rowid
        let has: i64 = conn
            .query_row(
                "SELECT COUNT(*) FROM sqlite_master WHERE type='table' AND name='events'",
                [],
                |r| r.get(0),
            )
            .unwrap_or(0);
        if has == 0 {
            return Ok((vec![], vec![], cursor.clone()));
        }
        let start: i64 = cursor.position.parse().unwrap_or(0);
        let mut stmt = conn.prepare(
            "SELECT rowid, COALESCE(id,''), COALESCE(type,'event'), COALESCE(payload,'{}')
             FROM events WHERE rowid > ?1 ORDER BY rowid ASC LIMIT ?2",
        )?;
        let rows = stmt.query_map(rusqlite::params![start, limit as i64], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
            ))
        })?;
        let mut raws = Vec::new();
        let mut ems = Vec::new();
        let mut last = start;
        for row in rows {
            let (rowid, id, ty, payload) = row?;
            last = rowid;
            let bytes = payload.as_bytes().to_vec();
            let hash = ContentHash::sha256_bytes(&bytes);
            let coord = format!("rowid:{rowid}");
            let raw_id =
                tv_domain::ids::raw_record_id(&ctx.installation_id, &ctx.source.id, &coord, &hash)
                    .into_string();
            let native_json: Value = serde_json::from_str(&payload).unwrap_or(json!({}));
            let envelope = RawRecordEnvelope {
                content_hash: hash.clone(),
                payload: RawPayload::inline_utf8(&bytes),
                native_type: ty.clone(),
                observed_at: now_utc().to_rfc3339(),
                coordinate: ProvenanceCoordinate {
                    installation_id: ctx.installation_id.clone(),
                    source_id: ctx.source.id.clone(),
                    coordinate: coord,
                    snapshot_id: None,
                    native_id: if id.is_empty() { None } else { Some(id) },
                    schema_fingerprint: self.schema_fingerprint(ctx).ok(),
                    parser_version: self.parser_version().into(),
                    ingest_run_id: ctx.ingest_run_id.clone(),
                },
                parse_state: ParseState::Complete,
                parse_reason: None,
                native_json: Some(native_json.clone()),
            };
            let session_id =
                DeterministicId::from_parts("sess", &[&ctx.source.provider, "default"])
                    .into_string();
            ems.push(CanonicalEmission {
                raw_record_id: raw_id.clone(),
                confidence: 1.0,
                entity: CanonicalEntity::Session(SessionEntity {
                    id: session_id.clone(),
                    provider: ctx.source.provider.clone(),
                    native_session_id: Some("default".into()),
                    parent_session_id: None,
                    started_at: None,
                    ended_at: None,
                    metadata: json!({}),
                }),
            });
            let event_id =
                DeterministicId::from_parts("evt", &[&session_id, &hash.hex]).into_string();
            ems.push(CanonicalEmission {
                raw_record_id: raw_id,
                confidence: 1.0,
                entity: CanonicalEntity::Event(EventEntity {
                    id: event_id,
                    session_id,
                    sequence: Some(rowid),
                    event_type: ty.clone(),
                    native_type: ty,
                    occurred_at: None,
                    content_hash: hash,
                    payload: native_json,
                    parent_event_id: None,
                }),
            });
            raws.push(envelope);
        }
        let new_cursor = SourceCursor {
            position: last.to_string(),
            generation: cursor.generation,
            content_fingerprint: cursor.content_fingerprint.clone(),
        };
        Ok((raws, ems, new_cursor))
    }
}

pub fn quarantine_record(
    ctx: &AdapterContext,
    line: &JsonlLine,
    reason: String,
) -> RawRecordEnvelope {
    let gen = ctx.source.generation.max(1);
    let coord = format!("byte:{}-{}:g{gen}", line.byte_start, line.byte_end);
    RawRecordEnvelope {
        content_hash: line.content_hash.clone(),
        payload: RawPayload::inline_utf8(&line.line_bytes),
        native_type: "quarantine".into(),
        observed_at: now_utc().to_rfc3339(),
        coordinate: ProvenanceCoordinate {
            installation_id: ctx.installation_id.clone(),
            source_id: ctx.source.id.clone(),
            coordinate: coord,
            snapshot_id: None,
            native_id: None,
            schema_fingerprint: None,
            parser_version: "0.1.0".into(),
            ingest_run_id: ctx.ingest_run_id.clone(),
        },
        parse_state: ParseState::Quarantined,
        parse_reason: Some(reason),
        native_json: None,
    }
}

/// Deliberately broken adapter for conformance negative tests.
pub struct BrokenDroppingAdapter;
impl Adapter for BrokenDroppingAdapter {
    fn name(&self) -> &str {
        "broken-drop"
    }
    fn parser_version(&self) -> &str {
        "0.0.0-broken"
    }
    fn capabilities(&self) -> CapabilityManifest {
        let mut m = CapabilityManifest::reference_jsonl();
        m.name = "broken-drop".into();
        m.provider = "broken-drop".into();
        m
    }
    fn schema_fingerprint(&self, _ctx: &AdapterContext) -> Result<String, AdapterError> {
        Ok("broken".into())
    }
    fn normalize_jsonl(
        &self,
        _ctx: &AdapterContext,
        _line: &JsonlLine,
    ) -> Result<(RawRecordEnvelope, Vec<CanonicalEmission>), AdapterError> {
        // Violates losslessness: pretend success but would drop — suite detects missing raw.
        Err(AdapterError::Message("deliberately drops records".into()))
    }
    fn read_sqlite_batch(
        &self,
        _ctx: &AdapterContext,
        cursor: &SourceCursor,
        _limit: usize,
    ) -> Result<(Vec<RawRecordEnvelope>, Vec<CanonicalEmission>, SourceCursor), AdapterError> {
        Ok((vec![], vec![], cursor.clone()))
    }
}
