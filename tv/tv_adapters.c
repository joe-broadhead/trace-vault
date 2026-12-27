#include "tv_common.h"
#include <unistd.h>

static const char *const ALL_PROVIDERS[13] = {
    "claude-code", "codex", "dsh", "goose", "grok", "hermes",
    "openclaw", "opencode", "pi", "pi-durable", "prime", "reference", "reference-sqlite"
};

const char *tv_canonical_provider(const char *name) {
    size_t i;
    if (name == 0 || name[0] == 0) return 0;
    if (strcmp(name, "claude") == 0) return "claude-code";
    if (strcmp(name, "opencode2") == 0) return "opencode";
    for (i = 0; i < 13; i++) {
        if (strcmp(name, ALL_PROVIDERS[i]) == 0) return ALL_PROVIDERS[i];
    }
    return 0;
}

int tv_provider_is_enrollable(const char *name) {
    const char *c = tv_canonical_provider(name);
    if (c == 0) return 0;
    return strcmp(c, "reference") != 0 && strcmp(c, "reference-sqlite") != 0;
}

void tv_raw_free(TvRawRec *r) {
    size_t i;
    if (r->raw_bytes) free(r->raw_bytes);
    if (r->native_json) free(r->native_json);
    for (i = 0; i < r->em_len; i++) {
        if (r->ems[i].metadata_json) free(r->ems[i].metadata_json);
        if (r->ems[i].payload_json) free(r->ems[i].payload_json);
        if (r->ems[i].evidence_json) free(r->ems[i].evidence_json);
    }
    if (r->ems) free(r->ems);
    memset(r, 0, sizeof *r);
}

void tv_raw_add_em(TvRawRec *r, const TvEmission *em) {
    if (r->em_len >= r->em_cap) {
        size_t nc = r->em_cap == 0 ? 4 : r->em_cap * 2;
        TvEmission *np = realloc(r->ems, nc * sizeof *np);
        if (np == 0) return;
        r->ems = np;
        r->em_cap = nc;
    }
    r->ems[r->em_len++] = *em;
}

static void mk_sess_id(const char *prov, const char *install_id, const char *native_sid, int is_ref, char out[96]) {
    if (is_ref) {
        const char *p[2] = { prov, native_sid };
        tv_id_from_parts("sess", p, 2, out);
    } else {
        const char *p[3] = { prov, install_id, native_sid };
        tv_id_from_parts("sess", p, 3, out);
    }
}

static void mk_ev_id(const char *sess_id, const char *coord, const char *content_hash, char out[96]) {
    const char *p[3] = { sess_id, coord, content_hash };
    tv_id_from_parts("ev", p, 3, out);
}

static void emit_session(TvRawRec *r, const char *prov, const char *sess_id,
                         const char *native_sid, const char *parent_sid,
                         const char *started_at, const char *cwd) {
    TvEmission em;
    memset(&em, 0, sizeof em);
    strcpy(em.kind, "session");
    snprintf(em.id, sizeof em.id, "%s", sess_id);
    snprintf(em.native_type, sizeof em.native_type, "%s", prov);
    if (native_sid) snprintf(em.native_session_id, sizeof em.native_session_id, "%s", native_sid);
    if (parent_sid) snprintf(em.parent_session_id, sizeof em.parent_session_id, "%s", parent_sid);
    if (started_at) snprintf(em.started_at, sizeof em.started_at, "%s", started_at);
    TvBuf meta; tv_buf_init(&meta);
    if (cwd && cwd[0]) {
        tv_buf_puts(&meta, "{\"cwd\":");
        tv_buf_json_cstr(&meta, cwd);
        tv_buf_putc(&meta, '}');
    } else {
        tv_buf_puts(&meta, "{}");
    }
    em.metadata_json = meta.data;
    tv_raw_add_em(r, &em);
}

static void emit_handoff_if_present(TvRawRec *r, const char *sess_id, const char *payload_text, size_t plen) {
    char pack[64], origin[96], logical[128];
    if (!tv_parse_handoff_marker(payload_text, plen, pack, origin, logical)) return;
    TvEmission em;
    memset(&em, 0, sizeof em);
    strcpy(em.kind, "edge");
    const char *ep[3] = { origin, sess_id, "handoff" };
    tv_id_from_parts("edge", ep, 3, em.id);
    snprintf(em.from_id, sizeof em.from_id, "%s", origin);
    snprintf(em.to_id, sizeof em.to_id, "%s", sess_id);
    strcpy(em.edge_type, "handoff");
    TvBuf ev; tv_buf_init(&ev);
    tv_buf_puts(&ev, "{\"pack_id\":"); tv_buf_json_cstr(&ev, pack);
    if (logical[0]) { tv_buf_puts(&ev, ",\"logical_session_id\":"); tv_buf_json_cstr(&ev, logical); }
    tv_buf_putc(&ev, '}');
    em.evidence_json = ev.data;
    tv_raw_add_em(r, &em);
}

static void emit_event(TvRawRec *r, const char *prov, const char *sess_id, const char *native_sid,
                       const char *etype, const char *ntype, const char *occurred_at,
                       int64_t seq, const char *payload_json, const char *parent_ev) {
    TvEmission em;
    memset(&em, 0, sizeof em);
    strcpy(em.kind, "event");
    snprintf(em.session_id, sizeof em.session_id, "%s", sess_id);
    snprintf(em.status, sizeof em.status, "%s", prov); /* carry provider for stub session */
    if (native_sid) snprintf(em.native_session_id, sizeof em.native_session_id, "%s", native_sid);
    snprintf(em.event_type, sizeof em.event_type, "%s", etype);
    snprintf(em.native_type, sizeof em.native_type, "%s", ntype);
    if (occurred_at) snprintf(em.occurred_at, sizeof em.occurred_at, "%s", occurred_at);
    em.sequence = seq;
    em.has_sequence = 1;
    if (parent_ev && parent_ev[0]) snprintf(em.parent_event_id, sizeof em.parent_event_id, "%s", parent_ev);
    const char *pj = (payload_json && payload_json[0]) ? payload_json : "{}";
    em.payload_json = strdup(pj);
    if (r->raw_bytes && strlen(pj) == r->raw_len && memcmp(pj, r->raw_bytes, r->raw_len) == 0) memcpy(em.content_hash, r->content_hash, 65);
    else tv_sha256_hex(pj, strlen(pj), em.content_hash);
    mk_ev_id(sess_id, r->coordinate, em.content_hash, em.id);
    tv_raw_add_em(r, &em);

    if (strcmp(etype, "user_message") == 0 && strstr(pj, "trace-vault:handoff") != 0) {
        TvJson *jj = tv_json_parse(pj, strlen(pj));
        if (jj) {
            TvBuf txt; tv_buf_init(&txt);
            tv_json_extract_text(jj, &txt);
            if (txt.len > 0) emit_handoff_if_present(r, sess_id, txt.data, txt.len);
            tv_buf_free(&txt);
            tv_json_free(jj);
        }
    }
}

