# Provider: OpenCode

| Field | Value |
|-------|--------|
| Adapter | `opencode` |
| Source kind | `sqlite_db` |
| Fingerprint family | `opencode-sqlite-v1:*` (tableset-derived) |
| Parser | `0.2.1` |
| Fixture | `fixtures/providers/opencode/opencode.db` |
| Support state | **tested** (fixture DB batch) |

## Discovery

Paths are matched below the walk root, never as an absolute path. See
[How discovery classifies a file](SUPPORT_MATRIX.md#how-discovery-classifies-a-file).

`~/.local/share/opencode/opencode.db` (filename `opencode.db`).

`context-pack --refresh` also includes a harness-relay bot store when
`~/.harness-relay/bots/*.toml` sets `assistant_root` and either
`<assistant_root>/.home/.local/share/opencode` or
`<assistant_root>/.local/share/opencode` exists. A bot database often has only
the OpenCode 2 tables. See [Harness parity](HARNESS_PARITY.md).

## Semantics
- Live DB read via **online backup snapshot** (never write native)
- Legacy vs current table layouts may report partial if fingerprint drifts
- `session.parent_id` and `session_v2.parent_id` are the session parent. `fork_session_id` is not. A later message row does not clear a parent already stored.
- OpenCode v2.0.26 was schema-checked on 2026-10-20. That check does not move the GA class.
