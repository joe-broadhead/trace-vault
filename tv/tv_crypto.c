#include "tv_common.h"
#include <errno.h>
#include <fcntl.h>
#include <dlfcn.h>
#include <limits.h>
#include <pthread.h>
#include <pwd.h>
#include <sys/stat.h>
#include <sys/file.h>
#include <sys/time.h>
#include <time.h>
#include <unistd.h>
#include <dirent.h>

/* ---- Growable buffer ---- */

void tv_buf_init(TvBuf *b) {
    b->data = 0;
    b->len = 0;
    b->cap = 0;
}

void tv_buf_free(TvBuf *b) {
    if (b->data != 0) free(b->data);
    b->data = 0;
    b->len = 0;
    b->cap = 0;
}

void tv_buf_clear(TvBuf *b) {
    b->len = 0;
    if (b->data != 0) b->data[0] = 0;
}

int tv_buf_reserve(TvBuf *b, size_t extra) {
    size_t need = b->len + extra + 1;
    size_t ncap;
    char *p;
    if (need <= b->cap) return 0;
    ncap = b->cap == 0 ? 256 : b->cap;
    while (ncap < need) ncap = ncap < (1u << 24) ? ncap * 2 : need + 65536;
    p = realloc(b->data, ncap);
    if (p == 0) return -1;
    b->data = p;
    b->cap = ncap;
    return 0;
}

int tv_buf_put(TvBuf *b, const char *s, size_t n) {
    if (n == 0) {
        if (b->cap == 0 && tv_buf_reserve(b, 0) != 0) return -1;
        b->data[b->len] = 0;
        return 0;
    }
    if (tv_buf_reserve(b, n) != 0) return -1;
    memcpy(b->data + b->len, s, n);
    b->len += n;
    b->data[b->len] = 0;
    return 0;
}

int tv_buf_puts(TvBuf *b, const char *s) {
    return tv_buf_put(b, s == 0 ? "" : s, s == 0 ? 0 : strlen(s));
}

int tv_buf_putc(TvBuf *b, char c) {
    return tv_buf_put(b, &c, 1);
}

int tv_buf_put_i64(TvBuf *b, int64_t v) {
    char tmp[32];
    int n = snprintf(tmp, sizeof tmp, "%lld", (long long)v);
    return n > 0 ? tv_buf_put(b, tmp, (size_t)n) : -1;
}

int tv_buf_put_u64(TvBuf *b, uint64_t v) {
    char tmp[32];
    int n = snprintf(tmp, sizeof tmp, "%llu", (unsigned long long)v);
    return n > 0 ? tv_buf_put(b, tmp, (size_t)n) : -1;
}

int tv_buf_put_f64(TvBuf *b, double v) {
    char tmp[64];
    int n = snprintf(tmp, sizeof tmp, "%.10g", v);
    return n > 0 ? tv_buf_put(b, tmp, (size_t)n) : -1;
}

int tv_buf_json_str(TvBuf *b, const char *s, size_t n) {
    static const char hex[] = "0123456789abcdef";
    size_t i;
    if (tv_buf_putc(b, '"') != 0) return -1;
    for (i = 0; i < n; i++) {
        unsigned char c = (unsigned char)s[i];
        if (c == '"' || c == '\\') {
            char pair[2] = { '\\', (char)c };
            if (tv_buf_put(b, pair, 2) != 0) return -1;
        } else if (c == '\n') {
            if (tv_buf_put(b, "\\n", 2) != 0) return -1;
        } else if (c == '\r') {
            if (tv_buf_put(b, "\\r", 2) != 0) return -1;
        } else if (c == '\t') {
            if (tv_buf_put(b, "\\t", 2) != 0) return -1;
        } else if (c == '\b') {
            if (tv_buf_put(b, "\\b", 2) != 0) return -1;
        } else if (c == '\f') {
            if (tv_buf_put(b, "\\f", 2) != 0) return -1;
        } else if (c < 0x20) {
            char u[6] = { '\\', 'u', '0', '0', hex[(c >> 4) & 0xf], hex[c & 0xf] };
            if (tv_buf_put(b, u, 6) != 0) return -1;
        } else {
            if (tv_buf_putc(b, (char)c) != 0) return -1;
        }
    }
    return tv_buf_putc(b, '"');
}

int tv_buf_json_cstr(TvBuf *b, const char *s) {
    return tv_buf_json_str(b, s == 0 ? "" : s, s == 0 ? 0 : strlen(s));
}

/* ---- Hardware-accelerated (macOS CommonCrypto) / portable (Linux) streaming SHA-256 ---- */

#ifndef __APPLE__
static const uint32_t TV_K256[64] = {
    0x428a2f98u,0x71374491u,0xb5c0fbcfu,0xe9b5dba5u,0x3956c25bu,0x59f111f1u,0x923f82a4u,0xab1c5ed5u,
    0xd807aa98u,0x12835b01u,0x243185beu,0x550c7dc3u,0x72be5d74u,0x80deb1feu,0x9bdc06a7u,0xc19bf174u,
    0xe49b69c1u,0xefbe4786u,0x0fc19dc6u,0x240ca1ccu,0x2de92c6fu,0x4a7484aau,0x5cb0a9dcu,0x76f988dau,
    0x983e5152u,0xa831c66du,0xb00327c8u,0xbf597fc7u,0xc6e00bf3u,0xd5a79147u,0x06ca6351u,0x14292967u,
    0x27b70a85u,0x2e1b2138u,0x4d2c6dfcu,0x53380d13u,0x650a7354u,0x766a0abbu,0x81c2c92eu,0x92722c85u,
    0xa2bfe8a1u,0xa81a664bu,0xc24b8b70u,0xc76c51a3u,0xd192e819u,0xd6990624u,0xf40e3585u,0x106aa070u,
    0x19a4c116u,0x1e376c08u,0x2748774cu,0x34b0bcb5u,0x391c0cb3u,0x4ed8aa4au,0x5b9cca4fu,0x682e6ff3u,
    0x748f82eeu,0x78a5636fu,0x84c87814u,0x8cc70208u,0x90befffau,0xa4506cebu,0xbef9a3f7u,0xc67178f2u
};

