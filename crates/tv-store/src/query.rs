//! Read-side query services for sessions, lineage, search, usage.

use crate::vault::Vault;
use rusqlite::params;
use serde::Serialize;
use serde_json::Value;

#[derive(Debug, Serialize)]
pub struct SessionSummary {
    pub id: String,
    pub provider: String,
    pub native_session_id: Option<String>,
    pub parent_session_id: Option<String>,
    pub started_at: Option<String>,
    pub ended_at: Option<String>,
    pub event_count: i64,
    pub turn_count: i64,
    /// The id of the source this session was first observed in: the value
    /// `trace-vault delete --source-id` takes.
    pub source_id: Option<String>,
    /// The source file this session was first observed in (e.g. a JSONL path).
    /// Lets a caller match a session to a working directory.
    pub source_path: Option<String>,
}

#[derive(Debug, Serialize)]
pub struct EventRow {
    pub id: String,
    pub session_id: String,
    pub sequence: Option<i64>,
    pub event_type: String,
    pub native_type: String,
    pub occurred_at: Option<String>,
    pub parent_event_id: Option<String>,
    pub raw_record_id: String,
}

#[derive(Debug, Serialize)]
pub struct LineageGraph {
    pub session_id: String,
    pub events: Vec<EventRow>,
    pub branches: Vec<Value>,
    pub correlations: Vec<Value>,
    pub tools: Vec<Value>,
}

#[derive(Debug, Serialize)]
pub struct SearchHit {
    pub doc_id: String,
    pub session_id: Option<String>,
    pub event_id: Option<String>,
    pub kind: String,
    pub title: Option<String>,
    pub snippet: String,
}

#[derive(Debug, Serialize)]
pub struct UsageSummary {
    pub session_id: Option<String>,
    pub provider: Option<String>,
    pub model: Option<String>,
    pub input_tokens: i64,
    pub output_tokens: i64,
    pub cache_read_tokens: i64,
    pub cache_write_tokens: i64,
    pub reasoning_tokens: i64,
    pub native_cost: Option<f64>,
    pub estimated_cost: Option<f64>,
    pub records: i64,
}

/// Recency of session `s`: its newest event time, else its end, else its start.
/// NULL when the session has no timestamp at all. Callers order by
/// `recency DESC NULLS LAST, s.id`, so a session without a time never
/// outranks one with a time (the session id is only a tiebreak).
const SESSION_RECENCY: &str = "COALESCE(
                 (SELECT MAX(e.occurred_at) FROM events e WHERE e.session_id = s.id),
                 s.ended_at, s.started_at
             )";

impl Vault {
    pub fn list_sessions(
        &self,
        limit: usize,
    ) -> Result<Vec<SessionSummary>, crate::vault::StoreError> {
        let mut stmt = self.conn().prepare(&format!(
            "SELECT s.id, s.provider, s.native_session_id, s.parent_session_id, s.started_at, s.ended_at,
                    (SELECT COUNT(*) FROM events e WHERE e.session_id = s.id),
                    (SELECT COUNT(*) FROM turns t WHERE t.session_id = s.id),
                    rr.source_id, so.path,
                    {SESSION_RECENCY} AS recency
             FROM sessions s
             LEFT JOIN raw_records rr ON rr.id = s.raw_record_id
             LEFT JOIN source_objects so ON so.id = rr.source_id
             ORDER BY recency DESC NULLS LAST, s.id LIMIT ?1"
        ))?;
        let rows = stmt.query_map(params![limit as i64], |r| {
            Ok(SessionSummary {
                id: r.get(0)?,
                provider: r.get(1)?,
                native_session_id: r.get(2)?,
                parent_session_id: r.get(3)?,
                started_at: r.get(4)?,
                ended_at: r.get(5)?,
                event_count: r.get(6)?,
                turn_count: r.get(7)?,
                source_id: r.get(8)?,
                source_path: r.get(9)?,
            })
        })?;
        Ok(rows.filter_map(|x| x.ok()).collect())
    }

