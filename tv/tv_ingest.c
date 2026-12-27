#include "tv_common.h"
#include <ctype.h>
#include <dirent.h>
#include <fcntl.h>
#include <sys/stat.h>
#include <unistd.h>

typedef struct TvSource {
    char provider[32];
    char kind[16];     /* "jsonl", "zstd_jsonl", "sqlite" */
    char path[1024];
} TvSource;

typedef struct TvSourceList {
    TvSource *items;
    size_t len;
    size_t cap;
} TvSourceList;

static void sl_push(TvSourceList *l, const char *prov, const char *kind, const char *path) {
    size_t i;
    for (i = 0; i < l->len; i++) {
        if (strcmp(l->items[i].path, path) == 0 && strcmp(l->items[i].provider, prov) == 0) return;
    }
    if (l->len >= l->cap) {
        size_t nc = l->cap == 0 ? 32 : l->cap * 2;
        TvSource *np = realloc(l->items, nc * sizeof *np);
        if (!np) return;
        l->items = np;
        l->cap = nc;
    }
    snprintf(l->items[l->len].provider, 32, "%s", prov);
    snprintf(l->items[l->len].kind, 16, "%s", kind);
    snprintf(l->items[l->len].path, 1024, "%s", path);
    l->len++;
}

static void str_lower(const char *in, char *out, size_t cap) {
    size_t i = 0;
    while (in[i] && i + 1 < cap) { out[i] = (char)tolower((unsigned char)in[i]); i++; }
    out[i] = 0;
}

static int ends_with(const char *s, const char *suf) {
    size_t sl = strlen(s), xl = strlen(suf);
    return sl >= xl && strcmp(s + sl - xl, suf) == 0;
}

static int prov_allowed(const char *prov, const char *const *providers, size_t nprovs) {
    size_t i;
    if (nprovs == 0) return 1;
    for (i = 0; i < nprovs; i++) {
        const char *c = tv_canonical_provider(providers[i]);
        if (c && strcmp(c, prov) == 0) return 1;
        if (strcmp(providers[i], prov) == 0) return 1;
    }
    return 0;
}

static void classify_file(const char *path, const char *forced_prov,
                          const char *const *providers, size_t nprovs, TvSourceList *out) {
    char low[1024];
    str_lower(path, low, sizeof low);
    const char *base = strrchr(low, '/');
    base = base ? base + 1 : low;

    int is_zst = ends_with(base, ".jsonl.zstd") || ends_with(base, ".jsonl.zst");
    int is_jsonl = ends_with(base, ".jsonl");
    int is_sq = ends_with(base, ".db") || ends_with(base, ".sqlite") || ends_with(base, ".sqlite3");
    if (!is_zst && !is_jsonl && !is_sq) return;
    if (ends_with(base, ".sqlite-wal") || ends_with(base, ".sqlite-shm")) return;

    const char *prov = 0;
    if (forced_prov && forced_prov[0]) {
        prov = tv_canonical_provider(forced_prov);
    } else if (is_zst && (strstr(low, "/dsh/") != 0 || ends_with(base, "session.v3.jsonl.zstd") || ends_with(base, "session.v3.jsonl.zst"))) {
        prov = "dsh";
    } else if (strstr(low, "/opencode/") != 0 || strcmp(base, "opencode.db") == 0) {
        if (is_sq) prov = "opencode";
    } else if (strcmp(base, "state.db") == 0 || strstr(low, "/hermes/") != 0) {
        if (is_sq) prov = "hermes";
    } else if (strstr(low, "/goose/") != 0 || (is_sq && strcmp(base, "sessions.db") == 0)) {
        if (is_sq) prov = "goose";
    } else if (strstr(low, "/pi-durable/") != 0 || strstr(base, "hr-fixture") != 0) {
        if (is_sq) prov = "pi-durable";
    } else if (strstr(low, "/openclaw/") != 0) {
        prov = "openclaw";
    } else if (strstr(low, "/claude-code/") != 0 || strstr(low, "/.claude/") != 0) {
        if (is_jsonl) prov = "claude-code";
    } else if (strstr(low, "/codex/") != 0 || strstr(low, "/.codex/") != 0) {
        if (is_jsonl) prov = "codex";
    } else if (strstr(low, "/grok/") != 0 || strstr(low, "/.grok/") != 0) {
        if (is_jsonl) prov = "grok";
    } else if (strstr(low, "/prime/") != 0 || strstr(low, "/.prime/") != 0) {
        if (is_jsonl) prov = "prime";
    } else if (strstr(low, "/dsh/") != 0 || strstr(low, "/.dsh/") != 0) {
        if (is_jsonl || is_zst) prov = "dsh";
    } else if (strstr(low, "/pi/") != 0 || strstr(low, "/.pi/") != 0) {
        if (is_jsonl) prov = "pi";
    } else if (is_jsonl) {
        prov = "reference";
    } else if (is_sq) {
        prov = "reference-sqlite";
    }
    if (!prov || !prov_allowed(prov, providers, nprovs)) return;
    sl_push(out, prov, is_zst ? "zstd_jsonl" : (is_sq ? "sqlite" : "jsonl"), path);
}

static void walk_root(const char *path, int depth, const char *forced_prov,
                      const char *const *providers, size_t nprovs, TvSourceList *out) {
    struct stat st;
    if (depth > 16 || tv_is_hostile_path(path)) return;
    if (lstat(path, &st) != 0 || S_ISLNK(st.st_mode)) return;
    if (S_ISREG(st.st_mode)) {
        classify_file(path, forced_prov, providers, nprovs, out);
        return;
    }
    if (!S_ISDIR(st.st_mode)) return;
    DIR *d = opendir(path);
    if (!d) return;
    struct dirent *de;
    while ((de = readdir(d)) != 0) {
        if (strcmp(de->d_name, ".") == 0 || strcmp(de->d_name, "..") == 0) continue;
        char child[1100];
        int n = snprintf(child, sizeof child, "%s/%s", path, de->d_name);
        if (n <= 0 || (size_t)n >= sizeof child) continue;
        walk_root(child, depth + 1, forced_prov, providers, nprovs, out);
    }
    closedir(d);
}

static int src_cmp(const void *a, const void *b) {
    const TvSource *sa = (const TvSource *)a;
    const TvSource *sb = (const TvSource *)b;
    int c = strcmp(sa->provider, sb->provider);
    return c != 0 ? c : strcmp(sa->path, sb->path);
}

static void discover_all(const char *const *roots, size_t nroots,
                         const char *const *providers, size_t nprovs, TvSourceList *out) {
    size_t i;
    const char *forced = (nprovs == 1) ? providers[0] : 0;
    for (i = 0; i < nroots; i++) {
        if (roots[i] && roots[i][0] && !tv_is_hostile_path(roots[i])) {
            walk_root(roots[i], 0, forced, providers, nprovs, out);
        }
    }
    if (out->len > 1) qsort(out->items, out->len, sizeof *out->items, src_cmp);
}

int tv_cmd_discover(const char *vault_dir, const char *const *roots, size_t nroots,
                    const char *const *providers, size_t nprovs, int as_json, TvBuf *out) {
    (void)vault_dir;
    TvSourceList sl = {0, 0, 0};
    discover_all(roots, nroots, providers, nprovs, &sl);
    size_t i;
    if (as_json) {
        tv_buf_putc(out, '[');
        for (i = 0; i < sl.len; i++) {
            if (i > 0) tv_buf_putc(out, ',');
            tv_buf_puts(out, "{\"provider\":"); tv_buf_json_cstr(out, sl.items[i].provider);
            tv_buf_puts(out, ",\"kind\":"); tv_buf_json_cstr(out, sl.items[i].kind);
            tv_buf_puts(out, ",\"path\":"); tv_buf_json_cstr(out, sl.items[i].path);
            tv_buf_putc(out, '}');
        }
        tv_buf_puts(out, "]\n");
    } else {
        for (i = 0; i < sl.len; i++) {
            tv_buf_puts(out, sl.items[i].provider); tv_buf_putc(out, ' ');
            tv_buf_puts(out, sl.items[i].kind); tv_buf_putc(out, ' ');
            tv_buf_puts(out, sl.items[i].path); tv_buf_putc(out, '\n');
        }
    }
    free(sl.items);
    return 0;
}