static void tv_sha_block(uint32_t h[8], const unsigned char blk[64]) {
    uint32_t w[64], a, b, c, d, e, f, g, hh;
    int i;
    for (i = 0; i < 16; i++) {
        w[i] = ((uint32_t)blk[i*4] << 24) | ((uint32_t)blk[i*4+1] << 16) |
               ((uint32_t)blk[i*4+2] << 8) | (uint32_t)blk[i*4+3];
    }
    for (i = 16; i < 64; i++) {
        uint32_t s0 = ((w[i-15] >> 7) | (w[i-15] << 25)) ^ ((w[i-15] >> 18) | (w[i-15] << 14)) ^ (w[i-15] >> 3);
        uint32_t s1 = ((w[i-2] >> 17) | (w[i-2] << 15)) ^ ((w[i-2] >> 19) | (w[i-2] << 13)) ^ (w[i-2] >> 10);
        w[i] = w[i-16] + s0 + w[i-7] + s1;
    }
    a = h[0]; b = h[1]; c = h[2]; d = h[3]; e = h[4]; f = h[5]; g = h[6]; hh = h[7];
    for (i = 0; i < 64; i++) {
        uint32_t S1 = ((e >> 6) | (e << 26)) ^ ((e >> 11) | (e << 21)) ^ ((e >> 25) | (e << 7));
        uint32_t ch = (e & f) ^ ((~e) & g);
        uint32_t t1 = hh + S1 + ch + TV_K256[i] + w[i];
        uint32_t S0 = ((a >> 2) | (a << 30)) ^ ((a >> 13) | (a << 19)) ^ ((a >> 22) | (a << 10));
        uint32_t maj = (a & b) ^ (a & c) ^ (b & c);
        uint32_t t2 = S0 + maj;
        hh = g; g = f; f = e; e = d + t1; d = c; c = b; b = a; a = t1 + t2;
    }
    h[0] += a; h[1] += b; h[2] += c; h[3] += d; h[4] += e; h[5] += f; h[6] += g; h[7] += hh;
}
#endif

void tv_sha_init(TvSha256 *ctx) {
#ifdef __APPLE__
    CC_SHA256_Init(&ctx->cc);
#else
    ctx->h[0] = 0x6a09e667u; ctx->h[1] = 0xbb67ae85u;
    ctx->h[2] = 0x3c6ef372u; ctx->h[3] = 0xa54ff53au;
    ctx->h[4] = 0x510e527fu; ctx->h[5] = 0x9b05688cu;
    ctx->h[6] = 0x1f83d9abu; ctx->h[7] = 0x5be0cd19u;
    ctx->bits = 0;
    ctx->buflen = 0;
#endif
}

void tv_sha_update(TvSha256 *ctx, const void *data, size_t len) {
    if (len == 0 || data == 0) return;
#ifdef __APPLE__
    CC_SHA256_Update(&ctx->cc, data, (CC_LONG)len);
#else
    const unsigned char *p = (const unsigned char *)data;
    ctx->bits += (uint64_t)len * 8u;
    if (ctx->buflen > 0) {
        size_t take = 64 - ctx->buflen;
        if (take > len) take = len;
        memcpy(ctx->buf + ctx->buflen, p, take);
        ctx->buflen += take;
        p += take;
        len -= take;
        if (ctx->buflen == 64) {
            tv_sha_block(ctx->h, ctx->buf);
            ctx->buflen = 0;
        }
    }
    while (len >= 64) {
        tv_sha_block(ctx->h, p);
        p += 64;
        len -= 64;
    }
    if (len > 0) {
        memcpy(ctx->buf, p, len);
        ctx->buflen = len;
    }
#endif
}

void tv_sha_final(TvSha256 *ctx, unsigned char out[32]) {
#ifdef __APPLE__
    CC_SHA256_Final(out, &ctx->cc);
#else
    unsigned char tail[128];
    size_t i, tlen;
    memset(tail, 0, sizeof tail);
    if (ctx->buflen > 0) memcpy(tail, ctx->buf, ctx->buflen);
    tail[ctx->buflen] = 0x80u;
    tlen = (ctx->buflen < 56) ? 64 : 128;
    for (i = 0; i < 8; i++) tail[tlen - 1 - i] = (unsigned char)((ctx->bits >> (i * 8)) & 0xffu);
    tv_sha_block(ctx->h, tail);
    if (tlen == 128) tv_sha_block(ctx->h, tail + 64);
    for (i = 0; i < 8; i++) {
        out[i*4] = (unsigned char)((ctx->h[i] >> 24) & 0xffu);
        out[i*4+1] = (unsigned char)((ctx->h[i] >> 16) & 0xffu);
        out[i*4+2] = (unsigned char)((ctx->h[i] >> 8) & 0xffu);
        out[i*4+3] = (unsigned char)(ctx->h[i] & 0xffu);
    }
#endif
}

void tv_hex_encode(const unsigned char *in, size_t len, char *out) {
    static const char hex[] = "0123456789abcdef";
    size_t i;
    for (i = 0; i < len; i++) {
        out[i*2] = hex[(in[i] >> 4) & 0xf];
        out[i*2+1] = hex[in[i] & 0xf];
    }
    out[len*2] = 0;
}

static int tv_hex_nib(char c) {
    if (c >= '0' && c <= '9') return c - '0';
    if (c >= 'a' && c <= 'f') return c - 'a' + 10;
    if (c >= 'A' && c <= 'F') return c - 'A' + 10;
    return -1;
}

int tv_hex_decode(const char *hex, size_t len, unsigned char *out, size_t cap, size_t *out_len) {
    size_t i;
    if (len % 2 != 0 || len / 2 > cap) return -1;
    for (i = 0; i < len / 2; i++) {
        int hi = tv_hex_nib(hex[i*2]);
        int lo = tv_hex_nib(hex[i*2+1]);
        if (hi < 0 || lo < 0) return -1;
        out[i] = (unsigned char)((hi << 4) | lo);
    }
    if (out_len != 0) *out_len = len / 2;
    return 0;
}

void tv_sha_final_hex(TvSha256 *ctx, char out[65]) {
    unsigned char dig[32];
    tv_sha_final(ctx, dig);
    tv_hex_encode(dig, 32, out);
}

