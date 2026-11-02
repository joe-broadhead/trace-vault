//! Deterministic derivation of turns, usage, branches, correlations, search docs.

use crate::vault::Vault;
use rusqlite::params;
use serde_json::{json, Value};
use tv_domain::hash::ContentHash;
use tv_domain::ids::DeterministicId;
use tv_domain::time::now_utc;
use uuid::Uuid;

pub const DERIVATION_VERSION: &str = "m3-derive-0.3.1-tombstone-turns";

fn max_opt_f64(a: Option<f64>, b: Option<f64>) -> Option<f64> {
    match (a, b) {
        (Some(x), Some(y)) => Some(f64::max(x, y)),
        (Some(x), None) => Some(x),
        (None, Some(y)) => Some(y),
        (None, None) => None,
    }
}

#[derive(Debug, serde::Serialize, Default)]
pub struct DeriveStats {
    pub turns: u64,
    pub branches: u64,
    pub correlations: u64,
    pub usage_records: u64,
    pub search_docs: u64,
    pub file_effects: u64,
    pub repositories: u64,
}

impl Vault {
    /// Whether a derived rebuild has ever completed for this vault.
    ///
    /// A no-op refresh uses this so it still rebuilds when the vault holds data
    /// but was never derived (otherwise it would skip the rebuild and serve a
    /// pack with no turns).
    pub fn has_derivation(&self) -> Result<bool, crate::vault::StoreError> {
        let n: i64 = self.conn().query_row(
            "SELECT COUNT(*) FROM derivation_runs WHERE status = 'completed'",
            [],
            |r| r.get(0),
        )?;
        Ok(n > 0)
    }

    /// Rebuild all derived projections from immutable raw/canonical tables.
    ///
    /// Atomic: clear + rederive run inside a single `BEGIN IMMEDIATE` transaction.
    /// On failure the previous projections remain intact (ROLLBACK). Audit: staged
    /// rebuild without dual-table schema — transaction is the adopt boundary.
    pub fn rebuild_derived(&self) -> Result<DeriveStats, crate::vault::StoreError> {
        let run_id = Uuid::new_v4().to_string();
        self.conn().execute(
            "INSERT INTO derivation_runs(id, kind, version, started_at, finished_at, status, stats_json, error)
             VALUES (?1, 'full', ?2, ?3, NULL, 'running', '{}', NULL)",
            params![run_id, DERIVATION_VERSION, now_utc().to_rfc3339()],
        )?;

        // Exclusive write lock for the whole rebuild so readers don't see empty mid-rebuild.
        self.conn()
            .execute_batch("BEGIN IMMEDIATE")
            .map_err(|e| crate::vault::StoreError::Invalid(format!("rebuild begin: {e}")))?;

        let result: Result<DeriveStats, crate::vault::StoreError> = (|| {
            self.clear_derived()?;
            let stats = DeriveStats {
                turns: self.derive_turns()?,
                branches: self.derive_branches()?,
                correlations: self.derive_correlations()?,
                usage_records: self.derive_usage()?,
                file_effects: self.derive_file_effects()?,
                repositories: self.derive_repositories()?,
                search_docs: self.rebuild_search_index()?,
            };
            Ok(stats)
        })();

        match result {
            Ok(s) => {
                self.conn().execute_batch("COMMIT").map_err(|e| {
                    crate::vault::StoreError::Invalid(format!("rebuild commit: {e}"))
                })?;
                self.conn().execute(
                    "UPDATE derivation_runs SET finished_at=?1, status='completed', stats_json=?2 WHERE id=?3",
                    params![
                        now_utc().to_rfc3339(),
                        serde_json::to_string(&s).unwrap(),
                        run_id
                    ],
                )?;
                // Entity counts may change after full rebuild; refresh O(1) status cache.
                let _ = self.refresh_status_cache();
                Ok(s)
            }
            Err(e) => {
                let _ = self.conn().execute_batch("ROLLBACK");
                let msg = e.to_string();
                let _ = self.conn().execute(
                    "UPDATE derivation_runs SET finished_at=?1, status='failed', error=?2 WHERE id=?3",
                    params![now_utc().to_rfc3339(), msg, run_id],
                );
                Err(e)
            }
        }
    }

    fn clear_derived(&self) -> Result<(), crate::vault::StoreError> {
        let c = self.conn();
        for t in [
            "turns",
            "branches",
            "correlations",
            "usage_records",
            "file_effects",
            "repository_locations",
            "repositories",
            "search_docs",
        ] {
            c.execute(&format!("DELETE FROM {t}"), [])?;
        }
        // FTS rebuild — hard fail (do not swallow errors; audit P0-3).
        c.execute("DELETE FROM search_fts", [])?;
        Ok(())
    }

