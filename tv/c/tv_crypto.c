#ifndef _GNU_SOURCE
#define _GNU_SOURCE
#endif
#include "tv_abi.h"
#include <errno.h>
#include <fcntl.h>
#include <limits.h>
#include <openssl/core_names.h>
#include <openssl/crypto.h>
#include <openssl/evp.h>
#include <openssl/kdf.h>
#include <openssl/rand.h>
#include <string.h>
#include <sys/stat.h>
#include <unistd.h>

#define TV02_HDR 40u
#define TV02_TAG 16u
#define TV02_OVR (TV02_HDR + TV02_TAG)
#define TV_GCM_MAX ((uint64_t)((1ULL << 36) - 32ULL))

static const uint8_t TV02_MAGIC[4] = { 'T', 'V', '0', '2' };
static const char KID_INFO[] = "trace-vault/key-id/v2";
static const char DEK_INFO[] = "trace-vault/tv02/dek";

uint64_t tv_sha_new(void) {
    EVP_MD_CTX *c = EVP_MD_CTX_new();
    if (!c) return 0;
    if (EVP_DigestInit_ex(c, EVP_sha256(), NULL) != 1) { EVP_MD_CTX_free(c); return 0; }
    return (uint64_t)(uintptr_t)c;
}
int32_t tv_sha_update(uint64_t h, const uint8_t *d, size_t n) {
    if (!h) return -1;
    return (n == 0 || EVP_DigestUpdate((EVP_MD_CTX *)(uintptr_t)h, d, n) == 1) ? 0 : -1;
}
int32_t tv_sha_final(uint64_t h, uint8_t *out, size_t cap) {
    EVP_MD_CTX *c = (EVP_MD_CTX *)(uintptr_t)h;
    if (!c || !out || cap < 32) { if (c) EVP_MD_CTX_free(c); return -1; }
    unsigned int ml = 0;
    int ok = EVP_DigestFinal_ex(c, out, &ml) == 1 && ml == 32;
    EVP_MD_CTX_free(c);
    return ok ? 0 : -1;
}
void tv_sha_free(uint64_t h) { if (h) EVP_MD_CTX_free((EVP_MD_CTX *)(uintptr_t)h); }

int32_t tv_sha256_once(const uint8_t *d, size_t n, uint8_t *out, size_t cap) {
    if (!out || cap < 32) return -1;
    uint64_t h = tv_sha_new();
    if (!h) return -1;
    if (n > 0 && tv_sha_update(h, d, n) != 0) { tv_sha_free(h); return -1; }
    return tv_sha_final(h, out, cap);
}

int32_t tv_sha256_file(const uint8_t *p, size_t n, uint8_t *out, size_t cap) {
    if (!out || cap < 32 || n == 0 || n >= 4096 || memchr(p, 0, n) != NULL) return -1;
    char pb[4096]; memcpy(pb, p, n); pb[n] = '\0';
    int fd = open(pb, O_RDONLY | O_NOFOLLOW | O_NONBLOCK | O_CLOEXEC);
    struct stat st;
    if (fd < 0) return -1;
    if (fstat(fd, &st) != 0 || !S_ISREG(st.st_mode)) { close(fd); return -1; }
    uint64_t h = tv_sha_new();
    if (!h) { close(fd); return -1; }
    uint8_t buf[65536]; int ok = 1;
    for (;;) {
        ssize_t r = read(fd, buf, sizeof buf);
        if (r < 0) { if (errno == EINTR) continue; ok = 0; break; }
        if (r == 0) break;
        if (tv_sha_update(h, buf, (size_t)r) != 0) { ok = 0; break; }
    }
    close(fd); OPENSSL_cleanse(buf, sizeof buf);
    if (!ok) { tv_sha_free(h); return -1; }
    return tv_sha_final(h, out, cap);
}

int32_t tv_crypto_random(uint8_t *out, size_t n) {
    if (n == 0) return 0;
    return (out && n <= (size_t)INT_MAX && RAND_bytes(out, (int)n) == 1) ? 0 : -1;
}
void tv_crypto_cleanse(uint8_t *buf, size_t n) { if (buf && n > 0) OPENSSL_cleanse(buf, n); }
int32_t tv_crypto_memcmp(const uint8_t *a, size_t an, const uint8_t *b, size_t bn) {
    if (an != bn) return -1;
    return (an == 0 || CRYPTO_memcmp(a, b, an) == 0) ? 0 : -1;
}

static int derive_kid(const uint8_t key[32], uint8_t kid[8]) {
    uint8_t d[32]; uint64_t h = tv_sha_new();
    if (!h) return -1;
    int ok = tv_sha_update(h, (const uint8_t *)KID_INFO, sizeof(KID_INFO) - 1) == 0 &&
             tv_sha_update(h, key, 32) == 0 && tv_sha_final(h, d, 32) == 0;
    if (ok) memcpy(kid, d, 8);
    OPENSSL_cleanse(d, 32);
    return ok ? 0 : -1;
}

