# v1.0.0 release artifacts (JOE-2172)

Built on this tip via `./scripts/release-candidate.sh`.

| Item | Location |
|------|----------|
| Archive (local `dist/`, gitignored) | `dist/trace-vault-1.0.0-aarch64-apple-darwin.tar.gz` |
| SHA256 | `artifacts-1.0.0/trace-vault-1.0.0-aarch64-apple-darwin.tar.gz.sha256` |
| OpenSSL detached sigs | `artifacts-1.0.0/*.sig` |
| SBOM | `artifacts-1.0.0/sbom.spdx.json` |
| Provenance | `artifacts-1.0.0/PROVENANCE.json` |
| Full inventory | `artifacts-1.0.0.json` |

Private signing key stays in `.signing/` (gitignored). Cosign/sigstore not required for v1.0.0 claim freeze.