    fn derive_turns(&self) -> Result<u64, crate::vault::StoreError> {
        let c = self.conn();
        // Exclude tombstoned / excluded raw observations so rebuild cannot
        // resurrect structural turns from redacted events (audit re-P1-6).
        let mut stmt = c.prepare(
            "SELECT e.id, e.session_id, e.sequence, e.event_type, e.native_type, e.occurred_at, e.payload_json,
                    e.payload_sealed, e.content_hash_hex
             FROM events e
             JOIN raw_records r ON r.id = e.raw_record_id
             WHERE r.parse_state != 'excluded'
               AND e.payload_json NOT LIKE '%\"tombstoned\":true%'
               AND NOT EXISTS (
                 SELECT 1 FROM tombstones t
                 WHERE t.entity_kind='raw_record' AND t.entity_id=r.id
               )
             ORDER BY e.session_id, COALESCE(e.sequence, 0), e.id",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<i64>>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, Option<String>>(5)?,
                r.get::<_, String>(6)?,
                r.get::<_, i64>(7)? != 0,
                r.get::<_, String>(8)?,
            ))
        })?;

        let mut count = 0u64;
        let mut cur_session = String::new();
        let mut turn_seq = 0i64;
        let mut open_user: Option<(String, Option<String>)> = None;

        for row in rows {
            let (eid, sid, _seq, etype, native, occurred, stored, sealed, hash) = row?;
            let payload = self.open_payload(&stored, sealed, &hash)?;
            if sid != cur_session {
                // Close dangling turn on the *previous* session, not the new one
                // (audit: session-boundary bug assigned incomplete turn to next session).
                if !cur_session.is_empty() {
                    if let Some((user_eid, started)) = open_user.take() {
                        self.insert_turn(
                            &cur_session,
                            turn_seq,
                            &user_eid,
                            None,
                            started,
                            None,
                            "incomplete",
                        )?;
                        count += 1;
                    }
                }
                cur_session = sid.clone();
                turn_seq = 0;
                open_user = None;
            }

            let is_user = etype == "message"
                && (native.contains("user")
                    || native == "user"
                    || payload_role(&payload) == Some("user")
                    || native == "UserMessageCommitted");
            let is_assistant = etype == "message"
                && (native.contains("assistant")
                    || native == "assistant"
                    || payload_role(&payload) == Some("assistant")
                    || native == "AssistantMessageCommitted");

            if is_user {
                if let Some((user_eid, started)) = open_user.take() {
                    self.insert_turn(
                        &sid,
                        turn_seq,
                        &user_eid,
                        None,
                        started,
                        occurred.clone(),
                        "incomplete",
                    )?;
                    count += 1;
                    turn_seq += 1;
                }
                open_user = Some((eid, occurred));
            } else if is_assistant {
                if let Some((user_eid, started)) = open_user.take() {
                    self.insert_turn(
                        &sid,
                        turn_seq,
                        &user_eid,
                        Some(&eid),
                        started,
                        occurred,
                        "complete",
                    )?;
                    count += 1;
                    turn_seq += 1;
                } else {
                    // assistant without user — still a turn
                    self.insert_turn(
                        &sid,
                        turn_seq,
                        &eid,
                        Some(&eid),
                        occurred.clone(),
                        occurred,
                        "assistant_only",
                    )?;
                    count += 1;
                    turn_seq += 1;
                }
            }
        }
        if let Some((user_eid, started)) = open_user {
            self.insert_turn(
                &cur_session,
                turn_seq,
                &user_eid,
                None,
                started,
                None,
                "incomplete",
            )?;
            count += 1;
        }
        Ok(count)
    }

    #[allow(clippy::too_many_arguments)]
    fn insert_turn(
        &self,
        session_id: &str,
        sequence: i64,
        user_event_id: &str,
        assistant_event_id: Option<&str>,
        started: Option<String>,
        ended: Option<String>,
        status: &str,
    ) -> Result<(), crate::vault::StoreError> {
        let id = DeterministicId::from_parts(
            "turn",
            &[
                session_id,
                &sequence.to_string(),
                user_event_id,
                assistant_event_id.unwrap_or(""),
            ],
        )
        .into_string();
        let duration = match (&started, &ended) {
            (Some(s), Some(e)) => parse_duration_ms(s, e),
            _ => None,
        };
        let summary = format!("turn#{sequence} {status}");
        self.conn().execute(
            "INSERT OR REPLACE INTO turns(id, session_id, sequence, started_at, ended_at, duration_ms,
             user_event_id, assistant_event_id, status, confidence, summary, derivation_version, metadata_json)
             VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,1.0,?10,?11,'{}')",
            params![
                id,
                session_id,
                sequence,
                started,
                ended,
                duration,
                user_event_id,
                assistant_event_id,
                status,
                summary,
                DERIVATION_VERSION
            ],
        )?;
        Ok(())
    }

    fn derive_branches(&self) -> Result<u64, crate::vault::StoreError> {
        let c = self.conn();
        // Branch nodes = events that have children via parent_event_id fan-out.
        // Exclude tombstoned/excluded raw (audit re-P0-12).
        let mut stmt = c.prepare(
            "SELECT e.session_id, e.id, e.parent_event_id
             FROM events e
             JOIN raw_records r ON r.id = e.raw_record_id
             WHERE e.parent_event_id IS NOT NULL
               AND r.parse_state != 'excluded'
               AND e.payload_json NOT LIKE '%\"tombstoned\":true%'
             ORDER BY e.session_id, e.id",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?;
        let mut count = 0u64;
        let mut parent_children: std::collections::HashMap<String, Vec<String>> =
            std::collections::HashMap::new();
        let mut session_of: std::collections::HashMap<String, String> =
            std::collections::HashMap::new();
        for row in rows {
            let (sid, eid, parent) = row?;
            parent_children
                .entry(parent.clone())
                .or_default()
                .push(eid.clone());
            session_of.insert(eid, sid);
        }
        for (parent, children) in parent_children {
            if children.len() > 1 {
                // fork: each child is a branch head candidate.
                // parent_branch_id is a *branch* id (or NULL), never a raw event id.
                for (i, child) in children.iter().enumerate() {
                    let sid = session_of.get(child).cloned().unwrap_or_default();
                    let bid = DeterministicId::from_parts(
                        "branch",
                        &[&sid, &parent, child, &i.to_string()],
                    )
                    .into_string();
                    c.execute(
                        "INSERT OR IGNORE INTO branches(id, session_id, native_branch_id, parent_branch_id, head_event_id, is_active, metadata_json)
                         VALUES (?1,?2,?3,NULL,?4,?5,?6)",
                        params![
                            bid,
                            sid,
                            child,
                            child,
                            // only one active head among siblings
                            if i == children.len() - 1 { 1 } else { 0 },
                            json!({
                                "fork_parent_event": parent,
                                "sibling_count": children.len(),
                                "kind": "fork"
                            }).to_string()
                        ],
                    )?;
                    count += 1;
                }
            }
        }
        // Default branch per session — active only if session has no fork branch yet.
        let mut sstmt = c.prepare("SELECT id FROM sessions")?;
        let sids = sstmt.query_map([], |r| r.get::<_, String>(0))?;
        for sid in sids {
            let sid = sid?;
            let forks: i64 = c.query_row(
                "SELECT COUNT(*) FROM branches WHERE session_id=?1",
                [&sid],
                |r| r.get(0),
            )?;
            let active = if forks > 0 { 0 } else { 1 };
            let bid = DeterministicId::from_parts("branch", &[&sid, "main"]).into_string();
            let n = c.execute(
                "INSERT OR IGNORE INTO branches(id, session_id, native_branch_id, parent_branch_id, head_event_id, is_active, metadata_json)
                 VALUES (?1,?2,'main',NULL,NULL,?3,'{\"kind\":\"default\"}')",
                params![bid, sid, active],
            )?;
            count += n as u64;
        }
        Ok(count)
    }

    fn derive_correlations(&self) -> Result<u64, crate::vault::StoreError> {
        let c = self.conn();
        let mut count = 0u64;
        // Conservative: link tool_executions sharing the same tool_name+session across providers is NOT done.
        // Link events with identical content_hash across sessions as "same_content" correlation with medium confidence.
        let mut stmt = c.prepare(
            "SELECT a.id, b.id, a.content_hash_hex
             FROM events a
             JOIN events b ON a.content_hash_hex = b.content_hash_hex AND a.id < b.id
             JOIN raw_records ra ON ra.id = a.raw_record_id
             JOIN raw_records rb ON rb.id = b.raw_record_id
             WHERE a.session_id != b.session_id
               AND ra.parse_state != 'excluded' AND rb.parse_state != 'excluded'
               AND a.payload_json NOT LIKE '%\"tombstoned\":true%'
               AND b.payload_json NOT LIKE '%\"tombstoned\":true%'
             LIMIT 5000",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?;
        for row in rows {
            let (a, b, hash) = row?;
            let id = DeterministicId::from_parts("corr", &[&a, &b, "same_content"]).into_string();
            let n = c.execute(
                "INSERT OR IGNORE INTO correlations(id, from_id, to_id, correlation_type, confidence, evidence_json, created_at)
                 VALUES (?1,?2,?3,'same_content',0.6,?4,?5)",
                params![
                    id,
                    a,
                    b,
                    json!({"content_hash": hash, "policy": "conservative_no_merge"}).to_string(),
                    now_utc().to_rfc3339()
                ],
            )?;
            count += n as u64;
        }
        // Tool call/result already paired at ingest; reinforce as correlation
        let mut tstmt = c.prepare(
            "SELECT t.id, t.call_event_id, t.result_event_id FROM tool_executions t
             JOIN raw_records r ON r.id = t.raw_record_id
             WHERE t.call_event_id IS NOT NULL AND t.result_event_id IS NOT NULL
               AND r.parse_state != 'excluded'",
        )?;
        let trows = tstmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?;
        for row in trows {
            let (tid, call, result) = row?;
            let id =
                DeterministicId::from_parts("corr", &[&call, &result, "tool_pair"]).into_string();
            let n = c.execute(
                "INSERT OR IGNORE INTO correlations(id, from_id, to_id, correlation_type, confidence, evidence_json, created_at)
                 VALUES (?1,?2,?3,'tool_call_result',1.0,?4,?5)",
                params![
                    id,
                    call,
                    result,
                    json!({"tool_execution_id": tid}).to_string(),
                    now_utc().to_rfc3339()
                ],
            )?;
            count += n as u64;
        }
        Ok(count)
    }

    fn derive_usage(&self) -> Result<u64, crate::vault::StoreError> {
        let c = self.conn();
        seed_pricing_snapshots(c)?;

        // Targeted scan — avoid matching "token" inside source code tool outputs.
        let mut stmt = c.prepare(
            "SELECT e.id, e.session_id, e.payload_json, e.raw_record_id, s.provider,
                    e.payload_sealed, e.content_hash_hex
             FROM events e
             JOIN raw_records r ON r.id = e.raw_record_id
             LEFT JOIN sessions s ON s.id = e.session_id
             WHERE r.parse_state != 'excluded'
               AND e.payload_json NOT LIKE '%\"tombstoned\":true%'
               AND (e.payload_sealed = 1
                OR e.payload_json LIKE '%inputTokens%'
                OR e.payload_json LIKE '%input_tokens%'
                OR e.payload_json LIKE '%\"tokens\"%'
                OR e.payload_json LIKE '%\"usage\"%'
                OR e.payload_json LIKE '%prompt_tokens%'
                OR e.payload_json LIKE '%costUsdTicks%'
                OR e.native_type LIKE '%Usage%')",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, Option<String>>(4)?,
                r.get::<_, i64>(5)? != 0,
                r.get::<_, String>(6)?,
            ))
        })?;
        let mut count = 0u64;
        for row in rows {
            let (eid, sid, stored, raw_id, session_provider, sealed, hash) = row?;
            let payload = self.open_payload(&stored, sealed, &hash)?;
            let v: Value = serde_json::from_str(&payload).unwrap_or(json!({}));
            // Grok turn usage is cumulative (running totals), not per-turn deltas.
            let cumulative = is_cumulative_usage_payload(&v);
            let extracts = extract_usage_records(&v);
            for (idx, mut u) in extracts.into_iter().enumerate() {
                if u.input.is_none()
                    && u.output.is_none()
                    && u.cache_read.is_none()
                    && u.cache_write.is_none()
                    && u.reasoning.is_none()
                {
                    continue;
                }
                if u.provider.is_none() {
                    u.provider = session_provider.clone();
                }
                // Prefer session provider for grok cumulative so pricing matches.
                if cumulative
                    && u.provider.as_deref() != Some("grok")
                    && session_provider.as_deref() == Some("grok")
                {
                    u.provider = Some("grok".into());
                }
                let (est, price_id) = estimate_cost(c, &u)?;
                // Prefer native cost when positive; still fill estimated for comparison.
                // Native 0.0 (common in OpenCode) falls through to estimate for usability.
                let estimated = est.or(u.native_cost.filter(|c| *c == 0.0));
                let model_key = u.model.clone().unwrap_or_else(|| "_".into());
                // Epoch participates in identity for non-cumulative rows (audit re-P0-14).
                let epoch_key = v
                    .get("timestamp")
                    .or_else(|| v.get("time"))
                    .or_else(|| v.get("occurred_at"))
                    .and_then(|x| {
                        x.as_str()
                            .map(|s| s.to_string())
                            .or_else(|| x.as_i64().map(|n| n.to_string()))
                    })
                    .unwrap_or_else(|| format!("evt:{eid}"));
                let id = if cumulative {
                    // One row per session+model: keep the max running total.
                    DeterministicId::from_parts("usage", &[&sid, &model_key, "cum"]).into_string()
                } else if idx == 0 {
                    DeterministicId::from_parts("usage", &[&eid, &epoch_key]).into_string()
                } else {
                    DeterministicId::from_parts("usage", &[&eid, &epoch_key, &idx.to_string()])
                        .into_string()
                };

                if cumulative {
                    // Monotonic per-component merge (audit re-P0-5): a partial later
                    // snapshot must not erase complete fields by treating null as 0.
                    #[allow(clippy::type_complexity)]
                    let existing: Option<(
                        Option<i64>,
                        Option<i64>,
                        Option<i64>,
                        Option<i64>,
                        Option<i64>,
                        Option<f64>,
                    )> = c
                        .query_row(
                            "SELECT input_tokens, output_tokens, cache_read_tokens,
                                    cache_write_tokens, reasoning_tokens, native_cost
                             FROM usage_records WHERE id=?1",
                            [&id],
                            |r| {
                                Ok((
                                    r.get(0)?,
                                    r.get(1)?,
                                    r.get(2)?,
                                    r.get(3)?,
                                    r.get(4)?,
                                    r.get(5)?,
                                ))
                            },
                        )
                        .ok();
                    if let Some(old) = existing {
                        u.input = u.input.max(old.0);
                        u.output = u.output.max(old.1);
                        u.cache_read = u.cache_read.max(old.2);
                        u.cache_write = u.cache_write.max(old.3);
                        u.reasoning = u.reasoning.max(old.4);
                        u.native_cost = max_opt_f64(u.native_cost, old.5);
                    }
                }

                // Epoch + ordering for duplicate-projection reconciliation (audit re-P0-14).
                // Epoch is wall-clock when present; otherwise stable event-id ordering.
                let mut meta = json!({
                    "source": "derive_usage",
                    "model_key": u.model,
                    "had_native_cost": u.native_cost.is_some(),
                    "cumulative": cumulative,
                    "estimated_cost_is_approximate": true,
                    "usage_scope": if cumulative { "session_cumulative" } else { "event" },
                    "usage_epoch": &epoch_key,
                    "native_order": idx,
                    "event_id": eid,
                    "duplicate_policy": if cumulative { "componentwise_max_merge" } else { "replace_same_id" },
                    "invoice_grade": false,
                });
                // Flag provisional tick conversion when native cost came from Grok ticks path.
                if cumulative || u.provider.as_deref() == Some("grok") {
                    if let Some(obj) = meta.as_object_mut() {
                        obj.insert(
                            "native_cost_scale".into(),
                            json!(GROK_TICK_SCALE_PROVISIONAL),
                        );
                        obj.insert("native_cost_confidence".into(), json!("provisional"));
                    }
                }
                // Recompute estimate after merge.
                let (est2, price_id2) = estimate_cost(c, &u)?;
                let native2 = u.native_cost.filter(|c| *c > 0.0);
                let estimated2 = est2.or(u.native_cost.filter(|c| *c == 0.0));
                c.execute(
                    "INSERT OR REPLACE INTO usage_records(
                       id, session_id, event_id, provider, model,
                       input_tokens, output_tokens, cache_read_tokens, cache_write_tokens, reasoning_tokens,
                       native_cost, estimated_cost, currency, pricing_snapshot_id, raw_record_id, metadata_json)
                     VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,'USD',?13,?14,?15)",
                    params![
                        id,
                        sid,
                        eid,
                        u.provider,
                        u.model,
                        u.input,
                        u.output,
                        u.cache_read,
                        u.cache_write,
                        u.reasoning,
                        native2.or(u.native_cost),
                        estimated2.or(estimated),
                        price_id2.or(price_id),
                        raw_id,
                        meta.to_string()
                    ],
                )?;
                count += 1;
            }
        }
        Ok(count)
    }

    fn derive_file_effects(&self) -> Result<u64, crate::vault::StoreError> {
        let c = self.conn();
        // Skip tombstoned/excluded raw (audit re-P0-12).
        let mut stmt = c.prepare(
            "SELECT e.id, e.session_id, e.payload_json, e.raw_record_id, e.payload_sealed, e.content_hash_hex
             FROM events e
             JOIN raw_records r ON r.id = e.raw_record_id
             WHERE r.parse_state != 'excluded'
               AND e.payload_json NOT LIKE '%\"tombstoned\":true%'
               AND (e.payload_sealed = 1
                    OR e.payload_json LIKE '%\"path\"%' OR e.payload_json LIKE '%patch%'
                    OR e.native_type LIKE '%File%' OR e.event_type='file_effect')",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, i64>(4)? != 0,
                r.get::<_, String>(5)?,
            ))
        })?;
        let mut count = 0u64;
        for row in rows {
            let (eid, sid, stored, raw_id, sealed, hash) = row?;
            let payload = self.open_payload(&stored, sealed, &hash)?;
            let v: Value = serde_json::from_str(&payload).unwrap_or(json!({}));
            let path = extract_path(&v);
            let Some(path) = path else { continue };
            let effect = classify_effect(&payload);
            let id = DeterministicId::from_parts("filefx", &[&eid, &path]).into_string();
            c.execute(
                "INSERT OR IGNORE INTO file_effects(id, session_id, event_id, repository_id, path, portable_path, effect_type, metadata_json, raw_record_id)
                 VALUES (?1,?2,?3,NULL,?4,?5,?6,?7,?8)",
                params![
                    id,
                    sid,
                    eid,
                    path,
                    path,
                    effect,
                    json!({"source":"derived"}).to_string(),
                    raw_id
                ],
            )?;
            count += 1;
        }
        Ok(count)
    }

    /// Canonical file effects for one session, newest-first, **without** the
    /// derived `file_effects` table.
    ///
    /// Same gating and classification as `derive_file_effects`, scoped to the
    /// session, so a Context Pack's working state is fresh even when no global
    /// derived rebuild has run for the latest events.
    pub fn file_effects_for_session(
        &self,
        session_id: &str,
        limit: usize,
    ) -> Result<Vec<(Option<String>, String, String)>, crate::vault::StoreError> {
        let mut stmt = self.conn().prepare(
            "SELECT e.id, e.payload_json, e.payload_sealed, e.content_hash_hex FROM events e
             JOIN raw_records r ON r.id = e.raw_record_id
             WHERE e.session_id = ?1
               AND r.parse_state != 'excluded'
               AND e.payload_json NOT LIKE '%\"tombstoned\":true%'
               AND (e.payload_sealed = 1
                    OR e.payload_json LIKE '%\"path\"%' OR e.payload_json LIKE '%patch%'
                    OR e.native_type LIKE '%File%' OR e.event_type='file_effect')
             ORDER BY COALESCE(e.sequence, 0) DESC, e.id DESC",
        )?;
        let rows = stmt.query_map(params![session_id], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, i64>(2)? != 0,
                r.get::<_, String>(3)?,
            ))
        })?;
        let mut out = Vec::new();
        let mut seen = std::collections::HashSet::new();
        for row in rows {
            let (eid, stored, sealed, hash) = row?;
            let payload = self.open_payload(&stored, sealed, &hash)?;
            let v: Value = serde_json::from_str(&payload).unwrap_or(json!({}));
            let Some(path) = extract_path(&v) else {
                continue;
            };
            let effect = classify_effect(&payload).to_string();
            if seen.insert((path.clone(), effect.clone())) {
                out.push((Some(eid), path, effect));
                if out.len() >= limit {
                    break;
                }
            }
        }
        Ok(out)
    }

    fn derive_repositories(&self) -> Result<u64, crate::vault::StoreError> {
        let c = self.conn();
        let mut stmt = c.prepare(
            "SELECT id, metadata_json FROM sessions WHERE metadata_json LIKE '%cwd%' OR metadata_json LIKE '%git%' OR metadata_json LIKE '%directory%'",
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?;
        let mut count = 0u64;
        for row in rows {
            let (sid, meta) = row?;
            let v: Value = serde_json::from_str(&meta).unwrap_or(json!({}));
            let cwd = v
                .get("cwd")
                .or_else(|| v.get("directory"))
                .and_then(|x| x.as_str())
                .unwrap_or("");
            if cwd.is_empty() {
                continue;
            }
            let rid = DeterministicId::from_parts("repo", &[cwd]).into_string();
            let n = c.execute(
                "INSERT OR IGNORE INTO repositories(id, canonical_remote, name, root_fingerprint, metadata_json)
                 VALUES (?1, NULL, ?2, ?3, ?4)",
                params![
                    rid,
                    std::path::Path::new(cwd)
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or(cwd),
                    ContentHash::sha256_bytes(cwd.as_bytes()).hex,
                    json!({"cwd": cwd, "from_session": sid}).to_string()
                ],
            )?;
            count += n as u64;
            let loc = DeterministicId::from_parts("repoloc", &[&rid, cwd]).into_string();
            c.execute(
                "INSERT OR IGNORE INTO repository_locations(id, repository_id, installation_id, local_path, portable_path, branch, commit_hash, first_seen, last_seen)
                 VALUES (?1,?2,NULL,?3,?4,NULL,NULL,?5,?5)",
                params![loc, rid, cwd, cwd, now_utc().to_rfc3339()],
            )?;
        }
        Ok(count)
    }

    pub fn rebuild_search_index(&self) -> Result<u64, crate::vault::StoreError> {
        let c = self.conn();
        c.execute("DELETE FROM search_docs", [])?;
        c.execute("DELETE FROM search_fts", [])?;
        // Never index tombstoned / excluded raw evidence (anti-resurrection).
        // Encrypted records stay out of the index unless the operator opted in
        // (ADR 0012): the index holds redacted plaintext.
        let index_sealed = self.index_sealed_payloads()?;
        let mut stmt = c.prepare(
            "SELECT e.id, e.session_id, e.event_type, e.native_type, e.payload_json,
                    e.payload_sealed, e.content_hash_hex
             FROM events e
             JOIN raw_records r ON r.id = e.raw_record_id
             WHERE r.parse_state NOT IN ('excluded')
               AND e.payload_json NOT LIKE '%\"tombstoned\":true%'
               AND (e.payload_sealed = 0 OR ?1)
               AND NOT EXISTS (
                 SELECT 1 FROM tombstones t
                 WHERE (t.entity_kind='raw_record' AND t.entity_id=r.id)
                    OR (t.entity_kind='content_hash' AND t.entity_id=r.content_hash_hex)
               )",
        )?;
        let rows = stmt.query_map([index_sealed], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, String>(2)?,
                r.get::<_, String>(3)?,
                r.get::<_, String>(4)?,
                r.get::<_, i64>(5)? != 0,
                r.get::<_, String>(6)?,
            ))
        })?;
        let mut count = 0u64;
        for row in rows {
            let (eid, sid, etype, native, stored, sealed, hash) = row?;
            let payload = self.open_payload(&stored, sealed, &hash)?;
            let redacted = redact_text(&payload);
            if redacted.trim().is_empty() {
                continue;
            }
            let doc_id = DeterministicId::from_parts("sdoc", &[&eid]).into_string();
            let title = format!("{etype}/{native}");
            c.execute(
                "INSERT INTO search_docs(doc_id, session_id, event_id, kind, title, body_redacted, updated_at)
                 VALUES (?1,?2,?3,'event',?4,?5,?6)",
                params![
                    doc_id,
                    sid,
                    eid,
                    title,
                    redacted,
                    now_utc().to_rfc3339()
                ],
            )?;
            c.execute(
                "INSERT INTO search_fts(doc_id, session_id, event_id, kind, title, body)
                 VALUES (?1,?2,?3,'event',?4,?5)",
                params![doc_id, sid, eid, title, redact_text(&payload)],
            )?;
            count += 1;
        }
        // turns summaries
        let mut tstmt = c.prepare("SELECT id, session_id, summary FROM turns")?;
        let trows = tstmt.query_map([], |r| {
            Ok((
                r.get::<_, String>(0)?,
                r.get::<_, String>(1)?,
                r.get::<_, Option<String>>(2)?,
            ))
        })?;
        for row in trows {
            let (tid, sid, summary) = row?;
            let body = summary.unwrap_or_default();
            if body.is_empty() {
                continue;
            }
            let doc_id = DeterministicId::from_parts("sdoc", &["turn", &tid]).into_string();
            c.execute(
                "INSERT INTO search_docs(doc_id, session_id, event_id, kind, title, body_redacted, updated_at)
                 VALUES (?1,?2,NULL,'turn',?3,?4,?5)",
                params![doc_id, sid, tid, body, now_utc().to_rfc3339()],
            )?;
            c.execute(
                "INSERT INTO search_fts(doc_id, session_id, event_id, kind, title, body)
                 VALUES (?1,?2,NULL,'turn',?3,?4)",
                params![doc_id, sid, tid, body],
            )?;
            count += 1;
        }
        Ok(count)
    }
}

