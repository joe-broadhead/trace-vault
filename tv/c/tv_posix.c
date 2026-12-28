#ifndef _GNU_SOURCE
#define _GNU_SOURCE
#endif
#include "tv_abi.h"
#include <dirent.h>
#include <errno.h>
#include <fcntl.h>
#include <pwd.h>
#include <signal.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <sys/file.h>
#include <sys/stat.h>
#include <time.h>
#include <unistd.h>
#if defined(__linux__)
#include <sys/random.h>
#endif

static volatile sig_atomic_t g_stop = 0;
static void on_stop(int sig) { (void)sig; g_stop = 1; }

static int dup_p(const uint8_t *p, size_t n, char *b, size_t cap) {
    if (!n || n >= cap || memchr(p, 0, n)) return -1;
    memcpy(b, p, n); b[n] = '\0'; return 0;
}

static int rand_u64(uint64_t *out) {
#if defined(__APPLE__)
    arc4random_buf(out, sizeof *out); return 0;
#else
    if (getrandom(out, sizeof *out, 0) == (ssize_t)sizeof *out) return 0;
    int fd = open("/dev/urandom", O_RDONLY | O_CLOEXEC);
    if (fd < 0) return -1;
    ssize_t r = read(fd, out, sizeof *out); close(fd);
    return r == (ssize_t)sizeof *out ? 0 : -1;
#endif
}

static void fill_m(const struct stat *st, int64_t *m) {
    m[0] = (int64_t)st->st_mode; m[1] = (int64_t)st->st_size;
#if defined(__APPLE__)
    m[2] = (int64_t)st->st_mtimespec.tv_sec * 1000LL + (int64_t)(st->st_mtimespec.tv_nsec / 1000000L);
#else
    m[2] = (int64_t)st->st_mtim.tv_sec * 1000LL + (int64_t)(st->st_mtim.tv_nsec / 1000000L);
#endif
    m[3] = (int64_t)st->st_dev; m[4] = (int64_t)st->st_ino; m[5] = (int64_t)st->st_nlink;
}

static int write_all(int fd, const uint8_t *d, size_t n) {
    for (size_t off = 0; off < n;) {
        ssize_t w = write(fd, d + off, n - off);
        if (w < 0) { if (errno == EINTR) continue; return -1; }
        off += (size_t)w;
    }
    return 0;
}

static int write_at_0600(int dfd, const char *leaf, const uint8_t *d, size_t len, int32_t excl) {
    uint64_t rnd = 0; char tmp[64];
    if (rand_u64(&rnd) != 0) return -1;
    snprintf(tmp, sizeof tmp, ".tmp.%016llx", (unsigned long long)rnd);
    int fd = openat(dfd, tmp, O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW | O_CLOEXEC, (mode_t)0600);
    if (fd < 0) return -1;
    int ok = fchmod(fd, (mode_t)0600) == 0 && write_all(fd, d, len) == 0 && fsync(fd) == 0;
    if (close(fd) != 0) ok = 0;
    if (!ok) { unlinkat(dfd, tmp, 0); return -1; }
    int rc = 0;
    if (excl) {
        if (linkat(dfd, tmp, dfd, leaf, 0) != 0) rc = (errno == EEXIST) ? -2 : -1;
        unlinkat(dfd, tmp, 0);
    } else if (renameat(dfd, tmp, dfd, leaf) != 0) { unlinkat(dfd, tmp, 0); rc = -1; }
    if (rc == 0 && fsync(dfd) != 0) rc = -1;
    return rc;
}

