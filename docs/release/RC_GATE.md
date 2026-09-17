# Release gate — v1.0.0

**Ship target:** public **`1.0.0`**.  
**Sole-archive / irreplaceable live history:** **REJECT** (not a v1.0.0 claim).  
**Repository visibility:** private until Joseph GO on Linear S3; no automation may change visibility.

Linear: S0–S3 · STATUS companion: `docs/release/STATUS.md`.

## Verdict classes

| Intended use | v1.0.0 decision |
|--------------|-----------------|
| Private engineering | Allowed |
| Synthetic fixtures | Allowed |
| Disposable copies of native stores | Allowed with caution |
| Public open-source release of the CLI/library | Allowed after S3 GO |
| Sole lossless archive / delete natives | **Rejected** |
| Invoice-grade billing | **Rejected** |

## Hard gates for public 1.0.0

- [ ] S0 claim freeze (STATUS / CLAIM_MATRIX / provider GA / sole-archive language)
- [ ] S1 integrity residuals closed or demoted with documented non-claims
- [ ] StarTrace PROVENANCE upstream pin **or** StarTrace kept experimental
- [ ] S2: version `1.0.0`, CI/dual-build green, artifacts (checksums/SBOM/openssl sign), docs truthful
- [ ] S3: freeze tip re-review, Joseph GO, tag `v1.0.0`, clean macOS+Linux install

## Soft / post-release (not sole-archive blockers for 1.0.0)

- Live soak ≥500 steps / ≥21 calendar days (required before any sole-archive language upgrade)
- Cosign/sigstore public-trust signatures
- Full O(raw) verify performance productization
- Third-party firm audit (first-party structured review acceptable for 1.0.0)

## Remediation history (alpha.4)

Code P0s from `REAUDIT_REJECT_2026-08-02.md` items 1–20, 22–23 closed on prior tips. Residual calendar soak + publication are tracked in Linear S1/S3, not as silent alpha.4 RC approval.

## Publication

Joseph only. Closing Linear issues ≠ public. Tag and GitHub Release attach S2 artifacts after GO.