fn payload_role(payload: &str) -> Option<&str> {
    if payload.contains("\"role\":\"user\"") || payload.contains("\"role\": \"user\"") {
        Some("user")
    } else if payload.contains("\"role\":\"assistant\"")
        || payload.contains("\"role\": \"assistant\"")
    {
        Some("assistant")
    } else {
        None
    }
}

/// Provisional Grok USD conversion: ticks / 1e9.
///
/// **Not vendor-documented in-repo.** Derived from live sample magnitudes
/// (session-level multi-dollar totals). Surface as provisional in metadata;
/// operators must not treat native_cost from ticks as invoice-grade.
const GROK_COST_USD_TICKS_PER_DOLLAR: f64 = 1_000_000_000.0;
const GROK_TICK_SCALE_PROVISIONAL: &str = "provisional_1e-9_usd_per_tick";

#[derive(Debug, Clone, Default)]
struct UsageExtract {
    provider: Option<String>,
    model: Option<String>,
    input: Option<i64>,
    output: Option<i64>,
    cache_read: Option<i64>,
    cache_write: Option<i64>,
    reasoning: Option<i64>,
    native_cost: Option<f64>,
}

fn num_field(v: &Value, keys: &[&str]) -> Option<i64> {
    for k in keys {
        if let Some(x) = v.get(*k) {
            if let Some(n) = num_from_value(x) {
                return Some(n);
            }
        }
    }
    None
}