static int upsert_installation(sqlite3 *db, const char *const *roots, size_t nroots,
                               int record_roots, char inst_id[96]) {
    char host[128], user[128], now[32];
    tv_hostname_str(host, sizeof host);
    tv_username_str(user, sizeof user);
    tv_now_rfc3339_ms(now);
    const char *fp[2] = { host, user };
    tv_id_from_parts("inst", fp, 2, inst_id);

    TvBuf rjson; tv_buf_init(&rjson);
    sqlite3_stmt *st = 0;
    if (sqlite3_prepare_v2(db, "SELECT roots_json FROM installations WHERE id=?1", -1, &st, 0) == SQLITE_OK) {
        sqlite3_bind_text(st, 1, inst_id, -1, SQLITE_TRANSIENT);
        if (sqlite3_step(st) == SQLITE_ROW) {
            const char *cur = (const char *)sqlite3_column_text(st, 0);
            if (cur) tv_buf_puts(&rjson, cur);
        }
        sqlite3_finalize(st);
    }
    if (record_roots && nroots > 0) {
        TvBuf merged; tv_buf_init(&merged);
        tv_buf_putc(&merged, '[');
        size_t cnt = 0, i;
        if (rjson.len > 2) {
            TvJson *ej = tv_json_parse(rjson.data, rjson.len);
            if (ej && ej->kind == TV_JARR) {
                for (i = 0; i < ej->len; i++) {
                    const char *s = tv_json_str(ej->items[i]);
                    if (s && s[0]) {
                        if (cnt++ > 0) tv_buf_putc(&merged, ',');
                        tv_buf_json_cstr(&merged, s);
                    }
                }
            }
            tv_json_free(ej);
        }
        for (i = 0; i < nroots; i++) {
            if (!roots[i] || !roots[i][0]) continue;
            if (merged.data && strstr(merged.data, roots[i]) != 0) continue;
            if (cnt++ > 0) tv_buf_putc(&merged, ',');
            tv_buf_json_cstr(&merged, roots[i]);
        }
        tv_buf_putc(&merged, ']');
        tv_buf_free(&rjson);
        rjson = merged;
    } else if (rjson.len == 0) {
        tv_buf_puts(&rjson, "[]");
    }
    if (sqlite3_prepare_v2(db,
        "INSERT INTO installations(id,fingerprint,hostname,username,roots_json,created_at) VALUES(?1,?2,?3,?4,?5,?6) "
        "ON CONFLICT(id) DO UPDATE SET roots_json=excluded.roots_json",
        -1, &st, 0) == SQLITE_OK) {
        sqlite3_bind_text(st, 1, inst_id, -1, SQLITE_TRANSIENT);
        sqlite3_bind_text(st, 2, host, -1, SQLITE_TRANSIENT);
        sqlite3_bind_text(st, 3, host, -1, SQLITE_TRANSIENT);
        sqlite3_bind_text(st, 4, user, -1, SQLITE_TRANSIENT);
        sqlite3_bind_text(st, 5, rjson.data ? rjson.data : "[]", -1, SQLITE_TRANSIENT);
        sqlite3_bind_text(st, 6, now, -1, SQLITE_STATIC);
        sqlite3_step(st);
        sqlite3_finalize(st);
    }
    tv_buf_free(&rjson);
    return 0;
}

static int load_known_roots(sqlite3 *db, char ***roots_out, size_t *n_out) {
    sqlite3_stmt *st = 0;
    char **list = 0; size_t n = 0;
    if (sqlite3_prepare_v2(db, "SELECT roots_json FROM installations", -1, &st, 0) == SQLITE_OK) {
        while (sqlite3_step(st) == SQLITE_ROW) {
            const char *rj = (const char *)sqlite3_column_text(st, 0);
            if (!rj) continue;
            TvJson *j = tv_json_parse(rj, strlen(rj));
            if (j && j->kind == TV_JARR) {
                size_t i;
                for (i = 0; i < j->len; i++) {
                    const char *s = tv_json_str(j->items[i]);
                    if (s && s[0]) {
                        list = realloc(list, (n + 1) * sizeof *list);
                        list[n++] = strdup(s);
                    }
                }
            }
            tv_json_free(j);
        }
        sqlite3_finalize(st);
    }
    *roots_out = list;
    *n_out = n;
    return 0;
}

static int snapshot_sqlite_zero_sleep(const char *src_path, const char *dst_path) {
    char uri[1400];
    sqlite3 *src = 0, *dst = 0;
    tv_sqlite_file_uri(src_path, uri, sizeof uri);
    if (sqlite3_open_v2(uri, &src, SQLITE_OPEN_READONLY | SQLITE_OPEN_URI, 0) != SQLITE_OK) {
        if (src) sqlite3_close(src);
        return -1;
    }
    if (sqlite3_open_v2(dst_path, &dst, SQLITE_OPEN_READWRITE | SQLITE_OPEN_CREATE, 0) != SQLITE_OK) {
        sqlite3_close(src);
        if (dst) sqlite3_close(dst);
        return -1;
    }
    sqlite3_backup *bk = sqlite3_backup_init(dst, "main", src, "main");
    if (!bk) { sqlite3_close(dst); sqlite3_close(src); return -1; }
    int rc = sqlite3_backup_step(bk, -1); /* zero sleep! */
    sqlite3_backup_finish(bk);
    sqlite3_close(dst);
    sqlite3_close(src);
    if (rc != SQLITE_DONE) { unlink(dst_path); return -1; }
    chmod(dst_path, 0600);
    return 0;
}

/* Single-fd streaming JSONL ingest (no reopen per batch, zero redundant SHA-256 passes!) */
static int ingest_jsonl_file(TvVault *v, const char *provider, const char *path,
                             const char *install_id, const char *source_id,
                             int64_t generation, int64_t start_off,
                             const char *run_id, const char *observed_at,
                             int batch_size, int64_t *end_off,
                             int64_t *n_ins, int64_t *n_quar, int64_t *n_unk, int64_t *n_tomb) {
    FILE *fp = fopen(path, "rb");
    if (!fp) return -1;
    if (start_off > 0 && fseeko(fp, (off_t)start_off, SEEK_SET) != 0) { fclose(fp); return -1; }
    if (batch_size <= 0) batch_size = TV_DEFAULT_BATCH_SIZE;
    TvRawRec *batch = calloc((size_t)batch_size, sizeof *batch);
    size_t blen = 0;
    int64_t off = start_off, bidx = 0;
    char cur_before[64], cur_after[64];
    snprintf(cur_before, sizeof cur_before, "%lld", (long long)start_off);
    char ctx_sess[160] = {0};

    char *line = 0;
    size_t lcap = 0;
    ssize_t lread;
    while ((lread = getline(&line, &lcap, fp)) >= 0) {
        size_t raw_len = (size_t)lread;
        int has_nl = (raw_len > 0 && line[raw_len - 1] == '\n');
        size_t len = has_nl ? raw_len - 1 : raw_len;
        if (len > 0 && line[len - 1] == '\r') len--;
        /* Roll back incomplete trailing JSON without newline */
        if (!has_nl && len > 0) {
            TvJson *chk = tv_json_parse(line, len);
            if (!chk) break;
            tv_json_free(chk);
        }
        tv_parse_jsonl_line(provider, install_id, source_id, generation, off, line, len,
                            run_id, observed_at, ctx_sess, sizeof ctx_sess, &batch[blen]);
        blen++;
        off += (int64_t)raw_len;
        if ((int)blen >= batch_size) {
            snprintf(cur_after, sizeof cur_after, "%lld", (long long)off);
            tv_vault_commit_raw_batch(v, run_id, source_id, cur_before, cur_after, bidx++, batch, blen, n_ins, n_quar, n_unk, n_tomb);
            for (size_t i = 0; i < blen; i++) tv_raw_free(&batch[i]);
            blen = 0;
            strcpy(cur_before, cur_after);
        }
    }
    if (blen > 0) {
        snprintf(cur_after, sizeof cur_after, "%lld", (long long)off);
        tv_vault_commit_raw_batch(v, run_id, source_id, cur_before, cur_after, bidx++, batch, blen, n_ins, n_quar, n_unk, n_tomb);
        for (size_t i = 0; i < blen; i++) tv_raw_free(&batch[i]);
    }
    free(line);
    free(batch);
    fclose(fp);
    if (end_off) *end_off = off;
    return 0;
}

