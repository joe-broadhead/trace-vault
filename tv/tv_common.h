#ifndef TV_COMMON_H
#define TV_COMMON_H

#ifndef _GNU_SOURCE
#define _GNU_SOURCE
#endif

#include <stdint.h>
#include <stddef.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sqlite3.h>

#define TV_VERSION "1.0.0"
#define TV_SCHEMA_VERSION 5
#define TV_ADAPTER_API_VERSION "0.1.0"
#define TV_DERIVATION_VERSION "1"
#define TV_INLINE_THRESHOLD 65536u
#define TV_MAX_RECORD_BYTES (16u * 1024u * 1024u)
#define TV_DEFAULT_BATCH_SIZE 64
#define TV_MAX_SQLITE_BATCHES 10000

/* Dynamic growable byte buffer */
typedef struct TvBuf {
    char *data;
    size_t len;
    size_t cap;
} TvBuf;

void tv_buf_init(TvBuf *b);
void tv_buf_free(TvBuf *b);
void tv_buf_clear(TvBuf *b);
int tv_buf_reserve(TvBuf *b, size_t extra);
int tv_buf_put(TvBuf *b, const char *s, size_t n);
int tv_buf_puts(TvBuf *b, const char *s);
int tv_buf_putc(TvBuf *b, char c);
int tv_buf_put_i64(TvBuf *b, int64_t v);
int tv_buf_put_u64(TvBuf *b, uint64_t v);
int tv_buf_put_f64(TvBuf *b, double v);
int tv_buf_json_str(TvBuf *b, const char *s, size_t n);
int tv_buf_json_cstr(TvBuf *b, const char *s);

#ifdef __APPLE__
#include <CommonCrypto/CommonDigest.h>
#endif

/* Streaming SHA-256 */
typedef struct TvSha256 {
#ifdef __APPLE__
    CC_SHA256_CTX cc;
#else
    uint32_t h[8];
    uint64_t bits;
    unsigned char buf[64];
    size_t buflen;
#endif
} TvSha256;

void tv_sha_init(TvSha256 *ctx);
void tv_sha_update(TvSha256 *ctx, const void *data, size_t len);
void tv_sha_final(TvSha256 *ctx, unsigned char out[32]);
void tv_sha_final_hex(TvSha256 *ctx, char out[65]);
void tv_sha256_hex(const void *data, size_t len, char out[65]);
int tv_sha256_file_hex(const char *path, char out[65]);

/* Deterministic ID: {kind}_{sha256(canonical({"kind":kind,"parts":[...]}))[..32]} */
void tv_id_from_parts(const char *kind, const char *const *parts, size_t nparts, char out[96]);
void tv_hex_encode(const unsigned char *in, size_t len, char *out);
int tv_hex_decode(const char *hex, size_t len, unsigned char *out, size_t cap, size_t *out_len);
void tv_b64_encode(const unsigned char *in, size_t len, TvBuf *out);
int tv_b64_decode(const char *in, size_t len, unsigned char **out, size_t *out_len);

/* Randomness, UUID v4, timestamps */
int tv_random_bytes(unsigned char *out, size_t len);
void tv_uuid_v4(char out[37]);
void tv_now_rfc3339_ms(char out[32]);
void tv_unix_ms_to_rfc3339(int64_t ms, char out[32]);
void tv_unix_sec_to_rfc3339(int64_t sec, char out[32]);
int64_t tv_parse_rfc3339_ms(const char *s, int *ok);
int64_t tv_mono_ns(void);

/* AES-256-GCM ("TV01" || nonce[12] || ct || tag[16]) */
int tv_aead_encrypt(const unsigned char key[32], const unsigned char nonce[12],
                    const unsigned char *pt, size_t pt_len, TvBuf *out);
int tv_aead_decrypt(const unsigned char key[32], const unsigned char *in, size_t in_len,
                    TvBuf *out);
int tv_load_master_key(const char *vault_dir, unsigned char key[32], int *has_key);

/* Optional lazy dlopened libzstd */
int tv_zstd_compress(const unsigned char *src, size_t src_len, TvBuf *out);
int tv_zstd_decompress_stream_file(const char *zst_path, const char *out_path, size_t *out_bytes);
int tv_zstd_decompress_buf(const unsigned char *src, size_t src_len, TvBuf *out);

/* Filesystem & OS helpers */
int tv_mkdir_p(const char *path, int mode);
int tv_chmod_owner_file(const char *path);
int tv_chmod_owner_dir(const char *path);
int tv_file_exists(const char *path);
int tv_is_dir(const char *path);
int tv_is_hostile_path(const char *path);
int tv_flock_open(const char *path, int exclusive);
void tv_flock_close(int fd);
int tv_read_file(const char *path, TvBuf *out, size_t max_bytes);
int tv_write_file_owner(const char *path, const char *data, size_t len);
int tv_atomic_write_owner(const char *path, const char *data, size_t len);
int tv_file_fingerprint(const char *path, char out[256], int64_t *size_out, int64_t *mtime_ms_out);
int tv_sqlite_file_uri(const char *path, char *out, size_t cap);
void tv_portable_path(const char *path, char *out, size_t cap);
int tv_copy_file_stream(const char *src, const char *dst, char sha_out[65]);
void tv_home_dir(char *out, size_t cap);
void tv_hostname_str(char *out, size_t cap);
void tv_username_str(char *out, size_t cap);
void tv_default_vault_dir(const char *flag_vault, char *out, size_t cap);

