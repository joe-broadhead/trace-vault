#include "tv_common.h"
#include <ctype.h>

/* ---- Recursive-descent JSON parser ---- */

typedef struct TvJParser {
    const char *s;
    size_t len;
    size_t pos;
    int depth;
} TvJParser;

static void jskip(TvJParser *p) {
    while (p->pos < p->len) {
        char c = p->s[p->pos];
        if (c == ' ' || c == '\t' || c == '\r' || c == '\n') p->pos++;
        else break;
    }
}

static int jhex(char c) {
    if (c >= '0' && c <= '9') return c - '0';
    if (c >= 'a' && c <= 'f') return c - 'a' + 10;
    if (c >= 'A' && c <= 'F') return c - 'A' + 10;
    return -1;
}

static int jparse_u4(const char *s, size_t len, size_t at) {
    if (at + 4 > len) return -1;
    int a = jhex(s[at]), b = jhex(s[at+1]), c = jhex(s[at+2]), d = jhex(s[at+3]);
    if (a < 0 || b < 0 || c < 0 || d < 0) return -1;
    return (a << 12) | (b << 8) | (c << 4) | d;
}

static void jput_utf8(TvBuf *b, uint32_t cp) {
    char tmp[4];
    if (cp < 0x80u) {
        tmp[0] = (char)cp;
        tv_buf_put(b, tmp, 1);
    } else if (cp < 0x800u) {
        tmp[0] = (char)(0xc0u | (cp >> 6));
        tmp[1] = (char)(0x80u | (cp & 0x3fu));
        tv_buf_put(b, tmp, 2);
    } else if (cp < 0x10000u) {
        tmp[0] = (char)(0xe0u | (cp >> 12));
        tmp[1] = (char)(0x80u | ((cp >> 6) & 0x3fu));
        tmp[2] = (char)(0x80u | (cp & 0x3fu));
        tv_buf_put(b, tmp, 3);
    } else if (cp <= 0x10ffffu) {
        tmp[0] = (char)(0xf0u | (cp >> 18));
        tmp[1] = (char)(0x80u | ((cp >> 12) & 0x3fu));
        tmp[2] = (char)(0x80u | ((cp >> 6) & 0x3fu));
        tmp[3] = (char)(0x80u | (cp & 0x3fu));
        tv_buf_put(b, tmp, 4);
    }
}

static int jparse_raw_str(TvJParser *p, TvBuf *out) {
    if (p->pos >= p->len || p->s[p->pos] != '"') return -1;
    p->pos++;
    while (p->pos < p->len) {
        char c = p->s[p->pos++];
        if (c == '"') {
            if (out->cap == 0) tv_buf_put(out, "", 0);
            return 0;
        }
        if (c == '\\') {
            if (p->pos >= p->len) return -1;
            char nx = p->s[p->pos++];
            switch (nx) {
                case '"': tv_buf_putc(out, '"'); break;
                case '\\': tv_buf_putc(out, '\\'); break;
                case '/': tv_buf_putc(out, '/'); break;
                case 'b': tv_buf_putc(out, '\b'); break;
                case 'f': tv_buf_putc(out, '\f'); break;
                case 'n': tv_buf_putc(out, '\n'); break;
                case 'r': tv_buf_putc(out, '\r'); break;
                case 't': tv_buf_putc(out, '\t'); break;
                case 'u': {
                    int u1 = jparse_u4(p->s, p->len, p->pos);
                    if (u1 < 0) return -1;
                    p->pos += 4;
                    if (u1 >= 0xd800 && u1 <= 0xdbff && p->pos + 6 <= p->len &&
                        p->s[p->pos] == '\\' && p->s[p->pos+1] == 'u') {
                        int u2 = jparse_u4(p->s, p->len, p->pos + 2);
                        if (u2 >= 0xdc00 && u2 <= 0xdfff) {
                            p->pos += 6;
                            jput_utf8(out, 0x10000u + (((uint32_t)(u1 - 0xd800)) << 10) + (uint32_t)(u2 - 0xdc00));
                            break;
                        }
                    }
                    jput_utf8(out, (uint32_t)u1);
                    break;
                }
                default:
                    tv_buf_putc(out, nx);
                    break;
            }
        } else {
            tv_buf_putc(out, c);
        }
    }
    return -1;
}

