# Provider: OpenCode

| Field | Value |
|-------|--------|
| Adapter | `opencode` |
| Source kind | `sqlite_db` |
| Fingerprint family | `opencode-sqlite-v1:*` (tableset-derived) |
| Parser | `0.2.0` |
| Fixture | `fixtures/providers/opencode/opencode.db` |
| Support state | **tested** (fixture DB batch) |

## Discovery
`~/.local/share/opencode/opencode.db` (filename `opencode.db`).

`context-pack --refresh` also includes a harness-relay bot store when
`~/.harness-relay/bots/*.toml` sets `assistant_root` and either
`<assistant_root>/.home/.local/share/opencode` or
`<assistant_root>/.local/share/opencode` exists. A bot database often has only
the OpenCode 2 tables. See [Harness parity](HARNESS_PARITY.md).

## Semantics
- Live DB read via **online backup snapshot** (never write native)
- Legacy vs current table layouts may report partial if fingerprint drifts