/* Minimal JSON DOM & canonicalizer & redactor (tv_json.c) */
typedef enum TvJsonKind {
    TV_JNULL = 0,
    TV_JBOOL,
    TV_JNUM,
    TV_JSTR,
    TV_JARR,
    TV_JOBJ
} TvJsonKind;

typedef struct TvJson TvJson;
typedef struct TvJsonKV {
    char *key;
    TvJson *val;
} TvJsonKV;

struct TvJson {
    TvJsonKind kind;
    int bool_val;
    char *num_raw; /* exact raw representation */
    char *str_val;
    size_t str_len;
    TvJson **items;
    size_t len;
    size_t cap;
    TvJsonKV *kvs;
};

TvJson *tv_json_parse(const char *s, size_t len);
void tv_json_free(TvJson *j);
TvJson *tv_json_get(const TvJson *obj, const char *key);
const char *tv_json_str(const TvJson *j);
const char *tv_json_get_str(const TvJson *obj, const char *key);
int64_t tv_json_i64(const TvJson *j, int *ok);
int64_t tv_json_get_i64(const TvJson *obj, const char *key, int *ok);
double tv_json_f64(const TvJson *j, int *ok);
double tv_json_get_f64(const TvJson *obj, const char *key, int *ok);
int tv_json_get_bool(const TvJson *obj, const char *key, int def);
int tv_json_write_canonical(const TvJson *j, TvBuf *out);
int tv_canonicalize_json_str(const char *s, size_t len, TvBuf *out);
void tv_json_extract_text(const TvJson *j, TvBuf *out);
void tv_redact_text(const char *in, size_t len, int strict, size_t max_bytes, TvBuf *out);
int tv_parse_handoff_marker(const char *text, size_t len, char pack_id[64], char origin[96], char logical[128]);
int tv_is_secret_json_key(const char *key, size_t klen);

/* Adapter model (tv_adapters.c) */
typedef struct TvEmission {
    char kind[24];          /* "session", "event", "edge", "tool" */
    char id[96];
    char session_id[96];
    char native_session_id[160];
    char parent_session_id[160];
    char event_type[48];    /* user_message, assistant_message, tool_call, tool_result, ... */
    char native_type[64];
    char occurred_at[40];
    char started_at[40];
    char ended_at[40];
    char parent_event_id[96];
    char from_id[96];
    char to_id[96];
    char edge_type[48];
    char call_event_id[96];
    char result_event_id[96];
    char tool_name[128];
    char status[32];
    int64_t sequence;
    int has_sequence;
    char *metadata_json;
    char *payload_json;
    char *evidence_json;
    char content_hash[65];
} TvEmission;

typedef struct TvRawRec {
    char id[96];
    char installation_id[96];
    char source_id[96];
    char coordinate[192];
    char content_hash[65];
    char native_type[64];
    char parse_state[24];   /* complete, partial, unknown, excluded, quarantined, failed */
    char parse_reason[160];
    char snapshot_id[96];
    char native_id[160];
    char schema_fp[96];
    char parser_version[24];
    char observed_at[40];
    char *raw_bytes;
    size_t raw_len;
    char *native_json;
    TvEmission *ems;
    size_t em_len;
    size_t em_cap;
} TvRawRec;

void tv_raw_free(TvRawRec *r);
void tv_raw_add_em(TvRawRec *r, const TvEmission *em);

const char *tv_canonical_provider(const char *name);
int tv_provider_is_enrollable(const char *name);
int tv_parse_jsonl_line(const char *provider, const char *install_id, const char *source_id,
                        int64_t generation, int64_t byte_start, const char *line, size_t line_len,
                        const char *run_id, const char *observed_at,
                        char *ctx_session, size_t ctx_sz, TvRawRec *out);
int tv_ingest_sqlite_provider(const char *provider, const char *snap_path,
                              const char *install_id, const char *source_id,
                              int64_t generation, const char *cursor_before,
                              const char *run_id, const char *observed_at,
                              sqlite3 *vault_db, const char *vault_dir,
                              const unsigned char *key, int has_key,
                              char *cursor_after, size_t cursor_sz,
                              int64_t *n_raw, int64_t *n_em, int64_t *n_quar, int64_t *n_unk,
                              int64_t *n_skip, int64_t *n_err, int *settled_out);
int tv_cmd_adapters(int as_json, TvBuf *out);
int tv_cmd_conformance(const char *fixtures_dir, int as_json, TvBuf *out);

/* Store operations (tv_store.c) */
typedef struct TvVault {
    sqlite3 *db;
    char vault_dir[1024];
    char db_path[1100];
    int lock_fd;
    unsigned char key[32];
    int has_key;
    int encrypted;
} TvVault;