static int open_parent(const char *dir, const char *rel, int mk, const char **leaf) {
    if (!rel[0] || rel[0] == '/') return -1;
    int dfd = open(dir, O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC);
    if (dfd < 0) return -1;
    for (const char *p = rel;;) {
        const char *sl = strchr(p, '/');
        if (!sl) {
            if (!p[0] || strcmp(p, ".") == 0 || strcmp(p, "..") == 0) { close(dfd); return -1; }
            *leaf = p; return dfd;
        }
        size_t sn = (size_t)(sl - p);
        if (!sn || sn >= 256 || (sn == 1 && p[0] == '.') || (sn == 2 && p[0] == '.' && p[1] == '.')) { close(dfd); return -1; }
        char seg[256]; memcpy(seg, p, sn); seg[sn] = '\0';
        if (mk && mkdirat(dfd, seg, (mode_t)0700) != 0 && errno != EEXIST) { close(dfd); return -1; }
        int nx = openat(dfd, seg, O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC);
        close(dfd);
        if (nx < 0) return -1;
        dfd = nx; p = sl + 1;
    }
}

static int split_parent_file(const char *full, char *dir, size_t dcap, const char **leaf) {
    const char *sl = strrchr(full, '/');
    if (!sl) { dir[0] = '.'; dir[1] = '\0'; *leaf = full; return 0; }
    if (sl == full) { dir[0] = '/'; dir[1] = '\0'; *leaf = sl + 1; return 0; }
    size_t n = (size_t)(sl - full);
    if (n >= dcap) return -1;
    memcpy(dir, full, n); dir[n] = '\0'; *leaf = sl + 1;
    return 0;
}

static int64_t read_fd_b(int fd, size_t max_b, int32_t owner_only, uint8_t *out, size_t cap) {
    struct stat st;
    if (fstat(fd, &st) != 0 || !S_ISREG(st.st_mode)) return -1;
    if (owner_only && ((st.st_mode & 0077) != 0 || st.st_uid != geteuid())) return -3;
    if (st.st_size < 0 || (uint64_t)st.st_size > (uint64_t)max_b) return -2;
    size_t sz = (size_t)st.st_size;
    if (cap < sz) return (int64_t)sz;
    size_t got = 0;
    while (got < sz) {
        ssize_t n = read(fd, out + got, sz - got);
        if (n < 0) { if (errno == EINTR) continue; return -1; }
        if (n == 0) break;
        got += (size_t)n;
    }
    return (int64_t)got;
}

int32_t tv_px_mkdir_0700(const uint8_t *p, size_t n) {
    char b[4096]; struct stat st;
    if (dup_p(p, n, b, sizeof b) != 0) return -1;
    while (n > 1 && b[n - 1] == '/') b[--n] = '\0';
    for (size_t i = 1; i < n; i++) if (b[i] == '/' && b[i - 1] != '/') {
        b[i] = '\0';
        if (stat(b, &st) != 0) { if (mkdir(b, (mode_t)0700) != 0 && errno != EEXIST) return -1; }
        else if (!S_ISDIR(st.st_mode)) return -1;
        b[i] = '/';
    }
    if (lstat(b, &st) != 0 && (mkdir(b, (mode_t)0700) != 0 && errno != EEXIST)) return -1;
    int dfd = open(b, O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC);
    if (dfd < 0) return -1;
    int ok = fstat(dfd, &st) == 0 && S_ISDIR(st.st_mode) && st.st_uid == geteuid() && fchmod(dfd, (mode_t)0700) == 0;
    close(dfd);
    return ok ? 0 : -1;
}

