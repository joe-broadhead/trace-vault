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
Conventional: `~/.pi/agent/sessions/**/*.jsonl` (path contains `/.pi/` or `/pi/`).

## Semantics
- Session/event identity from native session + message ids when present
- Unknown fields retained in raw `native_json`
- Branches: derived if not native
- Pi 1.3.0 stores tools on `message.content[]` (`toolCall` / `toolResult`). When a line has `message`, only that shape is read. Top-level `toolCalls` still apply when `message` is absent, which is what the committed fixture uses. The GA dogfood cell remains Pi 1.0.2 on 2026-10-15.

## Privacy
Live sessions may contain secrets — never commit real Pi history. Fixtures are synthetic.