static void emit_tool(TvRawRec *r, const char *sess_id, const char *ev_id, const char *tool_name, const char *status) {
    TvEmission em;
    memset(&em, 0, sizeof em);
    strcpy(em.kind, "tool");
    const char *tp[3] = { sess_id, ev_id, tool_name ? tool_name : "tool" };
    tv_id_from_parts("tool", tp, 3, em.id);
    snprintf(em.session_id, sizeof em.session_id, "%s", sess_id);
    snprintf(em.call_event_id, sizeof em.call_event_id, "%s", ev_id);
    if (tool_name) snprintf(em.tool_name, sizeof em.tool_name, "%s", tool_name);
    snprintf(em.status, sizeof em.status, "%s", status ? status : "observed");
    em.metadata_json = strdup("{}");
    tv_raw_add_em(r, &em);
}

int tv_parse_jsonl_line(const char *provider, const char *install_id, const char *source_id,
                        int64_t generation, int64_t byte_start, const char *line, size_t line_len,
                        const char *run_id, const char *observed_at,
                        char *ctx_session, size_t ctx_sz, TvRawRec *out) {
    (void)run_id;
    memset(out, 0, sizeof *out);
    int is_ref = (strcmp(provider, "reference") == 0);
    if (is_ref) snprintf(out->coordinate, sizeof out->coordinate, "byte:%lld", (long long)byte_start);
    else snprintf(out->coordinate, sizeof out->coordinate, "byte:%lld:g%lld", (long long)byte_start, (long long)generation);
    snprintf(out->installation_id, sizeof out->installation_id, "%s", install_id);
    snprintf(out->source_id, sizeof out->source_id, "%s", source_id);
    snprintf(out->parser_version, sizeof out->parser_version, "0.1.0");
    snprintf(out->observed_at, sizeof out->observed_at, "%s", observed_at ? observed_at : "");
    out->raw_bytes = malloc(line_len + 1);
    if (out->raw_bytes) {
        if (line_len > 0) memcpy(out->raw_bytes, line, line_len);
        out->raw_bytes[line_len] = 0;
    }
    out->raw_len = line_len;
    tv_sha256_hex(line, line_len, out->content_hash);
    const char *id_parts[4] = { install_id, source_id, out->coordinate, out->content_hash };
    tv_id_from_parts("raw", id_parts, 4, out->id);

    /* Explicit blank line record (zero silent drops) */
    size_t trim = 0;
    while (trim < line_len && (line[trim] == ' ' || line[trim] == '\t' || line[trim] == '\r')) trim++;
    if (trim == line_len) {
        strcpy(out->native_type, "blank");
        strcpy(out->parse_state, "excluded");
        strcpy(out->parse_reason, "blank_line");
        return 0;
    }

    TvJson *j = tv_json_parse(line, line_len);
    if (j == 0 || j->kind != TV_JOBJ) {
        if (j) tv_json_free(j);
        strcpy(out->native_type, "invalid_json");
        strcpy(out->parse_state, "quarantined");
        strcpy(out->parse_reason, "malformed_json");
        return 0;
    }
    out->native_json = malloc(line_len + 1);
    if (out->native_json) { memcpy(out->native_json, line, line_len); out->native_json[line_len] = 0; }

    const char *ntype = tv_json_get_str(j, "type");
    if (!ntype) ntype = tv_json_get_str(j, "event");
    if (!ntype) ntype = "unknown";
    snprintf(out->native_type, sizeof out->native_type, "%s", ntype);

    const char *ts = tv_json_get_str(j, "timestamp");
    if (!ts) ts = tv_json_get_str(j, "ts");
    char ts_buf[32] = {0};
    if (!ts) {
        int ok = 0;
        int64_t tms = tv_json_get_i64(j, "time", &ok);
        if (ok && tms > 0) {
            if (tms > 100000000000LL) tv_unix_ms_to_rfc3339(tms, ts_buf);
            else tv_unix_sec_to_rfc3339(tms, ts_buf);
            ts = ts_buf;
        }
    }

    const char *nsid = tv_json_get_str(j, "sessionId");
    if (!nsid) nsid = tv_json_get_str(j, "session_id");
    if (strcmp(ntype, "session") == 0 || strcmp(ntype, "session_meta") == 0) {
        const char *id = tv_json_get_str(j, "id");
        if (!id) {
            TvJson *pl = tv_json_get(j, "payload");
            if (pl) id = tv_json_get_str(pl, "id");
        }
        if (id && id[0]) nsid = id;
    }
    if (nsid && nsid[0] && ctx_session && ctx_sz > 0) snprintf(ctx_session, ctx_sz, "%s", nsid);
    const char *use_nsid = (ctx_session && ctx_session[0]) ? ctx_session : (nsid ? nsid : source_id);
    if (use_nsid[0]) snprintf(out->native_id, sizeof out->native_id, "%s", use_nsid);

    char sess_id[96];
    mk_sess_id(provider, install_id, use_nsid, is_ref, sess_id);

    int ok_seq = 0;
    int64_t seq = tv_json_get_i64(j, "seq", &ok_seq);
    if (!ok_seq) seq = byte_start;

    strcpy(out->parse_state, "complete");

    if (strcmp(provider, "claude-code") == 0) {
        if (strcmp(ntype, "user") == 0) {
            TvJson *msg = tv_json_get(j, "message");
            TvJson *cnt = msg ? tv_json_get(msg, "content") : 0;
            const char *et = "user_message";
            if (cnt && cnt->kind == TV_JARR && cnt->len > 0 && strcmp(tv_json_get_str(cnt->items[0], "type") ? tv_json_get_str(cnt->items[0], "type") : "", "tool_result") == 0) et = "tool_result";
            emit_event(out, provider, sess_id, use_nsid, et, ntype, ts, seq, line, 0);
        } else if (strcmp(ntype, "assistant") == 0) {
            emit_event(out, provider, sess_id, use_nsid, "assistant_message", ntype, ts, seq, line, 0);
            TvJson *msg = tv_json_get(j, "message");
            TvJson *cnt = msg ? tv_json_get(msg, "content") : 0;
            if (cnt && cnt->kind == TV_JARR) {
                size_t k;
                for (k = 0; k < cnt->len; k++) {
                    const char *bt = tv_json_get_str(cnt->items[k], "type");
                    if (bt && strcmp(bt, "tool_use") == 0) {
                        emit_tool(out, sess_id, out->ems[out->em_len - 1].id, tv_json_get_str(cnt->items[k], "name"), "called");
                    }
                }
            }
        } else if (strcmp(ntype, "mode") == 0 || strcmp(ntype, "queue-operation") == 0) {
            emit_session(out, provider, sess_id, use_nsid, 0, ts, tv_json_get_str(j, "cwd"));
            strcpy(out->parse_state, "partial");
        } else {
            strcpy(out->parse_state, "unknown");
        }
    } else if (strcmp(provider, "codex") == 0) {
        TvJson *pl = tv_json_get(j, "payload");
        if (strcmp(ntype, "session_meta") == 0) {
            emit_session(out, provider, sess_id, use_nsid, 0, ts, pl ? tv_json_get_str(pl, "cwd") : 0);
        } else if (strcmp(ntype, "response_item") == 0 && pl) {
            const char *pt = tv_json_get_str(pl, "type");
            if (pt && strcmp(pt, "message") == 0) {
                const char *role = tv_json_get_str(pl, "role");
                emit_event(out, provider, sess_id, use_nsid, (role && strcmp(role, "user") == 0) ? "user_message" : "assistant_message", ntype, ts, seq, line, 0);
            } else if (pt && strcmp(pt, "function_call") == 0) {
                emit_event(out, provider, sess_id, use_nsid, "tool_call", ntype, ts, seq, line, 0);
                emit_tool(out, sess_id, out->ems[out->em_len - 1].id, tv_json_get_str(pl, "name"), "called");
            } else if (pt && strcmp(pt, "function_call_output") == 0) {
                emit_event(out, provider, sess_id, use_nsid, "tool_result", ntype, ts, seq, line, 0);
            } else {
                strcpy(out->parse_state, "unknown");
            }
        } else if (strcmp(ntype, "event_msg") == 0 && pl) {
            const char *pt = tv_json_get_str(pl, "type");
            if (pt && strcmp(pt, "agent_message") == 0) emit_event(out, provider, sess_id, use_nsid, "assistant_message", ntype, ts, seq, line, 0);
            else strcpy(out->parse_state, "partial");
        } else if (strcmp(ntype, "turn_context") == 0) {
            strcpy(out->parse_state, "partial");
        } else {
            strcpy(out->parse_state, "unknown");
        }
    } else if (strcmp(provider, "dsh") == 0) {
        if (strcmp(ntype, "user/message") == 0) emit_event(out, provider, sess_id, use_nsid, "user_message", ntype, ts, seq, line, 0);
        else if (strcmp(ntype, "assistant/message") == 0) emit_event(out, provider, sess_id, use_nsid, "assistant_message", ntype, ts, seq, line, 0);
        else if (strcmp(ntype, "tool/call") == 0) {
            TvJson *d = tv_json_get(j, "data");
            emit_event(out, provider, sess_id, use_nsid, "tool_call", ntype, ts, seq, line, 0);
            emit_tool(out, sess_id, out->ems[out->em_len - 1].id, d ? tv_json_get_str(d, "name") : 0, "called");
        } else if (strcmp(ntype, "tool/result") == 0) emit_event(out, provider, sess_id, use_nsid, "tool_result", ntype, ts, seq, line, 0);
        else strcpy(out->parse_state, "unknown");
    } else if (strcmp(provider, "grok") == 0) {
        if (strcmp(ntype, "turn_started") == 0) emit_session(out, provider, sess_id, use_nsid, 0, ts, 0);
        else if (strcmp(ntype, "user_message") == 0) emit_event(out, provider, sess_id, use_nsid, "user_message", ntype, ts, seq, line, 0);
        else if (strcmp(ntype, "assistant_message") == 0) emit_event(out, provider, sess_id, use_nsid, "assistant_message", ntype, ts, seq, line, 0);
        else if (strcmp(ntype, "tool_call") == 0) {
            emit_event(out, provider, sess_id, use_nsid, "tool_call", ntype, ts, seq, line, 0);
            emit_tool(out, sess_id, out->ems[out->em_len - 1].id, tv_json_get_str(j, "name"), "called");
        } else if (strcmp(ntype, "tool_result") == 0) emit_event(out, provider, sess_id, use_nsid, "tool_result", ntype, ts, seq, line, 0);
        else if (strcmp(ntype, "loop_started") == 0 || strcmp(ntype, "phase_changed") == 0 || strcmp(ntype, "turn_completed") == 0) strcpy(out->parse_state, "partial");
        else strcpy(out->parse_state, "unknown");
    } else if (strcmp(provider, "pi") == 0 || strcmp(provider, "openclaw") == 0 || strcmp(provider, "prime") == 0 || strcmp(provider, "reference") == 0) {
        if (strcmp(ntype, "session") == 0) {
            emit_session(out, provider, sess_id, use_nsid, 0, ts, tv_json_get_str(j, "cwd"));
        } else if (strcmp(ntype, "message") == 0) {
            TvJson *msg = tv_json_get(j, "message");
            const char *role = tv_json_get_str(j, "role");
            if (!role && msg) role = tv_json_get_str(msg, "role");
            const char *et = "assistant_message";
            if (role && strcmp(role, "user") == 0) et = "user_message";
            else if (role && (strcmp(role, "toolResult") == 0 || strcmp(role, "tool") == 0)) et = "tool_result";
            else if (role && strcmp(role, "system") == 0) et = "system_message";
            emit_event(out, provider, sess_id, use_nsid, et, ntype, ts, seq, line, tv_json_get_str(j, "parentId"));
            if (msg) {
                TvJson *cnt = tv_json_get(msg, "content");
                if (cnt && cnt->kind == TV_JARR) {
                    size_t k;
                    for (k = 0; k < cnt->len; k++) {
                        const char *ct = tv_json_get_str(cnt->items[k], "type");
                        if (ct && (strcmp(ct, "toolCall") == 0 || strcmp(ct, "tool_use") == 0)) {
                            emit_tool(out, sess_id, out->ems[out->em_len - 1].id, tv_json_get_str(cnt->items[k], "name"), "called");
                        }
                    }
                }
            }
            TvJson *tcs = tv_json_get(j, "toolCalls");
            if (tcs && tcs->kind == TV_JARR) {
                size_t k;
                for (k = 0; k < tcs->len; k++) {
                    emit_tool(out, sess_id, out->ems[out->em_len - 1].id, tv_json_get_str(tcs->items[k], "name"), "called");
                }
            }
        } else if (strcmp(ntype, "model_change") == 0) {
            emit_event(out, provider, sess_id, use_nsid, "metadata", ntype, ts, seq, line, 0);
            strcpy(out->parse_state, "partial");
        } else {
            strcpy(out->parse_state, "unknown");
        }
    } else {
        strcpy(out->parse_state, "unknown");
    }

    tv_json_free(j);
    return 0;
}