void tv_sha256_hex(const void *data, size_t len, char out[65]) {
    TvSha256 ctx;
    tv_sha_init(&ctx);
    tv_sha_update(&ctx, data, len);
    tv_sha_final_hex(&ctx, out);
}

int tv_sha256_file_hex(const char *path, char out[65]) {
    unsigned char buf[65536];
    TvSha256 ctx;
    FILE *fp = fopen(path, "rb");
    size_t n;
    if (fp == 0) return -1;
    tv_sha_init(&ctx);
    while ((n = fread(buf, 1, sizeof buf, fp)) > 0) {
        tv_sha_update(&ctx, buf, n);
    }
    int err = ferror(fp);
    fclose(fp);
    if (err) return -1;
    tv_sha_final_hex(&ctx, out);
    return 0;
}

/* Stream {"kind":"...","parts":["...",...]} directly into SHA-256 (zero heap alloc on common path!). */
void tv_id_from_parts(const char *kind, const char *const *parts, size_t nparts, char out[96]) {
    char hex[65];
    size_t i;
    size_t need = strlen(kind) + 32;
    for (i = 0; i < nparts; i++) need += (parts[i] ? strlen(parts[i]) * 2 : 0) + 4;
    if (need <= 512) {
        char stack[512];
        size_t o = 0;
        memcpy(stack + o, "{\"kind\":\"", 9); o += 9;
        for (const char *p = kind; *p; p++) {
            if (*p == '"' || *p == '\\') { stack[o++] = '\\'; stack[o++] = *p; }
            else stack[o++] = *p;
        }
        memcpy(stack + o, "\",\"parts\":[", 11); o += 11;
        for (i = 0; i < nparts; i++) {
            if (i > 0) stack[o++] = ',';
            stack[o++] = '"';
            const char *s = parts[i] ? parts[i] : "";
            for (; *s; s++) {
                unsigned char c = (unsigned char)*s;
                if (c == '"' || c == '\\') { stack[o++] = '\\'; stack[o++] = (char)c; }
                else if (c == '\n') { stack[o++] = '\\'; stack[o++] = 'n'; }
                else if (c == '\r') { stack[o++] = '\\'; stack[o++] = 'r'; }
                else if (c == '\t') { stack[o++] = '\\'; stack[o++] = 't'; }
                else if (c < 0x20) {
                    o += (size_t)snprintf(stack + o, sizeof stack - o, "\\u%04x", (unsigned)c);
                } else stack[o++] = (char)c;
            }
            stack[o++] = '"';
        }
        memcpy(stack + o, "]}", 2); o += 2;
        tv_sha256_hex(stack, o, hex);
        snprintf(out, 96, "%s_%.32s", kind, hex);
        return;
    }
    TvBuf b;
    tv_buf_init(&b);
    tv_buf_puts(&b, "{\"kind\":");
    tv_buf_json_cstr(&b, kind);
    tv_buf_puts(&b, ",\"parts\":[");
    for (i = 0; i < nparts; i++) {
        if (i > 0) tv_buf_putc(&b, ',');
        tv_buf_json_cstr(&b, parts[i] == 0 ? "" : parts[i]);
    }
    tv_buf_puts(&b, "]}");
    tv_sha256_hex(b.data, b.len, hex);
    tv_buf_free(&b);
    snprintf(out, 96, "%s_%.32s", kind, hex);
}

/* ---- Base64 ---- */

void tv_b64_encode(const unsigned char *in, size_t len, TvBuf *out) {
    static const char T[] = "ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    size_t i = 0;
    while (i < len) {
        uint32_t a = in[i++];
        uint32_t b = i < len ? in[i++] : 0;
        uint32_t c = i < len ? in[i++] : 0;
        uint32_t t = (a << 16) | (b << 8) | c;
        char q[4];
        q[0] = T[(t >> 18) & 63];
        q[1] = T[(t >> 12) & 63];
        q[2] = (i - 1 > len && len % 3 == 1) ? '=' : T[(t >> 6) & 63];
        q[3] = (i > len && len % 3 != 0) ? '=' : T[t & 63];
        tv_buf_put(out, q, 4);
    }
}

/* ---- Random, UUID v4, Time ---- */

int tv_random_bytes(unsigned char *out, size_t len) {
#ifdef __APPLE__
    arc4random_buf(out, len);
    return 0;
#else
    int fd = open("/dev/urandom", O_RDONLY);
    size_t off = 0;
    if (fd < 0) return -1;
    while (off < len) {
        ssize_t r = read(fd, out + off, len - off);
        if (r <= 0) { close(fd); return -1; }
        off += (size_t)r;
    }
    close(fd);
    return 0;
#endif
}

void tv_uuid_v4(char out[37]) {
    unsigned char r[16];
    tv_random_bytes(r, 16);
    r[6] = (unsigned char)((r[6] & 0x0fu) | 0x40u);
    r[8] = (unsigned char)((r[8] & 0x3fu) | 0x80u);
    snprintf(out, 37,
        "%02x%02x%02x%02x-%02x%02x-%02x%02x-%02x%02x-%02x%02x%02x%02x%02x%02x",
        r[0],r[1],r[2],r[3],r[4],r[5],r[6],r[7],r[8],r[9],r[10],r[11],r[12],r[13],r[14],r[15]);
}

void tv_unix_ms_to_rfc3339(int64_t ms, char out[32]) {
    int64_t sec = ms / 1000;
    int64_t sub = ms % 1000;
    if (sub < 0) { sub += 1000; sec -= 1; }
    time_t t = (time_t)sec;
    struct tm g;
    gmtime_r(&t, &g);
    snprintf(out, 32, "%04d-%02d-%02dT%02d:%02d:%02d.%03lldZ",
             g.tm_year + 1900, g.tm_mon + 1, g.tm_mday,
             g.tm_hour, g.tm_min, g.tm_sec, (long long)sub);
}

void tv_unix_sec_to_rfc3339(int64_t sec, char out[32]) {
    time_t t = (time_t)sec;
    struct tm g;
    gmtime_r(&t, &g);
    snprintf(out, 32, "%04d-%02d-%02dT%02d:%02d:%02dZ",
             g.tm_year + 1900, g.tm_mon + 1, g.tm_mday,
             g.tm_hour, g.tm_min, g.tm_sec);
}