    /// Newest native session id for one provider, ordered the same way as
    /// [`Self::list_sessions`]. Not limited to a global window of sessions.
    pub fn latest_native_session(
        &self,
        provider: &str,
    ) -> Result<Option<String>, crate::vault::StoreError> {
        let id = self.conn().query_row(
            &format!(
                "SELECT s.native_session_id, {SESSION_RECENCY} AS recency
                 FROM sessions s
                 WHERE s.provider = ?1
                   AND s.native_session_id IS NOT NULL
                   AND TRIM(s.native_session_id) != ''
                 ORDER BY recency DESC NULLS LAST, s.id
                 LIMIT 1"
            ),
            params![provider],
            |r| r.get::<_, String>(0),
        );
        match id {
            Ok(id) => Ok(Some(id)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    /// One session by vault id or native session id, with the source it was
    /// first observed in (`source_id` is what `delete --source-id` takes).
    pub fn get_session(&self, id: &str) -> Result<Option<Value>, crate::vault::StoreError> {
        let row = self
            .conn()
            .query_row(
                "SELECT s.id, s.provider, s.native_session_id, s.parent_session_id, s.started_at,
                        s.ended_at, s.metadata_json, s.raw_record_id, rr.source_id, so.path
                 FROM sessions s
                 LEFT JOIN raw_records rr ON rr.id = s.raw_record_id
                 LEFT JOIN source_objects so ON so.id = rr.source_id
                 WHERE s.id=?1 OR s.native_session_id=?1
                 ORDER BY s.id LIMIT 1",
                params![id],
                |r| {
                    Ok(serde_json::json!({
                        "id": r.get::<_, String>(0)?,
                        "provider": r.get::<_, String>(1)?,
                        "native_session_id": r.get::<_, Option<String>>(2)?,
                        "parent_session_id": r.get::<_, Option<String>>(3)?,
                        "started_at": r.get::<_, Option<String>>(4)?,
                        "ended_at": r.get::<_, Option<String>>(5)?,
                        "metadata": serde_json::from_str::<Value>(&r.get::<_, String>(6)?).unwrap_or(serde_json::json!({})),
                        "raw_record_id": r.get::<_, String>(7)?,
                        "source_id": r.get::<_, Option<String>>(8)?,
                        "source_path": r.get::<_, Option<String>>(9)?,
                    }))
                },
            );
        match row {
            Ok(v) => Ok(Some(v)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    pub fn lineage(&self, session_id: &str) -> Result<LineageGraph, crate::vault::StoreError> {
        // resolve id
        let sid = self
            .conn()
            .query_row(
                "SELECT id FROM sessions WHERE id=?1 OR native_session_id=?1",
                params![session_id],
                |r| r.get::<_, String>(0),
            )
            .unwrap_or_else(|_| session_id.to_string());

        let mut estmt = self.conn().prepare(
            "SELECT id, session_id, sequence, event_type, native_type, occurred_at, parent_event_id, raw_record_id
             FROM events WHERE session_id=?1 ORDER BY COALESCE(sequence,0), id",
        )?;
        let events = estmt
            .query_map(params![sid], |r| {
                Ok(EventRow {
                    id: r.get(0)?,
                    session_id: r.get(1)?,
                    sequence: r.get(2)?,
                    event_type: r.get(3)?,
                    native_type: r.get(4)?,
                    occurred_at: r.get(5)?,
                    parent_event_id: r.get(6)?,
                    raw_record_id: r.get(7)?,
                })
            })?
            .filter_map(|x| x.ok())
            .collect();

        let mut bstmt = self.conn().prepare(
            "SELECT id, native_branch_id, parent_branch_id, head_event_id, is_active, metadata_json FROM branches WHERE session_id=?1",
        )?;
        let branches = bstmt
            .query_map(params![sid], |r| {
                Ok(serde_json::json!({
                    "id": r.get::<_, String>(0)?,
                    "native_branch_id": r.get::<_, Option<String>>(1)?,
                    "parent_branch_id": r.get::<_, Option<String>>(2)?,
                    "head_event_id": r.get::<_, Option<String>>(3)?,
                    "is_active": r.get::<_, i64>(4)? == 1,
                    "metadata": serde_json::from_str::<Value>(&r.get::<_, String>(5)?).unwrap_or_default(),
                }))
            })?
            .filter_map(|x| x.ok())
            .collect();

        let mut cstmt = self.conn().prepare(
            "SELECT id, from_id, to_id, correlation_type, confidence, evidence_json FROM correlations
             WHERE from_id IN (SELECT id FROM events WHERE session_id=?1)
                OR to_id IN (SELECT id FROM events WHERE session_id=?1)",
        )?;
        let correlations = cstmt
            .query_map(params![sid], |r| {
                Ok(serde_json::json!({
                    "id": r.get::<_, String>(0)?,
                    "from_id": r.get::<_, String>(1)?,
                    "to_id": r.get::<_, String>(2)?,
                    "type": r.get::<_, String>(3)?,
                    "confidence": r.get::<_, f64>(4)?,
                    "evidence": serde_json::from_str::<Value>(&r.get::<_, String>(5)?).unwrap_or_default(),
                }))
            })?
            .filter_map(|x| x.ok())
            .collect();

        let mut tstmt = self.conn().prepare(
            "SELECT id, call_event_id, result_event_id, tool_name, status FROM tool_executions WHERE session_id=?1",
        )?;
        let tools = tstmt
            .query_map(params![sid], |r| {
                Ok(serde_json::json!({
                    "id": r.get::<_, String>(0)?,
                    "call_event_id": r.get::<_, Option<String>>(1)?,
                    "result_event_id": r.get::<_, Option<String>>(2)?,
                    "tool_name": r.get::<_, Option<String>>(3)?,
                    "status": r.get::<_, String>(4)?,
                }))
            })?
            .filter_map(|x| x.ok())
            .collect();

        Ok(LineageGraph {
            session_id: sid,
            events,
            branches,
            correlations,
            tools,
        })
    }

    /// Full-text search over the redacted index.
    ///
    /// Each whitespace-separated term is matched as a quoted FTS5 phrase and
    /// the terms are ANDed, so `foo-bar` or `src/main.rs` match the words they
    /// contain instead of being parsed as FTS syntax. A term ending in `*`
    /// is a prefix match. Hits are ordered by relevance (bm25).
    ///
    /// Read-only: it never builds the index. An index that was never built
    /// is an error naming `trace-vault rebuild`, not an empty result.
    pub fn search(
        &self,
        query: &str,
        limit: usize,
    ) -> Result<Vec<SearchHit>, crate::vault::StoreError> {
        let Some(fts_q) = fts_phrase_query(query) else {
            if query.trim().is_empty() {
                return Ok(vec![]);
            }
            return Err(crate::vault::StoreError::Invalid(
                "search query has no letters or digits; search matches words".into(),
            ));
        };
        let has_docs =
            self.conn()
                .query_row("SELECT EXISTS(SELECT 1 FROM search_docs)", [], |r| {
                    r.get::<_, bool>(0)
                })?;
        if !has_docs && !self.has_derivation()? {
            let has_events =
                self.conn()
                    .query_row("SELECT EXISTS(SELECT 1 FROM events)", [], |r| {
                        r.get::<_, bool>(0)
                    })?;
            if has_events {
                return Err(crate::vault::StoreError::Invalid(
                    "the search index has not been built; run `trace-vault rebuild`".into(),
                ));
            }
        }
        let mut stmt = self.conn().prepare(
            "SELECT doc_id, session_id, event_id, kind, title,
                    snippet(search_fts, 5, '«', '»', '…', 12)
             FROM search_fts WHERE search_fts MATCH ?1
             ORDER BY rank, doc_id LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![fts_q, limit as i64], |r| {
            Ok(SearchHit {
                doc_id: r.get(0)?,
                session_id: r.get(1)?,
                event_id: r.get(2)?,
                kind: r.get(3)?,
                title: r.get(4)?,
                snippet: r.get(5)?,
            })
        })?;
        // The query is operator text: keep it out of the error.
        rows.collect::<Result<Vec<_>, _>>()
            .map_err(|e| crate::vault::StoreError::Invalid(format!("search: {e}")))
    }

    pub fn list_repositories(&self, limit: usize) -> Result<Vec<Value>, crate::vault::StoreError> {
        let mut stmt = self.conn().prepare(
            "SELECT id, canonical_remote, name, root_fingerprint, metadata_json FROM repositories LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit as i64], |r| {
            Ok(serde_json::json!({
                "id": r.get::<_, String>(0)?,
                "canonical_remote": r.get::<_, Option<String>>(1)?,
                "name": r.get::<_, Option<String>>(2)?,
                "root_fingerprint": r.get::<_, Option<String>>(3)?,
                "metadata": serde_json::from_str::<Value>(&r.get::<_, String>(4)?).unwrap_or_default(),
            }))
        })?;
        Ok(rows.filter_map(|x| x.ok()).collect())
    }

    pub fn list_file_effects(&self, limit: usize) -> Result<Vec<Value>, crate::vault::StoreError> {
        let mut stmt = self.conn().prepare(
            "SELECT id, session_id, event_id, path, effect_type, metadata_json FROM file_effects ORDER BY id DESC LIMIT ?1",
        )?;
        let rows = stmt.query_map(params![limit as i64], |r| {
            Ok(serde_json::json!({
                "id": r.get::<_, String>(0)?,
                "session_id": r.get::<_, Option<String>>(1)?,
                "event_id": r.get::<_, Option<String>>(2)?,
                "path": r.get::<_, String>(3)?,
                "effect_type": r.get::<_, String>(4)?,
                "metadata": serde_json::from_str::<Value>(&r.get::<_, String>(5)?).unwrap_or_default(),
            }))
        })?;
        Ok(rows.filter_map(|x| x.ok()).collect())
    }

    pub fn usage_summary(&self) -> Result<Vec<UsageSummary>, crate::vault::StoreError> {
        let mut stmt = self.conn().prepare(
            "SELECT session_id, provider, model,
                    COALESCE(SUM(input_tokens),0),
                    COALESCE(SUM(output_tokens),0),
                    COALESCE(SUM(cache_read_tokens),0),
                    COALESCE(SUM(cache_write_tokens),0),
                    COALESCE(SUM(reasoning_tokens),0),
                    SUM(native_cost),
                    SUM(estimated_cost),
                    COUNT(*)
             FROM usage_records
             GROUP BY session_id, provider, model
             ORDER BY COALESCE(SUM(estimated_cost), SUM(native_cost), 0) DESC",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(UsageSummary {
                session_id: r.get(0)?,
                provider: r.get(1)?,
                model: r.get(2)?,
                input_tokens: r.get(3)?,
                output_tokens: r.get(4)?,
                cache_read_tokens: r.get(5)?,
                cache_write_tokens: r.get(6)?,
                reasoning_tokens: r.get(7)?,
                native_cost: r.get(8)?,
                estimated_cost: r.get(9)?,
                records: r.get(10)?,
            })
        })?;
        Ok(rows.filter_map(|x| x.ok()).collect())
    }

    /// Vault-wide usage rollup (all sessions).
    pub fn usage_totals(&self) -> Result<serde_json::Value, crate::vault::StoreError> {
        // Prefer session-aggregate rows when present (Grok multi-model) so vault
        // totals do not double-count per-model + aggregate fields.
        let has_agg: i64 = self.conn().query_row(
            "SELECT COUNT(*) FROM usage_records WHERE model='_session_aggregate'",
            [],
            |r| r.get(0),
        )?;
        // When a session has `_session_aggregate`, count ONLY that row for the
        // session — never also sum model-null cumulative rows from the same
        // session: Grok reports usage in both forms, and summing both would
        // count it twice.
        let filter = if has_agg > 0 {
            "WHERE model='_session_aggregate' OR (
               (model IS NULL OR model != '_session_aggregate')
               AND session_id NOT IN (
                 SELECT DISTINCT session_id FROM usage_records WHERE model='_session_aggregate'
               )
             )"
        } else {
            ""
        };
        let sql = format!(
            "SELECT COUNT(*),
                    COALESCE(SUM(input_tokens),0),
                    COALESCE(SUM(output_tokens),0),
                    COALESCE(SUM(cache_read_tokens),0),
                    COALESCE(SUM(cache_write_tokens),0),
                    COALESCE(SUM(reasoning_tokens),0),
                    SUM(native_cost),
                    SUM(estimated_cost)
             FROM usage_records {filter}"
        );
        let provisional_native: i64 = self.conn().query_row(
            "SELECT COUNT(*) FROM usage_records
             WHERE metadata_json LIKE '%provisional%'
                OR metadata_json LIKE '%native_cost_confidence%'",
            [],
            |r| r.get(0),
        )?;
        let row = self.conn().query_row(&sql, [], |r| {
            Ok(serde_json::json!({
                "records": r.get::<_, i64>(0)?,
                "input_tokens": r.get::<_, i64>(1)?,
                "output_tokens": r.get::<_, i64>(2)?,
                "cache_read_tokens": r.get::<_, i64>(3)?,
                "cache_write_tokens": r.get::<_, i64>(4)?,
                "reasoning_tokens": r.get::<_, i64>(5)?,
                "native_cost_usd": r.get::<_, Option<f64>>(6)?,
                "estimated_cost_usd": r.get::<_, Option<f64>>(7)?,
                "prefers_session_aggregate": has_agg > 0,
                // Costs are estimates, never billing data; say so in the output.
                "estimated_cost_is_approximate": true,
                "native_cost_confidence": if provisional_native > 0 {
                    "mixed_provisional"
                } else {
                    "provider_reported_or_absent"
                },
                "pricing_notes": [
                    "estimated_cost_usd uses built-in pricing_snapshots rates and is non-authoritative",
                    "Grok costUsdTicks→USD uses a provisional 1e-9 scale until vendor-confirmed",
                    "Do not treat vault totals as invoice-grade billing data",
                ],
            }))
        })?;
        Ok(row)
    }
}

/// Quote every whitespace-separated term of `query` as an FTS5 phrase.
///
/// `"` inside a term is doubled, which is FTS5's only escape inside a
/// phrase. A trailing `*` stays outside the quotes as a prefix match. Terms
/// with no letter or digit would be empty phrases and are dropped. `None`
/// when nothing searchable is left.
fn fts_phrase_query(query: &str) -> Option<String> {
    let terms: Vec<String> = query
        .split_whitespace()
        .filter_map(|term| {
            let (word, prefix) = match term.strip_suffix('*') {
                Some(w) => (w, "*"),
                None => (term, ""),
            };
            word.chars()
                .any(char::is_alphanumeric)
                .then(|| format!("\"{}\"{prefix}", word.replace('"', "\"\"")))
        })
        .collect();
    (!terms.is_empty()).then(|| terms.join(" "))
}

#[cfg(test)]
mod tests {
    use super::fts_phrase_query;

