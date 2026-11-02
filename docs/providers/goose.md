# Provider: Goose

| Field | Value |
|-------|--------|
| Adapter | `goose` |
| Source kind | `sqlite_db` |
| Fingerprint | `goose-sessions-v1` |
| Parser | `0.2.2` |
| Fixture | `fixtures/providers/goose/sessions.db` |
| Support state | **Supported** |

Schema check on 2026-10-20 against Goose 1.54.0. `--version` still printed 1.54.0 on 2026-10-21. That check read column and key names only. It is not the GA dogfood set.

## Discovery

Paths are matched below the walk root, never as an absolute path. See
[How discovery classifies a file](SUPPORT_MATRIX.md#how-discovery-classifies-a-file).

The file name must be `sessions.db`, and the path must contain `/goose/sessions/sessions.db` or, for fixtures, `/providers/goose/`. `~/.config/goose` is configuration, not the session store.

`context-pack --refresh` includes `~/.local/share/goose/sessions` when that directory exists.

## What is stored

`sessions` and `messages` only. A session updated in place is found by its `updated_at` and column lengths, a message by its content; each changed row becomes one new raw observation of its coordinate. Recipe and extension columns are not selected. There is no parent column, so a `sub_agent` row is not a linked child. `session_type` and `name` stay on the session metadata. A later message does not clear those keys.

`content_json` is a list of text, `toolRequest`, and `toolResponse` items. The tool name is `toolCall.value.name`, then `toolCall.name`. A request and a response that share an `id` become one paired tool. The response status is `toolResult.status` (`success` or `error`) when that field is present, otherwise `result`. `created_timestamp` is integer unix seconds (milliseconds are also read) and is stored as RFC3339 UTC. `sessions.created_at` is the session start; RFC3339 and SQLite `YYYY-MM-DD HH:MM:SS` text are normalised to RFC3339 UTC. Invalid `content_json` is quarantined.

## Privacy

Live sessions may contain secrets. Fixtures are synthetic. Do not commit a copied Goose database.
