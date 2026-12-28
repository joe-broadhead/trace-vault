#ifndef _GNU_SOURCE
#define _GNU_SOURCE
#endif
#include "tv_abi.h"
#include <errno.h>
#include <fcntl.h>
#include <limits.h>
#include <sqlite3.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>

static int dup_cstr(const uint8_t *p, size_t n, char **out) {
    if (n == 0 || memchr(p, 0, n) != NULL) return -1;
    char *s = malloc(n + 1);
    if (!s) return -1;
    memcpy(s, p, n); s[n] = '\0'; *out = s;
    return 0;
}

static int build_ro_uri(const char *path, char **out) {
    static const char hx[] = "0123456789ABCDEF";
    size_t plen = strlen(path);
    if (plen == 0 || path[0] != '/') {
        char *abs = realpath(path, NULL);
        if (!abs) return -1;
        int r = build_ro_uri(abs, out); free(abs); return r;
    }
    char *u = malloc(plen * 3 + 16);
    if (!u) return -1;
    memcpy(u, "file:", 5);
    size_t o = 5;
    for (size_t i = 0; i < plen; i++) {
        unsigned char c = (unsigned char)path[i];
        if ((c >= 'a' && c <= 'z') || (c >= 'A' && c <= 'Z') || (c >= '0' && c <= '9') ||
            c == '/' || c == '-' || c == '_' || c == '.' || c == '~') u[o++] = (char)c;
        else { u[o++] = '%'; u[o++] = hx[c >> 4]; u[o++] = hx[c & 15]; }
    }
    memcpy(u + o, "?mode=ro", 9); *out = u;
    return 0;
}

static int exec_c(sqlite3 *db, const char *sql) {
    char *err = NULL;
    int rc = sqlite3_exec(db, sql, NULL, NULL, &err);
    if (err) sqlite3_free(err);
    return rc;
}

static int configure_db(sqlite3 *db, int32_t ro, int32_t cache_kib, int64_t mmap_b, int32_t busy_ms) {
    (void)sqlite3_db_config(db, SQLITE_DBCONFIG_DEFENSIVE, 1, (int *)NULL);
    char prag[256];
    int ck = cache_kib > 0 ? (int)cache_kib : 4096;
    int bm = busy_ms > 0 ? (int)busy_ms : 5000;
    long long mm = mmap_b >= 0 ? (long long)mmap_b : 0;
    if (exec_c(db, ro ? "PRAGMA trusted_schema=OFF;PRAGMA foreign_keys=ON;PRAGMA temp_store=MEMORY;PRAGMA query_only=ON;" : "PRAGMA trusted_schema=OFF;PRAGMA foreign_keys=ON;PRAGMA temp_store=MEMORY;") != SQLITE_OK) return -1;
    int n = snprintf(prag, sizeof prag, "PRAGMA busy_timeout=%d;PRAGMA cache_size=-%d;PRAGMA mmap_size=%lld;", bm, ck, mm);
    if (n <= 0 || (size_t)n >= sizeof prag || exec_c(db, prag) != SQLITE_OK) return -1;
    if (!ro && exec_c(db, "PRAGMA secure_delete=ON;PRAGMA journal_mode=WAL;PRAGMA synchronous=FULL;PRAGMA wal_autocheckpoint=4000;PRAGMA journal_size_limit=134217728;") != SQLITE_OK) return -1;
    return 0;
}

static int aux_all_enoent(const char *rp) {
    static const char *const sfx[3] = { "-wal", "-shm", "-journal" };
    size_t rl = strlen(rp);
    char *ap = malloc(rl + 10);
    if (!ap) return 0;
    int ok = 1;
    for (int i = 0; i < 3; i++) {
        struct stat st;
        snprintf(ap, rl + 10, "%s%s", rp, sfx[i]);
        if (lstat(ap, &st) == 0 || errno != ENOENT) { ok = 0; break; }
    }
    free(ap);
    return ok;
}

