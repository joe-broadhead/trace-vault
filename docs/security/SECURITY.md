# Security policy

## Reporting
Email the repository owner privately. Do not open public issues with exploit details.

## Supported versions
Current **Blood `0.0.25`** edition (`VERSION` `1.0.0`); security fixes land on `master`. Historical Rust `1.0.0` source is preserved on branch `rust-archive` (tag `rust-archive-9431342`).

## Hardening checklist
- [x] Private filesystem modes (`0o700`/`0o600`, `O_NOFOLLOW`/`O_EXCL` atomic `fsync`ed writes in `tv/c/tv_posix.c`)
- [x] OpenSSL `EVP` `TV02` (`aes-256-gcm-v2`) HKDF-SHA256 + AAD-bound encryption at rest (`encrypt-key` / `encrypt-key --migrate`, `encryption_scope = "full"` eliminates plaintext payloads and FTS unless `--allow-plaintext-fts`; operational metadata such as `cwd`, `file_effects.path`, repo/source paths, hostname, username, tool names, model names, and timestamps remains plaintext in SQLite)
- [x] Linear-time multi-stage secret redaction (`tv/redact.blood`) and redacted support bundles
- [x] Path hostility and confinement checks (`discover` rejects empty and `..` segments, symlinks, and escapes outside configured roots via `realpath` + `--exclude-root`; it does not block `$HOME` or `/`)
- [x] Transitive handoff-cascade and dual-provenance tombstone deletion
- [x] Zero third-party Blood package dependencies (no `deps` field in `tv/package.blood`), thin `< 1,000`-LOC `-Werror` C shim (`tv/c/{tv_abi.h,tv_sqlite.c,tv_crypto.c,tv_zstd.c,tv_posix.c}`), ASan/UBSan in CI
- [x] Zero `.Net` capability and zero network symbols in binary (enforced by `make seal`)

## Key management
- Default key path: `$VAULT/keys/master.key` (mode `0600`, raw 32-byte safe before trimming 64-hex keys)
- Override: `TRACE_VAULT_KEY_FILE`
- Never commit keys; never store keys inside `blobs/`
- See root [`SECURITY.md`](https://github.com/joe-broadhead/trace-vault/blob/master/SECURITY.md) for the full `TV02` boundary specification.