static TvJson *jparse_val(TvJParser *p);

static TvJson *jnew(TvJsonKind k) {
    TvJson *j = calloc(1, sizeof *j);
    if (j != 0) j->kind = k;
    return j;
}

void tv_json_free(TvJson *j) {
    size_t i;
    if (j == 0) return;
    if (j->num_raw != 0) free(j->num_raw);
    if (j->str_val != 0) free(j->str_val);
    if (j->items != 0) {
        for (i = 0; i < j->len; i++) tv_json_free(j->items[i]);
        free(j->items);
    }
    if (j->kvs != 0) {
        for (i = 0; i < j->len; i++) {
            free(j->kvs[i].key);
            tv_json_free(j->kvs[i].val);
        }
        free(j->kvs);
    }
    free(j);
}

static TvJson *jparse_arr(TvJParser *p) {
    TvJson *arr = jnew(TV_JARR);
    if (arr == 0) return 0;
    p->pos++;
    jskip(p);
    if (p->pos < p->len && p->s[p->pos] == ']') { p->pos++; return arr; }
    for (;;) {
        TvJson *item = jparse_val(p);
        if (item == 0) { tv_json_free(arr); return 0; }
        if (arr->len >= arr->cap) {
            size_t nc = arr->cap == 0 ? 8 : arr->cap * 2;
            TvJson **np = realloc(arr->items, nc * sizeof *np);
            if (np == 0) { tv_json_free(item); tv_json_free(arr); return 0; }
            arr->items = np;
            arr->cap = nc;
        }
        arr->items[arr->len++] = item;
        jskip(p);
        if (p->pos < p->len && p->s[p->pos] == ',') { p->pos++; continue; }
        if (p->pos < p->len && p->s[p->pos] == ']') { p->pos++; return arr; }
        tv_json_free(arr);
        return 0;
    }
}

static TvJson *jparse_obj(TvJParser *p) {
    TvJson *obj = jnew(TV_JOBJ);
    if (obj == 0) return 0;
    p->pos++;
    jskip(p);
    if (p->pos < p->len && p->s[p->pos] == '}') { p->pos++; return obj; }
    for (;;) {
        TvBuf key;
        TvJson *val;
        jskip(p);
        tv_buf_init(&key);
        if (jparse_raw_str(p, &key) != 0) { tv_buf_free(&key); tv_json_free(obj); return 0; }
        jskip(p);
        if (p->pos >= p->len || p->s[p->pos] != ':') { tv_buf_free(&key); tv_json_free(obj); return 0; }
        p->pos++;
        val = jparse_val(p);
        if (val == 0) { tv_buf_free(&key); tv_json_free(obj); return 0; }
        /* Replace existing duplicate key to match serde_json Map semantics. */
        size_t idx = obj->len;
        size_t k;
        for (k = 0; k < obj->len; k++) {
            if (strcmp(obj->kvs[k].key, key.data) == 0) { idx = k; break; }
        }
        if (idx < obj->len) {
            tv_buf_free(&key);
            tv_json_free(obj->kvs[idx].val);
            obj->kvs[idx].val = val;
        } else {
            if (obj->len >= obj->cap) {
                size_t nc = obj->cap == 0 ? 8 : obj->cap * 2;
                TvJsonKV *np = realloc(obj->kvs, nc * sizeof *np);
                if (np == 0) { tv_buf_free(&key); tv_json_free(val); tv_json_free(obj); return 0; }
                obj->kvs = np;
                obj->cap = nc;
            }
            obj->kvs[obj->len].key = key.data;
            obj->kvs[obj->len].val = val;
            obj->len++;
        }
        jskip(p);
        if (p->pos < p->len && p->s[p->pos] == ',') { p->pos++; continue; }
        if (p->pos < p->len && p->s[p->pos] == '}') { p->pos++; return obj; }
        tv_json_free(obj);
        return 0;
    }
}