int32_t tv_sql_open(const uint8_t *p, size_t n, int32_t ro, int32_t cache_kib, int64_t mmap_b, int32_t busy_ms, uint64_t *out) {
    if (!out) return -1;
    *out = 0;
    char *cp = NULL, *uri = NULL;
    if (dup_cstr(p, n, &cp) != 0) return -1;
    sqlite3 *db = NULL;
    int rc = -1, cfg_ok = 0;
    if (ro) {
        char *rp = realpath(cp, NULL);
        if (rp && build_ro_uri(rp, &uri) == 0) {
            rc = sqlite3_open_v2(uri, &db, SQLITE_OPEN_READONLY | SQLITE_OPEN_URI, NULL);
            if (rc == SQLITE_OK && db && configure_db(db, ro, cache_kib, mmap_b, busy_ms) == 0 && exec_c(db, "PRAGMA schema_version;") == SQLITE_OK) {
                cfg_ok = 1;
            } else {
                if (db) { sqlite3_close(db); db = NULL; }
                if (aux_all_enoent(rp)) {
                    size_t ul = strlen(uri);
                    char *u2 = realloc(uri, ul + 13);
                    if (u2) {
                        uri = u2; memcpy(uri + ul, "&immutable=1", 13);
                        rc = sqlite3_open_v2(uri, &db, SQLITE_OPEN_READONLY | SQLITE_OPEN_URI, NULL);
                        if (rc == SQLITE_OK && db && configure_db(db, ro, cache_kib, mmap_b, busy_ms) == 0) cfg_ok = 1;
                    }
                }
            }
            free(uri);
        }
        free(rp);
    } else {
        int fd = open(cp, O_RDWR | O_CREAT | O_NOFOLLOW | O_CLOEXEC, (mode_t)0600);
        struct stat st;
        if (fd >= 0 && fstat(fd, &st) == 0 && S_ISREG(st.st_mode) && fchmod(fd, (mode_t)0600) == 0 && close(fd) == 0)
            rc = sqlite3_open_v2(cp, &db, SQLITE_OPEN_READWRITE | SQLITE_OPEN_CREATE, NULL);
        else if (fd >= 0) close(fd);
        if (rc == SQLITE_OK && db && configure_db(db, ro, cache_kib, mmap_b, busy_ms) == 0) cfg_ok = 1;
    }
    free(cp);
    if (rc != SQLITE_OK || !db || !cfg_ok) { if (db) sqlite3_close(db); return -1; }
    *out = (uint64_t)(uintptr_t)db;
    return 0;
}

int32_t tv_sql_close(uint64_t db) { return db ? (sqlite3_close((sqlite3 *)(uintptr_t)db) == SQLITE_OK ? 0 : -1) : 0; }

int32_t tv_sql_exec(uint64_t db, const uint8_t *s, size_t n) {
    if (!db || n == 0) return -1;
    char *cs = NULL;
    if (dup_cstr(s, n, &cs) != 0) return -1;
    int rc = exec_c((sqlite3 *)(uintptr_t)db, cs);
    free(cs);
    return rc == SQLITE_OK ? 0 : -rc;
}

int64_t tv_sql_errmsg(uint64_t db, uint8_t *out, size_t cap) {
    if (!db) return 0;
    const char *m = sqlite3_errmsg((sqlite3 *)(uintptr_t)db);
    size_t n = m ? strlen(m) : 0;
    if (n > cap) n = cap;
    if (n > 0 && out) memcpy(out, m, n);
    return (int64_t)n;
}

int64_t tv_sql_changes(uint64_t db) { return db ? (int64_t)sqlite3_changes64((sqlite3 *)(uintptr_t)db) : 0; }

int32_t tv_sql_prepare(uint64_t db, const uint8_t *s, size_t n, uint64_t *out) {
    if (!db || !out || n == 0 || n > (size_t)INT_MAX) return -1;
    *out = 0;
    sqlite3_stmt *st = NULL;
    int rc = sqlite3_prepare_v2((sqlite3 *)(uintptr_t)db, (const char *)s, (int)n, &st, NULL);
    if (rc != SQLITE_OK || !st) { if (st) sqlite3_finalize(st); return -rc; }
    *out = (uint64_t)(uintptr_t)st;
    return 0;
}

