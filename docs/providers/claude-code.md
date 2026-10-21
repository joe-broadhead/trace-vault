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
- Claude Code 2.1.296 on 2026-10-20 matched the existing fixture shape. Parser stays `0.2.0`. The GA class was not re-qualified.
- UUID / sessionId / type-driven normalization
- Tool use and results are emitted by the adapter when a content block has `tool_use` or `tool_result` and an id
- Malformed lines quarantine / fail closed without drop of other lines

## Privacy
Transcripts often include paths and code — use redacted search; exclude roots if needed.