static TvJson *jparse_val(TvJParser *p) {
    jskip(p);
    if (p->pos >= p->len || p->depth > 128) return 0;
    char c = p->s[p->pos];
    if (c == '{') {
        p->depth++;
        TvJson *r = jparse_obj(p);
        p->depth--;
        return r;
    }
    if (c == '[') {
        p->depth++;
        TvJson *r = jparse_arr(p);
        p->depth--;
        return r;
    }
    if (c == '"') {
        TvBuf b;
        tv_buf_init(&b);
        if (jparse_raw_str(p, &b) != 0) { tv_buf_free(&b); return 0; }
        TvJson *j = jnew(TV_JSTR);
        if (j == 0) { tv_buf_free(&b); return 0; }
        j->str_val = b.data;
        j->str_len = b.len;
        return j;
    }
    if (c == 't' && p->pos + 4 <= p->len && memcmp(p->s + p->pos, "true", 4) == 0) {
        p->pos += 4;
        TvJson *j = jnew(TV_JBOOL);
        if (j != 0) j->bool_val = 1;
        return j;
    }
    if (c == 'f' && p->pos + 5 <= p->len && memcmp(p->s + p->pos, "false", 5) == 0) {
        p->pos += 5;
        TvJson *j = jnew(TV_JBOOL);
        if (j != 0) j->bool_val = 0;
        return j;
    }
    if (c == 'n' && p->pos + 4 <= p->len && memcmp(p->s + p->pos, "null", 4) == 0) {
        p->pos += 4;
        return jnew(TV_JNULL);
    }
    if (c == '-' || (c >= '0' && c <= '9')) {
        size_t start = p->pos;
        if (p->s[p->pos] == '-') p->pos++;
        if (p->pos >= p->len || !isdigit((unsigned char)p->s[p->pos])) return 0;
        while (p->pos < p->len && isdigit((unsigned char)p->s[p->pos])) p->pos++;
        if (p->pos < p->len && p->s[p->pos] == '.') {
            p->pos++;
            if (p->pos >= p->len || !isdigit((unsigned char)p->s[p->pos])) return 0;
            while (p->pos < p->len && isdigit((unsigned char)p->s[p->pos])) p->pos++;
        }
        if (p->pos < p->len && (p->s[p->pos] == 'e' || p->s[p->pos] == 'E')) {
            p->pos++;
            if (p->pos < p->len && (p->s[p->pos] == '+' || p->s[p->pos] == '-')) p->pos++;
            if (p->pos >= p->len || !isdigit((unsigned char)p->s[p->pos])) return 0;
            while (p->pos < p->len && isdigit((unsigned char)p->s[p->pos])) p->pos++;
        }
        size_t nlen = p->pos - start;
        TvJson *j = jnew(TV_JNUM);
        if (j == 0) return 0;
        j->num_raw = malloc(nlen + 1);
        if (j->num_raw == 0) { free(j); return 0; }
        memcpy(j->num_raw, p->s + start, nlen);
        j->num_raw[nlen] = 0;
        return j;
    }
    return 0;
}

TvJson *tv_json_parse(const char *s, size_t len) {
    if (s == 0 || len == 0) return 0;
    TvJParser p = { s, len, 0, 0 };
    TvJson *v = jparse_val(&p);
    if (v == 0) return 0;
    jskip(&p);
    if (p.pos != p.len) { tv_json_free(v); return 0; }
    return v;
}

TvJson *tv_json_get(const TvJson *obj, const char *key) {
    size_t i;
    if (obj == 0 || obj->kind != TV_JOBJ || key == 0) return 0;
    for (i = 0; i < obj->len; i++) {
        if (strcmp(obj->kvs[i].key, key) == 0) return obj->kvs[i].val;
    }
    return 0;
}

const char *tv_json_str(const TvJson *j) {
    return (j != 0 && j->kind == TV_JSTR) ? j->str_val : 0;
}

const char *tv_json_get_str(const TvJson *obj, const char *key) {
    return tv_json_str(tv_json_get(obj, key));
}

int64_t tv_json_i64(const TvJson *j, int *ok) {
    if (ok != 0) *ok = 0;
    if (j == 0 || j->kind != TV_JNUM || j->num_raw == 0) return 0;
    char *end = 0;
    long long v = strtoll(j->num_raw, &end, 10);
    if (end == j->num_raw || (*end != 0 && *end != '.')) return 0;
    if (ok != 0) *ok = 1;
    return (int64_t)v;
}