int32_t tv_sql_finalize(uint64_t st) { return st ? (sqlite3_finalize((sqlite3_stmt *)(uintptr_t)st) == SQLITE_OK ? 0 : -1) : 0; }
int32_t tv_sql_reset(uint64_t st) {
    if (!st) return -1;
    sqlite3_stmt *s = (sqlite3_stmt *)(uintptr_t)st;
    return (sqlite3_reset(s) == SQLITE_OK && sqlite3_clear_bindings(s) == SQLITE_OK) ? 0 : -1;
}
int32_t tv_sql_bind_null(uint64_t st, int32_t idx) { return st && sqlite3_bind_null((sqlite3_stmt *)(uintptr_t)st, (int)idx) == SQLITE_OK ? 0 : -1; }
int32_t tv_sql_bind_i64(uint64_t st, int32_t idx, int64_t v) { return st && sqlite3_bind_int64((sqlite3_stmt *)(uintptr_t)st, (int)idx, v) == SQLITE_OK ? 0 : -1; }
int32_t tv_sql_bind_f64(uint64_t st, int32_t idx, double v) { return st && sqlite3_bind_double((sqlite3_stmt *)(uintptr_t)st, (int)idx, v) == SQLITE_OK ? 0 : -1; }
int32_t tv_sql_bind_text(uint64_t st, int32_t idx, const uint8_t *p, size_t n) {
    if (!st || n > (size_t)INT_MAX) return -1;
    return sqlite3_bind_text((sqlite3_stmt *)(uintptr_t)st, (int)idx, n ? (const char *)p : "", (int)n, SQLITE_TRANSIENT) == SQLITE_OK ? 0 : -1;
}
int32_t tv_sql_bind_blob(uint64_t st, int32_t idx, const uint8_t *p, size_t n) {
    if (!st || n > (size_t)INT_MAX) return -1;
    return sqlite3_bind_blob((sqlite3_stmt *)(uintptr_t)st, (int)idx, n ? (const void *)p : "", (int)n, SQLITE_TRANSIENT) == SQLITE_OK ? 0 : -1;
}
int32_t tv_sql_step(uint64_t st) {
    if (!st) return -1;
    int rc = sqlite3_step((sqlite3_stmt *)(uintptr_t)st);
    return (rc == SQLITE_ROW || rc == SQLITE_DONE) ? (int32_t)rc : -rc;
}
int32_t tv_sql_col_count(uint64_t st) { return st ? (int32_t)sqlite3_column_count((sqlite3_stmt *)(uintptr_t)st) : 0; }
int32_t tv_sql_col_type(uint64_t st, int32_t c) { return st ? (int32_t)sqlite3_column_type((sqlite3_stmt *)(uintptr_t)st, (int)c) : SQLITE_NULL; }
int64_t tv_sql_col_i64(uint64_t st, int32_t c) { return st ? sqlite3_column_int64((sqlite3_stmt *)(uintptr_t)st, (int)c) : 0; }
double tv_sql_col_f64(uint64_t st, int32_t c) { return st ? sqlite3_column_double((sqlite3_stmt *)(uintptr_t)st, (int)c) : 0.0; }
int64_t tv_sql_col_bytes(uint64_t st, int32_t c) {
    if (!st) return 0;
    int n = sqlite3_column_bytes((sqlite3_stmt *)(uintptr_t)st, (int)c);
    return n > 0 ? (int64_t)n : 0;
}
int64_t tv_sql_col_copy(uint64_t st, int32_t c, uint8_t *out, size_t cap) {
    if (!st) return -1;
    sqlite3_stmt *s = (sqlite3_stmt *)(uintptr_t)st;
    const void *p = (sqlite3_column_type(s, (int)c) == SQLITE_BLOB) ? sqlite3_column_blob(s, (int)c) : (const void *)sqlite3_column_text(s, (int)c);
    int nb = sqlite3_column_bytes(s, (int)c);
    if (nb < 0 || (size_t)nb > cap) return -1;
    if (nb > 0 && p && out) memcpy(out, p, (size_t)nb);
    return (int64_t)nb;
}
int32_t tv_sql_col_name(uint64_t st, int32_t c, uint8_t *out, size_t cap) {
    if (!st) return -1;
    const char *nm = sqlite3_column_name((sqlite3_stmt *)(uintptr_t)st, (int)c);
    size_t n = nm ? strlen(nm) : 0;
    if (!nm || n > cap) return -1;
    if (n > 0 && out) memcpy(out, nm, n);
    return (int32_t)n;
}
int32_t tv_sql_in_tx(uint64_t db) {
    return db ? (sqlite3_get_autocommit((sqlite3 *)(uintptr_t)db) == 0 ? 1 : 0) : 0;
}
int32_t tv_sql_wal_checkpoint_truncate(uint64_t db) {
    if (!db) return -1;
    int log_f = 0, chk_f = 0;
    int rc = sqlite3_wal_checkpoint_v2((sqlite3 *)(uintptr_t)db, NULL, SQLITE_CHECKPOINT_TRUNCATE, &log_f, &chk_f);
    return (rc == SQLITE_OK && (log_f < 0 || chk_f >= log_f)) ? 0 : -1;
}

