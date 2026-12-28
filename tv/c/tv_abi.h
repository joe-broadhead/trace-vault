#ifndef TV_ABI_H
#define TV_ABI_H
#include <stddef.h>
#include <stdint.h>

/* tv_sqlite.c */
int32_t tv_sql_open(const uint8_t *p, size_t n, int32_t ro, int32_t cache_kib, int64_t mmap_b, int32_t busy_ms, uint64_t *out);
int32_t tv_sql_close(uint64_t db);
int32_t tv_sql_exec(uint64_t db, const uint8_t *s, size_t n);
int64_t tv_sql_errmsg(uint64_t db, uint8_t *out, size_t cap);
int64_t tv_sql_changes(uint64_t db);
int32_t tv_sql_prepare(uint64_t db, const uint8_t *s, size_t n, uint64_t *out);
int32_t tv_sql_finalize(uint64_t st);
int32_t tv_sql_reset(uint64_t st);
int32_t tv_sql_bind_null(uint64_t st, int32_t idx);
int32_t tv_sql_bind_i64(uint64_t st, int32_t idx, int64_t v);
int32_t tv_sql_bind_f64(uint64_t st, int32_t idx, double v);
int32_t tv_sql_bind_text(uint64_t st, int32_t idx, const uint8_t *p, size_t n);
int32_t tv_sql_bind_blob(uint64_t st, int32_t idx, const uint8_t *p, size_t n);
int32_t tv_sql_step(uint64_t st);
int32_t tv_sql_col_count(uint64_t st);
int32_t tv_sql_col_type(uint64_t st, int32_t c);
int64_t tv_sql_col_i64(uint64_t st, int32_t c);
double tv_sql_col_f64(uint64_t st, int32_t c);
int64_t tv_sql_col_bytes(uint64_t st, int32_t c);
int64_t tv_sql_col_copy(uint64_t st, int32_t c, uint8_t *out, size_t cap);
int32_t tv_sql_col_name(uint64_t st, int32_t c, uint8_t *out, size_t cap);
int32_t tv_sql_in_tx(uint64_t db);
int32_t tv_sql_wal_checkpoint_truncate(uint64_t db);
int32_t tv_sql_backup_file(uint64_t db, const uint8_t *dst, size_t n);
int32_t tv_sql_snapshot_ro(const uint8_t *src, size_t sn, const uint8_t *dst, size_t dn);

/* tv_crypto.c */
uint64_t tv_sha_new(void);
int32_t tv_sha_update(uint64_t h, const uint8_t *d, size_t n);
int32_t tv_sha_final(uint64_t h, uint8_t *out, size_t cap);
void tv_sha_free(uint64_t h);
int32_t tv_sha256_once(const uint8_t *d, size_t n, uint8_t *out, size_t cap);
int32_t tv_sha256_file(const uint8_t *p, size_t n, uint8_t *out, size_t cap);
int32_t tv_crypto_random(uint8_t *out, size_t n);
void tv_crypto_cleanse(uint8_t *buf, size_t n);
int32_t tv_crypto_memcmp(const uint8_t *a, size_t an, const uint8_t *b, size_t bn);
int64_t tv_aead_encrypt_tv02(const uint8_t *k, size_t kn, const uint8_t *aad, size_t an, const uint8_t *pt, size_t pn, uint8_t *out, size_t cap);
int64_t tv_aead_decrypt_tv02(const uint8_t *k, size_t kn, const uint8_t *aad, size_t an, const uint8_t *ct, size_t cn, uint8_t *out, size_t cap);

/* tv_zstd.c */
int64_t tv_zstd_compress_buf(const uint8_t *s, size_t sn, uint8_t *out, size_t cap);
int64_t tv_zstd_decompress_buf(const uint8_t *s, size_t sn, size_t max_out, uint8_t *out, size_t cap);
int64_t tv_zstd_decompress_file(const uint8_t *s, size_t sn, const uint8_t *d, size_t dn, size_t max_out);

/* tv_posix.c */
int32_t tv_px_mkdir_0700(const uint8_t *p, size_t n);
int32_t tv_px_lstat(const uint8_t *p, size_t n, int64_t *m, size_t mn);
int32_t tv_px_fstat_fd(int32_t fd, int64_t *m, size_t mn);
int64_t tv_px_realpath(const uint8_t *p, size_t n, uint8_t *out, size_t cap);
int64_t tv_px_read_file_nofollow(const uint8_t *p, size_t n, size_t max_b, int32_t owner_only, uint8_t *out, size_t cap);
int32_t tv_px_write_atomic_0600(const uint8_t *p, size_t n, const uint8_t *d, size_t dn, int32_t excl);
int32_t tv_px_atomic_open_0600(const uint8_t *p, size_t n, int32_t *out_fds, size_t fds_n, uint8_t *tmp_out, size_t tmp_cap);
int32_t tv_px_write_fd(int32_t fd, const uint8_t *d, size_t n);
int32_t tv_px_atomic_commit_0600(int32_t fd, int32_t dfd, const uint8_t *p, size_t n, const uint8_t *tmp, size_t tn);
void tv_px_atomic_abort(int32_t fd, int32_t dfd, const uint8_t *tmp, size_t tn);
int64_t tv_px_openat_read(const uint8_t *dir, size_t dn, const uint8_t *rel, size_t rn, size_t max_b, uint8_t *out, size_t cap);
int32_t tv_px_openat_write_0600(const uint8_t *dir, size_t dn, const uint8_t *rel, size_t rn, const uint8_t *d, size_t len, int32_t excl);
int32_t tv_px_openat_unlink(const uint8_t *dir, size_t dn, const uint8_t *rel, size_t rn);
int32_t tv_px_open_ro_nofollow(const uint8_t *p, size_t n);
int64_t tv_px_pread(int32_t fd, int64_t off, uint8_t *out, size_t cap);
void tv_px_close_fd(int32_t fd);
int32_t tv_px_unlink(const uint8_t *p, size_t n);
int32_t tv_px_rmdir(const uint8_t *p, size_t n);
int32_t tv_px_rename(const uint8_t *s, size_t sn, const uint8_t *d, size_t dn);
int64_t tv_px_listdir(const uint8_t *p, size_t n, uint8_t *out, size_t cap);
int32_t tv_px_flock_open(const uint8_t *p, size_t n, int32_t excl);
void tv_px_flock_close(int32_t fd);
uint32_t tv_px_getuid(void);
int64_t tv_px_hostname(uint8_t *out, size_t cap);
int64_t tv_px_username(uint8_t *out, size_t cap);
int64_t tv_px_now_unix_ms(void);
int32_t tv_px_install_stop_signals(void);
int32_t tv_px_stop_requested(void);
int32_t tv_px_sleep_ms(int64_t ms);
#endif