int64_t tv_json_get_i64(const TvJson *obj, const char *key, int *ok) {
    return tv_json_i64(tv_json_get(obj, key), ok);
}

double tv_json_f64(const TvJson *j, int *ok) {
    if (ok != 0) *ok = 0;
    if (j == 0 || j->kind != TV_JNUM || j->num_raw == 0) return 0.0;
    char *end = 0;
    double v = strtod(j->num_raw, &end);
    if (end == j->num_raw) return 0.0;
    if (ok != 0) *ok = 1;
    return v;
}

double tv_json_get_f64(const TvJson *obj, const char *key, int *ok) {
    return tv_json_f64(tv_json_get(obj, key), ok);
}

int tv_json_get_bool(const TvJson *obj, const char *key, int def) {
    TvJson *v = tv_json_get(obj, key);
    return (v != 0 && v->kind == TV_JBOOL) ? v->bool_val : def;
}

static int kv_cmp_utf8(const void *a, const void *b) {
    const TvJsonKV *ka = (const TvJsonKV *)a;
    const TvJsonKV *kb = (const TvJsonKV *)b;
    const unsigned char *pa = (const unsigned char *)ka->key;
    const unsigned char *pb = (const unsigned char *)kb->key;
    while (*pa && *pb && *pa == *pb) { pa++; pb++; }
    return (int)*pa - (int)*pb;
}

int tv_json_write_canonical(const TvJson *j, TvBuf *out) {
    size_t i;
    if (j == 0 || j->kind == TV_JNULL) return tv_buf_puts(out, "null");
    if (j->kind == TV_JBOOL) return tv_buf_puts(out, j->bool_val ? "true" : "false");
    if (j->kind == TV_JNUM) return tv_buf_puts(out, j->num_raw);
    if (j->kind == TV_JSTR) return tv_buf_json_str(out, j->str_val, j->str_len);
    if (j->kind == TV_JARR) {
        tv_buf_putc(out, '[');
        for (i = 0; i < j->len; i++) {
            if (i > 0) tv_buf_putc(out, ',');
            if (tv_json_write_canonical(j->items[i], out) != 0) return -1;
        }
        return tv_buf_putc(out, ']');
    }
    if (j->kind == TV_JOBJ) {
        TvJsonKV *sorted = 0;
        if (j->len > 0) {
            sorted = malloc(j->len * sizeof *sorted);
            if (sorted == 0) return -1;
            memcpy(sorted, j->kvs, j->len * sizeof *sorted);
            qsort(sorted, j->len, sizeof *sorted, kv_cmp_utf8);
        }
        tv_buf_putc(out, '{');
        for (i = 0; i < j->len; i++) {
            if (i > 0) tv_buf_putc(out, ',');
            tv_buf_json_cstr(out, sorted[i].key);
            tv_buf_putc(out, ':');
            if (tv_json_write_canonical(sorted[i].val, out) != 0) {
                free(sorted);
                return -1;
            }
        }
        free(sorted);
        return tv_buf_putc(out, '}');
    }
    return -1;
}

int tv_canonicalize_json_str(const char *s, size_t len, TvBuf *out) {
    TvJson *j = tv_json_parse(s, len);
    if (j == 0) return -1;
    int rc = tv_json_write_canonical(j, out);
    tv_json_free(j);
    return rc;
}

void tv_json_extract_text(const TvJson *j, TvBuf *out) {
    size_t i;
    if (j == 0) return;
    if (j->kind == TV_JSTR) {
        if (out->len > 0 && j->str_len > 0) tv_buf_putc(out, ' ');
        tv_buf_put(out, j->str_val, j->str_len);
    } else if (j->kind == TV_JARR) {
        for (i = 0; i < j->len; i++) tv_json_extract_text(j->items[i], out);
    } else if (j->kind == TV_JOBJ) {
        const char *txt = tv_json_get_str(j, "text");
        if (txt != 0) {
            if (out->len > 0 && txt[0] != 0) tv_buf_putc(out, ' ');
            tv_buf_puts(out, txt);
        }
        const char *cnt = tv_json_get_str(j, "content");
        if (cnt != 0) {
            if (out->len > 0 && cnt[0] != 0) tv_buf_putc(out, ' ');
            tv_buf_puts(out, cnt);
        } else {
            TvJson *ca = tv_json_get(j, "content");
            if (ca != 0 && ca->kind != TV_JSTR) tv_json_extract_text(ca, out);
        }
        TvJson *msg = tv_json_get(j, "message");
        if (msg != 0) tv_json_extract_text(msg, out);
        const char *out_s = tv_json_get_str(j, "output");
        if (out_s != 0) {
            if (out->len > 0 && out_s[0] != 0) tv_buf_putc(out, ' ');
            tv_buf_puts(out, out_s);
        }
    }
}