static int table_exists(sqlite3 *db, const char *tbl) {
    sqlite3_stmt *st = 0;
    int hit = 0;
    if (sqlite3_prepare_v2(db, "SELECT 1 FROM sqlite_master WHERE type='table' AND name=?1", -1, &st, 0) != SQLITE_OK) return 0;
    sqlite3_bind_text(st, 1, tbl, -1, SQLITE_STATIC);
    if (sqlite3_step(st) == SQLITE_ROW) hit = 1;
    sqlite3_finalize(st);
    return hit;
}

static int col_exists(sqlite3 *db, const char *tbl, const char *col) {
    char sql[128];
    sqlite3_stmt *st = 0;
    int hit = 0;
    snprintf(sql, sizeof sql, "PRAGMA table_info(%s);", tbl);
    if (sqlite3_prepare_v2(db, sql, -1, &st, 0) != SQLITE_OK) return 0;
    while (sqlite3_step(st) == SQLITE_ROW) {
        const char *nm = (const char *)sqlite3_column_text(st, 1);
        if (nm && strcmp(nm, col) == 0) { hit = 1; break; }
    }
    sqlite3_finalize(st);
    return hit;
}

static void mk_sqlite_raw(TvRawRec *r, const char *install_id, const char *source_id,
                          const char *coord, const char *ntype, const char *state,
                          const char *observed_at, const char *payload, size_t plen) {
    memset(r, 0, sizeof *r);
    snprintf(r->installation_id, sizeof r->installation_id, "%s", install_id);
    snprintf(r->source_id, sizeof r->source_id, "%s", source_id);
    snprintf(r->coordinate, sizeof r->coordinate, "%s", coord);
    snprintf(r->native_type, sizeof r->native_type, "%s", ntype);
    snprintf(r->parse_state, sizeof r->parse_state, "%s", state);
    snprintf(r->parser_version, sizeof r->parser_version, "0.1.0");
    snprintf(r->observed_at, sizeof r->observed_at, "%s", observed_at ? observed_at : "");
    r->raw_bytes = malloc(plen + 1);
    if (r->raw_bytes) {
        if (plen > 0) memcpy(r->raw_bytes, payload, plen);
        r->raw_bytes[plen] = 0;
    }
    r->raw_len = plen;
    tv_sha256_hex(payload, plen, r->content_hash);
    const char *id_parts[4] = { install_id, source_id, coord, r->content_hash };
    tv_id_from_parts("raw", id_parts, 4, r->id);
}