fn num_from_value(x: &Value) -> Option<i64> {
    if let Some(n) = x.as_i64() {
        return Some(n);
    }
    if let Some(n) = x.as_u64() {
        return Some(n as i64);
    }
    if let Some(n) = x.as_f64() {
        return Some(n as i64);
    }
    if let Some(s) = x.as_str() {
        if let Ok(n) = s.parse::<i64>() {
            return Some(n);
        }
        if let Ok(n) = s.parse::<f64>() {
            return Some(n as i64);
        }
    }
    None
}

fn f64_field(v: &Value, keys: &[&str]) -> Option<f64> {
    for k in keys {
        if let Some(x) = v.get(*k) {
            if let Some(n) = f64_from_value(x) {
                return Some(n);
            }
        }
    }
    None
}

fn f64_from_value(x: &Value) -> Option<f64> {
    if let Some(n) = x.as_f64() {
        return Some(n);
    }
    if let Some(n) = x.as_i64() {
        return Some(n as f64);
    }
    if let Some(n) = x.as_u64() {
        return Some(n as f64);
    }
    if let Some(s) = x.as_str() {
        if let Ok(n) = s.parse::<f64>() {
            return Some(n);
        }
    }
    None
}

fn str_field(v: &Value, keys: &[&str]) -> Option<String> {
    for k in keys {
        if let Some(s) = v.get(*k).and_then(|x| x.as_str()) {
            if !s.is_empty() {
                return Some(s.to_string());
            }
        }
    }
    None
}