static void unlink_aux(const char *dst_path) {
    size_t dl = strlen(dst_path);
    char *aux = malloc(dl + 5);
    if (!aux) return;
    memcpy(aux, dst_path, dl);
    memcpy(aux + dl, "-wal", 5); (void)unlink(aux);
    memcpy(aux + dl, "-shm", 5); (void)unlink(aux);
    free(aux);
}

static int backup_to_file(sqlite3 *src, const char *dst_path) {
    int fd = open(dst_path, O_RDWR | O_CREAT | O_EXCL | O_NOFOLLOW | O_CLOEXEC, (mode_t)0600);
    if (fd < 0) return -1;
    sqlite3 *dst = NULL;
    if (fchmod(fd, (mode_t)0600) != 0 || sqlite3_open_v2(dst_path, &dst, SQLITE_OPEN_READWRITE, NULL) != SQLITE_OK || !dst) {
        if (dst) sqlite3_close(dst);
        close(fd); unlink(dst_path); unlink_aux(dst_path); return -1;
    }
    sqlite3_backup *bk = sqlite3_backup_init(dst, "main", src, "main");
    int ok = bk && sqlite3_backup_step(bk, -1) == SQLITE_DONE;
    if (bk && sqlite3_backup_finish(bk) != SQLITE_OK) ok = 0;
    if (ok && exec_c(dst, "PRAGMA journal_mode=DELETE;") != SQLITE_OK) ok = 0;
    if (sqlite3_close(dst) != SQLITE_OK) ok = 0;
    unlink_aux(dst_path);
    if (fsync(fd) != 0) ok = 0;
    if (close(fd) != 0) ok = 0;
    if (!ok) { unlink(dst_path); return -1; }
    return 0;
}

int32_t tv_sql_backup_file(uint64_t db, const uint8_t *dst, size_t n) {
    char *cd = NULL;
    if (!db || dup_cstr(dst, n, &cd) != 0) return -1;
    int rc = backup_to_file((sqlite3 *)(uintptr_t)db, cd);
    free(cd); return rc;
}

int32_t tv_sql_snapshot_ro(const uint8_t *src, size_t sn, const uint8_t *dst, size_t dn) {
    char *cs = NULL, *cd = NULL, *uri = NULL;
    if (dup_cstr(src, sn, &cs) != 0) return -1;
    if (dup_cstr(dst, dn, &cd) != 0) { free(cs); return -1; }
    int rc = -1;
    if (build_ro_uri(cs, &uri) == 0) {
        sqlite3 *sdb = NULL;
        if (sqlite3_open_v2(uri, &sdb, SQLITE_OPEN_READONLY | SQLITE_OPEN_URI, NULL) == SQLITE_OK && sdb) {
            (void)sqlite3_db_config(sdb, SQLITE_DBCONFIG_DEFENSIVE, 1, (int *)NULL);
            (void)exec_c(sdb, "PRAGMA trusted_schema=OFF;PRAGMA busy_timeout=5000;");
            rc = backup_to_file(sdb, cd);
            sqlite3_close(sdb);
        }
        free(uri);
    }
    free(cs); free(cd); return rc;
}