void tv_now_rfc3339_ms(char out[32]) {
    struct timeval tv;
    gettimeofday(&tv, 0);
    int64_t ms = (int64_t)tv.tv_sec * 1000 + (int64_t)(tv.tv_usec / 1000);
    tv_unix_ms_to_rfc3339(ms, out);
}

static int64_t days_from_civil(int y, int m, int d) {
    y -= (m <= 2);
    int64_t era = (y >= 0 ? y : y - 399) / 400;
    int64_t yoe = (int64_t)(y - era * 400);
    int64_t doy = (153 * (m + (m > 2 ? -3 : 9)) + 2) / 5 + d - 1;
    int64_t doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    return era * 146097 + doe - 719468;
}

int64_t tv_parse_rfc3339_ms(const char *s, int *ok) {
    int y, mo, d, h, mi, se;
    int ms = 0;
    if (ok != 0) *ok = 0;
    if (s == 0 || strlen(s) < 19) return 0;
    if (sscanf(s, "%d-%d-%dT%d:%d:%d", &y, &mo, &d, &h, &mi, &se) != 6) return 0;
    const char *p = s + 19;
    if (*p == '.') {
        p++;
        int mult = 100;
        while (*p >= '0' && *p <= '9') {
            if (mult > 0) { ms += (*p - '0') * mult; mult /= 10; }
            p++;
        }
    }
    int64_t tz = 0;
    if (*p == '+' || *p == '-') {
        int sign = (*p == '-') ? -1 : 1;
        int th = 0, tm = 0;
        if (sscanf(p + 1, "%2d:%2d", &th, &tm) >= 1) tz = sign * (th * 3600 + tm * 60);
    }
    int64_t secs = days_from_civil(y, mo, d) * 86400 + h * 3600 + mi * 60 + se - tz;
    if (ok != 0) *ok = 1;
    return secs * 1000 + ms;
}

int64_t tv_mono_ns(void) {
    struct timespec ts;
    if (clock_gettime(CLOCK_MONOTONIC, &ts) != 0) return -1;
    return (int64_t)ts.tv_sec * 1000000000LL + (int64_t)ts.tv_nsec;
}

/* ---- FIPS-197 AES-256 + NIST SP 800-38D GCM (zero external crypto dep) ---- */

static const unsigned char AES_SBOX[256] = {
  0x63,0x7c,0x77,0x7b,0xf2,0x6b,0x6f,0xc5,0x30,0x01,0x67,0x2b,0xfe,0xd7,0xab,0x76,
  0xca,0x82,0xc9,0x7d,0xfa,0x59,0x47,0xf0,0xad,0xd4,0xa2,0xaf,0x9c,0xa4,0x72,0xc0,
  0xb7,0xfd,0x93,0x26,0x36,0x3f,0xf7,0xcc,0x34,0xa5,0xe5,0xf1,0x71,0xd8,0x31,0x15,
  0x04,0xc7,0x23,0xc3,0x18,0x96,0x05,0x9a,0x07,0x12,0x80,0xe2,0xeb,0x27,0xb2,0x75,
  0x09,0x83,0x2c,0x1a,0x1b,0x6e,0x5a,0xa0,0x52,0x3b,0xd6,0xb3,0x29,0xe3,0x2f,0x84,
  0x53,0xd1,0x00,0xed,0x20,0xfc,0xb1,0x5b,0x6a,0xcb,0xbe,0x39,0x4a,0x4c,0x58,0xcf,
  0xd0,0xef,0xaa,0xfb,0x43,0x4d,0x33,0x85,0x45,0xf9,0x02,0x7f,0x50,0x3c,0x9f,0xa8,
  0x51,0xa3,0x40,0x8f,0x92,0x9d,0x38,0xf5,0xbc,0xb6,0xda,0x21,0x10,0xff,0xf3,0xd2,
  0xcd,0x0c,0x13,0xec,0x5f,0x97,0x44,0x17,0xc4,0xa7,0x7e,0x3d,0x64,0x5d,0x19,0x73,
  0x60,0x81,0x4f,0xdc,0x22,0x2a,0x90,0x88,0x46,0xee,0xb8,0x14,0xde,0x5e,0x0b,0xdb,
  0xe0,0x32,0x3a,0x0a,0x49,0x06,0x24,0x5c,0xc2,0xd3,0xac,0x62,0x91,0x95,0xe4,0x79,
  0xe7,0xc8,0x37,0x6d,0x8d,0xd5,0x4e,0xa9,0x6c,0x56,0xf4,0xea,0x65,0x7a,0xae,0x08,
  0xba,0x78,0x25,0x2e,0x1c,0xa6,0xb4,0xc6,0xe8,0xdd,0x74,0x1f,0x4b,0xbd,0x8b,0x8a,
  0x70,0x3e,0xb5,0x66,0x48,0x03,0xf6,0x0e,0x61,0x35,0x57,0xb9,0x86,0xc1,0x1d,0x9e,
  0xe1,0xf8,0x98,0x11,0x69,0xd9,0x8e,0x94,0x9b,0x1e,0x87,0xe9,0xce,0x55,0x28,0xdf,
  0x8c,0xa1,0x89,0x0d,0xbf,0xe6,0x42,0x68,0x41,0x99,0x2d,0x0f,0xb0,0x54,0xbb,0x16
};

static unsigned char aes_xtime(unsigned char x) {
    return (unsigned char)((x << 1) ^ (((x >> 7) & 1) * 0x1b));
}

static void aes256_expand(const unsigned char key[32], unsigned char rk[240]) {
    unsigned char rcon = 1;
    int i;
    memcpy(rk, key, 32);
    for (i = 32; i < 240; i += 4) {
        unsigned char t[4];
        memcpy(t, rk + i - 4, 4);
        if (i % 32 == 0) {
            unsigned char tmp = t[0];
            t[0] = AES_SBOX[t[1]] ^ rcon;
            t[1] = AES_SBOX[t[2]];
            t[2] = AES_SBOX[t[3]];
            t[3] = AES_SBOX[tmp];
            rcon = aes_xtime(rcon);
        } else if (i % 32 == 16) {
            t[0] = AES_SBOX[t[0]];
            t[1] = AES_SBOX[t[1]];
            t[2] = AES_SBOX[t[2]];
            t[3] = AES_SBOX[t[3]];
        }
        rk[i]   = rk[i-32] ^ t[0];
        rk[i+1] = rk[i-31] ^ t[1];
        rk[i+2] = rk[i-30] ^ t[2];
        rk[i+3] = rk[i-29] ^ t[3];
    }
}

