# Provider: Pi Durable

| Field | Value |
|-------|--------|
| Adapter | `pi-durable` |
| Source kind | `sqlite_db` |
| Fingerprint | `pi-durable-sqlite-v1` |
| Parser | `0.2.2` |
| Fixture | `fixtures/providers/pi-durable/hr-fixture.sqlite` |
| Class | **Supported** |

This is not the `pi` adapter. `@earendil-works/pi-durable` writes its own SQLite file. Schema-checked against version 1.3.0 (column names and id types).

## Discovery

Store directories match whole path components, and name rules read only the
path below the walk root, never the absolute path. See
[How discovery classifies a file](SUPPORT_MATRIX.md#how-discovery-classifies-a-file).

A `.sqlite`, `.sqlite3`, or `.db` file in a Pi Durable store: `<work>/.harness-relay/pi-durable`, the per-bot `agent-state/<bot>/pi-durable` that harness-relay keeps next to its `state.json`, or the fixture layout `providers/pi-durable`. The walk root may be the store, a directory inside it, or a directory above it. Outside a store, a file whose path below the walk root contains `/pi-durable/sessions/`.

`context-pack --refresh` includes `~/.harness-relay/pi-durable/sessions` when that directory exists, and `<assistant_root>/.harness-relay/pi-durable/sessions` for each `assistant_root` in `~/.harness-relay/bots/*.toml` when that directory exists. Comments are ignored. A leading `~/` in `assistant_root` expands to the home directory. `~user` is not expanded. Retired profile directories are not scanned. The per-bot `agent-state` store is not a refresh or enroll root; ingest it with `--root`, for example `--root ~/.harness-relay/agent-state`.

## What is stored

Conversation and entry ids are numbers or strings. The root conversation is the lowest `rowid` with no `parent.conversationId`. Its native session id is the stem of the source file, which is the id harness-relay resumes. The ingest snapshot is not that name. Any other conversation keeps its decimal id. `parent.conversationId` is `parent_session_id` and is the branch this adapter emits. `owner` stays on the conversation payload and is not a parent or a subagent. `tasks`, `submissions`, and `documents` are not read.

Every conversation is read to map ids, so an entry read in a later batch than its conversation keeps that conversation's session.

A conversation or entry rewritten in place (for example `head` or the record) is found by its content and becomes one new raw observation of its coordinate.

Entries are events. `model` content with `type: toolCall` and a `toolResult` message pair on the call id. A record that is not JSON is quarantined.

## Privacy

Live sessions may contain secrets. Fixtures are synthetic. Do not commit a copied Pi Durable database.
