# Private RC gate result (JOE-1449) — 2026-08-01

## Publication decision

| Channel | Decision |
|---------|----------|
| Private local RC artifact | **PASS** (built, checksummed, openssl-signed) |
| GitHub public / crates / open-source | **NOT APPROVED** |
| Product sole archive claim | **NOT APPROVED** |

**No automation changed repository visibility.** Package remains `0.1.0-alpha.4`.

## Tree / artifact

| Field | Value |
|-------|--------|
| Version | `0.1.0-alpha.4` |
| Target | `aarch64-apple-darwin` |
| Archive | `dist/trace-vault-0.1.0-alpha.4-aarch64-apple-darwin.tar.gz` |
| SHA256 | `e25deae00cf9b3047956ba19972920d783ccd92603eeac4ea17f0866f3ae0815` |
| Provenance | `dist/trace-vault-0.1.0-alpha.4/PROVENANCE.json` |
| SBOM | `dist/trace-vault-0.1.0-alpha.4/sbom/sbom.spdx.json` |
| Signatures | `*.sig` beside archive (openssl detached; key `.signing/rc-signing.pub.pem`) |

## Gate steps executed

| Step | Result |
|------|--------|
| `cargo test --workspace --locked` | Pass |
| `cargo clippy -D warnings` | Pass (after lint cleanup) |
| `cargo fmt --check` | Pass (after fmt) |
| Release build `tv-cli` | Pass |
| Fixture smoke init/ingest/verify | `ok=true` |
| Accelerated soak 15 cycles | `passed: true` |
| RC drills backup/restore/reingest | `dist/rc-drills-report.json` passed |
| Independent review (JOE-1447) | Accept private alpha; reject public |

## Still required before **public** RC

1. Live soak ≥500 steps / 21 days (`docs/release/SOAK.md` + launchd agent installed).
2. Joseph explicit sign-off to open-source / publish.
3. Optional external security firm review.
4. Protected main / cosign public-trust if going public.

## Operator sign-off

| Role | Decision |
|------|----------|
| Gate runner (agent) | Private artifact **PASS**; public **HOLD** |
| Joseph Broadhead | _Required for any public publication_ |