static void aes256_enc_block(const unsigned char rk[240], const unsigned char in[16], unsigned char out[16]) {
    unsigned char s[16], t[16];
    int i, r;
    for (i = 0; i < 16; i++) s[i] = in[i] ^ rk[i];
    for (r = 1; r <= 14; r++) {
        for (i = 0; i < 16; i++) t[i] = AES_SBOX[s[i]];
        s[0]=t[0]; s[1]=t[5]; s[2]=t[10]; s[3]=t[15];
        s[4]=t[4]; s[5]=t[9]; s[6]=t[14]; s[7]=t[3];
        s[8]=t[8]; s[9]=t[13]; s[10]=t[2]; s[11]=t[7];
        s[12]=t[12]; s[13]=t[1]; s[14]=t[6]; s[15]=t[11];
        if (r < 14) {
            for (i = 0; i < 16; i += 4) {
                unsigned char a0=s[i], a1=s[i+1], a2=s[i+2], a3=s[i+3];
                unsigned char xr = a0 ^ a1 ^ a2 ^ a3;
                s[i]   ^= xr ^ aes_xtime(a0 ^ a1);
                s[i+1] ^= xr ^ aes_xtime(a1 ^ a2);
                s[i+2] ^= xr ^ aes_xtime(a2 ^ a3);
                s[i+3] ^= xr ^ aes_xtime(a3 ^ a0);
            }
        }
        for (i = 0; i < 16; i++) s[i] ^= rk[r * 16 + i];
    }
    memcpy(out, s, 16);
}

static void ghash_mul(const unsigned char x[16], const unsigned char y[16], unsigned char out[16]) {
    unsigned char z[16], v[16];
    int i, j;
    memset(z, 0, 16);
    memcpy(v, y, 16);
    for (i = 0; i < 16; i++) {
        for (j = 7; j >= 0; j--) {
            if ((x[i] >> j) & 1) {
                int k;
                for (k = 0; k < 16; k++) z[k] ^= v[k];
            }
            unsigned char lsb = v[15] & 1;
            int k;
            for (k = 15; k > 0; k--) v[k] = (unsigned char)((v[k] >> 1) | ((v[k-1] & 1) << 7));
            v[0] >>= 1;
            if (lsb) v[0] ^= 0xe1u;
        }
    }
    memcpy(out, z, 16);
}

static void gcm_inc32(unsigned char ctr[16]) {
    uint32_t v = ((uint32_t)ctr[12] << 24) | ((uint32_t)ctr[13] << 16) | ((uint32_t)ctr[14] << 8) | ctr[15];
    v++;
    ctr[12] = (unsigned char)(v >> 24);
    ctr[13] = (unsigned char)(v >> 16);
    ctr[14] = (unsigned char)(v >> 8);
    ctr[15] = (unsigned char)v;
}

static void gcm_tag(const unsigned char rk[240], const unsigned char h[16], const unsigned char j0[16],
                    const unsigned char *ct, size_t ct_len, unsigned char tag[16]) {
    unsigned char acc[16], blk[16], e0[16];
    size_t off = 0;
    int i;
    memset(acc, 0, 16);
    while (off < ct_len) {
        size_t take = ct_len - off;
        if (take > 16) take = 16;
        memset(blk, 0, 16);
        memcpy(blk, ct + off, take);
        for (i = 0; i < 16; i++) acc[i] ^= blk[i];
        ghash_mul(acc, h, acc);
        off += take;
    }
    memset(blk, 0, 16);
    uint64_t cbits = (uint64_t)ct_len * 8u;
    for (i = 0; i < 8; i++) blk[15 - i] = (unsigned char)((cbits >> (i * 8)) & 0xffu);
    for (i = 0; i < 16; i++) acc[i] ^= blk[i];
    ghash_mul(acc, h, acc);
    aes256_enc_block(rk, j0, e0);
    for (i = 0; i < 16; i++) tag[i] = acc[i] ^ e0[i];
}

int tv_aead_encrypt(const unsigned char key[32], const unsigned char nonce[12],
                    const unsigned char *pt, size_t pt_len, TvBuf *out) {
    unsigned char rk[240], h[16], j0[16], ctr[16], ks[16], tag[16], zero[16];
    size_t off = 0;
    memset(zero, 0, 16);
    aes256_expand(key, rk);
    aes256_enc_block(rk, zero, h);
    memcpy(j0, nonce, 12);
    j0[12] = 0; j0[13] = 0; j0[14] = 0; j0[15] = 1;
    memcpy(ctr, j0, 16);
    if (tv_buf_put(out, "TV01", 4) != 0) return -1;
    if (tv_buf_put(out, (const char *)nonce, 12) != 0) return -1;
    size_t ct_start = out->len;
    if (tv_buf_reserve(out, pt_len + 16) != 0) return -1;
    while (off < pt_len) {
        size_t take = pt_len - off, k;
        if (take > 16) take = 16;
        gcm_inc32(ctr);
        aes256_enc_block(rk, ctr, ks);
        for (k = 0; k < take; k++) out->data[out->len++] = (char)(pt[off + k] ^ ks[k]);
        off += take;
    }
    gcm_tag(rk, h, j0, (const unsigned char *)(out->data + ct_start), pt_len, tag);
    return tv_buf_put(out, (const char *)tag, 16);
}

