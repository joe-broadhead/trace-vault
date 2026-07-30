# Provider: Pi

| Field | Value |
|-------|--------|
| Adapter | `pi` |
| Source kind | `jsonl_file` |
| Fingerprint | `pi-jsonl-v3` |
| Parser | `0.2.0` |
| Fixture | `fixtures/providers/pi/session.jsonl` |
| Support state | **tested** (fixture + JSONL normalize suite) |

## Discovery
Conventional: `~/.pi/agent/sessions/**/*.jsonl` (path contains `/.pi/` or `/pi/`).

## Semantics
- Session/event identity from native session + message ids when present
- Unknown fields retained in raw `native_json`
- Branches: derived if not native

## Privacy
Live sessions may contain secrets — never commit real Pi history. Fixtures are synthetic.