int tv_cmd_ingest(const char *vault_dir, const char *const *roots, size_t nroots,
                  const char *const *providers, size_t nprovs, int batch_size,
                  int fail_fast, int force_rescan, int do_rebuild, int record_roots,
                  int as_json, TvBuf *out) {
    (void)fail_fast;
    TvVault v; TvBuf err; tv_buf_init(&err);
    int or = tv_vault_open(vault_dir, 0, &v, &err);
    if (or != 0) { tv_buf_put(out, err.data ? err.data : "error\n", err.data ? err.len : 6); tv_buf_free(&err); return 1; }
    tv_buf_free(&err);

    char inst_id[96], run_id[40], now[32];
    upsert_installation(v.db, roots, nroots, record_roots, inst_id);
    tv_uuid_v4(run_id);
    tv_now_rfc3339_ms(now);

    sqlite3_stmt *st = 0;
    if (sqlite3_prepare_v2(v.db, "INSERT INTO ingest_runs(id,state,started_at,stats_json,config_json) VALUES(?1,'running',?2,'{}','{}')", -1, &st, 0) == SQLITE_OK) {
        sqlite3_bind_text(st, 1, run_id, -1, SQLITE_TRANSIENT);
        sqlite3_bind_text(st, 2, now, -1, SQLITE_STATIC);
        sqlite3_step(st);
        sqlite3_finalize(st);
    }

    TvSourceList sl = {0, 0, 0};
    discover_all(roots, nroots, providers, nprovs, &sl);

    int64_t tot_ins = 0, tot_quar = 0, tot_unk = 0, tot_tomb = 0, skipped = 0, errors = 0;
    size_t i;
    for (i = 0; i < sl.len; i++) {
        TvSource *s = &sl.items[i];
        char ppath[1024], src_id[96], fp[256];
        int64_t sz = 0, mtime_ms = 0;
        if (tv_file_fingerprint(s->path, fp, &sz, &mtime_ms) != 0) { errors++; continue; }
        /* Also include WAL sidecar size/mtime for SQLite */
        if (strcmp(s->kind, "sqlite") == 0) {
            char wal[1100]; struct stat wst;
            snprintf(wal, sizeof wal, "%s-wal", s->path);
            if (stat(wal, &wst) == 0) {
#ifdef __APPLE__
                int64_t wns = (int64_t)wst.st_mtimespec.tv_sec * 1000000000LL + wst.st_mtimespec.tv_nsec;
#else
                int64_t wns = (int64_t)wst.st_mtim.tv_sec * 1000000000LL + wst.st_mtim.tv_nsec;
#endif
                char wbuf[80]; snprintf(wbuf, sizeof wbuf, "|wal:%lld:%lld", (long long)wst.st_size, (long long)wns);
                strncat(fp, wbuf, sizeof fp - strlen(fp) - 1);
            } else {
                strncat(fp, "|wal:0", sizeof fp - strlen(fp) - 1);
            }
        }
        tv_portable_path(s->path, ppath, sizeof ppath);
        const char *sp[4] = { inst_id, s->provider, s->kind, s->path };
        tv_id_from_parts("src", sp, 4, src_id);

        if (sqlite3_prepare_v2(v.db,
            "INSERT INTO source_objects(id,installation_id,provider,kind,path,portable_path,generation,size_bytes,mtime_ms) "
            "VALUES(?1,?2,?3,?4,?5,?6,0,?7,?8) ON CONFLICT(id) DO UPDATE SET size_bytes=excluded.size_bytes,mtime_ms=excluded.mtime_ms",
            -1, &st, 0) == SQLITE_OK) {
            sqlite3_bind_text(st, 1, src_id, -1, SQLITE_TRANSIENT);
            sqlite3_bind_text(st, 2, inst_id, -1, SQLITE_TRANSIENT);
            sqlite3_bind_text(st, 3, s->provider, -1, SQLITE_TRANSIENT);
            sqlite3_bind_text(st, 4, s->kind, -1, SQLITE_TRANSIENT);
            sqlite3_bind_text(st, 5, s->path, -1, SQLITE_TRANSIENT);
            sqlite3_bind_text(st, 6, ppath, -1, SQLITE_TRANSIENT);
            sqlite3_bind_int64(st, 7, sz);
            sqlite3_bind_int64(st, 8, mtime_ms);
            sqlite3_step(st);
            sqlite3_finalize(st);
        }

        /* Fast cursor check — skip unchanged sources completely! */
        char cur_pos[128] = {0}, cur_fp[256] = {0};
        int64_t cur_gen = 0;
        if (!force_rescan && sqlite3_prepare_v2(v.db, "SELECT position, generation, content_fingerprint FROM source_cursors WHERE source_id=?1", -1, &st, 0) == SQLITE_OK) {
            sqlite3_bind_text(st, 1, src_id, -1, SQLITE_TRANSIENT);
            if (sqlite3_step(st) == SQLITE_ROW) {
                const char *p = (const char *)sqlite3_column_text(st, 0);
                cur_gen = sqlite3_column_int64(st, 1);
                const char *f = (const char *)sqlite3_column_text(st, 2);
                if (p) snprintf(cur_pos, sizeof cur_pos, "%s", p);
                if (f) snprintf(cur_fp, sizeof cur_fp, "%s", f);
            }
            sqlite3_finalize(st);
        }
        if (!force_rescan && cur_fp[0] && strcmp(cur_fp, fp) == 0) {
            skipped++;
            continue;
        }

        char new_pos[128] = {0};
        if (strcmp(s->kind, "jsonl") == 0) {
            int64_t start_off = 0, end_off = 0;
            if (!force_rescan && cur_pos[0]) {
                int64_t prev = strtoll(cur_pos, 0, 10);
                if (prev > 0 && prev <= sz) start_off = prev;
                else if (prev > sz) cur_gen++; /* rotated/truncated */
            }
            if (ingest_jsonl_file(&v, s->provider, s->path, inst_id, src_id, cur_gen, start_off,
                                  run_id, now, batch_size, &end_off, &tot_ins, &tot_quar, &tot_unk, &tot_tomb) != 0) {
                errors++;
                continue;
            }
            snprintf(new_pos, sizeof new_pos, "%lld", (long long)end_off);
        } else if (strcmp(s->kind, "zstd_jsonl") == 0) {
            char snap[1300], uid[40];
            tv_uuid_v4(uid);
            snprintf(snap, sizeof snap, "%s/snapshots/snap-%s.jsonl", v.vault_dir, uid);
            size_t dec_bytes = 0;
            if (tv_zstd_decompress_stream_file(s->path, snap, &dec_bytes) != 0) { errors++; continue; }
            int64_t end_off = 0;
            ingest_jsonl_file(&v, s->provider, snap, inst_id, src_id, cur_gen, 0,
                              run_id, now, batch_size, &end_off, &tot_ins, &tot_quar, &tot_unk, &tot_tomb);
            unlink(snap);
            snprintf(new_pos, sizeof new_pos, "%lld", (long long)end_off);
        } else if (strcmp(s->kind, "sqlite") == 0) {
            char snap[1300], uid[40];
            tv_uuid_v4(uid);
            snprintf(snap, sizeof snap, "%s/snapshots/snap-%s.sqlite", v.vault_dir, uid);
            if (snapshot_sqlite_zero_sleep(s->path, snap) != 0) { errors++; continue; }
            int64_t em = 0, sk = 0, er = 0; int settled = 0;
            tv_ingest_sqlite_provider(s->provider, snap, inst_id, src_id, cur_gen, cur_pos,
                                      run_id, now, v.db, v.vault_dir, v.key, v.has_key,
                                      new_pos, sizeof new_pos, &tot_ins, &em, &tot_quar, &tot_unk, &sk, &er, &settled);
            unlink(snap);
        }

        if (sqlite3_prepare_v2(v.db,
            "INSERT OR REPLACE INTO source_cursors(source_id,position,generation,content_fingerprint,updated_at) VALUES(?1,?2,?3,?4,?5)",
            -1, &st, 0) == SQLITE_OK) {
            sqlite3_bind_text(st, 1, src_id, -1, SQLITE_TRANSIENT);
            sqlite3_bind_text(st, 2, new_pos, -1, SQLITE_TRANSIENT);
            sqlite3_bind_int64(st, 3, cur_gen);
            sqlite3_bind_text(st, 4, fp, -1, SQLITE_TRANSIENT);
            sqlite3_bind_text(st, 5, now, -1, SQLITE_STATIC);
            sqlite3_step(st);
            sqlite3_finalize(st);
        }
    }

    char fin[32], stats[256];
    tv_now_rfc3339_ms(fin);
    const char *state = errors > 0 ? "completedwitherrors" : "completed";
    snprintf(stats, sizeof stats, "{\"sources\":%llu,\"inserted\":%lld,\"skipped\":%lld,\"quarantined\":%lld,\"unknown\":%lld,\"tombstoned\":%lld,\"errors\":%lld}",
             (unsigned long long)sl.len, (long long)tot_ins, (long long)skipped, (long long)tot_quar, (long long)tot_unk, (long long)tot_tomb, (long long)errors);
    if (sqlite3_prepare_v2(v.db, "UPDATE ingest_runs SET state=?1, finished_at=?2, stats_json=?3 WHERE id=?4", -1, &st, 0) == SQLITE_OK) {
        sqlite3_bind_text(st, 1, state, -1, SQLITE_STATIC);
        sqlite3_bind_text(st, 2, fin, -1, SQLITE_STATIC);
        sqlite3_bind_text(st, 3, stats, -1, SQLITE_TRANSIENT);
        sqlite3_bind_text(st, 4, run_id, -1, SQLITE_TRANSIENT);
        sqlite3_step(st);
        sqlite3_finalize(st);
    }

    if (do_rebuild && (tot_ins > 0 || force_rescan)) {
        TvBuf rbuf; tv_buf_init(&rbuf);
        tv_vault_rebuild_derived(&v, 0, 0, &rbuf);
        tv_buf_free(&rbuf);
    }
    free(sl.items);
    tv_vault_close(&v);

    if (as_json) { tv_buf_puts(out, stats); tv_buf_putc(out, '\n'); }
    else {
        tv_buf_puts(out, "ingest: sources="); tv_buf_put_u64(out, (uint64_t)sl.len);
        tv_buf_puts(out, " inserted="); tv_buf_put_i64(out, tot_ins);
        tv_buf_puts(out, " skipped="); tv_buf_put_i64(out, skipped);
        tv_buf_puts(out, " errors="); tv_buf_put_i64(out, errors);
        tv_buf_putc(out, '\n');
    }
    return errors > 0 ? 2 : 0;
}