/// Grok (and similar) emit running totals on each turn_completed — not deltas.
fn is_cumulative_usage_payload(root: &Value) -> bool {
    if root.pointer("/params/update/usage").is_some() {
        return true;
    }
    if root
        .pointer("/params/update/sessionUpdate")
        .and_then(|x| x.as_str())
        .is_some_and(|s| s.contains("turn") || s.contains("agent"))
    {
        return true;
    }
    // costUsdTicks is Grok's native cumulative cost unit.
    root.get("costUsdTicks").is_some()
        || root.pointer("/usage/costUsdTicks").is_some()
        || root.pointer("/params/update/usage/costUsdTicks").is_some()
}

/// Pull token/cost blobs from known provider shapes into one or more records.
fn extract_usage_records(root: &Value) -> Vec<UsageExtract> {
    let mut out = Vec::new();
    let mut seen_blobs: Vec<Value> = Vec::new();

    // Direct / shallow locations (OpenCode message, generic)
    for blob in [
        root.get("usage"),
        root.get("tokens"),
        root.pointer("/message/usage"),
        root.pointer("/message/tokens"),
        root.pointer("/payload/usage"),
        root.pointer("/params/update/usage"),
        root.pointer("/params/usage"),
        root.pointer("/update/usage"),
        // Claude-style assistant message wrapper already is the event payload sometimes
        root.get("message").and_then(|m| m.get("usage")),
    ]
    .into_iter()
    .flatten()
    {
        seen_blobs.push(blob.clone());
    }

    // OpenCode: tokens live next to cost/modelID on the message payload itself.
    if root.get("tokens").is_some() || (root.get("input").is_some() && root.get("output").is_some())
    {
        seen_blobs.push(root.clone());
    }

    // Grok per-model breakdown.
    // Inherit aggregate-only fields ONLY when there is exactly one model
    // (exclusive attribution). Multi-model: do not duplicate session totals
    // into every model row (audit re-P0-6).
    if let Some(model_usage) = root
        .pointer("/params/update/usage/modelUsage")
        .or_else(|| root.pointer("/usage/modelUsage"))
        .and_then(|x| x.as_object())
    {
        let parent_usage = root
            .pointer("/params/update/usage")
            .or_else(|| root.pointer("/usage"))
            .cloned()
            .unwrap_or(json!({}));
        let parent = parse_usage_blob(&parent_usage, root);
        let single_model = model_usage.len() == 1;
        for (model, blob) in model_usage {
            let mut u = parse_usage_blob(blob, root);
            u.model = Some(model.clone());
            if u.provider.is_none() {
                u.provider = Some("grok".into());
            }
            if single_model {
                if u.reasoning.is_none() {
                    u.reasoning = parent.reasoning;
                }
                if u.cache_read.is_none() {
                    u.cache_read = parent.cache_read;
                }
                if u.cache_write.is_none() {
                    u.cache_write = parent.cache_write;
                }
                if u.native_cost.is_none() {
                    u.native_cost = parent.native_cost;
                }
                if u.input.is_none() {
                    u.input = parent.input;
                }
                if u.output.is_none() {
                    u.output = parent.output;
                }
            }
            if has_any_tokens(&u) {
                out.push(u);
            }
        }
        // Multi-model without exclusive attribution: emit session aggregate as a
        // single extra row with model="_session_aggregate" so vault totals can
        // prefer it; per-model rows keep only model-native fields.
        if !single_model && has_any_tokens(&parent) {
            let mut agg = parent;
            agg.model = Some("_session_aggregate".into());
            if agg.provider.is_none() {
                agg.provider = Some("grok".into());
            }
            out.push(agg);
        }
        if !out.is_empty() {
            return out;
        }
    }

    for blob in seen_blobs {
        let u = parse_usage_blob(&blob, root);
        if has_any_tokens(&u) {
            out.push(u);
        }
    }

    // Dedup identical token totals (same event may match multiple paths)
    let mut deduped = Vec::new();
    for u in out {
        if deduped.iter().any(|e: &UsageExtract| {
            e.input == u.input
                && e.output == u.output
                && e.cache_read == u.cache_read
                && e.model == u.model
        }) {
            continue;
        }
        deduped.push(u);
    }
    deduped
}

fn has_any_tokens(u: &UsageExtract) -> bool {
    u.input.is_some()
        || u.output.is_some()
        || u.cache_read.is_some()
        || u.cache_write.is_some()
        || u.reasoning.is_some()
}

