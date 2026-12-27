#ifndef _GNU_SOURCE
#define _GNU_SOURCE
#endif
#include "tv_abi.h"
#include <errno.h>
#include <fcntl.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>
#include <zstd.h>

int64_t tv_zstd_compress_buf(const uint8_t *s, size_t sn, uint8_t *out, size_t cap) {
    if (!out || cap == 0) return -1;
    size_t r = ZSTD_compress(out, cap, sn ? (const void *)s : "", sn, 3);
    return ZSTD_isError(r) ? -1 : (int64_t)r;
}

int64_t tv_zstd_decompress_buf(const uint8_t *s, size_t sn, size_t max_out, uint8_t *out, size_t cap) {
    if (!s || sn == 0 || !out) return -1;
    size_t lim = cap < max_out ? cap : max_out;
    ZSTD_DStream *ds = ZSTD_createDStream();
    if (!ds || ZSTD_isError(ZSTD_initDStream(ds))) { if (ds) ZSTD_freeDStream(ds); return -1; }
    ZSTD_inBuffer in = { s, sn, 0 };
    ZSTD_outBuffer ob = { out, lim, 0 };
    int64_t res = -1;
    for (;;) {
        size_t pi = in.pos, po = ob.pos;
        size_t r = ZSTD_decompressStream(ds, &ob, &in);
        if (ZSTD_isError(r)) { res = -1; break; }
        if (ob.pos == lim && (r != 0 || in.pos < in.size)) { res = -2; break; }
        if (in.pos == in.size) { res = (r == 0) ? (int64_t)ob.pos : -1; break; }
        if (in.pos == pi && ob.pos == po) { res = -1; break; }
    }
    ZSTD_freeDStream(ds);
    return res;
}

static int write_all(int fd, const uint8_t *b, size_t n) {
    for (size_t off = 0; off < n;) {
        ssize_t w = write(fd, b + off, n - off);
        if (w < 0) { if (errno == EINTR) continue; return -1; }
        off += (size_t)w;
    }
    return 0;
}

int64_t tv_zstd_decompress_file(const uint8_t *s, size_t sn, const uint8_t *d, size_t dn, size_t max_out) {
    if (!sn || !dn || sn >= 4096 || dn >= 4096 || memchr(s, 0, sn) || memchr(d, 0, dn)) return -1;
    char sp[4096], dp[4096];
    memcpy(sp, s, sn); sp[sn] = '\0'; memcpy(dp, d, dn); dp[dn] = '\0';
    int ifd = open(sp, O_RDONLY | O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC);
    struct stat st;
    if (ifd < 0) return -1;
    if (fstat(ifd, &st) != 0 || !S_ISREG(st.st_mode)) { close(ifd); return -1; }
    int ofd = open(dp, O_WRONLY | O_CREAT | O_EXCL | O_NOFOLLOW | O_CLOEXEC, (mode_t)0600);
    if (ofd < 0) { close(ifd); return -1; }
    ZSTD_DStream *ds = ZSTD_createDStream();
    if (fchmod(ofd, (mode_t)0600) != 0 || !ds || ZSTD_isError(ZSTD_initDStream(ds))) {
        if (ds) ZSTD_freeDStream(ds);
        close(ifd); close(ofd); unlink(dp); return -1;
    }
    uint8_t ib[16384], ob_buf[65536];
    size_t tot_out = 0, tot_in = 0, last_r = 1;
    int64_t res = -1;
    for (;;) {
        ssize_t n = read(ifd, ib, sizeof ib);
        if (n < 0) { if (errno == EINTR) continue; res = -1; break; }
        if (n == 0) { res = (tot_in > 0 && last_r == 0) ? (int64_t)tot_out : -1; break; }
        tot_in += (size_t)n;
        ZSTD_inBuffer in = { ib, (size_t)n, 0 };
        while (in.pos < in.size) {
            ZSTD_outBuffer ob = { ob_buf, sizeof ob_buf, 0 };
            size_t r = ZSTD_decompressStream(ds, &ob, &in);
            if (ZSTD_isError(r)) { res = -1; goto done; }
            last_r = r;
            if (ob.pos > max_out - tot_out) { res = -2; goto done; }
            if (ob.pos > 0 && write_all(ofd, ob_buf, ob.pos) != 0) { res = -1; goto done; }
            tot_out += ob.pos;
        }
    }
done:
    ZSTD_freeDStream(ds); close(ifd);
    if (res >= 0 && (fsync(ofd) != 0 || close(ofd) != 0)) { unlink(dp); return -1; }
    if (res < 0) { close(ofd); unlink(dp); }
    return res;
}