int tv_ingest_sqlite_provider(const char *provider, const char *snap_path,
                              const char *install_id, const char *source_id,
                              int64_t generation, const char *cursor_before,
                              const char *run_id, const char *observed_at,
                              sqlite3 *vault_db, const char *vault_dir,
                              const unsigned char *key, int has_key,
                              char *cursor_after, size_t cursor_sz,
                              int64_t *n_raw, int64_t *n_em, int64_t *n_quar, int64_t *n_unk,
                              int64_t *n_skip, int64_t *n_err, int *settled_out) {
    (void)cursor_before; (void)n_skip; (void)n_err;
    sqlite3 *src = 0;
    TvVault vw;
    memset(&vw, 0, sizeof vw);
    vw.db = vault_db;
    vw.lock_fd = -1;
    snprintf(vw.vault_dir, sizeof vw.vault_dir, "%s", vault_dir);
    if (has_key && key) { memcpy(vw.key, key, 32); vw.has_key = 1; vw.encrypted = 1; }

    char uri[1400];
    tv_sqlite_file_uri(snap_path, uri, sizeof uri);
    if (sqlite3_open_v2(uri, &src, SQLITE_OPEN_READONLY | SQLITE_OPEN_URI, 0) != SQLITE_OK) {
        if (src) sqlite3_close(src);
        return -1;
    }
    sqlite3_db_config(src, SQLITE_DBCONFIG_LOOKASIDE, 0, 0, 0);

    TvRawRec *batch = calloc(64, sizeof *batch);
    size_t blen = 0;
    int64_t bidx = 0, tot_raw = 0, tot_em = 0, tot_q = 0, tot_u = 0, max_seq = 0;
    int is_ref = (strcmp(provider, "reference-sqlite") == 0);

    #define FLUSH_BATCH() do { \
        if (blen > 0) { \
            int64_t ins=0, q=0, u=0, tb=0; \
            tv_vault_commit_raw_batch(&vw, run_id, source_id, "0", "sqlite", bidx++, batch, blen, &ins, &q, &u, &tb); \
            for (size_t _i=0; _i<blen; _i++) { tot_em += (int64_t)batch[_i].em_len; tv_raw_free(&batch[_i]); } \
            tot_raw += (int64_t)blen; tot_q += q; tot_u += u; blen = 0; \
        } \
    } while(0)

    sqlite3_stmt *st = 0;
    if (strcmp(provider, "goose") == 0) {
        if (table_exists(src, "sessions") && sqlite3_prepare_v2(src, "SELECT id, working_dir, created_at FROM sessions", -1, &st, 0) == SQLITE_OK) {
            while (sqlite3_step(st) == SQLITE_ROW) {
                const char *id = (const char *)sqlite3_column_text(st, 0);
                const char *cwd = (const char *)sqlite3_column_text(st, 1);
                const char *ca = (const char *)sqlite3_column_text(st, 2);
                if (!id) continue;
                TvBuf pl; tv_buf_init(&pl);
                tv_buf_puts(&pl, "{\"id\":"); tv_buf_json_cstr(&pl, id);
                if (cwd) { tv_buf_puts(&pl, ",\"cwd\":"); tv_buf_json_cstr(&pl, cwd); }
                tv_buf_putc(&pl, '}');
                char coord[160], sid[96];
                snprintf(coord, sizeof coord, "row:sessions:%s:g%lld", id, (long long)generation);
                mk_sqlite_raw(&batch[blen], install_id, source_id, coord, "session", "complete", observed_at, pl.data, pl.len);
                mk_sess_id(provider, install_id, id, 0, sid);
                emit_session(&batch[blen], provider, sid, id, 0, ca, cwd);
                tv_buf_free(&pl);
                blen++; if (blen >= 64) FLUSH_BATCH();
            }
            sqlite3_finalize(st);
        }
        if (table_exists(src, "messages") && sqlite3_prepare_v2(src, "SELECT id, session_id, role, content_json, created_timestamp FROM messages ORDER BY id", -1, &st, 0) == SQLITE_OK) {
            while (sqlite3_step(st) == SQLITE_ROW) {
                int64_t mid = sqlite3_column_int64(st, 0);
                const char *nsid = (const char *)sqlite3_column_text(st, 1);
                const char *role = (const char *)sqlite3_column_text(st, 2);
                const char *cj = (const char *)sqlite3_column_text(st, 3);
                int64_t ct = sqlite3_column_int64(st, 4);
                if (mid > max_seq) max_seq = mid;
                char coord[160], sid[96], ts[32];
                if (ct > 100000000000LL) tv_unix_ms_to_rfc3339(ct, ts);
                else if (ct > 0) tv_unix_sec_to_rfc3339(ct, ts);
                else ts[0] = 0;
                snprintf(coord, sizeof coord, "row:messages:%lld:g%lld", (long long)mid, (long long)generation);
                const char *pj = cj ? cj : "{}";
                mk_sqlite_raw(&batch[blen], install_id, source_id, coord, role ? role : "message", "complete", observed_at, pj, strlen(pj));
                mk_sess_id(provider, install_id, nsid ? nsid : source_id, 0, sid);
                const char *et = (role && strcmp(role, "user") == 0) ? "user_message" : "assistant_message";
                emit_event(&batch[blen], provider, sid, nsid, et, role ? role : "message", ts[0] ? ts : 0, mid, pj, 0);
                blen++; if (blen >= 64) FLUSH_BATCH();
            }
            sqlite3_finalize(st);
        }
    } else if (strcmp(provider, "hermes") == 0) {
        if (table_exists(src, "sessions") && sqlite3_prepare_v2(src, "SELECT id, cwd, started_at, parent_session_id FROM sessions", -1, &st, 0) == SQLITE_OK) {
            while (sqlite3_step(st) == SQLITE_ROW) {
                const char *id = (const char *)sqlite3_column_text(st, 0);
                const char *cwd = (const char *)sqlite3_column_text(st, 1);
                const char *sa = (const char *)sqlite3_column_text(st, 2);
                const char *pa = (const char *)sqlite3_column_text(st, 3);
                if (!id) continue;
                TvBuf pl; tv_buf_init(&pl);
                tv_buf_puts(&pl, "{\"id\":"); tv_buf_json_cstr(&pl, id); tv_buf_putc(&pl, '}');
                char coord[160], sid[96];
                snprintf(coord, sizeof coord, "row:sessions:%s:g%lld", id, (long long)generation);
                mk_sqlite_raw(&batch[blen], install_id, source_id, coord, "session", "complete", observed_at, pl.data, pl.len);
                mk_sess_id(provider, install_id, id, 0, sid);
                emit_session(&batch[blen], provider, sid, id, pa, sa, cwd);
                tv_buf_free(&pl);
                blen++; if (blen >= 64) FLUSH_BATCH();
            }
            sqlite3_finalize(st);
        }
        if (table_exists(src, "messages") && sqlite3_prepare_v2(src, "SELECT id, session_id, role, content, tool_name, timestamp FROM messages ORDER BY id", -1, &st, 0) == SQLITE_OK) {
            while (sqlite3_step(st) == SQLITE_ROW) {
                int64_t mid = sqlite3_column_int64(st, 0);
                const char *nsid = (const char *)sqlite3_column_text(st, 1);
                const char *role = (const char *)sqlite3_column_text(st, 2);
                const char *cnt = (const char *)sqlite3_column_text(st, 3);
                const char *tn = (const char *)sqlite3_column_text(st, 4);
                const char *ts = (const char *)sqlite3_column_text(st, 5);
                if (mid > max_seq) max_seq = mid;
                TvBuf pl; tv_buf_init(&pl);
                tv_buf_puts(&pl, "{\"content\":"); tv_buf_json_cstr(&pl, cnt ? cnt : ""); tv_buf_putc(&pl, '}');
                char coord[160], sid[96];
                snprintf(coord, sizeof coord, "row:messages:%lld:g%lld", (long long)mid, (long long)generation);
                mk_sqlite_raw(&batch[blen], install_id, source_id, coord, role ? role : "message", "complete", observed_at, pl.data, pl.len);
                mk_sess_id(provider, install_id, nsid ? nsid : source_id, 0, sid);
                const char *et = (role && strcmp(role, "user") == 0) ? "user_message" : (role && strcmp(role, "tool") == 0 ? "tool_result" : "assistant_message");
                emit_event(&batch[blen], provider, sid, nsid, et, role ? role : "message", ts, mid, pl.data, 0);
                if (tn && tn[0]) emit_tool(&batch[blen], sid, batch[blen].ems[batch[blen].em_len - 1].id, tn, "observed");
                tv_buf_free(&pl);
                blen++; if (blen >= 64) FLUSH_BATCH();
            }
            sqlite3_finalize(st);
        }
    } else if (strcmp(provider, "opencode") == 0) {
        if (table_exists(src, "session")) {
            const char *sql = col_exists(src, "session", "version")
                ? "SELECT id, directory, parent_id, time_created, version FROM session"
                : "SELECT id, directory, parent_id, time_created FROM session";
            if (sqlite3_prepare_v2(src, sql, -1, &st, 0) == SQLITE_OK) {
                while (sqlite3_step(st) == SQLITE_ROW) {
                    const char *id = (const char *)sqlite3_column_text(st, 0);
                    const char *dir = (const char *)sqlite3_column_text(st, 1);
                    const char *pa = (const char *)sqlite3_column_text(st, 2);
                    int64_t tc = sqlite3_column_int64(st, 3);
                    if (!id) continue;
                    char ts[32] = {0};
                    if (tc > 100000000000LL) tv_unix_ms_to_rfc3339(tc, ts);
                    else if (tc > 0) tv_unix_sec_to_rfc3339(tc, ts);
                    TvBuf pl; tv_buf_init(&pl);
                    tv_buf_puts(&pl, "{\"id\":"); tv_buf_json_cstr(&pl, id);
                    if (dir) { tv_buf_puts(&pl, ",\"cwd\":"); tv_buf_json_cstr(&pl, dir); }
                    tv_buf_putc(&pl, '}');
                    char coord[160], sid[96];
                    snprintf(coord, sizeof coord, "row:session:%s:g%lld", id, (long long)generation);
                    mk_sqlite_raw(&batch[blen], install_id, source_id, coord, "session", "complete", observed_at, pl.data, pl.len);
                    mk_sess_id(provider, install_id, id, 0, sid);
                    emit_session(&batch[blen], provider, sid, id, pa, ts[0] ? ts : 0, dir);
                    tv_buf_free(&pl);
                    blen++; if (blen >= 64) FLUSH_BATCH();
                }
                sqlite3_finalize(st);
            }
        }
        if (table_exists(src, "message") && sqlite3_prepare_v2(src, "SELECT id, session_id, time_created, data FROM message ORDER BY time_created, id", -1, &st, 0) == SQLITE_OK) {
            int64_t seq = 0;
            while (sqlite3_step(st) == SQLITE_ROW) {
                const char *id = (const char *)sqlite3_column_text(st, 0);
                const char *nsid = (const char *)sqlite3_column_text(st, 1);
                int64_t tc = sqlite3_column_int64(st, 2);
                const char *data = (const char *)sqlite3_column_text(st, 3);
                const char *pj = data ? data : "{}";
                TvJson *dj = tv_json_parse(pj, strlen(pj));
                const char *role = dj ? tv_json_get_str(dj, "role") : 0;
                char ts[32] = {0};
                if (tc > 100000000000LL) tv_unix_ms_to_rfc3339(tc, ts);
                else if (tc > 0) tv_unix_sec_to_rfc3339(tc, ts);
                char coord[160], sid[96];
                snprintf(coord, sizeof coord, "row:message:%s:g%lld", id ? id : "0", (long long)generation);
                mk_sqlite_raw(&batch[blen], install_id, source_id, coord, role ? role : "message", "complete", observed_at, pj, strlen(pj));
                mk_sess_id(provider, install_id, nsid ? nsid : source_id, 0, sid);
                emit_event(&batch[blen], provider, sid, nsid, (role && strcmp(role, "user") == 0) ? "user_message" : "assistant_message", role ? role : "message", ts[0] ? ts : 0, ++seq, pj, 0);
                if (dj) tv_json_free(dj);
                blen++; if (blen >= 64) FLUSH_BATCH();
                max_seq = seq;
            }
            sqlite3_finalize(st);
        }
        if (table_exists(src, "part") && sqlite3_prepare_v2(src, "SELECT id, message_id, session_id, time_created, data FROM part ORDER BY time_created, id", -1, &st, 0) == SQLITE_OK) {
            int64_t seq = max_seq;
            while (sqlite3_step(st) == SQLITE_ROW) {
                const char *id = (const char *)sqlite3_column_text(st, 0);
                const char *nsid = (const char *)sqlite3_column_text(st, 2);
                int64_t tc = sqlite3_column_int64(st, 3);
                const char *data = (const char *)sqlite3_column_text(st, 4);
                const char *pj = data ? data : "{}";
                char ts[32] = {0};
                if (tc > 100000000000LL) tv_unix_ms_to_rfc3339(tc, ts);
                else if (tc > 0) tv_unix_sec_to_rfc3339(tc, ts);
                char coord[160], sid[96];
                snprintf(coord, sizeof coord, "row:part:%s:g%lld", id ? id : "0", (long long)generation);
                mk_sqlite_raw(&batch[blen], install_id, source_id, coord, "part", "complete", observed_at, pj, strlen(pj));
                mk_sess_id(provider, install_id, nsid ? nsid : source_id, 0, sid);
                emit_event(&batch[blen], provider, sid, nsid, "assistant_message", "part", ts[0] ? ts : 0, ++seq, pj, 0);
                blen++; if (blen >= 64) FLUSH_BATCH();
                max_seq = seq;
            }
            sqlite3_finalize(st);
        }
    } else if (strcmp(provider, "openclaw") == 0) {
        if (table_exists(src, "acp_sessions") && sqlite3_prepare_v2(src, "SELECT id, created_at FROM acp_sessions", -1, &st, 0) == SQLITE_OK) {
            while (sqlite3_step(st) == SQLITE_ROW) {
                const char *id = (const char *)sqlite3_column_text(st, 0);
                const char *ca = (const char *)sqlite3_column_text(st, 1);
                if (!id) continue;
                TvBuf pl; tv_buf_init(&pl);
                tv_buf_puts(&pl, "{\"id\":"); tv_buf_json_cstr(&pl, id); tv_buf_putc(&pl, '}');
                char coord[160], sid[96];
                snprintf(coord, sizeof coord, "row:acp_sessions:%s:g%lld", id, (long long)generation);
                mk_sqlite_raw(&batch[blen], install_id, source_id, coord, "acp_session", "complete", observed_at, pl.data, pl.len);
                mk_sess_id(provider, install_id, id, 0, sid);
                emit_session(&batch[blen], provider, sid, id, 0, ca, 0);
                tv_buf_free(&pl);
                blen++; if (blen >= 64) FLUSH_BATCH();
            }
            sqlite3_finalize(st);
        }
        if (table_exists(src, "acp_replay_events") && sqlite3_prepare_v2(src, "SELECT id, session_id, seq, type, payload FROM acp_replay_events ORDER BY id", -1, &st, 0) == SQLITE_OK) {
            while (sqlite3_step(st) == SQLITE_ROW) {
                int64_t id = sqlite3_column_int64(st, 0);
                const char *nsid = (const char *)sqlite3_column_text(st, 1);
                int64_t seq = sqlite3_column_int64(st, 2);
                const char *tp = (const char *)sqlite3_column_text(st, 3);
                const char *pl = (const char *)sqlite3_column_text(st, 4);
                const char *pj = pl ? pl : "{}";
                char coord[160], sid[96];
                snprintf(coord, sizeof coord, "row:acp_replay_events:%lld:g%lld", (long long)id, (long long)generation);
                mk_sqlite_raw(&batch[blen], install_id, source_id, coord, tp ? tp : "event", "complete", observed_at, pj, strlen(pj));
                mk_sess_id(provider, install_id, nsid ? nsid : source_id, 0, sid);
                const char *et = (tp && strstr(tp, "user") != 0) ? "user_message" : "assistant_message";
                emit_event(&batch[blen], provider, sid, nsid, et, tp ? tp : "event", 0, seq, pj, 0);
                blen++; if (blen >= 64) FLUSH_BATCH();
                if (id > max_seq) max_seq = id;
            }
            sqlite3_finalize(st);
        }
    } else if (strcmp(provider, "pi-durable") == 0) {
        if (table_exists(src, "conversations") && sqlite3_prepare_v2(src, "SELECT id, record FROM conversations ORDER BY id", -1, &st, 0) == SQLITE_OK) {
            while (sqlite3_step(st) == SQLITE_ROW) {
                int64_t cid = sqlite3_column_int64(st, 0);
                const char *rec = (const char *)sqlite3_column_text(st, 1);
                char nsid[32], coord[160], sid[96];
                snprintf(nsid, sizeof nsid, "%lld", (long long)cid);
                snprintf(coord, sizeof coord, "row:conversations:%lld:g%lld", (long long)cid, (long long)generation);
                const char *pj = rec ? rec : "{}";
                mk_sqlite_raw(&batch[blen], install_id, source_id, coord, "conversation", "complete", observed_at, pj, strlen(pj));
                mk_sess_id(provider, install_id, nsid, 0, sid);
                emit_session(&batch[blen], provider, sid, nsid, 0, 0, 0);
                blen++; if (blen >= 64) FLUSH_BATCH();
            }
            sqlite3_finalize(st);
        }
        if (table_exists(src, "entries") && sqlite3_prepare_v2(src, "SELECT id, conversation_id, commit_seq, record FROM entries ORDER BY commit_seq, id", -1, &st, 0) == SQLITE_OK) {
            while (sqlite3_step(st) == SQLITE_ROW) {
                int64_t eid = sqlite3_column_int64(st, 0);
                int64_t cid = sqlite3_column_int64(st, 1);
                int64_t cseq = sqlite3_column_int64(st, 2);
                const char *rec = (const char *)sqlite3_column_text(st, 3);
                char nsid[32], coord[160], sid[96];
                snprintf(nsid, sizeof nsid, "%lld", (long long)cid);
                snprintf(coord, sizeof coord, "row:entries:%lld:g%lld", (long long)eid, (long long)generation);
                const char *pj = rec ? rec : "{}";
                TvJson *rj = tv_json_parse(pj, strlen(pj));
                const char *role = rj ? tv_json_get_str(rj, "role") : 0;
                mk_sqlite_raw(&batch[blen], install_id, source_id, coord, role ? role : "entry", rj ? "complete" : "quarantined", observed_at, pj, strlen(pj));
                mk_sess_id(provider, install_id, nsid, 0, sid);
                if (rj) {
                    emit_event(&batch[blen], provider, sid, nsid, (role && strcmp(role, "user") == 0) ? "user_message" : "assistant_message", role ? role : "entry", 0, cseq, pj, 0);
                    tv_json_free(rj);
                }
                blen++; if (blen >= 64) FLUSH_BATCH();
                if (cseq > max_seq) max_seq = cseq;
            }
            sqlite3_finalize(st);
        }
    } else if (is_ref && table_exists(src, "events")) {
        if (sqlite3_prepare_v2(src, "SELECT id, session_id, type, body FROM events ORDER BY id", -1, &st, 0) == SQLITE_OK) {
            while (sqlite3_step(st) == SQLITE_ROW) {
                int64_t id = sqlite3_column_int64(st, 0);
                const char *nsid = (const char *)sqlite3_column_text(st, 1);
                const char *tp = (const char *)sqlite3_column_text(st, 2);
                const char *body = (const char *)sqlite3_column_text(st, 3);
                char coord[160], sid[96];
                snprintf(coord, sizeof coord, "row:events:%lld", (long long)id);
                const char *pj = body ? body : "{}";
                mk_sqlite_raw(&batch[blen], install_id, source_id, coord, tp ? tp : "event", "complete", observed_at, pj, strlen(pj));
                mk_sess_id(provider, install_id, nsid ? nsid : "ref", 1, sid);
                emit_event(&batch[blen], provider, sid, nsid, (tp && strcmp(tp, "user") == 0) ? "user_message" : "assistant_message", tp ? tp : "event", 0, id, pj, 0);
                blen++; if (blen >= 64) FLUSH_BATCH();
                if (id > max_seq) max_seq = id;
            }
            sqlite3_finalize(st);
        }
    }

    FLUSH_BATCH();
    free(batch);
    sqlite3_close(src);
    if (cursor_after && cursor_sz > 0) snprintf(cursor_after, cursor_sz, "%lld#sq:1", (long long)max_seq);
    if (n_raw) *n_raw = tot_raw;
    if (n_em) *n_em = tot_em;
    if (n_quar) *n_quar = tot_q;
    if (n_unk) *n_unk = tot_u;
    if (settled_out) *settled_out = 1;
    return 0;
}