    #[test]
    fn terms_become_quoted_phrases() {
        assert_eq!(fts_phrase_query("foo-bar").as_deref(), Some("\"foo-bar\""));
        assert_eq!(
            fts_phrase_query("src/main.rs  error").as_deref(),
            Some("\"src/main.rs\" \"error\"")
        );
        assert_eq!(
            fts_phrase_query("say \"hi\"").as_deref(),
            Some("\"say\" \"\"\"hi\"\"\"")
        );
        assert_eq!(fts_phrase_query("migr*").as_deref(), Some("\"migr\"*"));
        assert_eq!(
            fts_phrase_query("NOT OR AND").as_deref(),
            Some("\"NOT\" \"OR\" \"AND\"")
        );
        assert_eq!(fts_phrase_query("-- ** \""), None);
        assert_eq!(fts_phrase_query("   "), None);
    }
}

#[cfg(test)]
mod session_order_tests {
    use crate::vault::Vault;
    use tempfile::tempdir;

    /// Sessions `sess_a` (no time at all), `sess_b` (2024 start), and
    /// `sess_c` (2020 start, newest event in 2026), all from `provider`.
    fn seeded(provider: &str) -> (tempfile::TempDir, Vault) {
        let dir = tempdir().unwrap();
        let v = Vault::init(dir.path()).unwrap();
        v.conn().execute_batch("PRAGMA foreign_keys=OFF;").unwrap();
        v.conn()
            .execute(
                "INSERT INTO sessions (id, provider, native_session_id, started_at, metadata_json, raw_record_id)
                 VALUES
                 ('sess_a', ?1, 'untimed', NULL, '{}', 'r1'),
                 ('sess_b', ?1, 'started-2024', '2024-01-01T00:00:00Z', '{}', 'r2'),
                 ('sess_c', ?1, 'active-2026', '2020-01-01T00:00:00Z', '{}', 'r3')",
                [provider],
            )
            .unwrap();
        v.conn()
            .execute_batch(
                "INSERT INTO events (id, session_id, event_type, native_type, occurred_at,
                                     content_hash_algo, content_hash_hex, payload_json, raw_record_id)
                 VALUES ('e1', 'sess_c', 'message', 'message', '2026-01-01T00:00:00.000Z',
                         'sha256', 'h', '{}', 'r3'),
                        ('e2', 'sess_a', 'message', 'message', NULL, 'sha256', 'h', '{}', 'r1');",
            )
            .unwrap();
        (dir, v)
    }

    #[test]
    fn a_session_without_a_timestamp_never_sorts_first() {
        let (_dir, v) = seeded("opencode");
        let ids: Vec<String> = v
            .list_sessions(10)
            .unwrap()
            .into_iter()
            .map(|s| s.id)
            .collect();
        assert_eq!(ids, ["sess_c", "sess_b", "sess_a"]);
    }

    #[test]
    fn latest_native_session_prefers_any_timestamp_over_none() {
        let (_dir, v) = seeded("opencode");
        assert_eq!(
            v.latest_native_session("opencode").unwrap().as_deref(),
            Some("active-2026")
        );
        v.conn()
            .execute_batch("DELETE FROM events; DELETE FROM sessions WHERE id='sess_c';")
            .unwrap();
        assert_eq!(
            v.latest_native_session("opencode").unwrap().as_deref(),
            Some("started-2024")
        );
    }
}