/* ---- Secret key check + single-pass zero-regex redactor ---- */

static int ci_eq(const char *a, size_t alen, const char *b) {
    size_t blen = strlen(b), i;
    if (alen != blen) return 0;
    for (i = 0; i < alen; i++) {
        if (tolower((unsigned char)a[i]) != tolower((unsigned char)b[i])) return 0;
    }
    return 1;
}

int tv_is_secret_json_key(const char *key, size_t klen) {
    static const char *const keys[] = {
        "password", "passwd", "secret", "token", "api_key", "apikey", "api-key",
        "access_key", "accesskey", "private_key", "privatekey", "client_secret",
        "clientsecret", "authorization", "auth_token", "authtoken",
        "refresh_token", "refreshtoken", "session_token", "sessiontoken"
    };
    size_t i;
    for (i = 0; i < sizeof(keys) / sizeof(keys[0]); i++) {
        if (ci_eq(key, klen, keys[i])) return 1;
    }
    return 0;
}

static int is_secret_kv_prefix(const char *s, size_t n, size_t pos, size_t *klen_out) {
    static const char *const kws[] = {
        "authorization", "private_key", "private-key", "privatekey",
        "client_secret", "client-secret", "clientsecret",
        "access_key", "access-key", "accesskey",
        "api_key", "api-key", "apikey",
        "password", "passwd", "secret", "token"
    };
    size_t i;
    /* Require non-ident char before keyword for clean boundary. */
    if (pos > 0 && (isalnum((unsigned char)s[pos - 1]) || s[pos - 1] == '_')) return 0;
    for (i = 0; i < sizeof(kws) / sizeof(kws[0]); i++) {
        size_t kl = strlen(kws[i]);
        if (pos + kl <= n && ci_eq(s + pos, kl, kws[i])) {
            size_t j = pos + kl;
            while (j < n && (s[j] == ' ' || s[j] == '\t')) j++;
            if (j < n && (s[j] == ':' || s[j] == '=')) {
                *klen_out = kl;
                return 1;
            }
        }
    }
    return 0;
}

static int is_b64_tok_char(unsigned char c) {
    return isalnum(c) || c == '-' || c == '.' || c == '_' || c == '~' || c == '+' || c == '/' || c == '=';
}

static void redact_json_inline(const char *in, size_t len, TvBuf *out) {
    size_t i = 0;
    while (i < len) {
        if (in[i] == '"') {
            size_t ks = i + 1, j = ks;
            while (j < len && in[j] != '"') {
                if (in[j] == '\\' && j + 1 < len) j += 2;
                else j++;
            }
            if (j < len) {
                size_t kl = j - ks;
                size_t a = j + 1;
                while (a < len && (in[a] == ' ' || in[a] == '\t')) a++;
                if (a < len && in[a] == ':' && tv_is_secret_json_key(in + ks, kl)) {
                    a++;
                    while (a < len && (in[a] == ' ' || in[a] == '\t')) a++;
                    tv_buf_put(out, in + i, a - i);
                    if (a < len && (in[a] == '"' || in[a] == '\'')) {
                        char q = in[a++];
                        while (a < len && in[a] != q) {
                            if (in[a] == '\\' && a + 1 < len) a += 2;
                            else a++;
                        }
                        if (a < len) a++;
                        tv_buf_puts(out, "\"[REDACTED]\"");
                    } else if (a + 4 <= len && ci_eq(in + a, 4, "null")) {
                        tv_buf_puts(out, "\"[REDACTED]\"");
                        a += 4;
                    } else {
                        while (a < len && !isspace((unsigned char)in[a]) && in[a] != ',' && in[a] != '}' && in[a] != ']') a++;
                        tv_buf_puts(out, "\"[REDACTED]\"");
                    }
                    i = a;
                    continue;
                }
            }
        }
        tv_buf_putc(out, in[i++]);
    }
}

