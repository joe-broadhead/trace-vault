# Provider: Claude Code

| Field | Value |
|-------|--------|
| Adapter | `claude-code` |
| Source kind | `jsonl_file` |
| Fingerprint | `claude-code-jsonl-v1` |
| Parser | `0.2.0` |
| Fixture | `fixtures/providers/claude-code/session.jsonl` |
| Support state | **tested** |

## Discovery
`~/.claude/projects/**/*.jsonl` (path contains `claude`).

## Semantics
- UUID / sessionId / type-driven normalization
- Tool use and results paired in derivation when ids allow
- Malformed lines quarantine / fail closed without drop of other lines

## Privacy
Transcripts often include paths and code — use redacted search; exclude roots if needed.
