# Provider: Pi Durable

| Field | Value |
|-------|--------|
| Adapter | `pi-durable` |
| Source kind | `sqlite_db` |
| Fingerprint | `pi-durable-sqlite-v1` |
| Parser | `0.2.0` |
| Fixture | `fixtures/providers/pi-durable/hr-fixture.sqlite` |
| Support state | **Experimental** |

This is not the `pi` adapter. `@earendil-works/pi-durable` writes its own SQLite file.

## Discovery

A `.sqlite`, `.sqlite3`, or `.db` file whose path contains `/pi-durable/sessions/` or, for fixtures, `/providers/pi-durable/`.

`context-pack --refresh` includes `~/.harness-relay/pi-durable/sessions` when that directory exists, and `<assistant_root>/.harness-relay/pi-durable/sessions` for each `assistant_root` in `~/.harness-relay/bots/*.toml` when that directory exists. The same profile scan as OpenCode applies: comments ignored, tilde not expanded, retired directories not scanned.

## What is stored

The file stem is the native session id harness-relay resumes. The root conversation (lowest row with no parent) uses that stem. Any other conversation keeps its own id and records `parent.conversationId` as `parent_session_id`. That parent link is the branch and subagent relationship this adapter emits. The owner task stays on the conversation payload.

Entries are events. `model` content with `type: toolCall` and a `toolResult` message pair on the call id. A record that is not JSON is quarantined.

## Privacy

Live sessions may contain secrets. Fixtures are synthetic. Do not commit a copied Pi Durable database.
