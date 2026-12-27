# Threat model — trace-vault (Blood `0.0.25` edition)

## Assets
- Native agent traces (prompts, tool output, paths, secrets)
- Vault SQLite DB, content-addressed blob store (`blobs/<hh>/<sha256>`), search index
- Export/backup bundles (`manifest.json` SHA-256 verified)
- Encryption keys (`keys/master.key` / `TRACE_VAULT_KEY_FILE`)

## Trust boundaries
1. **Native stores** — untrusted content; read-only access only (`file:...?mode=ro`, `SQLITE_DBCONFIG_DEFENSIVE=1`, `trusted_schema=OFF`)
2. **Local operator** — trusted for vault path and key material
3. **Adapters/parsers** — Blood `0.0.25` (`tv/adapters.blood`) processes hostile JSON/SQLite; untrusted parsing never runs in C (`tv/c/` is `< 1,000` LOC of thin wrappers only)
4. **Exports/backups** — explicit inclusion of raw; default redacted; `master.key` excluded from backups unless `--include-key-dangerously`
5. **Supply chain** — no `deps` field in `tv/package.blood` (zero third-party Blood package dependencies); pinned Blood `0.0.25` installer with SHA-256 verification and full-SHA pinned GitHub Actions (`scripts/check_action_pins.sh`); audited system libraries (`libsqlite3`, OpenSSL `libcrypto`, `libzstd`) listed in `THIRD_PARTY_NOTICES.md`

## Adversaries
| Actor | Goals | Controls |
|-------|--------|----------|
| Malicious trace content | injection, path escape, DoS | hostile path checks, `tv/redact.blood`, bounded `TV_MAX_RECORD_BYTES` `pread` reader, `TV_MAX_BATCH_SIZE` |
| Local malware with user perms | read vault | `0700`/`0600` defaults, `O_NOFOLLOW`/`O_EXCL`, OpenSSL `EVP` `TV02` (`aes-256-gcm-v2`) full encryption |
| Accidental operator error | wipe evidence | dry-run `delete`/`gc`/`retention`, tombstones, manifest-verified atomic restore |
| Compromised dependency / exfiltration | RCE / network egress | zero third-party Blood deps, `< 1,000`-LOC `-Werror` C shim with ASan/UBSan, zero `.Net` capability, `make seal` verifies zero network symbols |

## Data representations

See the [PRIVACY.md Representations table](../runbooks/PRIVACY.md) for the three
layers. When encryption is enabled (`encryption_scope = "full"`), plaintext *payloads and FTS* are eliminated: `raw_records.native_json`
is `NULL`, event payloads live in `TV02`-encrypted blobs, and `search_docs` / `search_fts` /
`turns.summary` stay empty unless the operator explicitly opts into `rebuild --allow-plaintext-fts`
(surfaced by `status` and `verify`). Operational metadata (`cwd`, `file_effects.path`, repo/source paths, hostname, username, tool names, model names, and timestamps) remains plaintext in SQLite.

## Residual risk
- Redaction is defense-in-depth, not a formal proof against arbitrary obfuscated secrets
- Keys must not be committed; loss of key = loss of all `TV02`-encrypted payloads
- Native stores remain outside vault deletion scope
- Blood `0.0.25` is a pre-alpha compiler/stdlib; cryptography, SQLite, and zstd are delegated to audited C libraries (`libcrypto`, `libsqlite3`, `libzstd`) behind the CI-sanitized thin C shim
- Release artifacts carry OpenSSL detached signatures (`.sig` via `scripts/sign-release.sh`); multi-day live soak is operator-owned
- Historical Rust `1.0.0` threat context and source are preserved on branch `rust-archive` (tag `rust-archive-9431342`)

## Mapped controls

See [CLAIM_MATRIX.md](../architecture/CLAIM_MATRIX.md) for the
claim→implementation mapping. One control is unique to this threat model:

- **Path confinement** — `discover` rejects empty paths and `..` segments (`tv/ingest.blood`), ignores symlinks, and confines walks to configured roots via `realpath` + `--exclude-root`; it does not block `$HOME` or `/`.
