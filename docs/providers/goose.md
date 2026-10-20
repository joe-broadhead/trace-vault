# Provider: Goose

| Field | Value |
|-------|--------|
| Adapter | `goose` |
| Source kind | `sqlite_db` |
| Fingerprint | `goose-sessions-v1` |
| Parser | `0.2.0` |
| Fixture | `fixtures/providers/goose/sessions.db` |
| Support state | **Experimental** |

## Discovery

`~/.local/share/goose/sessions/sessions.db`. The file name must be `sessions.db` and the path must contain `/goose/`. `~/.config/goose` is configuration, not the session store.

## What is stored

`sessions` and `messages` only. Recipe and extension columns are not selected. `session_type` stays on the session payload. There is no parent column, so a `sub_agent` row is not a linked child.

`content_json` is a list of text, `toolRequest`, and `toolResponse` items. A `toolRequest` and a `toolResponse` that share an `id` become a paired tool. Invalid `content_json` is quarantined.

## Privacy

Live sessions may contain secrets. Fixtures are synthetic. Do not commit a copied Goose database.