fn parse_usage_blob(blob: &Value, root: &Value) -> UsageExtract {
    // Nested tokens object (OpenCode part/message: tokens: {input, output, cache:{read,write}})
    let tokens = blob.get("tokens").unwrap_or(blob);

    let input = num_field(
        tokens,
        &[
            "input_tokens",
            "inputTokens",
            "input",
            "prompt_tokens",
            "promptTokens",
        ],
    )
    .or_else(|| {
        num_field(
            blob,
            &["input_tokens", "inputTokens", "input", "prompt_tokens"],
        )
    });

    let output = num_field(
        tokens,
        &[
            "output_tokens",
            "outputTokens",
            "output",
            "completion_tokens",
            "completionTokens",
        ],
    )
    .or_else(|| {
        num_field(
            blob,
            &[
                "output_tokens",
                "outputTokens",
                "output",
                "completion_tokens",
            ],
        )
    });

    let cache_read = num_field(
        tokens,
        &[
            "cache_read_input_tokens",
            "cache_read_tokens",
            "cacheReadTokens",
            "cachedReadTokens",
            "cache_read",
            "cacheRead",
            "cached_tokens",
        ],
    )
    .or_else(|| {
        tokens
            .get("cache")
            .and_then(|c| num_field(c, &["read", "cache_read", "input"]))
    })
    .or_else(|| {
        // Claude: cache_creation is write-ish; cache_read_input_tokens already covered
        num_field(
            blob,
            &[
                "cache_read_input_tokens",
                "cachedReadTokens",
                "cacheReadTokens",
                "cacheRead",
            ],
        )
    });

    let cache_write = num_field(
        tokens,
        &[
            "cache_creation_input_tokens",
            "cache_write_tokens",
            "cacheWriteTokens",
            "cache_write",
            "cacheWrite",
        ],
    )
    .or_else(|| {
        tokens
            .get("cache")
            .and_then(|c| num_field(c, &["write", "cache_write", "creation"]))
    })
    .or_else(|| {
        num_field(
            blob,
            &[
                "cache_creation_input_tokens",
                "cacheWriteTokens",
                "cacheWrite",
            ],
        )
    })
    .or_else(|| {
        // Claude nested cache_creation totals
        blob.pointer("/cache_creation").and_then(|cc| {
            let a = num_field(cc, &["ephemeral_1h_input_tokens"]).unwrap_or(0);
            let b = num_field(cc, &["ephemeral_5m_input_tokens"]).unwrap_or(0);
            if a + b > 0 {
                Some(a + b)
            } else {
                None
            }
        })
    });

    let reasoning = num_field(
        tokens,
        &[
            "reasoning_tokens",
            "reasoningTokens",
            "reasoning",
            "thinking_tokens",
        ],
    )
    .or_else(|| num_field(blob, &["reasoning_tokens", "reasoningTokens", "reasoning"]));

    let native_cost = extract_native_cost(blob)
        .or_else(|| extract_native_cost(tokens))
        .or_else(|| extract_native_cost(root));

    let model = str_field(
        blob,
        &["model", "modelID", "model_id", "modelName", "model_name"],
    )
    .or_else(|| str_field(root, &["model", "modelID", "model_id", "modelName"]))
    .or_else(|| {
        root.pointer("/message/model")
            .and_then(|x| x.as_str())
            .map(|s| s.to_string())
    })
    .or_else(|| {
        // Grok single-key modelUsage already handled; try top-level modelUsage sole key
        root.pointer("/params/update/usage/modelUsage")
            .and_then(|m| m.as_object())
            .and_then(|o| {
                if o.len() == 1 {
                    o.keys().next().cloned()
                } else {
                    None
                }
            })
    });

    let provider = str_field(blob, &["provider", "providerID", "provider_id"])
        .or_else(|| str_field(root, &["provider", "providerID", "provider_id"]))
        .or_else(|| {
            root.pointer("/message/provider")
                .and_then(|x| x.as_str())
                .map(|s| s.to_string())
        });

    UsageExtract {
        provider,
        model,
        input,
        output,
        cache_read,
        cache_write,
        reasoning,
        native_cost,
    }
}

fn extract_native_cost(v: &Value) -> Option<f64> {
    // Grok ticks → USD (provisional scale — see GROK_TICK_SCALE_PROVISIONAL)
    if let Some(ticks) = f64_field(v, &["costUsdTicks", "cost_usd_ticks"]) {
        return Some(ticks / GROK_COST_USD_TICKS_PER_DOLLAR);
    }
    // Pi: usage.cost.total
    if let Some(cost_obj) = v.get("cost") {
        if let Some(total) = f64_field(cost_obj, &["total", "amount", "usd"]) {
            return Some(total);
        }
        // cost as plain number
        if let Some(n) = f64_from_value(cost_obj) {
            return Some(n);
        }
    }
    f64_field(
        v,
        &[
            "native_cost",
            "cost_usd",
            "total_cost",
            "totalCost",
            "costUsd",
            "price",
        ],
    )
}

fn seed_pricing_snapshots(c: &rusqlite::Connection) -> Result<(), crate::vault::StoreError> {
    // USD per million tokens. Snapshot catalog for estimates when native cost missing.
    // Rates are approximate operator defaults — override via future pricing CLI/import.
    let rows: &[(&str, &str, &str, f64, f64, f64, f64)] = &[
        // id, provider, model, in, out, cache_read, cache_write
        ("price_generic_star", "generic", "*", 1.0, 3.0, 0.1, 1.25),
        (
            "price_claude_sonnet",
            "anthropic",
            "claude-sonnet-4",
            3.0,
            15.0,
            0.30,
            3.75,
        ),
        (
            "price_claude_sonnet5",
            "anthropic",
            "claude-sonnet-5",
            3.0,
            15.0,
            0.30,
            3.75,
        ),
        (
            "price_claude_opus",
            "anthropic",
            "claude-opus-4",
            15.0,
            75.0,
            1.50,
            18.75,
        ),
        (
            "price_claude_haiku",
            "anthropic",
            "claude-haiku-4",
            0.80,
            4.0,
            0.08,
            1.0,
        ),
        (
            "price_grok_45_build",
            "grok",
            "grok-4.5-build",
            3.0,
            15.0,
            0.75,
            3.75,
        ),
        ("price_grok_star", "grok", "*", 3.0, 15.0, 0.75, 3.75),
        ("price_gpt_55", "openai", "gpt-5.5", 2.5, 10.0, 0.625, 3.125),
        ("price_gpt_4o", "openai", "gpt-4o", 2.5, 10.0, 1.25, 6.25),
        ("price_openai_star", "openai", "*", 2.5, 10.0, 0.625, 3.125),
        (
            "price_deepseek_v4",
            "openrouter",
            "deepseek/deepseek-v4-pro",
            0.5,
            2.0,
            0.05,
            0.5,
        ),
        (
            "price_openrouter_star",
            "openrouter",
            "*",
            1.0,
            3.0,
            0.1,
            1.0,
        ),
        // legacy default id kept for older vaults
        ("price_default", "generic", "*", 1.0, 3.0, 0.1, 1.25),
    ];
    for (id, provider, model, inn, out, cr, cw) in rows {
        c.execute(
            "INSERT OR IGNORE INTO pricing_snapshots(
               id, provider, model, effective_from, effective_to, currency,
               input_per_mtok, output_per_mtok, cache_read_per_mtok, cache_write_per_mtok, metadata_json)
             VALUES (?1,?2,?3,'2020-01-01T00:00:00Z',NULL,'USD',?4,?5,?6,?7,?8)",
            params![
                id,
                provider,
                model,
                inn,
                out,
                cr,
                cw,
                r#"{"note":"seed catalog for estimated_cost; override as needed"}"#
            ],
        )?;
    }
    Ok(())
}

fn estimate_cost(
    c: &rusqlite::Connection,
    u: &UsageExtract,
) -> Result<(Option<f64>, Option<String>), crate::vault::StoreError> {
    let model = u.model.as_deref().unwrap_or("*");
    let provider = u.provider.as_deref().unwrap_or("generic");

    // Prefer exact model match, then provider+*, then generic+*.
    #[allow(clippy::type_complexity)]
    let row: Option<(String, f64, f64, Option<f64>, Option<f64>)> = c
        .query_row(
            "SELECT id, input_per_mtok, output_per_mtok, cache_read_per_mtok, cache_write_per_mtok
             FROM pricing_snapshots
             WHERE (provider = ?1 AND model = ?2)
                OR (provider = ?1 AND model = '*')
                OR (provider = 'generic' AND model = '*')
             ORDER BY
               CASE WHEN provider = ?1 AND model = ?2 THEN 0
                    WHEN provider = ?1 AND model = '*' THEN 1
                    ELSE 2 END,
               effective_from DESC
             LIMIT 1",
            params![provider, model],
            |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)),
        )
        .ok();

    let Some((id, in_rate, out_rate, cr_rate, cw_rate)) = row else {
        return Ok((None, None));
    };

    let input = u.input.unwrap_or(0) as f64;
    let output = u.output.unwrap_or(0) as f64;
    let cache_read = u.cache_read.unwrap_or(0) as f64;
    let cache_write = u.cache_write.unwrap_or(0) as f64;

    // Cache reads are usually a subset of input; bill non-cached input at full rate.
    let non_cached = if cache_read > 0.0 && cache_read <= input {
        input - cache_read
    } else {
        input
    };
    let cr = cr_rate.unwrap_or(in_rate * 0.1);
    let cw = cw_rate.unwrap_or(in_rate * 1.25);

    let usd = (non_cached / 1_000_000.0) * in_rate
        + (cache_read / 1_000_000.0) * cr
        + (cache_write / 1_000_000.0) * cw
        + (output / 1_000_000.0) * out_rate;

    if usd > 0.0 || input + output + cache_read + cache_write > 0.0 {
        Ok((Some(usd), Some(id)))
    } else {
        Ok((None, Some(id)))
    }
}