int tv_cmd_sync(const char *vault_dir, const char *const *roots, size_t nroots,
                const char *const *providers, size_t nprovs, int batch_size,
                int enrolled, int as_json, TvBuf *out) {
    (void)enrolled;
    if (nroots > 0) {
        return tv_cmd_ingest(vault_dir, roots, nroots, providers, nprovs, batch_size, 0, 0, 1, !enrolled, as_json, out);
    }
    char **known = 0; size_t nk = 0;
    TvVault v; TvBuf err; tv_buf_init(&err);
    if (tv_vault_open(vault_dir, 1, &v, &err) != 0) { tv_buf_put(out, err.data ? err.data : "error\n", err.data ? err.len : 6); tv_buf_free(&err); return 1; }
    tv_buf_free(&err);
    load_known_roots(v.db, &known, &nk);
    tv_vault_close(&v);
    int rc = tv_cmd_ingest(vault_dir, (const char *const *)known, nk, providers, nprovs, batch_size, 0, 0, 1, 0, as_json, out);
    for (size_t i = 0; i < nk; i++) free(known[i]);
    free(known);
    return rc;
}

int tv_cmd_watch(const char *vault_dir, const char *const *roots, size_t nroots,
                 const char *const *providers, size_t nprovs, int interval_secs,
                 int once, int batch_size, int as_json, TvBuf *out) {
    if (interval_secs < 1) interval_secs = 5;
    for (;;) {
        int rc = tv_cmd_sync(vault_dir, roots, nroots, providers, nprovs, batch_size, 0, as_json, out);
        if (once) return rc;
        sleep((unsigned int)interval_secs);
    }
}

int tv_cmd_enroll(const char *vault_dir, int commit, int dry_run, int include_bots,
                  const char *const *providers, size_t nprovs,
                  const char *const *roots, size_t nroots,
                  const char *const *excludes, size_t nexcl,
                  int interval_secs, const char *const *prov_intervals, size_t npi,
                  int no_supervisor, int as_json, TvBuf *out) {
    (void)include_bots; (void)excludes; (void)nexcl; (void)prov_intervals; (void)npi; (void)no_supervisor;
    if (interval_secs < 15) interval_secs = 60;
    int do_commit = commit && !dry_run;
    char epath[1200];
    snprintf(epath, sizeof epath, "%s/enrollment.json", vault_dir);
    TvBuf doc; tv_buf_init(&doc);
    tv_buf_puts(&doc, "{\"interval_secs\":"); tv_buf_put_i64(&doc, interval_secs);
    tv_buf_puts(&doc, ",\"uid\":"); tv_buf_put_u64(&doc, (uint64_t)getuid());
    tv_buf_puts(&doc, ",\"providers\":[");
    size_t i;
    for (i = 0; i < nprovs; i++) {
        if (i > 0) tv_buf_putc(&doc, ',');
        const char *c = tv_canonical_provider(providers[i]);
        tv_buf_json_cstr(&doc, c ? c : providers[i]);
    }
    tv_buf_puts(&doc, "],\"roots\":[");
    for (i = 0; i < nroots; i++) {
        if (i > 0) tv_buf_putc(&doc, ',');
        tv_buf_json_cstr(&doc, roots[i]);
    }
    tv_buf_puts(&doc, "]}\n");
    if (do_commit) {
        tv_mkdir_p(vault_dir, 0700);
        if (tv_atomic_write_owner(epath, doc.data, doc.len) != 0) {
            tv_buf_free(&doc);
            tv_buf_puts(out, "error: cannot write enrollment.json\n");
            return 1;
        }
        if (nroots > 0) {
            TvBuf ing; tv_buf_init(&ing);
            (void)tv_cmd_ingest(vault_dir, roots, nroots, providers, nprovs, 64, 0, 0, 1, 0, as_json, &ing);
            tv_buf_free(&ing);
        }
    }
    if (as_json) tv_buf_put(out, doc.data, doc.len);
    else { tv_buf_puts(out, do_commit ? "enrolled: " : "enroll preview: "); tv_buf_put(out, doc.data, doc.len); }
    tv_buf_free(&doc);
    return 0;
}

