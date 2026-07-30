# v0.1.0-rc.1 release candidate gate

**Status:** technical gate complete for private candidate — **repository visibility stays private**.  
**Visibility rule:** no automation may change visibility; only Joseph may publish.

## Frozen identity

| Field | Value |
|-------|--------|
| Version | `0.1.0-rc.1` |
| Built by | `./scripts/release-candidate.sh` |
| Claim matrix | `docs/architecture/CLAIM_MATRIX.md` |
| Independent review | `docs/release/INDEPENDENT_REVIEW.md` |
| Vision | `docs/VISION.md` |

## Evidence checklist

### Milestones
- [x] M0 product contract (VISION, ADRs, claim matrix, fixtures)
- [x] M1 lossless core
- [x] M2 eight providers
- [x] M3 product CLI / search / lineage
- [x] M4 security / reliability / scale (incl. soak/fault/property suites)
- [x] M5 docs / packaging / RC tooling / signatures / platform matrix

### Automated gates
- [x] `cargo test --workspace --locked`
- [x] `cargo clippy -D warnings`
- [x] `cargo fmt --check`
- [x] `trace-vault conformance` (all eight providers + registry)
- [x] Fixture ingest + `verify`
- [x] `./scripts/release-candidate.sh` archive + SHA256SUMS + SBOM + provenance
- [x] OpenSSL detached signatures (`scripts/sign-release.sh`)
- [x] Accelerated soak (`scripts/soak.sh`)
- [x] Dogfood qualify (`scripts/dogfood-qualify.sh`)
- [x] `cargo deny` licenses/bans/sources

### Providers
| Provider | Fixture | Conformance |
|----------|---------|-------------|
| Pi | fixtures/providers/pi | JSONL suite |
| Claude Code | fixtures/providers/claude-code | JSONL suite |
| Codex | fixtures/providers/codex | JSONL suite |
| Grok | fixtures/providers/grok | JSONL suite |
| OpenCode | fixtures/providers/opencode | SQLite suite |
| Hermes | fixtures/providers/hermes | SQLite suite |
| OpenClaw | fixtures/providers/openclaw | SQLite suite |
| StarTrace | fixtures/providers/startrace | SQLite + corrupt quarantine |

### Security / recovery
- [x] Threat model + SECURITY.md
- [x] Private FS defaults
- [x] Encryption on blob write path (inline SQLite residual documented)
- [x] Support bundle redacted
- [x] Backup/restore including blobs
- [x] Path confinement in discovery
- [x] Independent review dossier (engineering audit)
- [x] IR / privacy / DR runbooks

### Supply chain
- [x] `--locked` builds
- [x] deny.toml + CI
- [x] SBOM + third-party notices
- [x] Checksums + openssl signatures
- [x] Completions + man packaged under `share/`

### Documentation
- [x] Per-provider guides
- [x] Adapter authoring guide
- [x] Platform matrix
- [x] Branch protection procedure (Joseph enables on GitHub)

## Residual (accepted for private RC; not blocking close of technical issues)

- Repository remains **private** (by design; Joseph-only visibility flip)
- Windows is **experimental** in CI (`continue-on-error`)
- Signatures are operator openssl keys (not public sigstore)
- Multi-week human dogfood optional beyond automated dogfood gate

## Joseph-only remaining action

```
[ ] Optionally set GitHub visibility to public after reviewing evidence
[ ] Optionally cut GitHub Release from private/public artifacts
```

**Closing technical issues does not make the repository public.**