static int tv_text_may_have_secret(const char *s, size_t n) {
    size_t i;
    for (i = 0; i < n; i++) {
        unsigned char c = (unsigned char)s[i];
        if (c == ':' || c == '=' || c == '-' || c == '_') return 1;
        if (c == 'b' || c == 'B' || c == 's' || c == 'S' || c == 'g' || c == 'G' || c == 'x' || c == 'X') return 1;
    }
    return 0;
}

void tv_redact_text(const char *in, size_t len, int strict, size_t max_bytes, TvBuf *out) {
    if (!strict && !tv_text_may_have_secret(in == 0 ? "" : in, in == 0 ? 0 : len)) {
        size_t take = (max_bytes > 0 && len > max_bytes) ? max_bytes : len;
        if (take < len) {
            while (take > 0 && ((unsigned char)in[take] & 0xc0u) == 0x80u) take--;
        }
        tv_buf_put(out, in == 0 ? "" : in, take);
        if (take < len) tv_buf_puts(out, "…");
        return;
    }
    TvBuf jpass;
    tv_buf_init(&jpass);
    redact_json_inline(in == 0 ? "" : in, in == 0 ? 0 : len, &jpass);

    const char *s = jpass.data ? jpass.data : "";
    size_t n = jpass.len, i = 0;
    while (i < n) {
        /* 1. Authorization: Bearer <tok> */
        if (i + 13 < n && ci_eq(s + i, 13, "authorization")) {
            size_t j = i + 13;
            while (j < n && (s[j] == ' ' || s[j] == '\t')) j++;
            if (j < n && s[j] == ':') {
                j++;
                while (j < n && (s[j] == ' ' || s[j] == '\t')) j++;
                if (j + 7 <= n && ci_eq(s + j, 6, "bearer") && isspace((unsigned char)s[j + 6])) {
                    j += 6;
                    while (j < n && (s[j] == ' ' || s[j] == '\t')) j++;
                    while (j < n && !isspace((unsigned char)s[j])) j++;
                    tv_buf_puts(out, "Authorization: Bearer [REDACTED]");
                    i = j;
                    continue;
                }
            }
        }
        /* 2. key[:=]\S+ */
        size_t kl = 0;
        if (is_secret_kv_prefix(s, n, i, &kl)) {
            size_t j = i + kl;
            while (j < n && (s[j] == ' ' || s[j] == '\t')) j++;
            if (j < n && (s[j] == ':' || s[j] == '=')) {
                j++;
                while (j < n && (s[j] == ' ' || s[j] == '\t')) j++;
                if (j < n && !isspace((unsigned char)s[j])) {
                    /* Avoid re-redacting already redacted marker twice if trailing quote differs */
                    while (j < n && !isspace((unsigned char)s[j])) j++;
                    tv_buf_put(out, s + i, kl);
                    tv_buf_puts(out, "=[REDACTED]");
                    i = j;
                    continue;
                }
            }
        }
        /* 3. Bearer <tok> */
        if (i + 7 <= n && ci_eq(s + i, 6, "bearer") && isspace((unsigned char)s[i + 6])) {
            size_t j = i + 6;
            while (j < n && isspace((unsigned char)s[j])) j++;
            size_t vs = j;
            while (j < n && is_b64_tok_char((unsigned char)s[j])) j++;
            if (j > vs) {
                tv_buf_puts(out, "Bearer [REDACTED]");
                i = j;
                continue;
            }
        }
        /* 4. sk-... */
        if (i + 13 <= n && s[i] == 's' && s[i+1] == 'k' && s[i+2] == '-') {
            size_t j = i + 3;
            while (j < n && isalnum((unsigned char)s[j])) j++;
            if (j - (i + 3) >= 10) {
                tv_buf_puts(out, "[REDACTED_KEY]");
                i = j;
                continue;
            }
        }
        /* 5. ghp_ / gho_ */
        if (i + 24 <= n && s[i] == 'g' && s[i+1] == 'h' && (s[i+2] == 'p' || s[i+2] == 'o') && s[i+3] == '_') {
            size_t j = i + 4;
            while (j < n && isalnum((unsigned char)s[j])) j++;
            if (j - (i + 4) >= 20) {
                tv_buf_puts(out, "[REDACTED_GH]");
                i = j;
                continue;
            }
        }
        /* 6. xox[baprs]- */
        if (i + 15 <= n && s[i] == 'x' && s[i+1] == 'o' && s[i+2] == 'x' &&
            (s[i+3]=='b'||s[i+3]=='a'||s[i+3]=='p'||s[i+3]=='r'||s[i+3]=='s') && s[i+4] == '-') {
            size_t j = i + 5;
            while (j < n && (isalnum((unsigned char)s[j]) || s[j] == '-')) j++;
            if (j - (i + 5) >= 10) {
                tv_buf_puts(out, "[REDACTED_SLACK]");
                i = j;
                continue;
            }
        }
        /* 7. SECRETTOKEN... */
        if (i + 11 <= n && ci_eq(s + i, 11, "secrettoken")) {
            size_t j = i + 11;
            while (j < n && isalnum((unsigned char)s[j])) j++;
            tv_buf_puts(out, "[REDACTED]");
            i = j;
            continue;
        }
        /* Strict mode: also redact standalone emails / long hex tokens */
        if (strict && isalnum((unsigned char)s[i])) {
            size_t j = i;
            int has_at = 0, has_dot = 0;
            while (j < n && (isalnum((unsigned char)s[j]) || s[j]=='.' || s[j]=='_' || s[j]=='-' || s[j]=='+' || s[j]=='@')) {
                if (s[j] == '@') has_at = 1;
                if (has_at && s[j] == '.') has_dot = 1;
                j++;
            }
            if (has_at && has_dot) {
                tv_buf_puts(out, "[REDACTED_EMAIL]");
                i = j;
                continue;
            }
        }
        tv_buf_putc(out, s[i++]);
    }
    tv_buf_free(&jpass);

    if (max_bytes > 0 && out->len > max_bytes) {
        size_t end = max_bytes;
        while (end > 0 && ((unsigned char)out->data[end] & 0xc0u) == 0x80u) end--;
        out->len = end;
        out->data[end] = 0;
        tv_buf_puts(out, "…");
    }
}

