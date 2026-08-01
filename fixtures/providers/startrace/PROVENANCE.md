# StarTrace fixture provenance (audit re-P0-17)

## Status

These journals are **synthetic / generator-derived** fixtures used for adapter
conformance and CI. They are **not** dumps from a pinned upstream StarTrace
binary release.

| File | Purpose |
|------|---------|
| `journal.sqlite3` | Minimal valid session + seq chain for happy-path ingest |
| `journal-corrupt.sqlite3` | Corruption cases for verify/quarantine paths |

## Generator

Primary generator (when regenerating):

```bash
python3 scripts/gen_startrace_fixture.py
```

Document the generator revision (git blob of the script) in the commit message
whenever fixtures are regenerated.

## Upstream pin (required for release claims)

Before claiming StarTrace fidelity against a real product binary:

1. Pin an upstream StarTrace commit/tag SHA in this file.
2. Build that exact binary.
3. Capture a redacted journal from a disposable sandbox.
4. Replace or dual-track fixtures with the captured file + SHA256.

Until that pin exists, StarTrace support is **fixture-backed only** — not a
claim of bit-exact fidelity to any shipping StarTrace release.

## Upstream pin (fill when available)

```text
upstream_repo:   (unset)
upstream_commit: (unset)
binary_sha256:   (unset)
capture_date:    (unset)
```