int32_t tv_px_lstat(const uint8_t *p, size_t n, int64_t *m, size_t mn) {
    char b[4096]; struct stat st;
    if (!m || mn < 6 || dup_p(p, n, b, sizeof b) != 0 || lstat(b, &st) != 0) return -1;
    fill_m(&st, m); return 0;
}
int32_t tv_px_fstat_fd(int32_t fd, int64_t *m, size_t mn) {
    struct stat st;
    if (fd < 0 || !m || mn < 6 || fstat((int)fd, &st) != 0) return -1;
    fill_m(&st, m); return 0;
}
int64_t tv_px_realpath(const uint8_t *p, size_t n, uint8_t *out, size_t cap) {
    char b[4096];
    if (dup_p(p, n, b, sizeof b) != 0) return -1;
    char *rp = realpath(b, NULL);
    if (!rp) return -1;
    size_t l = strlen(rp);
    if (l > cap) { free(rp); return -1; }
    if (l > 0 && out) memcpy(out, rp, l);
    free(rp); return (int64_t)l;
}
int64_t tv_px_read_file_nofollow(const uint8_t *p, size_t n, size_t max_b, int32_t owner_only, uint8_t *out, size_t cap) {
    char b[4096];
    if (dup_p(p, n, b, sizeof b) != 0) return -1;
    int fd = open(b, O_RDONLY | O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC);
    if (fd < 0) return -1;
    int64_t r = read_fd_b(fd, max_b, owner_only, out, cap); close(fd); return r;
}
int32_t tv_px_write_atomic_0600(const uint8_t *p, size_t n, const uint8_t *d, size_t dn, int32_t excl) {
    char b[4096], dir[4096]; const char *leaf = NULL;
    if (dup_p(p, n, b, sizeof b) != 0 || split_parent_file(b, dir, sizeof dir, &leaf) != 0 || !leaf[0]) return -1;
    int dfd = open(dir, O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC);
    if (dfd < 0) return -1;
    int rc = write_at_0600(dfd, leaf, d, dn, excl); close(dfd); return rc;
}
int32_t tv_px_atomic_open_0600(const uint8_t *p, size_t n, int32_t *out_fds, size_t fds_n, uint8_t *tmp_out, size_t tmp_cap) {
    char b[4096], dir[4096], tmp[64]; const char *leaf = NULL; uint64_t rnd = 0;
    if (!out_fds || fds_n < 2 || !tmp_out) return -1;
    out_fds[0] = -1; out_fds[1] = -1;
    if (dup_p(p, n, b, sizeof b) != 0 || split_parent_file(b, dir, sizeof dir, &leaf) != 0 || !leaf[0]) return -1;
    if (rand_u64(&rnd) != 0) return -1;
    int tn = snprintf(tmp, sizeof tmp, ".tmp.%016llx", (unsigned long long)rnd);
    if (tn <= 0 || (size_t)tn >= tmp_cap) return -1;
    int dfd = open(dir, O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC);
    if (dfd < 0) return -1;
    int fd = openat(dfd, tmp, O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW | O_CLOEXEC, (mode_t)0600);
    if (fd < 0) { close(dfd); return -1; }
    if (fchmod(fd, (mode_t)0600) != 0) { close(fd); (void)unlinkat(dfd, tmp, 0); close(dfd); return -1; }
    memcpy(tmp_out, tmp, (size_t)tn);
    out_fds[0] = (int32_t)fd; out_fds[1] = (int32_t)dfd;
    return (int32_t)tn;
}
int32_t tv_px_write_fd(int32_t fd, const uint8_t *d, size_t n) {
    return (fd >= 0 && (n == 0 || write_all((int)fd, d, n) == 0)) ? 0 : -1;
}
int32_t tv_px_atomic_commit_0600(int32_t fd, int32_t dfd, const uint8_t *p, size_t n, const uint8_t *tmp, size_t tn) {
    char b[4096], dir[4096], tb[64]; const char *leaf = NULL;
    if (fd < 0 || dfd < 0) { if (fd >= 0) close(fd); if (dfd >= 0) close(dfd); return -1; }
    if (dup_p(tmp, tn, tb, sizeof tb) != 0) { close(fd); close(dfd); return -1; }
    int ok = dup_p(p, n, b, sizeof b) == 0 && split_parent_file(b, dir, sizeof dir, &leaf) == 0 && leaf[0] && fsync(fd) == 0;
    if (close(fd) != 0) ok = 0;
    if (ok && renameat(dfd, tb, dfd, leaf) != 0) ok = 0;
    if (!ok) (void)unlinkat(dfd, tb, 0);
    else if (fsync(dfd) != 0) ok = 0;
    close(dfd);
    return ok ? 0 : -1;
}
void tv_px_atomic_abort(int32_t fd, int32_t dfd, const uint8_t *tmp, size_t tn) {
    char tb[64];
    if (fd >= 0) close((int)fd);
    if (dfd >= 0) { if (dup_p(tmp, tn, tb, sizeof tb) == 0) (void)unlinkat((int)dfd, tb, 0); close((int)dfd); }
}
int64_t tv_px_openat_read(const uint8_t *dir, size_t dn, const uint8_t *rel, size_t rn, size_t max_b, uint8_t *out, size_t cap) {
    char db[4096], rb[1024]; const char *leaf = NULL;
    if (dup_p(dir, dn, db, sizeof db) != 0 || dup_p(rel, rn, rb, sizeof rb) != 0) return -1;
    int pfd = open_parent(db, rb, 0, &leaf);
    if (pfd < 0) return -1;
    int fd = openat(pfd, leaf, O_RDONLY | O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC); close(pfd);
    if (fd < 0) return -1;
    int64_t r = read_fd_b(fd, max_b, 0, out, cap); close(fd); return r;
}
int32_t tv_px_openat_write_0600(const uint8_t *dir, size_t dn, const uint8_t *rel, size_t rn, const uint8_t *d, size_t len, int32_t excl) {
    char db[4096], rb[1024]; const char *leaf = NULL;
    if (dup_p(dir, dn, db, sizeof db) != 0 || dup_p(rel, rn, rb, sizeof rb) != 0) return -1;
    int pfd = open_parent(db, rb, 1, &leaf);
    if (pfd < 0) return -1;
    int rc = write_at_0600(pfd, leaf, d, len, excl); close(pfd); return rc;
}
int32_t tv_px_openat_unlink(const uint8_t *dir, size_t dn, const uint8_t *rel, size_t rn) {
    char db[4096], rb[1024]; const char *leaf = NULL;
    if (dup_p(dir, dn, db, sizeof db) != 0 || dup_p(rel, rn, rb, sizeof rb) != 0) return -1;
    int pfd = open_parent(db, rb, 0, &leaf);
    if (pfd < 0) return -1;
    int rc = (unlinkat(pfd, leaf, 0) == 0 || errno == ENOENT) ? 0 : -1;
    if (rc == 0) (void)fsync(pfd);
    close(pfd); return rc;
}
int32_t tv_px_open_ro_nofollow(const uint8_t *p, size_t n) {
    char b[4096]; struct stat st;
    if (dup_p(p, n, b, sizeof b) != 0) return -1;
    int fd = open(b, O_RDONLY | O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC);
    if (fd < 0) return -1;
    if (fstat(fd, &st) != 0 || !S_ISREG(st.st_mode)) { close(fd); return -1; }
    return (int32_t)fd;
}
int64_t tv_px_pread(int32_t fd, int64_t off, uint8_t *out, size_t cap) {
    if (fd < 0 || off < 0) return -1;
    for (;;) {
        ssize_t r = pread((int)fd, out, cap, (off_t)off);
        if (r < 0) { if (errno == EINTR) continue; return -1; }
        return (int64_t)r;
    }
}
void tv_px_close_fd(int32_t fd) { if (fd >= 0) close((int)fd); }
int32_t tv_px_unlink(const uint8_t *p, size_t n) {
    char b[4096];
    return dup_p(p, n, b, sizeof b) == 0 && (unlink(b) == 0 || errno == ENOENT) ? 0 : -1;
}
int32_t tv_px_rmdir(const uint8_t *p, size_t n) {
    char b[4096];
    return dup_p(p, n, b, sizeof b) == 0 && (rmdir(b) == 0 || errno == ENOENT) ? 0 : -1;
}
int32_t tv_px_rename(const uint8_t *s, size_t sn, const uint8_t *d, size_t dn) {
    char sb[4096], db[4096], pdir[4096]; const char *leaf = NULL;
    if (dup_p(s, sn, sb, sizeof sb) != 0 || dup_p(d, dn, db, sizeof db) != 0 || rename(sb, db) != 0) return -1;
    if (split_parent_file(db, pdir, sizeof pdir, &leaf) != 0) return -1;
    int dfd = open(pdir, O_RDONLY | O_DIRECTORY | O_NOFOLLOW | O_CLOEXEC);
    if (dfd < 0) return -1;
    int rc = fsync(dfd); close(dfd); return rc == 0 ? 0 : -1;
}
int64_t tv_px_listdir(const uint8_t *p, size_t n, uint8_t *out, size_t cap) {
    char b[4096];
    if (dup_p(p, n, b, sizeof b) != 0) return -1;
    DIR *d = opendir(b);
    if (!d) return -1;
    size_t pos = 0; struct dirent *de;
    while ((de = readdir(d)) != NULL) {
        if (strcmp(de->d_name, ".") == 0 || strcmp(de->d_name, "..") == 0) continue;
        size_t nl = strlen(de->d_name);
        if (pos < cap && nl + 1 <= cap - pos && out) { memcpy(out + pos, de->d_name, nl); out[pos + nl] = 0; }
        pos += nl + 1;
    }
    closedir(d); return (int64_t)pos;
}
int32_t tv_px_flock_open(const uint8_t *p, size_t n, int32_t excl) {
    char b[4096]; struct stat st;
    if (dup_p(p, n, b, sizeof b) != 0) return -1;
    int fd = open(b, O_RDWR | O_CREAT | O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC, (mode_t)0600);
    if (fd < 0) return -1;
    if (fstat(fd, &st) != 0 || !S_ISREG(st.st_mode) || st.st_nlink != 1 || st.st_uid != geteuid()) { close(fd); return -1; }
    if (flock(fd, (excl ? LOCK_EX : LOCK_SH) | LOCK_NB) != 0) {
        int e = errno; close(fd); return (e == EWOULDBLOCK || e == EAGAIN) ? -2 : -1;
    }
    if (fchmod(fd, (mode_t)0600) != 0) { (void)flock(fd, LOCK_UN); close(fd); return -1; }
    return (int32_t)fd;
}
void tv_px_flock_close(int32_t fd) { if (fd >= 0) { (void)flock((int)fd, LOCK_UN); close((int)fd); } }
uint32_t tv_px_getuid(void) { return (uint32_t)getuid(); }
int64_t tv_px_hostname(uint8_t *out, size_t cap) {
    char h[256];
    if (gethostname(h, sizeof h - 1) != 0) return -1;
    h[sizeof h - 1] = '\0'; size_t n = strlen(h); if (n > cap) n = cap;
    if (n && out) memcpy(out, h, n);
    return (int64_t)n;
}
int64_t tv_px_username(uint8_t *out, size_t cap) {
    struct passwd *pw = getpwuid(getuid());
    const char *u = (pw && pw->pw_name) ? pw->pw_name : getenv("USER");
    size_t n = u ? strlen(u) : 0; if (n > cap) n = cap;
    if (n && out) memcpy(out, u, n);
    return (int64_t)n;
}
int64_t tv_px_now_unix_ms(void) {
    struct timespec ts;
    return clock_gettime(CLOCK_REALTIME, &ts) == 0 ? (int64_t)ts.tv_sec * 1000LL + (int64_t)(ts.tv_nsec / 1000000L) : 0;
}
int32_t tv_px_install_stop_signals(void) {
    g_stop = 0;
    struct sigaction sa; memset(&sa, 0, sizeof sa);
    sa.sa_handler = on_stop; sigemptyset(&sa.sa_mask);
    return (sigaction(SIGINT, &sa, NULL) == 0 && sigaction(SIGTERM, &sa, NULL) == 0) ? 0 : -1;
}
int32_t tv_px_stop_requested(void) { return (int32_t)g_stop; }
int32_t tv_px_sleep_ms(int64_t ms) {
    for (int64_t left = ms; left > 0 && !g_stop;) {
        int64_t ch = left > 100 ? 100 : left;
        struct timespec req = { (time_t)(ch / 1000), (long)((ch % 1000) * 1000000L) };
        (void)nanosleep(&req, NULL); left -= ch;
    }
    return g_stop ? 1 : 0;
}
