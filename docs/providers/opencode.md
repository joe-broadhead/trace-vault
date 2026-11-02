# Provider: OpenCode

| Field | Value |
|-------|--------|
| Adapter | `opencode` |
| Source kind | `sqlite_db` |
| Fingerprint family | `opencode-sqlite-v1:*` (tableset-derived) |
| Parser | `0.2.2` |
| Fixture | `fixtures/providers/opencode/opencode.db` |
| Class | **GA** |

## Discovery

Store directories match whole path components, and name rules read only the
path below the walk root, never the absolute path. See
[How discovery classifies a file](SUPPORT_MATRIX.md#how-discovery-classifies-a-file).

Any SQLite file (`.db`, `.sqlite`, `.sqlite3`) in `~/.local/share/opencode`, except under its `snapshot/` directory, which is not walked. Outside that directory, a file named `opencode.db`, or a `.db` file whose path below the walk root contains `opencode`.

`context-pack --refresh` also includes a harness-relay bot store when
`~/.harness-relay/bots/*.toml` sets `assistant_root` and either
`<assistant_root>/.home/.local/share/opencode` or
`<assistant_root>/.local/share/opencode` exists. A bot database often has only
the OpenCode 2 tables. See [Harness parity](HARNESS_PARITY.md).

## Semantics
- Live DB read via **online backup snapshot** (never write native)
- Rows updated in place (a streaming `part`, a session's `time_updated`) are found by their `time_updated` and column lengths, or by content for the `event` table, which has no clock. Each becomes one new raw observation of its coordinate; unchanged rows are not read again
- Legacy vs current table layouts may report partial if fingerprint drifts
- `session.parent_id` and `session_v2.parent_id` are the session parent. `fork_session_id` is not. A later message row does not clear a parent already stored.
- Schema-checked against OpenCode v2.0.26.

## Times
OpenCode stores unix milliseconds. They become RFC3339 UTC with millisecond precision:

- `session.time_created` and `session_v2.time_created` are the session start. No end time is recorded, because an OpenCode session has none.
- `message.time_created` is the message event time, then `data.time.created`.
- `part.time_created` is the part event time, then `data.time.start`. The column is read beside the row and is not added to the stored part projection.
- `session_message.time_created` is the v2 message event time.
- Rows of the `event` table carry no time.