int tv_aead_decrypt(const unsigned char key[32], const unsigned char *in, size_t in_len,
                    TvBuf *out) {
    unsigned char rk[240], h[16], j0[16], ctr[16], ks[16], tag[16], zero[16], diff = 0;
    size_t ct_len, off = 0;
    int i;
    if (in_len < 32 || memcmp(in, "TV01", 4) != 0) return -1;
    ct_len = in_len - 32;
    memset(zero, 0, 16);
    aes256_expand(key, rk);
    aes256_enc_block(rk, zero, h);
    memcpy(j0, in + 4, 12);
    j0[12] = 0; j0[13] = 0; j0[14] = 0; j0[15] = 1;
    gcm_tag(rk, h, j0, in + 16, ct_len, tag);
    for (i = 0; i < 16; i++) diff |= (unsigned char)(tag[i] ^ in[16 + ct_len + i]);
    if (diff != 0) return -1;
    memcpy(ctr, j0, 16);
    if (tv_buf_reserve(out, ct_len) != 0) return -1;
    while (off < ct_len) {
        size_t take = ct_len - off, k;
        if (take > 16) take = 16;
        gcm_inc32(ctr);
        aes256_enc_block(rk, ctr, ks);
        for (k = 0; k < take; k++) out->data[out->len++] = (char)(in[16 + off + k] ^ ks[k]);
        off += take;
    }
    out->data[out->len] = 0;
    return 0;
}

int tv_load_master_key(const char *vault_dir, unsigned char key[32], int *has_key) {
    const char *env_kf = getenv("TRACE_VAULT_KEY_FILE");
    char path[1200];
    TvBuf raw;
    size_t out_len = 0;
    if (has_key != 0) *has_key = 0;
    if (env_kf != 0 && env_kf[0] != 0) snprintf(path, sizeof path, "%s", env_kf);
    else snprintf(path, sizeof path, "%s/keys/master.key", vault_dir);
    if (!tv_file_exists(path)) return 0;
    tv_buf_init(&raw);
    if (tv_read_file(path, &raw, 4096) != 0) { tv_buf_free(&raw); return -1; }
    while (raw.len > 0 && (raw.data[raw.len-1] == '\n' || raw.data[raw.len-1] == '\r' || raw.data[raw.len-1] == ' ')) raw.len--;
    if (raw.len == 32) {
        memcpy(key, raw.data, 32);
    } else if (raw.len == 64 && tv_hex_decode(raw.data, 64, key, 32, &out_len) == 0 && out_len == 32) {
        /* ok */
    } else {
        tv_buf_free(&raw);
        return -1;
    }
    tv_buf_free(&raw);
    if (has_key != 0) *has_key = 1;
    return 1;
}

/* ---- Lazy dlopened libzstd ---- */

typedef size_t (*zstd_compress_fn)(void *dst, size_t dstCap, const void *src, size_t srcSize, int level);
typedef size_t (*zstd_bound_fn)(size_t srcSize);
typedef unsigned (*zstd_iserr_fn)(size_t code);
typedef unsigned long long (*zstd_fsize_fn)(const void *src, size_t srcSize);
typedef size_t (*zstd_decomp_fn)(void *dst, size_t dstCap, const void *src, size_t srcSize);
typedef void *(*zstd_dstream_new_fn)(void);
typedef size_t (*zstd_dstream_free_fn)(void *);
typedef size_t (*zstd_dstream_init_fn)(void *);
typedef struct { const void *src; size_t size; size_t pos; } TvZIn;
typedef struct { void *dst; size_t size; size_t pos; } TvZOut;
typedef size_t (*zstd_dstream_run_fn)(void *, TvZOut *, TvZIn *);

static pthread_once_t tv_zstd_once = PTHREAD_ONCE_INIT;
static int tv_zstd_ok = 0;
static zstd_compress_fn fn_z_comp = 0;
static zstd_bound_fn fn_z_bound = 0;
static zstd_iserr_fn fn_z_iserr = 0;
static zstd_fsize_fn fn_z_fsize = 0;
static zstd_decomp_fn fn_z_decomp = 0;
static zstd_dstream_new_fn fn_z_dsnew = 0;
static zstd_dstream_free_fn fn_z_dsfree = 0;
static zstd_dstream_init_fn fn_z_dsinit = 0;
static zstd_dstream_run_fn fn_z_dsrun = 0;

static void tv_zstd_init_once(void) {
    void *lib = 0;
#ifdef __APPLE__
    lib = dlopen("/opt/homebrew/lib/libzstd.1.dylib", RTLD_LAZY | RTLD_LOCAL);
    if (lib == 0) lib = dlopen("libzstd.1.dylib", RTLD_LAZY | RTLD_LOCAL);
    if (lib == 0) lib = dlopen("/usr/local/lib/libzstd.1.dylib", RTLD_LAZY | RTLD_LOCAL);
#else
    lib = dlopen("libzstd.so.1", RTLD_LAZY | RTLD_LOCAL);
    if (lib == 0) lib = dlopen("/usr/lib/x86_64-linux-gnu/libzstd.so.1", RTLD_LAZY | RTLD_LOCAL);
    if (lib == 0) lib = dlopen("/usr/lib/aarch64-linux-gnu/libzstd.so.1", RTLD_LAZY | RTLD_LOCAL);
#endif
    if (lib == 0) return;
    fn_z_comp = (zstd_compress_fn)dlsym(lib, "ZSTD_compress");
    fn_z_bound = (zstd_bound_fn)dlsym(lib, "ZSTD_compressBound");
    fn_z_iserr = (zstd_iserr_fn)dlsym(lib, "ZSTD_isError");
    fn_z_fsize = (zstd_fsize_fn)dlsym(lib, "ZSTD_getFrameContentSize");
    fn_z_decomp = (zstd_decomp_fn)dlsym(lib, "ZSTD_decompress");
    fn_z_dsnew = (zstd_dstream_new_fn)dlsym(lib, "ZSTD_createDStream");
    fn_z_dsfree = (zstd_dstream_free_fn)dlsym(lib, "ZSTD_freeDStream");
    fn_z_dsinit = (zstd_dstream_init_fn)dlsym(lib, "ZSTD_initDStream");
    fn_z_dsrun = (zstd_dstream_run_fn)dlsym(lib, "ZSTD_decompressStream");
    if (fn_z_comp && fn_z_bound && fn_z_iserr && fn_z_dsnew && fn_z_dsfree && fn_z_dsinit && fn_z_dsrun) {
        tv_zstd_ok = 1;
    }
}