static int hkdf_32(const uint8_t ikm[32], const uint8_t salt[16], uint8_t out[32]) {
    EVP_KDF *kdf = EVP_KDF_fetch(NULL, "HKDF", NULL);
    if (!kdf) return -1;
    EVP_KDF_CTX *kc = EVP_KDF_CTX_new(kdf);
    EVP_KDF_free(kdf);
    if (!kc) return -1;
    char dg[] = "SHA256";
    OSSL_PARAM ps[5] = {
        OSSL_PARAM_construct_utf8_string(OSSL_KDF_PARAM_DIGEST, dg, 0),
        OSSL_PARAM_construct_octet_string(OSSL_KDF_PARAM_KEY, (void *)(uintptr_t)ikm, 32),
        OSSL_PARAM_construct_octet_string(OSSL_KDF_PARAM_SALT, (void *)(uintptr_t)salt, 16),
        OSSL_PARAM_construct_octet_string(OSSL_KDF_PARAM_INFO, (void *)(uintptr_t)DEK_INFO, sizeof(DEK_INFO) - 1),
        OSSL_PARAM_construct_end()
    };
    int rc = EVP_KDF_derive(kc, out, 32, ps) == 1 ? 0 : -1;
    EVP_KDF_CTX_free(kc);
    return rc;
}

int64_t tv_aead_encrypt_tv02(const uint8_t *k, size_t kn, const uint8_t *aad, size_t an,
                             const uint8_t *pt, size_t pn, uint8_t *out, size_t cap) {
    if (!k || kn != 32 || !out || an > (size_t)INT_MAX || pn > (size_t)INT_MAX ||
        (uint64_t)pn > TV_GCM_MAX || pn > SIZE_MAX - TV02_OVR) return -1;
    size_t need = pn + TV02_OVR;
    if (cap < need) return -1;
    uint8_t dek[32], kid[8], salt[16], nonce[12];
    EVP_CIPHER_CTX *ctx = NULL; int64_t res = -1; int len = 0, fl = 0;
    if (derive_kid(k, kid) || RAND_bytes(salt, 16) != 1 || RAND_bytes(nonce, 12) != 1 || hkdf_32(k, salt, dek)) goto done;
    memcpy(out, TV02_MAGIC, 4); memcpy(out + 4, kid, 8);
    memcpy(out + 12, salt, 16); memcpy(out + 28, nonce, 12);
    if (!(ctx = EVP_CIPHER_CTX_new())) goto done;
    if (EVP_EncryptInit_ex(ctx, EVP_aes_256_gcm(), NULL, NULL, NULL) != 1 ||
        EVP_CIPHER_CTX_ctrl(ctx, EVP_CTRL_GCM_SET_IVLEN, 12, NULL) != 1 ||
        EVP_EncryptInit_ex(ctx, NULL, NULL, dek, nonce) != 1) goto done;
    if (an > 0 && EVP_EncryptUpdate(ctx, NULL, &len, aad, (int)an) != 1) goto done;
    len = 0;
    if (pn > 0 && EVP_EncryptUpdate(ctx, out + TV02_HDR, &len, pt, (int)pn) != 1) goto done;
    if (EVP_EncryptFinal_ex(ctx, out + TV02_HDR + len, &fl) != 1 || (size_t)(len + fl) != pn) goto done;
    if (EVP_CIPHER_CTX_ctrl(ctx, EVP_CTRL_GCM_GET_TAG, (int)TV02_TAG, out + TV02_HDR + pn) != 1) goto done;
    res = (int64_t)need;
done:
    if (ctx) EVP_CIPHER_CTX_free(ctx);
    OPENSSL_cleanse(dek, 32); OPENSSL_cleanse(kid, 8);
    if (res < 0) OPENSSL_cleanse(out, need);
    return res;
}

int64_t tv_aead_decrypt_tv02(const uint8_t *k, size_t kn, const uint8_t *aad, size_t an,
                             const uint8_t *ct, size_t cn, uint8_t *out, size_t cap) {
    if (!k || kn != 32 || !ct || cn < TV02_OVR || an > (size_t)INT_MAX || cn > (size_t)INT_MAX) return -1;
    if (memcmp(ct, TV02_MAGIC, 4) != 0) return -1;
    size_t pn = cn - TV02_OVR;
    if (cap < pn) return -1;
    uint8_t dek[32], kid[8], tag[TV02_TAG];
    EVP_CIPHER_CTX *ctx = NULL; int64_t res = -1; int len = 0, fl = 0;
    if (derive_kid(k, kid) || CRYPTO_memcmp(kid, ct + 4, 8) != 0 || hkdf_32(k, ct + 12, dek)) goto done;
    memcpy(tag, ct + TV02_HDR + pn, TV02_TAG);
    if (!(ctx = EVP_CIPHER_CTX_new())) goto done;
    if (EVP_DecryptInit_ex(ctx, EVP_aes_256_gcm(), NULL, NULL, NULL) != 1 ||
        EVP_CIPHER_CTX_ctrl(ctx, EVP_CTRL_GCM_SET_IVLEN, 12, NULL) != 1 ||
        EVP_DecryptInit_ex(ctx, NULL, NULL, dek, ct + 28) != 1) goto done;
    if (an > 0 && EVP_DecryptUpdate(ctx, NULL, &len, aad, (int)an) != 1) goto done;
    len = 0;
    if (pn > 0 && EVP_DecryptUpdate(ctx, out, &len, ct + TV02_HDR, (int)pn) != 1) goto done;
    if (EVP_CIPHER_CTX_ctrl(ctx, EVP_CTRL_GCM_SET_TAG, (int)TV02_TAG, tag) != 1) goto done;
    if (EVP_DecryptFinal_ex(ctx, out + len, &fl) != 1 || (size_t)(len + fl) != pn) goto done;
    res = (int64_t)pn;
done:
    if (ctx) EVP_CIPHER_CTX_free(ctx);
    OPENSSL_cleanse(dek, 32); OPENSSL_cleanse(kid, 8);
    if (res < 0 && out && pn > 0) OPENSSL_cleanse(out, pn);
    return res;
}