int tv_cmd_adapters(int as_json, TvBuf *out) {
    size_t i;
    if (as_json) {
        tv_buf_putc(out, '[');
        for (i = 0; i < 13; i++) {
            if (i > 0) tv_buf_putc(out, ',');
            tv_buf_puts(out, "{\"id\":"); tv_buf_json_cstr(out, ALL_PROVIDERS[i]);
            tv_buf_puts(out, ",\"api_version\":\"0.1.0\",\"enrollable\":");
            tv_buf_puts(out, tv_provider_is_enrollable(ALL_PROVIDERS[i]) ? "true" : "false");
            tv_buf_putc(out, '}');
        }
        tv_buf_puts(out, "]\n");
    } else {
        for (i = 0; i < 13; i++) {
            tv_buf_puts(out, ALL_PROVIDERS[i]);
            tv_buf_puts(out, " api=0.1.0\n");
        }
    }
    return 0;
}

int tv_cmd_conformance(const char *fixtures_dir, int as_json, TvBuf *out) {
    const char *base = (fixtures_dir && fixtures_dir[0]) ? fixtures_dir : "fixtures/providers";
    int passed = 0, failed = 0;
    const char *jsonl_cases[][2] = {
        { "claude-code", "claude-code/session.jsonl" },
        { "codex",       "codex/rollout.jsonl" },
        { "dsh",         "dsh/sess-dsh-1/session.v3.jsonl" },
        { "grok",        "grok/events.jsonl" },
        { "openclaw",    "openclaw/sessions/sess.jsonl" },
        { "pi",          "pi/session.jsonl" },
        { "prime",       "prime/sess-prime-1.jsonl" },
    };
    size_t i;
    for (i = 0; i < 7; i++) {
        char path[1024];
        snprintf(path, sizeof path, "%s/%s", base, jsonl_cases[i][1]);
        TvBuf content; tv_buf_init(&content);
        if (tv_read_file(path, &content, 1024 * 1024) == 0 && content.len > 0) {
            char ctx[128] = {0};
            size_t pos = 0; int ok_lines = 0;
            while (pos < content.len) {
                size_t start = pos;
                while (pos < content.len && content.data[pos] != '\n') pos++;
                TvRawRec rec;
                tv_parse_jsonl_line(jsonl_cases[i][0], "inst_conf", "src_conf", 0, (int64_t)start,
                                    content.data + start, pos - start, "run_conf", "2026-10-01T00:00:00.000Z",
                                    ctx, sizeof ctx, &rec);
                if (strcmp(rec.parse_state, "failed") != 0 && strcmp(rec.parse_state, "quarantined") != 0) ok_lines++;
                tv_raw_free(&rec);
                if (pos < content.len) pos++;
            }
            if (ok_lines > 0) passed++; else failed++;
        } else {
            failed++;
        }
        tv_buf_free(&content);
    }
    const char *sq_cases[][2] = {
        { "goose",      "goose/sessions.db" },
        { "hermes",     "hermes/state.db" },
        { "openclaw",   "openclaw/openclaw.sqlite" },
        { "opencode",   "opencode/opencode.db" },
        { "pi-durable", "pi-durable/hr-fixture.sqlite" },
    };
    for (i = 0; i < 5; i++) {
        char path[1024], tv_tmp[128];
        snprintf(path, sizeof path, "%s/%s", base, sq_cases[i][1]);
        if (!tv_file_exists(path)) { failed++; continue; }
        char uid[40]; tv_uuid_v4(uid);
        const char *tmp = getenv("TMPDIR");
        snprintf(tv_tmp, sizeof tv_tmp, "%s/tv-conf-%s", (tmp && tmp[0]) ? tmp : "/tmp", uid);
        TvBuf ign, errb; tv_buf_init(&ign); tv_buf_init(&errb);
        TvVault v;
        if (tv_vault_init(tv_tmp, &ign, 0) == 0 && tv_vault_open(tv_tmp, 0, &v, &errb) == 0) {
            sqlite3_exec(v.db, "INSERT INTO installations(id,fingerprint,roots_json,created_at) VALUES('inst_conf','conf','[]','2026-10-01T00:00:00.000Z');", 0, 0, 0);
            sqlite3_exec(v.db, "INSERT INTO source_objects(id,installation_id,provider,kind,path,portable_path) VALUES('src_conf','inst_conf','conf','sqlite','conf','conf');", 0, 0, 0);
            sqlite3_exec(v.db, "INSERT INTO ingest_runs(id,state,started_at,stats_json,config_json) VALUES('run_conf','running','2026-10-01T00:00:00.000Z','{}','{}');", 0, 0, 0);
            char ca[64] = {0};
            int64_t nr=0, ne=0, nq=0, nu=0, ns=0, ner=0; int settled = 0;
            int rc = tv_ingest_sqlite_provider(sq_cases[i][0], path, "inst_conf", "src_conf", 0, "0",
                                               "run_conf", "2026-10-01T00:00:00.000Z", v.db, v.vault_dir,
                                               0, 0, ca, sizeof ca, &nr, &ne, &nq, &nu, &ns, &ner, &settled);
            tv_vault_close(&v);
            if (rc == 0 && nr > 0 && ner == 0) passed++; else failed++;
        } else {
            failed++;
        }
        tv_buf_free(&ign); tv_buf_free(&errb);
        char rm_cmd[256];
        snprintf(rm_cmd, sizeof rm_cmd, "%s/vault.sqlite3", tv_tmp); unlink(rm_cmd);
        snprintf(rm_cmd, sizeof rm_cmd, "%s/vault.sqlite3-wal", tv_tmp); unlink(rm_cmd);
        snprintf(rm_cmd, sizeof rm_cmd, "%s/vault.sqlite3-shm", tv_tmp); unlink(rm_cmd);
        snprintf(rm_cmd, sizeof rm_cmd, "%s/vault.lock", tv_tmp); unlink(rm_cmd);
        snprintf(rm_cmd, sizeof rm_cmd, "%s/blobs", tv_tmp); rmdir(rm_cmd);
        snprintf(rm_cmd, sizeof rm_cmd, "%s/snapshots", tv_tmp); rmdir(rm_cmd);
        snprintf(rm_cmd, sizeof rm_cmd, "%s/keys", tv_tmp); rmdir(rm_cmd);
        rmdir(tv_tmp);
    }
    if (as_json) {
        tv_buf_puts(out, "{\"passed\":"); tv_buf_put_i64(out, passed);
        tv_buf_puts(out, ",\"failed\":"); tv_buf_put_i64(out, failed);
        tv_buf_puts(out, "}\n");
    } else {
        tv_buf_puts(out, "conformance: passed="); tv_buf_put_i64(out, passed);
        tv_buf_puts(out, " failed="); tv_buf_put_i64(out, failed);
        tv_buf_putc(out, '\n');
    }
    return failed > 0 ? 4 : 0;
}
