# v0.1.0-rc.1 release candidate gate

**Status:** technical gate prepared — **publication requires Joseph's explicit approval**.  
**Visibility rule:** repository must remain private; no automation may change visibility.

## Frozen identity

| Field | Value |
|-------|--------|
| Version | `0.1.0-rc.1` |
| Git SHA | `10dd909b2258fb09b024cef55eae194935cead8a` (M5 landing commit; re-stamp after optional tag) |
| Tag | `v0.1.0-rc.1` (optional private tag; Joseph only) |
| Artifact dir | `dist/trace-vault-0.1.0-rc.1/` |
| Built by | `./scripts/release-candidate.sh` |
| Local RC archive (aarch64-apple-darwin) | `dist/trace-vault-0.1.0-rc.1-aarch64-apple-darwin.tar.gz` |
| Local archive SHA-256 (pre-freeze dirty tree) | `1165bc4ddb01b7c6f2ab2e8156ae7860bce1d4ac0a5f907fdb83d8341f6f327a` — re-run script on clean checkout for final publish evidence |

## Evidence checklist

### Milestones
- [x] M1 lossless core
- [x] M2 eight providers
- [x] M3 product CLI / search / lineage
- [x] M4 security / reliability / scale
- [x] M5 docs / packaging / RC tooling

### Automated gates (local `./scripts/release-candidate.sh`, 2026-07-30)
- [x] `cargo test --workspace --locked` (29 unit/integration tests + property/scale)
- [x] `cargo clippy -D warnings`
- [x] `cargo fmt --check`
- [x] `trace-vault conformance` (smoke path)
- [x] Fixture ingest + `verify` (raw=61, quarantine=1 expected corrupt StarTrace)
- [x] Archive + `SHA256SUMS` + SPDX-lite SBOM + `PROVENANCE.json`

### Providers (truthful claims)
| Provider | Fixture | Conformance path |
|----------|---------|------------------|
| Pi | fixtures/providers/pi | adapter normalize |
| Claude Code | fixtures/providers/claude-code | adapter normalize |
| Codex | fixtures/providers/codex | adapter normalize |
| Grok | fixtures/providers/grok | adapter normalize |
| OpenCode | fixtures/providers/opencode | SQLite batch |
| Hermes | fixtures/providers/hermes | SQLite batch (no FTS ingest) |
| OpenClaw | fixtures/providers/openclaw | SQLite + JSONL |
| StarTrace | fixtures/providers/startrace | hash-chain + corrupt quarantine |

### Security / recovery
- [x] Threat model published
- [x] SECURITY.md disclosure path
- [x] Private FS defaults tested
- [x] Encryption optional + tests
- [x] Support bundle redacted
- [x] Backup/restore tests
- [ ] Independent human security review _(Joseph or designate)_
- [ ] Multi-day soak _(operator; optional before public)_

### Supply chain
- [x] `--locked` builds
- [x] deny.toml license allowlist
- [x] SBOM generator (`scripts/generate-sbom.py`)
- [x] Third-party notices (`scripts/generate-third-party-notices.sh`)
- [x] Checksums in release script
- [ ] Cosign/GPG signature _(skipped for rc.1; optional)_
- [ ] Clean-machine install from `dist/` archive _(operator)_

### Documentation truthfulness
- [x] README matches commands
- [x] Limitations explicit (not SaaS, redaction imperfect, Windows secondary)
- [x] Publication boundary documented

## Residual honesty (known before public)

- Redaction is heuristic; not a perfect secret scanner.
- Windows is secondary; primary qualification is macOS + Linux.
- No multi-day soak evidence yet.
- No signed release artifacts (cosign) for rc.1.
- Repo must stay **private** until Joseph approves and flips visibility manually.

## Joseph decision

```
[ ] APPROVE candidate as public-release-ready (still private until you flip visibility)
[ ] REJECT — list blockers: _______________
```

**Only after APPROVE:** Joseph may manually set GitHub visibility to public and authorize the first GitHub Release / package publish.

Signature / date: ______________________
