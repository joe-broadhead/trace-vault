# Security Policy

See also:

- [`docs/security/SECURITY.md`](docs/security/SECURITY.md)
- [`docs/security/THREAT_MODEL.md`](docs/security/THREAT_MODEL.md)

## Reporting

Do not open public issues with exploit details or real vault traces. Contact the repository owner privately via GitHub Security Advisories or private channel.

## Encryption-at-Rest Boundary (`aes-256-gcm-v2` / `TV02`)

When encryption is enabled via `trace-vault encrypt-key` (or `encrypt-key --migrate` on an existing unencrypted vault):

- **Library:** OpenSSL `libcrypto` (`EVP_aes_256_gcm`, `HKDF-SHA256`, `RAND_bytes`, `OPENSSL_cleanse`, `CRYPTO_memcmp`). No hand-rolled cryptography is used.
- **Format:** `TV02 || key_id[8] || salt[16] || nonce[12] || ct || tag[16]`, with per-blob HKDF-derived 256-bit DEK and mandatory AAD binding `TV02|<vault_id>|<obj_id>|<content_hash_hex>|aes-256-gcm-v2`.
- **SQLite plaintext policy (`encryption_scope = "full"` by default):**
  - Eliminates plaintext *payloads and FTS*:
    - `raw_records.native_json` is `NULL` (all raw payloads stored as `TV02` blobs under `blobs/<hh>/<sha256>`).
    - `events.payload_json` holds only a `blob_ref` JSON pointer; event bodies are stored as `TV02`-encrypted blobs.
    - `search_docs`, `search_fts`, and `turns.summary` remain empty by default. `search` scans decrypted event payloads in memory unless the operator explicitly opts in with `rebuild --allow-plaintext-fts` (visibly surfaced by `status` and `verify`).
  - Operational metadata remains plaintext in SQLite (`cwd`, `file_effects.path`, repo/source paths, hostname, username, tool names, model names, and timestamps).
- **Key hygiene:** Keys are loaded from `TRACE_VAULT_KEY_FILE` or `<vault>/keys/master.key` with `O_NOFOLLOW`, regular-file check, and strict `0600` (`(mode & 0077) == 0`) enforcement. Raw 32-byte keys are accepted verbatim before whitespace trimming for 64-character hex keys.
- **Redaction:** `tv/redact.blood` provides linear-time multi-stage secret redaction (JSON, escaped JSON, nested objects, YAML/multiline, dotenv, PEM private keys, URL userinfo, `Authorization` headers, modern AI/cloud token prefixes), verified by adversarial tests. Treat redaction as defense-in-depth, not a formal proof against arbitrary obfuscated secrets.
- **Backup & deletion:** Backups write a manifest-verified bundle (`vault.sqlite3`, all live `blobs/`, `manifest.json` with SHA-256 + `key_fingerprint`); `master.key` is excluded unless `--include-key-dangerously` is passed. `delete` cascades across `handoff` edges, respects dual-provenance `occurrences`, removes `blobs` rows inside the transaction, drains unlinks via `openat`+`unlinkat`, runs FTS5 `optimize`, `VACUUM`, and `wal_checkpoint(TRUNCATE)`.

## Binary Isolation & Supply Chain

- `tv/package.blood` declares `caps: [.Env, .Fs, .Stdio, .Clock, .Random, .Process]` with **no `.Net` capability** and no `deps` field (zero third-party Blood package dependencies).
- `make seal` verifies zero network symbols (`socket`, `connect`, `bind`, `listen`, `accept`, `getaddrinfo`) in the release binary `./tv/trace-vault`.
- Historical Rust `1.0.0` source and Cargo dependencies are preserved on branch `rust-archive` (tag `rust-archive-9431342`).

## Note on Blood `0.0.25`

Blood `0.0.25` is an early pre-alpha compiler/stdlib. All cryptographic primitives and SQLite/zstd operations are intentionally delegated to audited C libraries (`libcrypto`, `libsqlite3`, `libzstd`) behind a strictly `< 1,000`-line `-Werror` C shim gated by ASan/UBSan in CI.