int tv_vault_init(const char *vault_dir, TvBuf *out, int as_json);
int tv_vault_open(const char *vault_dir, int read_only, TvVault *v, TvBuf *err);
void tv_vault_close(TvVault *v);
int tv_vault_store_blob(TvVault *v, const char *hash_hex, const char *data, size_t len, int allow_zstd);
int tv_vault_commit_raw_batch(TvVault *v, const char *run_id, const char *source_id,
                              const char *cursor_before, const char *cursor_after,
                              int64_t batch_index, TvRawRec *recs, size_t nrecs,
                              int64_t *n_inserted, int64_t *n_quar, int64_t *n_unk, int64_t *n_tomb);
int tv_vault_rebuild_derived(TvVault *v, int dry_run, int as_json, TvBuf *out);
int tv_cmd_config(const char *vault_dir, const char *get_k, const char *set_k, const char *val, int as_json, TvBuf *out);
int tv_cmd_status(const char *vault_dir, int as_json, TvBuf *out);
int tv_cmd_doctor(const char *vault_dir, int as_json, TvBuf *out);
int tv_cmd_verify(const char *vault_dir, int as_json, TvBuf *out);
int tv_cmd_search(const char *vault_dir, const char *query, int limit, int as_json, int ndjson, TvBuf *out);
int tv_cmd_sessions(const char *vault_dir, int limit, int as_json, int ndjson, TvBuf *out);
int tv_cmd_session(const char *vault_dir, const char *id, int as_json, TvBuf *out);
int tv_cmd_lineage(const char *vault_dir, const char *sid, int as_json, TvBuf *out);
int tv_cmd_repositories(const char *vault_dir, int limit, int as_json, TvBuf *out);
int tv_cmd_files(const char *vault_dir, int limit, int as_json, TvBuf *out);
int tv_cmd_usage(const char *vault_dir, int as_json, TvBuf *out);
int tv_cmd_context_pack(const char *vault_dir, const char *const *sessions, size_t nsess,
                        const char *const *native_sessions, size_t nnat,
                        const char *logical_session, int budget_tokens, int max_pack_bytes,
                        const char *redaction, int include_tool_output, int include_file_effects,
                        const char *format, const char *out_path, int refresh,
                        const char *const *refresh_roots, size_t nref_roots, TvBuf *out);
int tv_cmd_export(const char *vault_dir, const char *out_path, int include_raw, int ndjson_events, int as_json, TvBuf *out);
int tv_cmd_backup(const char *vault_dir, const char *out_path, int as_json, TvBuf *out);
int tv_cmd_restore(const char *from_path, const char *to_dir, int as_json, TvBuf *out);
int tv_cmd_gc(const char *vault_dir, int dry_run, int as_json, TvBuf *out);
int tv_cmd_retention(const char *vault_dir, int64_t older_days, int dry_run, int as_json, TvBuf *out);
int tv_cmd_support_bundle(const char *vault_dir, const char *out_path, int as_json, TvBuf *out);
int tv_cmd_encrypt_key(const char *vault_dir, int as_json, TvBuf *out);
int tv_cmd_delete(const char *vault_dir, const char *raw_id, const char *source_id,
                  int64_t expires_days, int has_expires, int dry_run, int as_json, TvBuf *out);
int tv_cmd_tombstones(const char *vault_dir, int purge_expired, int as_json, TvBuf *out);

/* Ingest & Enroll (tv_ingest.c) */
int tv_cmd_discover(const char *vault_dir, const char *const *roots, size_t nroots,
                    const char *const *providers, size_t nprovs, int as_json, TvBuf *out);
int tv_cmd_ingest(const char *vault_dir, const char *const *roots, size_t nroots,
                  const char *const *providers, size_t nprovs, int batch_size,
                  int fail_fast, int force_rescan, int do_rebuild, int record_roots,
                  int as_json, TvBuf *out);
int tv_cmd_sync(const char *vault_dir, const char *const *roots, size_t nroots,
                const char *const *providers, size_t nprovs, int batch_size,
                int enrolled, int as_json, TvBuf *out);
int tv_cmd_watch(const char *vault_dir, const char *const *roots, size_t nroots,
                 const char *const *providers, size_t nprovs, int interval_secs,
                 int once, int batch_size, int as_json, TvBuf *out);
int tv_cmd_enroll(const char *vault_dir, int commit, int dry_run, int include_bots,
                  const char *const *providers, size_t nprovs,
                  const char *const *roots, size_t nroots,
                  const char *const *excludes, size_t nexcl,
                  int interval_secs, const char *const *prov_intervals, size_t npi,
                  int no_supervisor, int as_json, TvBuf *out);
int tv_cmd_enrollment(const char *vault_dir, int as_json, TvBuf *out);
int tv_cmd_unenroll(const char *vault_dir, int as_json, TvBuf *out);

/* CLI entry dispatch helper exposed to Blood */
int tv_cli_exec(const char *argv_nl, size_t argv_len, char *out, size_t cap, size_t *out_len, int *is_err_out);

#endif