int tv_cmd_enrollment(const char *vault_dir, int as_json, TvBuf *out) {
    char epath[1200];
    snprintf(epath, sizeof epath, "%s/enrollment.json", vault_dir);
    if (!tv_file_exists(epath)) {
        if (as_json) tv_buf_puts(out, "{\"enrolled\":false}\n");
        else tv_buf_puts(out, "not enrolled\n");
        return 0;
    }
    TvBuf doc; tv_buf_init(&doc);
    tv_read_file(epath, &doc, 1024 * 1024);
    tv_buf_put(out, doc.data ? doc.data : "{}\n", doc.data ? doc.len : 3);
    tv_buf_free(&doc);
    return 0;
}

int tv_cmd_unenroll(const char *vault_dir, int as_json, TvBuf *out) {
    char epath[1200];
    snprintf(epath, sizeof epath, "%s/enrollment.json", vault_dir);
    unlink(epath);
    if (as_json) tv_buf_puts(out, "{\"unenrolled\":true}\n");
    else tv_buf_puts(out, "unenrolled\n");
    return 0;
}

/* ---- Full 33-subcommand CLI dispatch (called from Blood main.blood) ---- */

static int eq(const char *a, const char *b) { return a != 0 && b != 0 && strcmp(a, b) == 0; }

