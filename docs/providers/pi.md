# Provider: Pi

| Field | Value |
|-------|--------|
| Adapter | `pi` |
| Source kind | `jsonl_file` |
| Fingerprint | `pi-jsonl-v3` |
| Parser | `0.2.1` |
| Fixture | `fixtures/providers/pi/session.jsonl` |
| Support state | **tested** (fixture + JSONL normalize suite) |

## Discovery
Conventional: `~/.pi/agent/sessions/**/*.jsonl`. Outside a `.pi` store, a path
below the walk root that contains `/pi/`.

## Semantics
- Session/event identity from native session + message ids when present
- Unknown fields retained in raw `native_json`
- Branches: `parentId` is stored as `parent_event_id`
- Pi 1.3.0 stores a tool call on `message.content[]` (`type: toolCall`). A tool result is `message.role` `toolResult` with `message.toolCallId`, not a `content[]` item. When a line has `message`, only that shape is read. Top-level `toolCalls` still apply when `message` is absent, which is what the committed fixture uses. The GA dogfood cell remains Pi 1.0.2 on 2026-10-15.

## Privacy
Live sessions may contain secrets — never commit real Pi history. Fixtures are synthetic.