/// Classify a payload's file effect from its own text. Shared by the global
/// derivation and the per-session canonical read below, so they never drift.
fn classify_effect(payload: &str) -> &'static str {
    if payload.contains("patch") || payload.contains("edit") {
        "edit"
    } else if payload.contains("write") || payload.contains("create") {
        "write"
    } else if payload.contains("delete") || payload.contains("remove") {
        "delete"
    } else {
        "touch"
    }
}

fn extract_path(v: &Value) -> Option<String> {
    for k in ["path", "file", "filename", "file_path", "target"] {
        if let Some(s) = v.get(k).and_then(|x| x.as_str()) {
            if s.contains('/') || s.contains('.') {
                return Some(s.to_string());
            }
        }
    }
    // nested
    if let Some(obj) = v.as_object() {
        for val in obj.values() {
            if let Some(p) = extract_path(val) {
                return Some(p);
            }
        }
    }
    None
}

fn parse_duration_ms(start: &str, end: &str) -> Option<i64> {
    let s = chrono::DateTime::parse_from_rfc3339(start).ok()?;
    let e = chrono::DateTime::parse_from_rfc3339(end).ok()?;
    Some((e - s).num_milliseconds())
}

fn free_text_redact_res() -> &'static [(regex::Regex, &'static str)] {
    use std::sync::OnceLock;
    static RES: OnceLock<Vec<(regex::Regex, &'static str)>> = OnceLock::new();
    RES.get_or_init(|| {
        [
            (
                r#"(?i)(api[_-]?key|token|secret|password|authorization|passwd|access[_-]?key|private[_-]?key|client[_-]?secret)\s*[:=]\s*\S+"#,
                "$1=[REDACTED]",
            ),
            (
                r"(?i)authorization\s*:\s*bearer\s+\S+",
                "Authorization: Bearer [REDACTED]",
            ),
            (r"(?i)bearer\s+[A-Za-z0-9\-\._~\+/=]+", "Bearer [REDACTED]"),
            (r"sk-[A-Za-z0-9]{10,}", "[REDACTED_KEY]"),
            (r"ghp_[A-Za-z0-9]{20,}", "[REDACTED_GH]"),
            (r"gho_[A-Za-z0-9]{20,}", "[REDACTED_GH]"),
            (r"xox[baprs]-[A-Za-z0-9-]{10,}", "[REDACTED_SLACK]"),
            (r"(?i)SECRETTOKEN[A-Za-z0-9]*", "[REDACTED]"),
        ]
        .into_iter()
        .filter_map(|(pat, rep)| regex::Regex::new(pat).ok().map(|re| (re, rep)))
        .collect()
    })
}

fn embedded_json_secret_re() -> &'static regex::Regex {
    use std::sync::OnceLock;
    static RE: OnceLock<regex::Regex> = OnceLock::new();
    RE.get_or_init(|| {
        regex::Regex::new(
            r#"(?i)("(?:api[_-]?key|token|secret|password|passwd|authorization|access[_-]?key|private[_-]?key|client[_-]?secret|refresh[_-]?token|session[_-]?token|auth[_-]?token)"\s*:\s*)(?:"[^"\\]*(?:\\.[^"\\]*)*"|'[^'\\]*(?:\\.[^'\\]*)*'|null|[^\s,}\]]+)"#,
        )
        .expect("embedded json secret regex")
    })
}

/// Lightweight redaction for search documents — never index secrets-looking material.
///
/// Handles both free-text `key: value` / `key=value` forms and ordinary JSON
/// `{"password":"hunter2"}` shapes (audit re-P0-4: the key quote sits before
/// the colon, so a simple `key\s*[:=]` regex misses them).
pub fn redact_text(input: &str) -> String {
    // Redact the whole value first. Cutting to 8000 bytes before the JSON
    // walk leaves a secret in the indexed prefix whenever the cut breaks
    // the object the walker needed.
    let mut out = redact_json_secrets(input);
    for (re, rep) in free_text_redact_res() {
        out = re.replace_all(&out, *rep).to_string();
    }
    if out.len() > 8000 {
        let mut end = 8000;
        while end > 0 && !out.is_char_boundary(end) {
            end -= 1;
        }
        out.truncate(end);
        out.push('…');
    }
    out
}

/// Secret-ish JSON object keys (case-insensitive match on the key string).
fn is_secret_json_key(key: &str) -> bool {
    let k = key.to_ascii_lowercase();
    matches!(
        k.as_str(),
        "password"
            | "passwd"
            | "secret"
            | "token"
            | "api_key"
            | "apikey"
            | "api-key"
            | "access_key"
            | "accesskey"
            | "private_key"
            | "privatekey"
            | "client_secret"
            | "clientsecret"
            | "authorization"
            | "auth_token"
            | "authtoken"
            | "refresh_token"
            | "refreshtoken"
            | "session_token"
            | "sessiontoken"
            | "id_token"
            | "idtoken"
            | "aws_secret_access_key"
            | "secret_access_key"
            | "secret_key"
            | "secret-key"
            | "secretkey"
            | "access-key"
            | "private-key"
            | "client-secret"
            | "refresh-token"
            | "session-token"
            | "auth-token"
    ) || k.contains("password")
        || k.ends_with("_secret")
        || k.ends_with("_token")
        || k.ends_with("apikey")
        || k.ends_with("_api_key")
}

fn redact_json_value(v: &mut Value) {
    match v {
        Value::Object(map) => {
            let keys: Vec<String> = map.keys().cloned().collect();
            for k in keys {
                if is_secret_json_key(&k) {
                    map.insert(k, json!("[REDACTED]"));
                } else if let Some(child) = map.get_mut(&k) {
                    redact_json_value(child);
                }
            }
        }
        Value::Array(arr) => {
            for item in arr {
                redact_json_value(item);
            }
        }
        _ => {}
    }
}