int tv_cli_exec(const char *argv_nl, size_t argv_len, char *out, size_t cap, size_t *out_len, int *is_err_out) {
    if (out_len) *out_len = 0;
    if (is_err_out) *is_err_out = 0;
    /* Split argv by '\0' or '\n' (we pass '\n'-delimited args from Blood) */
    char *buf = malloc(argv_len + 1);
    if (!buf) return 1;
    memcpy(buf, argv_nl, argv_len); buf[argv_len] = 0;
    const char *args[256];
    int argc = 0;
    char *p = buf;
    while (p < buf + argv_len && argc < 256) {
        char *nl = strchr(p, '\n');
        if (nl) *nl = 0;
        args[argc++] = p;
        if (!nl) break;
        p = nl + 1;
    }

    const char *flag_vault = 0, *cmd = 0;
    int as_json = 0, ndjson = 0;
    const char *pos[64]; int npos = 0;
    const char *roots[64]; size_t nroots = 0;
    const char *providers[32]; size_t nprovs = 0;
    const char *sessions[32]; size_t nsess = 0;
    const char *native_sessions[32]; size_t nnat = 0;
    const char *excludes[32]; size_t nexcl = 0;
    const char *prov_intervals[32]; size_t npi = 0;
    const char *refresh_roots[32]; size_t nref_roots = 0;
    const char *set_k = 0, *get_k = 0, *val_s = 0, *out_path = 0, *from_path = 0, *to_path = 0;
    const char *logical_session = 0, *redaction = "default", *format = "json";
    const char *raw_id = 0, *source_id = 0;
    int batch_size = 64, fail_fast = 0, force_rescan = 0, rebuild = 1, enrolled = 0;
    int dry_run = 0, commit = 0, include_bots = 0, no_supervisor = 0, once = 0;
    int limit = 0, budget_tokens = 12000, max_pack_bytes = 262144;
    int include_tool_output = 0, include_file_effects = 1, refresh = 0;
    int include_raw = 0, ndjson_events = 0, purge_expired = 0, interval_secs = 60, watch_interval = 5;
    int64_t older_days = 90, expires_days = 0; int has_expires = 0;

    int i;
    for (i = 0; i < argc; i++) {
        const char *a = args[i];
        if (eq(a, "--version") || eq(a, "-V")) {
            TvBuf b; tv_buf_init(&b);
            tv_buf_puts(&b, "trace-vault " TV_VERSION "\n");
            size_t cp = b.len < cap ? b.len : cap - 1;
            memcpy(out, b.data, cp); out[cp] = 0;
            if (out_len) *out_len = cp;
            tv_buf_free(&b); free(buf); return 0;
        }
        if (eq(a, "--help") || eq(a, "-h")) {
            const char *help =
                "trace-vault " TV_VERSION " — private, read-only agent trace warehouse (Blood port)\n"
                "Commands: init config status discover ingest sync watch enroll enrollment unenroll\n"
                "  verify doctor conformance adapters rebuild search sessions session lineage\n"
                "  repositories files usage context-pack export backup restore gc retention\n"
                "  completions support-bundle encrypt-key delete tombstones\n";
            size_t hl = strlen(help);
            size_t cp = hl < cap ? hl : cap - 1;
            memcpy(out, help, cp); out[cp] = 0;
            if (out_len) *out_len = cp;
            free(buf); return 0;
        }
        if (eq(a, "--json")) { as_json = 1; continue; }
        if (eq(a, "--ndjson")) { ndjson = 1; continue; }
        if (eq(a, "--vault") && i + 1 < argc) { flag_vault = args[++i]; continue; }
        if (!cmd && a[0] != '-') { cmd = a; continue; }
        if (eq(a, "--root") && i + 1 < argc && nroots < 64) { roots[nroots++] = args[++i]; continue; }
        if (eq(a, "--provider") && i + 1 < argc && nprovs < 32) { providers[nprovs++] = args[++i]; continue; }
        if (eq(a, "--session") && i + 1 < argc && nsess < 32) { sessions[nsess++] = args[++i]; continue; }
        if (eq(a, "--native-session") && i + 1 < argc && nnat < 32) { native_sessions[nnat++] = args[++i]; continue; }
        if (eq(a, "--exclude-root") && i + 1 < argc && nexcl < 32) { excludes[nexcl++] = args[++i]; continue; }
        if (eq(a, "--provider-interval") && i + 1 < argc && npi < 32) { prov_intervals[npi++] = args[++i]; continue; }
        if (eq(a, "--refresh-root") && i + 1 < argc && nref_roots < 32) { refresh_roots[nref_roots++] = args[++i]; continue; }
        if (eq(a, "--batch-size") && i + 1 < argc) { batch_size = atoi(args[++i]); continue; }
        if (eq(a, "--interval-secs") && i + 1 < argc) { int v = atoi(args[++i]); interval_secs = v; watch_interval = v; continue; }
        if (eq(a, "--limit") && i + 1 < argc) { limit = atoi(args[++i]); continue; }
        if (eq(a, "--set") && i + 1 < argc) { set_k = args[++i]; continue; }
        if (eq(a, "--get") && i + 1 < argc) { get_k = args[++i]; continue; }
        if (eq(a, "--value") && i + 1 < argc) { val_s = args[++i]; continue; }
        if (eq(a, "--out") && i + 1 < argc) { out_path = args[++i]; continue; }
        if (eq(a, "--from") && i + 1 < argc) { from_path = args[++i]; continue; }
        if (eq(a, "--to") && i + 1 < argc) { to_path = args[++i]; continue; }
        if (eq(a, "--logical-session") && i + 1 < argc) { logical_session = args[++i]; continue; }
        if (eq(a, "--budget-tokens") && i + 1 < argc) { budget_tokens = atoi(args[++i]); continue; }
        if (eq(a, "--max-pack-bytes") && i + 1 < argc) { max_pack_bytes = atoi(args[++i]); continue; }
        if (eq(a, "--redaction") && i + 1 < argc) { redaction = args[++i]; continue; }
        if (eq(a, "--format") && i + 1 < argc) { format = args[++i]; continue; }
        if (eq(a, "--raw-record-id") && i + 1 < argc) { raw_id = args[++i]; continue; }
        if (eq(a, "--source-id") && i + 1 < argc) { source_id = args[++i]; continue; }
        if (eq(a, "--older-than-days") && i + 1 < argc) { older_days = strtoll(args[++i], 0, 10); continue; }
        if (eq(a, "--expires-in-days") && i + 1 < argc) { expires_days = strtoll(args[++i], 0, 10); has_expires = 1; continue; }
        if (eq(a, "--fail-fast")) { fail_fast = 1; continue; }
        if (eq(a, "--force-rescan")) { force_rescan = 1; continue; }
        if (eq(a, "--rebuild")) { rebuild = 1; continue; }
        if (eq(a, "--enrolled")) { enrolled = 1; continue; }
        if (eq(a, "--dry-run")) { dry_run = 1; continue; }
        if (eq(a, "--commit")) { commit = 1; continue; }
        if (eq(a, "--include-bots")) { include_bots = 1; continue; }
        if (eq(a, "--no-supervisor")) { no_supervisor = 1; continue; }
        if (eq(a, "--once")) { once = 1; continue; }
        if (eq(a, "--include-tool-output")) { include_tool_output = 1; continue; }
        if (eq(a, "--include-file-effects")) { include_file_effects = 1; continue; }
        if (eq(a, "--refresh")) { refresh = 1; continue; }
        if (eq(a, "--include-raw")) { include_raw = 1; continue; }
        if (eq(a, "--ndjson-events")) { ndjson_events = 1; continue; }
        if (eq(a, "--purge-expired")) { purge_expired = 1; continue; }
        if (a[0] != '-' && npos < 64) { pos[npos++] = a; continue; }
    }

    char vdir[1024];
    tv_default_vault_dir(flag_vault, vdir, sizeof vdir);
    TvBuf res; tv_buf_init(&res);
    int rc = 2;

    if (!cmd) {
        tv_buf_puts(&res, "error: subcommand required (try --help)\n");
        rc = 2;
    } else if (eq(cmd, "init")) {
        rc = tv_vault_init(vdir, &res, as_json);
    } else if (eq(cmd, "config")) {
        rc = tv_cmd_config(vdir, get_k, set_k, val_s, as_json, &res);
    } else if (eq(cmd, "status")) {
        rc = tv_cmd_status(vdir, as_json, &res);
    } else if (eq(cmd, "discover")) {
        rc = (nroots == 0) ? (tv_buf_puts(&res, "error: --root required\n"), 2) : tv_cmd_discover(vdir, roots, nroots, providers, nprovs, as_json, &res);
    } else if (eq(cmd, "ingest")) {
        rc = (nroots == 0) ? (tv_buf_puts(&res, "error: --root required\n"), 2) : tv_cmd_ingest(vdir, roots, nroots, providers, nprovs, batch_size, fail_fast, force_rescan, rebuild, 1, as_json, &res);
    } else if (eq(cmd, "sync")) {
        rc = tv_cmd_sync(vdir, roots, nroots, providers, nprovs, batch_size, enrolled, as_json, &res);
    } else if (eq(cmd, "watch")) {
        rc = tv_cmd_watch(vdir, roots, nroots, providers, nprovs, watch_interval, once, batch_size, as_json, &res);
    } else if (eq(cmd, "enroll")) {
        rc = tv_cmd_enroll(vdir, commit, dry_run, include_bots, providers, nprovs, roots, nroots, excludes, nexcl, interval_secs, prov_intervals, npi, no_supervisor, as_json, &res);
    } else if (eq(cmd, "enrollment")) {
        rc = tv_cmd_enrollment(vdir, as_json, &res);
    } else if (eq(cmd, "unenroll")) {
        rc = tv_cmd_unenroll(vdir, as_json, &res);
    } else if (eq(cmd, "verify")) {
        rc = tv_cmd_verify(vdir, as_json, &res);
    } else if (eq(cmd, "doctor")) {
        rc = tv_cmd_doctor(vdir, as_json, &res);
    } else if (eq(cmd, "conformance")) {
        rc = tv_cmd_conformance(npos > 0 ? pos[0] : "fixtures/providers", as_json, &res);
    } else if (eq(cmd, "adapters")) {
        rc = tv_cmd_adapters(as_json, &res);
    } else if (eq(cmd, "rebuild")) {
        TvVault v; TvBuf err; tv_buf_init(&err);
        if (tv_vault_open(vdir, dry_run, &v, &err) != 0) { tv_buf_put(&res, err.data ? err.data : "error\n", err.data ? err.len : 6); rc = 1; }
        else { rc = tv_vault_rebuild_derived(&v, dry_run, as_json, &res); tv_vault_close(&v); }
        tv_buf_free(&err);
    } else if (eq(cmd, "search")) {
        rc = (npos == 0) ? (tv_buf_puts(&res, "error: query required\n"), 2) : tv_cmd_search(vdir, pos[0], limit > 0 ? limit : 20, as_json, ndjson, &res);
    } else if (eq(cmd, "sessions")) {
        rc = tv_cmd_sessions(vdir, limit > 0 ? limit : 50, as_json, ndjson, &res);
    } else if (eq(cmd, "session")) {
        rc = (npos == 0) ? (tv_buf_puts(&res, "error: session id required\n"), 2) : tv_cmd_session(vdir, pos[0], as_json, &res);
    } else if (eq(cmd, "lineage")) {
        rc = (npos == 0) ? (tv_buf_puts(&res, "error: session id required\n"), 2) : tv_cmd_lineage(vdir, pos[0], as_json, &res);
    } else if (eq(cmd, "repositories")) {
        rc = tv_cmd_repositories(vdir, limit > 0 ? limit : 50, as_json, &res);
    } else if (eq(cmd, "files")) {
        rc = tv_cmd_files(vdir, limit > 0 ? limit : 50, as_json, &res);
    } else if (eq(cmd, "usage")) {
        rc = tv_cmd_usage(vdir, as_json, &res);
    } else if (eq(cmd, "context-pack")) {
        rc = tv_cmd_context_pack(vdir, sessions, nsess, native_sessions, nnat, logical_session,
                                 budget_tokens, max_pack_bytes, redaction, include_tool_output,
                                 include_file_effects, format, out_path, refresh, refresh_roots, nref_roots, &res);
    } else if (eq(cmd, "export")) {
        rc = (!out_path) ? (tv_buf_puts(&res, "error: --out required\n"), 2) : tv_cmd_export(vdir, out_path, include_raw, ndjson_events, as_json, &res);
    } else if (eq(cmd, "backup")) {
        rc = (!out_path) ? (tv_buf_puts(&res, "error: --out required\n"), 2) : tv_cmd_backup(vdir, out_path, as_json, &res);
    } else if (eq(cmd, "restore")) {
        rc = (!from_path || !to_path) ? (tv_buf_puts(&res, "error: --from and --to required\n"), 2) : tv_cmd_restore(from_path, to_path, as_json, &res);
    } else if (eq(cmd, "gc")) {
        rc = tv_cmd_gc(vdir, dry_run, as_json, &res);
    } else if (eq(cmd, "retention")) {
        rc = tv_cmd_retention(vdir, older_days, dry_run, as_json, &res);
    } else if (eq(cmd, "completions")) {
        const char *sh = npos > 0 ? pos[0] : "bash";
        tv_buf_puts(&res, "# trace-vault completions for "); tv_buf_puts(&res, sh);
        tv_buf_puts(&res, "\ncomplete -W 'init config status discover ingest sync watch enroll enrollment unenroll verify doctor conformance adapters rebuild search sessions session lineage repositories files usage context-pack export backup restore gc retention completions support-bundle encrypt-key delete tombstones' trace-vault\n");
        rc = 0;
    } else if (eq(cmd, "support-bundle")) {
        rc = (!out_path) ? (tv_buf_puts(&res, "error: --out required\n"), 2) : tv_cmd_support_bundle(vdir, out_path, as_json, &res);
    } else if (eq(cmd, "encrypt-key")) {
        rc = tv_cmd_encrypt_key(vdir, as_json, &res);
    } else if (eq(cmd, "delete")) {
        rc = tv_cmd_delete(vdir, raw_id, source_id, expires_days, has_expires, dry_run, as_json, &res);
    } else if (eq(cmd, "tombstones")) {
        rc = tv_cmd_tombstones(vdir, purge_expired, as_json, &res);
    } else {
        tv_buf_puts(&res, "error: unknown subcommand: "); tv_buf_puts(&res, cmd); tv_buf_putc(&res, '\n');
        rc = 2;
    }

    if (rc != 0 && res.data && strncmp(res.data, "error:", 6) == 0 && is_err_out) *is_err_out = 1;
    if (res.len > 0 && cap > 0) {
        size_t cp = res.len < cap - 1 ? res.len : cap - 1;
        memcpy(out, res.data, cp);
        out[cp] = 0;
        if (out_len) *out_len = cp;
    }
    tv_buf_free(&res);
    free(buf);
    return rc;
}

