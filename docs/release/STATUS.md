# Release status — v1.0.0 ship track

> **Superseded.** This ship track targeted a public `1.0.0` release that was
> never executed. The repository remains **private** and the only tag is
> `v1.0.0-beta.1`. The rest of this page is a historical record of that
> (cancelled) plan.

**Target (historical, not executed):** public **`1.0.0`** (Linear S0–S3).  
**Current package on this branch tip:** see `Cargo.toml` (bumped in S2).  
**Repository:** **private** (never made public; see the note above).  
**Sole archive / irreplaceable live history:** **not claimed** for v1.0.0 — see [`V1_SOLE_ARCHIVE_DECISION.md`](V1_SOLE_ARCHIVE_DECISION.md).

Linear: [JOE-2163](https://linear.app/joe-broadhead/issue/JOE-2163) · project ship track S0–S3.

## What v1.0.0 asserts

- Private CLI/library evidence plane per `docs/VISION.md`
- Read-only multi-provider ingest with sealed raw provenance
- Rebuildable derived projections; provenance deletion with anti-resurrection
- Honest provider support matrix (GA vs experimental) — not eight-way production parity by default
- macOS + Linux first-class; Windows experimental
- Signed/checksummed/SBOM release artifacts
- Fixture soak + private dogfood evidence; verify/restore drills

## What v1.0.0 refuses

- Sole-archive / “delete natives after ingest” recommendations
- Invoice-grade usage/cost accounting
- Hosted SaaS, harness/supervisor, RAG ownership
- Cosign/sigstore as a hard requirement (openssl detached signatures suffice unless later claimed)
- Bit-exact StarTrace fidelity without an upstream-pinned fixture in PROVENANCE

## Historical alpha.4 context

Prior `0.1.0-alpha.4` remediation closed re-audit code P0s (see `AUDIT_REMEDIATION_STATUS.md`, `REAUDIT_REJECT_2026-08-02.md`). That work is the engineering base for 1.0.0; version/docs framing moved from “private RC of 0.1.0” to “1.0.0 with explicit non-claims (private).”

## Live dogfood snapshot (disposable vault evidence)

| Provider | Sources | Raw inserted | Errors |
|----------|---------|--------------|--------|
| claude-code | 669 | 120,999 | 0 |
| pi | 39 | 2,912 | 0 |
| grok | 8 | 8,092 | 0 |
| opencode | 1 | 213,483 | 0 |
| **totals** | **717** | **345,486** | **0** |

Sessions: 2,906 · Events: 330,106 · Blobs: 1,139 · Quarantine: 0 · schema v4 / contract 0.3.1  
Usage disclaimers apply (not invoice-grade).

## Ship gates (S0–S3)

| Gate | Linear | Role |
|------|--------|------|
| Claim freeze | S0 / JOE-2159 | Promise, non-claims, provider GA |
| Live integrity | S1 / JOE-2160 | Soak ship evidence, restore, StarTrace pin, residual demotions |
| Release engineering | S2 / JOE-2161 | Version, artifacts, docs, platforms |
| Review & ship | S3 / JOE-2162 | Freeze review, Joseph GO, publish |

## Calendar soak vs ship

Multi-day live soak (≥500 steps / ≥21 days) remains the **sole-archive qualification** bar. It is **not** a hard blocker for public 1.0.0 while sole-archive stays refused. Progress: `docs/release/SOAK_PROGRESS.md`.

Integrity residuals: [`V1_INTEGRITY_RESIDUALS.md`](V1_INTEGRITY_RESIDUALS.md).

See `docs/release/RC_GATE.md` and `docs/architecture/CLAIM_MATRIX.md`.
