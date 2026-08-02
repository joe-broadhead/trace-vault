# StarTrace fixture provenance (JOE-2168)

## Status

| File | Origin |
|------|--------|
| `journal.sqlite3` | Synthetic generator (`scripts/gen_startrace_fixture.py`) — CI happy path |
| `journal-corrupt.sqlite3` | Synthetic generator — corruption cases |
| `journal-upstream-pin.sqlite3` | **Captured via StarTrace library/binary API** (pinned below) |

## Upstream pin

```text
upstream_repo:   https://github.com/joe-broadhead/prototyping (path active/md-stack/star-trace)
upstream_tree:   8f517072a2ddf5bb736136e377aeed9b4120387d
upstream_version: 0.2.0-alpha.0 (Cargo.toml)
binary_sha256:   7bb9eeca11189c5b8249da846107785f01044c5f7fe5d8b267f72d62500b9c32
capture_date:    2026-08-02
capture_journal_sha256: 4d9da7e1a58ec54db5be045209576513c1e671dbfd55c1acfed21d4ecc95e965
capture_method:  SqliteSessionStore.append(SessionStarted) via release star-trace crate API
                 (same schema path as CLI binary `star-trace`)
```

## Capture procedure (reproducible)

```bash
# Build StarTrace (requires rustc 1.96 per its rust-toolchain.toml)
cd /path/to/md-stack/star-trace
cargo build --release

# One-off capture helper (see Linear JOE-2168 evidence) that links star-trace
# and appends a SessionStarted entry, writing journal.sqlite3.

cp "$OUT/journal.sqlite3" \
  /path/to/trace-vault/fixtures/providers/startrace/journal-upstream-pin.sqlite3
shasum -a 256 target/release/star-trace \
  fixtures/providers/startrace/journal-upstream-pin.sqlite3
```

## Generator (synthetic only)

```bash
python3 scripts/gen_startrace_fixture.py
```

Document the generator revision whenever synthetic fixtures are regenerated.

## Product claim

With this pin, StarTrace adapter tests may cite a real upstream schema/binary
identity. StarTrace remains **Experimental** in the v1.0.0 SUPPORT_MATRIX until
broader live dogfood coverage expands; the pin removes the “generator-only”
blocker for release honesty.