int tv_cli_main(const char *argv_nl, size_t argv_len) {
    char *buf = malloc(argv_len + 1);
    if (!buf) return 1;
    memcpy(buf, argv_nl, argv_len); buf[argv_len] = 0;
    const char *args[256];
    int argc = 0;
    char *p = buf;
    while (p < buf + argv_len && argc < 256) {
        char *nl = strchr(p, '\n');
        if (nl) *nl = 0;
        args[argc++] = p;
        if (!nl) break;
        p = nl + 1;
    }
    const char *flag_vault = 0, *cmd = 0;
    int as_json = 0, ndjson = 0;
    const char *pos[64]; int npos = 0;
    const char *roots[64]; size_t nroots = 0;
    const char *providers[32]; size_t nprovs = 0;
    const char *sessions[32]; size_t nsess = 0;
    const char *native_sessions[32]; size_t nnat = 0;
    const char *excludes[32]; size_t nexcl = 0;
    const char *prov_intervals[32]; size_t npi = 0;
    const char *refresh_roots[32]; size_t nref_roots = 0;
    const char *set_k = 0, *get_k = 0, *val_s = 0, *out_path = 0, *from_path = 0, *to_path = 0;
    const char *logical_session = 0, *redaction = "default", *format = "json";
    const char *raw_id = 0, *source_id = 0;
    int batch_size = 64, fail_fast = 0, force_rescan = 0, rebuild = 1, enrolled = 0;
    int dry_run = 0, commit = 0, include_bots = 0, no_supervisor = 0, once = 0;
    int limit = 0, budget_tokens = 12000, max_pack_bytes = 262144;
    int include_tool_output = 0, include_file_effects = 1, refresh = 0;
    int include_raw = 0, ndjson_events = 0, purge_expired = 0, interval_secs = 60, watch_interval = 5;
    int64_t older_days = 90, expires_days = 0; int has_expires = 0;
    int i;
    for (i = 0; i < argc; i++) {
        const char *a = args[i];
        if (eq(a, "--version") || eq(a, "-V")) { fputs("trace-vault " TV_VERSION "\n", stdout); fflush(stdout); free(buf); return 0; }
        if (eq(a, "--help") || eq(a, "-h")) {
            fputs("trace-vault " TV_VERSION " — private, read-only agent trace warehouse (Blood port)\n"
                  "Commands: init config status discover ingest sync watch enroll enrollment unenroll\n"
                  "  verify doctor conformance adapters rebuild search sessions session lineage\n"
                  "  repositories files usage context-pack export backup restore gc retention\n"
                  "  completions support-bundle encrypt-key delete tombstones\n", stdout);
            fflush(stdout); free(buf); return 0;
        }
        if (eq(a, "--json")) { as_json = 1; continue; }
        if (eq(a, "--ndjson")) { ndjson = 1; continue; }
        if (eq(a, "--vault") && i + 1 < argc) { flag_vault = args[++i]; continue; }
        if (!cmd && a[0] != '-') { cmd = a; continue; }
        if (eq(a, "--root") && i + 1 < argc && nroots < 64) { roots[nroots++] = args[++i]; continue; }
        if (eq(a, "--provider") && i + 1 < argc && nprovs < 32) { providers[nprovs++] = args[++i]; continue; }
        if (eq(a, "--session") && i + 1 < argc && nsess < 32) { sessions[nsess++] = args[++i]; continue; }
        if (eq(a, "--native-session") && i + 1 < argc && nnat < 32) { native_sessions[nnat++] = args[++i]; continue; }
        if (eq(a, "--exclude-root") && i + 1 < argc && nexcl < 32) { excludes[nexcl++] = args[++i]; continue; }
        if (eq(a, "--provider-interval") && i + 1 < argc && npi < 32) { prov_intervals[npi++] = args[++i]; continue; }
        if (eq(a, "--refresh-root") && i + 1 < argc && nref_roots < 32) { refresh_roots[nref_roots++] = args[++i]; continue; }
        if (eq(a, "--batch-size") && i + 1 < argc) { batch_size = atoi(args[++i]); continue; }
        if (eq(a, "--interval-secs") && i + 1 < argc) { int v = atoi(args[++i]); interval_secs = v; watch_interval = v; continue; }
        if (eq(a, "--limit") && i + 1 < argc) { limit = atoi(args[++i]); continue; }
        if (eq(a, "--set") && i + 1 < argc) { set_k = args[++i]; continue; }
        if (eq(a, "--get") && i + 1 < argc) { get_k = args[++i]; continue; }
        if (eq(a, "--value") && i + 1 < argc) { val_s = args[++i]; continue; }
        if (eq(a, "--out") && i + 1 < argc) { out_path = args[++i]; continue; }
        if (eq(a, "--from") && i + 1 < argc) { from_path = args[++i]; continue; }
        if (eq(a, "--to") && i + 1 < argc) { to_path = args[++i]; continue; }
        if (eq(a, "--logical-session") && i + 1 < argc) { logical_session = args[++i]; continue; }
        if (eq(a, "--budget-tokens") && i + 1 < argc) { budget_tokens = atoi(args[++i]); continue; }
        if (eq(a, "--max-pack-bytes") && i + 1 < argc) { max_pack_bytes = atoi(args[++i]); continue; }
        if (eq(a, "--redaction") && i + 1 < argc) { redaction = args[++i]; continue; }
        if (eq(a, "--format") && i + 1 < argc) { format = args[++i]; continue; }
        if (eq(a, "--raw-record-id") && i + 1 < argc) { raw_id = args[++i]; continue; }
        if (eq(a, "--source-id") && i + 1 < argc) { source_id = args[++i]; continue; }
        if (eq(a, "--older-than-days") && i + 1 < argc) { older_days = strtoll(args[++i], 0, 10); continue; }
        if (eq(a, "--expires-in-days") && i + 1 < argc) { expires_days = strtoll(args[++i], 0, 10); has_expires = 1; continue; }
        if (eq(a, "--fail-fast")) { fail_fast = 1; continue; }
        if (eq(a, "--force-rescan")) { force_rescan = 1; continue; }
        if (eq(a, "--rebuild")) { rebuild = 1; continue; }
        if (eq(a, "--enrolled")) { enrolled = 1; continue; }
        if (eq(a, "--dry-run")) { dry_run = 1; continue; }
        if (eq(a, "--commit")) { commit = 1; continue; }
        if (eq(a, "--include-bots")) { include_bots = 1; continue; }
        if (eq(a, "--no-supervisor")) { no_supervisor = 1; continue; }
        if (eq(a, "--once")) { once = 1; continue; }
        if (eq(a, "--include-tool-output")) { include_tool_output = 1; continue; }
        if (eq(a, "--include-file-effects")) { include_file_effects = 1; continue; }
        if (eq(a, "--refresh")) { refresh = 1; continue; }
        if (eq(a, "--include-raw")) { include_raw = 1; continue; }
        if (eq(a, "--ndjson-events")) { ndjson_events = 1; continue; }
        if (eq(a, "--purge-expired")) { purge_expired = 1; continue; }
        if (a[0] != '-' && npos < 64) { pos[npos++] = a; continue; }
    }
    char vdir[1024];
    tv_default_vault_dir(flag_vault, vdir, sizeof vdir);
    TvBuf res; tv_buf_init(&res);
    int rc = 2;
    if (!cmd) { tv_buf_puts(&res, "error: subcommand required (try --help)\n"); rc = 2; }
    else if (eq(cmd, "init")) rc = tv_vault_init(vdir, &res, as_json);
    else if (eq(cmd, "config")) rc = tv_cmd_config(vdir, get_k, set_k, val_s, as_json, &res);
    else if (eq(cmd, "status")) rc = tv_cmd_status(vdir, as_json, &res);
    else if (eq(cmd, "discover")) rc = (nroots == 0) ? (tv_buf_puts(&res, "error: --root required\n"), 2) : tv_cmd_discover(vdir, roots, nroots, providers, nprovs, as_json, &res);
    else if (eq(cmd, "ingest")) rc = (nroots == 0) ? (tv_buf_puts(&res, "error: --root required\n"), 2) : tv_cmd_ingest(vdir, roots, nroots, providers, nprovs, batch_size, fail_fast, force_rescan, rebuild, 1, as_json, &res);
    else if (eq(cmd, "sync")) rc = tv_cmd_sync(vdir, roots, nroots, providers, nprovs, batch_size, enrolled, as_json, &res);
    else if (eq(cmd, "watch")) rc = tv_cmd_watch(vdir, roots, nroots, providers, nprovs, watch_interval, once, batch_size, as_json, &res);
    else if (eq(cmd, "enroll")) rc = tv_cmd_enroll(vdir, commit, dry_run, include_bots, providers, nprovs, roots, nroots, excludes, nexcl, interval_secs, prov_intervals, npi, no_supervisor, as_json, &res);
    else if (eq(cmd, "enrollment")) rc = tv_cmd_enrollment(vdir, as_json, &res);
    else if (eq(cmd, "unenroll")) rc = tv_cmd_unenroll(vdir, as_json, &res);
    else if (eq(cmd, "verify")) rc = tv_cmd_verify(vdir, as_json, &res);
    else if (eq(cmd, "doctor")) rc = tv_cmd_doctor(vdir, as_json, &res);
    else if (eq(cmd, "conformance")) rc = tv_cmd_conformance(npos > 0 ? pos[0] : "fixtures/providers", as_json, &res);
    else if (eq(cmd, "adapters")) rc = tv_cmd_adapters(as_json, &res);
    else if (eq(cmd, "rebuild")) {
        TvVault v; TvBuf err; tv_buf_init(&err);
        if (tv_vault_open(vdir, dry_run, &v, &err) != 0) { tv_buf_put(&res, err.data ? err.data : "error\n", err.data ? err.len : 6); rc = 1; }
        else { rc = tv_vault_rebuild_derived(&v, dry_run, as_json, &res); tv_vault_close(&v); }
        tv_buf_free(&err);
    }
    else if (eq(cmd, "search")) rc = (npos == 0) ? (tv_buf_puts(&res, "error: query required\n"), 2) : tv_cmd_search(vdir, pos[0], limit > 0 ? limit : 20, as_json, ndjson, &res);
    else if (eq(cmd, "sessions")) rc = tv_cmd_sessions(vdir, limit > 0 ? limit : 50, as_json, ndjson, &res);
    else if (eq(cmd, "session")) rc = (npos == 0) ? (tv_buf_puts(&res, "error: session id required\n"), 2) : tv_cmd_session(vdir, pos[0], as_json, &res);
    else if (eq(cmd, "lineage")) rc = (npos == 0) ? (tv_buf_puts(&res, "error: session id required\n"), 2) : tv_cmd_lineage(vdir, pos[0], as_json, &res);
    else if (eq(cmd, "repositories")) rc = tv_cmd_repositories(vdir, limit > 0 ? limit : 50, as_json, &res);
    else if (eq(cmd, "files")) rc = tv_cmd_files(vdir, limit > 0 ? limit : 50, as_json, &res);
    else if (eq(cmd, "usage")) rc = tv_cmd_usage(vdir, as_json, &res);
    else if (eq(cmd, "context-pack")) rc = tv_cmd_context_pack(vdir, sessions, nsess, native_sessions, nnat, logical_session, budget_tokens, max_pack_bytes, redaction, include_tool_output, include_file_effects, format, out_path, refresh, refresh_roots, nref_roots, &res);
    else if (eq(cmd, "export")) rc = (!out_path) ? (tv_buf_puts(&res, "error: --out required\n"), 2) : tv_cmd_export(vdir, out_path, include_raw, ndjson_events, as_json, &res);
    else if (eq(cmd, "backup")) rc = (!out_path) ? (tv_buf_puts(&res, "error: --out required\n"), 2) : tv_cmd_backup(vdir, out_path, as_json, &res);
    else if (eq(cmd, "restore")) rc = (!from_path || !to_path) ? (tv_buf_puts(&res, "error: --from and --to required\n"), 2) : tv_cmd_restore(from_path, to_path, as_json, &res);
    else if (eq(cmd, "gc")) rc = tv_cmd_gc(vdir, dry_run, as_json, &res);
    else if (eq(cmd, "retention")) rc = tv_cmd_retention(vdir, older_days, dry_run, as_json, &res);
    else if (eq(cmd, "completions")) {
        const char *sh = npos > 0 ? pos[0] : "bash";
        tv_buf_puts(&res, "# trace-vault completions for "); tv_buf_puts(&res, sh);
        tv_buf_puts(&res, "\ncomplete -W 'init config status discover ingest sync watch enroll enrollment unenroll verify doctor conformance adapters rebuild search sessions session lineage repositories files usage context-pack export backup restore gc retention completions support-bundle encrypt-key delete tombstones' trace-vault\n");
        rc = 0;
    }
    else if (eq(cmd, "support-bundle")) rc = (!out_path) ? (tv_buf_puts(&res, "error: --out required\n"), 2) : tv_cmd_support_bundle(vdir, out_path, as_json, &res);
    else if (eq(cmd, "encrypt-key")) rc = tv_cmd_encrypt_key(vdir, as_json, &res);
    else if (eq(cmd, "delete")) rc = tv_cmd_delete(vdir, raw_id, source_id, expires_days, has_expires, dry_run, as_json, &res);
    else if (eq(cmd, "tombstones")) rc = tv_cmd_tombstones(vdir, purge_expired, as_json, &res);
    else { tv_buf_puts(&res, "error: unknown subcommand: "); tv_buf_puts(&res, cmd); tv_buf_putc(&res, '\n'); rc = 2; }
    if (res.len > 0) {
        FILE *fp = (rc != 0 && res.data && strncmp(res.data, "error:", 6) == 0) ? stderr : stdout;
        fwrite(res.data, 1, res.len, fp);
        fflush(fp);
    }
    tv_buf_free(&res);
    free(buf);
    return rc;
}