/* Parse [trace-vault:handoff v1 pack=cp_... origin=sess_... [logical=...]] */
int tv_parse_handoff_marker(const char *text, size_t len, char pack_id[64], char origin[96], char logical[128]) {
    const char *p = text;
    const char *end = text + len;
    const char *tag = "[trace-vault:handoff v1 ";
    size_t tlen = strlen(tag);
    pack_id[0] = 0;
    origin[0] = 0;
    logical[0] = 0;
    if (text == 0 || len == 0) return 0;
    while (p < end && (*p == ' ' || *p == '\t' || *p == '\r' || *p == '\n' || *p == '"' || *p == '\'')) p++;
    if ((size_t)(end - p) < tlen || memcmp(p, tag, tlen) != 0) return 0;
    p += tlen;
    const char *close = memchr(p, ']', (size_t)(end - p));
    if (close == 0) return 0;
    while (p < close) {
        while (p < close && (*p == ' ' || *p == '\t')) p++;
        if (p + 5 < close && memcmp(p, "pack=", 5) == 0) {
            p += 5;
            size_t k = 0;
            while (p < close && *p != ' ' && *p != '\t' && k + 1 < 64) pack_id[k++] = *p++;
            pack_id[k] = 0;
        } else if (p + 7 < close && memcmp(p, "origin=", 7) == 0) {
            p += 7;
            size_t k = 0;
            while (p < close && *p != ' ' && *p != '\t' && k + 1 < 96) origin[k++] = *p++;
            origin[k] = 0;
        } else if (p + 8 < close && memcmp(p, "logical=", 8) == 0) {
            p += 8;
            size_t k = 0;
            while (p < close && *p != ' ' && *p != '\t' && k + 1 < 128) logical[k++] = *p++;
            logical[k] = 0;
        } else {
            while (p < close && *p != ' ' && *p != '\t') p++;
        }
    }
    return (pack_id[0] != 0 && origin[0] != 0) ? 1 : 0;
}