int tv_zstd_compress(const unsigned char *src, size_t src_len, TvBuf *out) {
    pthread_once(&tv_zstd_once, tv_zstd_init_once);
    if (!tv_zstd_ok) return -1;
    size_t bound = fn_z_bound(src_len);
    if (tv_buf_reserve(out, bound) != 0) return -1;
    size_t r = fn_z_comp(out->data + out->len, bound, src, src_len, 3);
    if (fn_z_iserr(r)) return -1;
    out->len += r;
    out->data[out->len] = 0;
    return 0;
}

int tv_zstd_decompress_buf(const unsigned char *src, size_t src_len, TvBuf *out) {
    pthread_once(&tv_zstd_once, tv_zstd_init_once);
    if (!tv_zstd_ok) return -1;
    void *ds = fn_z_dsnew();
    if (ds == 0) return -1;
    fn_z_dsinit(ds);
    TvZIn zin = { src, src_len, 0 };
    unsigned char tmp[65536];
    while (zin.pos < zin.size) {
        TvZOut zout = { tmp, sizeof tmp, 0 };
        size_t r = fn_z_dsrun(ds, &zout, &zin);
        if (fn_z_iserr(r)) break;
        if (zout.pos > 0 && tv_buf_put(out, (const char *)tmp, zout.pos) != 0) {
            fn_z_dsfree(ds);
            return -1;
        }
        if (r == 0 && zin.pos < zin.size) fn_z_dsinit(ds);
    }
    fn_z_dsfree(ds);
    return 0;
}

int tv_zstd_decompress_stream_file(const char *zst_path, const char *out_path, size_t *out_bytes) {
    pthread_once(&tv_zstd_once, tv_zstd_init_once);
    if (!tv_zstd_ok) return -1;
    FILE *fi = fopen(zst_path, "rb");
    if (fi == 0) return -1;
    FILE *fo = fopen(out_path, "wb");
    if (fo == 0) { fclose(fi); return -1; }
    chmod(out_path, 0600);
    void *ds = fn_z_dsnew();
    fn_z_dsinit(ds);
    unsigned char ibuf[65536], obuf[65536];
    size_t total = 0, nr;
    while ((nr = fread(ibuf, 1, sizeof ibuf, fi)) > 0) {
        TvZIn zin = { ibuf, nr, 0 };
        while (zin.pos < zin.size) {
            TvZOut zout = { obuf, sizeof obuf, 0 };
            size_t r = fn_z_dsrun(ds, &zout, &zin);
            if (zout.pos > 0) {
                fwrite(obuf, 1, zout.pos, fo);
                total += zout.pos;
            }
            if (fn_z_iserr(r)) goto done; /* stop cleanly on torn trailing frame */
            if (r == 0 && zin.pos < zin.size) fn_z_dsinit(ds);
        }
    }
done:
    fn_z_dsfree(ds);
    fclose(fi);
    fclose(fo);
    if (out_bytes != 0) *out_bytes = total;
    return 0;
}

/* ---- Filesystem & OS helpers ---- */

int tv_mkdir_p(const char *path, int mode) {
    char tmp[1200];
    size_t n, i;
    if (path == 0 || path[0] == 0) return -1;
    n = strlen(path);
    if (n >= sizeof tmp) return -1;
    memcpy(tmp, path, n + 1);
    for (i = 1; i < n; i++) {
        if (tmp[i] == '/') {
            tmp[i] = 0;
            if (mkdir(tmp, (mode_t)mode) != 0 && errno != EEXIST) return -1;
            tmp[i] = '/';
        }
    }
    if (mkdir(tmp, (mode_t)mode) != 0 && errno != EEXIST) return -1;
    return 0;
}

int tv_chmod_owner_file(const char *path) { return chmod(path, 0600); }
int tv_chmod_owner_dir(const char *path) { return chmod(path, 0700); }

int tv_file_exists(const char *path) {
    struct stat st;
    return path != 0 && path[0] != 0 && stat(path, &st) == 0;
}

int tv_is_dir(const char *path) {
    struct stat st;
    return path != 0 && path[0] != 0 && stat(path, &st) == 0 && S_ISDIR(st.st_mode);
}

int tv_is_hostile_path(const char *path) {
    if (path == 0 || path[0] == 0) return 1;
    const char *p = path;
    while (*p != 0) {
        if (p[0] == '.' && p[1] == '.' && (p[2] == '/' || p[2] == 0) &&
            (p == path || p[-1] == '/')) {
            return 1;
        }
        p++;
    }
    return 0;
}

int tv_flock_open(const char *path, int exclusive) {
    int flags = O_CREAT | O_RDWR;
#ifdef O_NOFOLLOW
    flags |= O_NOFOLLOW;
#endif
    int fd = open(path, flags, 0600);
    if (fd < 0) return -1;
    int op = (exclusive ? LOCK_EX : LOCK_SH) | LOCK_NB;
    if (flock(fd, op) != 0) {
        close(fd);
        return -2; /* lock busy */
    }
    return fd;
}

void tv_flock_close(int fd) {
    if (fd >= 0) {
        flock(fd, LOCK_UN);
        close(fd);
    }
}

int tv_read_file(const char *path, TvBuf *out, size_t max_bytes) {
    FILE *fp = fopen(path, "rb");
    unsigned char buf[65536];
    size_t n;
    if (fp == 0) return -1;
    while ((n = fread(buf, 1, sizeof buf, fp)) > 0) {
        if (max_bytes > 0 && out->len + n > max_bytes) { fclose(fp); return -2; }
        if (tv_buf_put(out, (const char *)buf, n) != 0) { fclose(fp); return -1; }
    }
    int err = ferror(fp);
    fclose(fp);
    return err ? -1 : 0;
}

int tv_write_file_owner(const char *path, const char *data, size_t len) {
    int flags = O_WRONLY | O_CREAT | O_TRUNC;
#ifdef O_NOFOLLOW
    flags |= O_NOFOLLOW;
#endif
    int fd = open(path, flags, 0600);
    size_t off = 0;
    if (fd < 0) return -1;
    while (off < len) {
        ssize_t w = write(fd, data + off, len - off);
        if (w <= 0) { close(fd); return -1; }
        off += (size_t)w;
    }
    fchmod(fd, 0600);
    close(fd);
    return 0;
}

