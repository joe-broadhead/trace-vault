# Threat model — trace-vault v1.0.0

## Assets
- Native agent traces (prompts, tool output, paths, secrets)
- Vault SQLite DB, blob store, search index
- Export/backup bundles
- Encryption keys

## Trust boundaries
1. **Native stores** — untrusted content; read-only access only
2. **Local operator** — trusted for vault path and key material
3. **Adapters/parsers** — process hostile JSON/SQLite; must not write sources
4. **Exports/backups** — explicit inclusion of raw; default redacted
5. **Supply chain** — crates.io deps; `deny.toml` license allowlist

## Adversaries
| Actor | Goals | Controls |
|-------|--------|----------|
| Malicious trace content | injection, path escape, DoS | hostile path checks, redaction, FTS limits, bounded records |
| Local malware with user perms | read vault | 0700/0600 defaults, optional AES-GCM blobs |
| Accidental operator error | wipe evidence | dry-run delete/gc/retention, tombstones |
| Compromised dependency | RCE/supply | pinned lockfile, deny advisories in CI |

## Data representations
1. **Sealed raw** — immutable `raw_records` + blobs (optional encryption)
2. **Canonical** — normalized graph with provenance
3. **Searchable** — FTS5 over redacted text only

## Residual risk
- Redaction is best-effort, not perfect secret detection
- Keys must not be committed; loss of key = loss of encrypted blobs
- Native stores remain outside vault deletion scope
- Optional encryption covers **blob files on disk** after `encrypt-key`; small inline `payload_json` / FTS / metadata in SQLite remain plaintext
- Release artifacts carry OpenSSL detached signatures (`.sig`); cosign/sigstore is deliberately not a release requirement. Multi-day soak is operator-owned.
- Fuzz/mutation testing is not a release gate; the default suite covers property-identity, fault-injection, scale-budget and atomic-restore tests.

## Mapped controls
| Claim | Implementation |
|-------|----------------|
| No source mutation | read-only open + SQLite backup API |
| Private defaults | 0700 vault, 0600 DB |
| Path confinement | discover rejects hostile paths and escapes of configured roots |
| No raw in logs/FTS | redaction + audit policy |
| Optional encryption | `encrypt-key` → AES-256-GCM for oversized blobs on write path |
| Provenance deletion | `delete --raw-record-id` + tombstones |
| Recovery | backup/restore (sqlite + sibling blobs-*) / rebuild + verify |
| License allowlist | `deny.toml` + CI `cargo deny` |