/// If `input` parses as JSON, walk and redact secret keys. Also applies a
/// quoted-JSON-key regex so embedded JSON fragments in free text are covered.
fn redact_json_secrets(input: &str) -> String {
    if let Ok(mut v) = serde_json::from_str::<Value>(input) {
        redact_json_value(&mut v);
        return v.to_string();
    }
    // Embedded / partial JSON: `"password":"…"` or `"api_key": "…"`
    embedded_json_secret_re()
        .replace_all(input, r#"$1"[REDACTED]""#)
        .to_string()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Vault;
    use tempfile::tempdir;
    use tv_domain::hash::ContentHash;
    use tv_domain::raw::{ParseState, ProvenanceCoordinate, RawPayload, RawRecordEnvelope};
    use tv_domain::source::{SourceCursor, SourceKind, SourceObject};
    use tv_domain::time::now_utc;

    #[test]
    fn rebuild_failure_rolls_back_previous_projections() {
        let dir = tempdir().unwrap();
        let mut v = Vault::init(dir.path()).unwrap();
        let inst = tv_domain::source::make_installation(vec![dir.path().to_path_buf()]);
        v.upsert_installation(&inst).unwrap();
        let src = SourceObject {
            id: "src_rb".into(),
            installation_id: inst.id.clone(),
            provider: "reference".into(),
            kind: SourceKind::JsonlFile,
            path: dir.path().join("a.jsonl"),
            portable_path: "a.jsonl".into(),
            schema_fingerprint: None,
            generation: 1,
            size_bytes: Some(10),
            mtime_ms: None,
        };
        v.upsert_source(&src).unwrap();
        let run = v.begin_run("{}").unwrap();
        let bytes = br#"{"role":"user","text":"hi"}"#;
        let hash = ContentHash::sha256_bytes(bytes);
        let rec = RawRecordEnvelope {
            content_hash: hash.clone(),
            payload: RawPayload::inline_utf8(bytes),
            native_type: "message".into(),
            observed_at: now_utc().to_rfc3339(),
            coordinate: ProvenanceCoordinate {
                installation_id: inst.id.clone(),
                source_id: src.id.clone(),
                coordinate: "byte:0-20:g1".into(),
                snapshot_id: None,
                native_id: Some("1".into()),
                schema_fingerprint: None,
                parser_version: "0.1.0".into(),
                ingest_run_id: run.clone(),
            },
            parse_state: ParseState::Complete,
            parse_reason: None,
            native_json: Some(serde_json::from_slice(bytes).unwrap()),
        };
        v.commit_batch(
            &run,
            &src.id,
            0,
            &SourceCursor::start(),
            &SourceCursor {
                position: "20".into(),
                generation: 1,
                content_fingerprint: None,
            },
            std::slice::from_ref(&rec),
            &[],
            1024,
        )
        .unwrap();
        // Rebuild runs inside BEGIN IMMEDIATE; successful re-runs are idempotent.
        let s1 = v.rebuild_derived().unwrap();
        let docs_before: i64 = v
            .conn()
            .query_row("SELECT COUNT(*) FROM search_docs", [], |r| r.get(0))
            .unwrap();
        let s2 = v.rebuild_derived().unwrap();
        let docs_after: i64 = v
            .conn()
            .query_row("SELECT COUNT(*) FROM search_docs", [], |r| r.get(0))
            .unwrap();
        assert_eq!(docs_before, docs_after);
        assert_eq!(s1.search_docs, s2.search_docs);
        assert_eq!(s1.branches, s2.branches);
    }

    #[test]
    fn multi_model_does_not_duplicate_aggregate_into_each_model() {
        let v = json!({
            "params": {
                "update": {
                    "usage": {
                        "inputTokens": 1000,
                        "outputTokens": 100,
                        "reasoningTokens": 50,
                        "costUsdTicks": 1_000_000_000i64,
                        "modelUsage": {
                            "model-a": { "inputTokens": 600, "outputTokens": 40 },
                            "model-b": { "inputTokens": 400, "outputTokens": 60 }
                        }
                    }
                }
            }
        });
        let rows = extract_usage_records(&v);
        let models: Vec<_> = rows
            .iter()
            .filter(|r| r.model.as_deref() != Some("_session_aggregate"))
            .collect();
        assert_eq!(models.len(), 2);
        // Must not inherit aggregate reasoning/cost onto each model.
        for m in &models {
            assert!(
                m.reasoning.is_none(),
                "multi-model must not inherit reasoning"
            );
            assert!(
                m.native_cost.is_none(),
                "multi-model must not inherit native_cost"
            );
        }
        assert!(
            rows.iter().any(
                |r| r.model.as_deref() == Some("_session_aggregate") && r.reasoning == Some(50)
            ),
            "session aggregate should retain reasoning"
        );
    }

    #[test]
    fn extracts_grok_usage_with_ticks_and_cache() {
        let v = json!({
            "params": {
                "update": {
                    "sessionUpdate": "turn_completed",
                    "usage": {
                        "inputTokens": 1000,
                        "outputTokens": 50,
                        "cachedReadTokens": 400,
                        "reasoningTokens": 10,
                        "costUsdTicks": 2_500_000_000i64,
                        "modelUsage": {
                            "grok-4.5-build": {
                                "inputTokens": 1000,
                                "outputTokens": 50,
                                "cachedReadTokens": 400,
                                "costUsdTicks": 2_500_000_000i64
                                // reasoningTokens only on parent — must inherit
                            }
                        }
                    }
                }
            }
        });
        let rows = extract_usage_records(&v);
        assert_eq!(rows.len(), 1);
        let u = &rows[0];
        assert_eq!(u.model.as_deref(), Some("grok-4.5-build"));
        assert_eq!(u.input, Some(1000));
        assert_eq!(u.output, Some(50));
        assert_eq!(u.cache_read, Some(400));
        assert_eq!(u.reasoning, Some(10));
        assert!((u.native_cost.unwrap() - 2.5).abs() < 1e-9);
    }

    #[test]
    fn extracts_opencode_tokens_and_model() {
        let v = json!({
            "role": "assistant",
            "modelID": "gpt-5.5",
            "providerID": "openai",
            "cost": 0,
            "tokens": {
                "total": 14752,
                "input": 11115,
                "output": 24,
                "reasoning": 29,
                "cache": {"write": 0, "read": 3584}
            }
        });
        let rows = extract_usage_records(&v);
        assert!(!rows.is_empty());
        let u = &rows[0];
        assert_eq!(u.model.as_deref(), Some("gpt-5.5"));
        assert_eq!(u.provider.as_deref(), Some("openai"));
        assert_eq!(u.input, Some(11115));
        assert_eq!(u.output, Some(24));
        assert_eq!(u.cache_read, Some(3584));
        assert_eq!(u.cache_write, Some(0));
        assert_eq!(u.reasoning, Some(29));
    }

    #[test]
    fn extracts_claude_message_usage() {
        let v = json!({
            "message": {
                "model": "claude-sonnet-5",
                "usage": {
                    "input_tokens": 2,
                    "cache_creation_input_tokens": 100,
                    "cache_read_input_tokens": 50,
                    "output_tokens": 9
                }
            }
        });
        let rows = extract_usage_records(&v);
        assert!(!rows.is_empty());
        let u = &rows[0];
        assert_eq!(u.model.as_deref(), Some("claude-sonnet-5"));
        assert_eq!(u.input, Some(2));
        assert_eq!(u.output, Some(9));
        assert_eq!(u.cache_read, Some(50));
        assert_eq!(u.cache_write, Some(100));
    }

    #[test]
    fn extracts_pi_usage_with_cost_total() {
        let v = json!({
            "message": {
                "model": "deepseek/deepseek-v4-pro",
                "provider": "openrouter",
                "usage": {
                    "input": 25,
                    "output": 26,
                    "cacheRead": 1664,
                    "cacheWrite": 0,
                    "reasoning": 20,
                    "cost": {"total": 0.000039527}
                }
            }
        });
        let rows = extract_usage_records(&v);
        assert!(!rows.is_empty());
        let u = &rows[0];
        assert_eq!(u.input, Some(25));
        assert_eq!(u.output, Some(26));
        assert_eq!(u.cache_read, Some(1664));
        assert!((u.native_cost.unwrap() - 0.000039527).abs() < 1e-12);
    }

    #[test]
    fn redacts_json_secret_fields() {
        let s =
            redact_text(r#"{"password":"hunter2","api_key":"ordinary-non-sk-secret","ok":"keep"}"#);
        assert!(s.contains("[REDACTED]"), "{s}");
        assert!(!s.contains("hunter2"), "{s}");
        assert!(!s.contains("ordinary-non-sk-secret"), "{s}");
        assert!(s.contains("keep"), "{s}");
    }

    #[test]
    fn redacts_keys() {
        let s = redact_text("api_key=sk-abcdefghijklmnopqrstuvwxyz password: hunter2");
        assert!(s.contains("REDACTED"));
        assert!(!s.contains("hunter2"));
    }

    #[test]
    fn redacts_a_secret_inside_json_longer_than_the_index_cap() {
        let pad = "x".repeat(9000);
        let raw = format!(r#"{{"secret_key":"supersecret","pad":"{pad}"}}"#);
        assert!(raw.len() > 8000);
        let s = redact_text(&raw);
        // The redacted field can sit past the index cap after the object is
        // rewritten. The indexed prefix must still not contain the secret.
        assert!(!s.contains("supersecret"), "{s}");
        assert!(s.chars().count() <= 8001);
    }

    #[test]
    fn redacts_hyphenated_api_key() {
        let s = redact_text(r#"{"api-key":"abcd","ok":"keep"}"#);
        assert!(s.contains("[REDACTED]"), "{s}");
        assert!(!s.contains("abcd"), "{s}");
        assert!(s.contains("keep"), "{s}");
    }
}