int tv_atomic_write_owner(const char *path, const char *data, size_t len) {
    char tmp[1400];
    snprintf(tmp, sizeof tmp, "%s.tmp.%d", path, (int)getpid());
    if (tv_write_file_owner(tmp, data, len) != 0) return -1;
    if (rename(tmp, path) != 0) { unlink(tmp); return -1; }
    return 0;
}

int tv_file_fingerprint(const char *path, char out[256], int64_t *size_out, int64_t *mtime_ms_out) {
    struct stat st;
    unsigned char head[64], tail[64];
    char hhex[17], thex[17];
    char digest[65];
    int fd;
    size_t hlen = 0, tlen = 0;
    if (stat(path, &st) != 0) return -1;
    int64_t sz = (int64_t)st.st_size;
#ifdef __APPLE__
    int64_t mtime_ns = (int64_t)st.st_mtimespec.tv_sec * 1000000000LL + st.st_mtimespec.tv_nsec;
#else
    int64_t mtime_ns = (int64_t)st.st_mtim.tv_sec * 1000000000LL + st.st_mtim.tv_nsec;
#endif
    memset(head, 0, sizeof head);
    memset(tail, 0, sizeof tail);
    fd = open(path, O_RDONLY);
    if (fd >= 0) {
        ssize_t r = read(fd, head, 64);
        if (r > 0) hlen = (size_t)r;
        if (sz > 64) {
            lseek(fd, (off_t)(sz - 64), SEEK_SET);
            r = read(fd, tail, 64);
            if (r > 0) tlen = (size_t)r;
        } else {
            memcpy(tail, head, hlen);
            tlen = hlen;
        }
        close(fd);
    }
    tv_sha256_hex(head, hlen, digest);
    memcpy(hhex, digest, 16); hhex[16] = 0;
    tv_sha256_hex(tail, tlen, digest);
    memcpy(thex, digest, 16); thex[16] = 0;
    snprintf(out, 256, "%lld:%lld:%llu:%llu:%s:%s",
             (long long)sz, (long long)mtime_ns,
             (unsigned long long)st.st_dev, (unsigned long long)st.st_ino,
             hhex, thex);
    if (size_out != 0) *size_out = sz;
    if (mtime_ms_out != 0) *mtime_ms_out = mtime_ns / 1000000LL;
    return 0;
}

int tv_sqlite_file_uri(const char *path, char *out, size_t cap) {
    size_t i, o = 0;
    const char *prefix = "file:";
    const char *suffix = "?mode=ro";
    if (cap < 32) return -1;
    memcpy(out, prefix, 5); o = 5;
    for (i = 0; path[i] != 0 && o + 12 < cap; i++) {
        char c = path[i];
        if (c == '\\') c = '/';
        if (c == '%') { memcpy(out + o, "%25", 3); o += 3; }
        else if (c == '#') { memcpy(out + o, "%23", 3); o += 3; }
        else if (c == '?') { memcpy(out + o, "%3F", 3); o += 3; }
        else if (c == ' ') { memcpy(out + o, "%20", 3); o += 3; }
        else out[o++] = c;
    }
    if (o + strlen(suffix) + 1 >= cap) return -1;
    strcpy(out + o, suffix);
    return 0;
}

void tv_home_dir(char *out, size_t cap) {
    const char *h = getenv("HOME");
    if (h != 0 && h[0] != 0) { snprintf(out, cap, "%s", h); return; }
    struct passwd *pw = getpwuid(getuid());
    if (pw != 0 && pw->pw_dir != 0) { snprintf(out, cap, "%s", pw->pw_dir); return; }
    snprintf(out, cap, "/tmp");
}

void tv_portable_path(const char *path, char *out, size_t cap) {
    char home[512];
    tv_home_dir(home, sizeof home);
    size_t hlen = strlen(home);
    if (hlen > 0 && strncmp(path, home, hlen) == 0 && (path[hlen] == '/' || path[hlen] == 0)) {
        snprintf(out, cap, "~%s", path + hlen);
    } else {
        snprintf(out, cap, "%s", path);
    }
}

void tv_hostname_str(char *out, size_t cap) {
    const char *e = getenv("HOSTNAME");
    if (e != 0 && e[0] != 0) { snprintf(out, cap, "%s", e); return; }
    if (gethostname(out, cap) != 0) snprintf(out, cap, "unknown");
    out[cap - 1] = 0;
}

void tv_username_str(char *out, size_t cap) {
    const char *e = getenv("USER");
    if (e == 0 || e[0] == 0) e = getenv("USERNAME");
    if (e != 0 && e[0] != 0) { snprintf(out, cap, "%s", e); return; }
    struct passwd *pw = getpwuid(getuid());
    if (pw != 0 && pw->pw_name != 0) { snprintf(out, cap, "%s", pw->pw_name); return; }
    snprintf(out, cap, "local");
}

void tv_default_vault_dir(const char *flag_vault, char *out, size_t cap) {
    if (flag_vault != 0 && flag_vault[0] != 0) {
        snprintf(out, cap, "%s", flag_vault);
        return;
    }
    const char *env = getenv("TRACE_VAULT_DIR");
    if (env != 0 && env[0] != 0) {
        snprintf(out, cap, "%s", env);
        return;
    }
    char home[512];
    tv_home_dir(home, sizeof home);
    snprintf(out, cap, "%s/.trace-vault", home);
}

int tv_copy_file_stream(const char *src, const char *dst, char sha_out[65]) {
    unsigned char buf[65536];
    TvSha256 sha;
    FILE *fi = fopen(src, "rb");
    if (fi == 0) return -1;
    FILE *fo = fopen(dst, "wb");
    if (fo == 0) { fclose(fi); return -1; }
    chmod(dst, 0600);
    tv_sha_init(&sha);
    size_t n;
    while ((n = fread(buf, 1, sizeof buf, fi)) > 0) {
        tv_sha_update(&sha, buf, n);
        if (fwrite(buf, 1, n, fo) != n) { fclose(fi); fclose(fo); unlink(dst); return -1; }
    }
    int err = ferror(fi) || ferror(fo);
    fclose(fi);
    fclose(fo);
    if (err) { unlink(dst); return -1; }
    if (sha_out != 0) tv_sha_final_hex(&sha, sha_out);
    return 0;
}
