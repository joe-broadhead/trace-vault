# Provider: Prime

| Field | Value |
|-------|--------|
| Adapter | `prime` |
| Source kind | `jsonl_file` |
| Fingerprint | `prime-jsonl-v1` |
| Parser | `0.2.1` |
| Fixture | `fixtures/providers/prime/sess-prime-1.jsonl` |
| Support state | **Supported** |

Schema check on 2026-10-20 against `prime-agent` 0.10.0. `--version` still printed 0.10.0 on 2026-10-21. That check read key names only. It is not the GA dogfood set. The CLI on disk is `prime-agent`. harness-relay's agent name is `prime`.

## Discovery

Paths are matched below the walk root, never as an absolute path. See
[How discovery classifies a file](SUPPORT_MATRIX.md#how-discovery-classifies-a-file).

`~/.prime/agent/sessions/**/*.jsonl` and `~/.prime/agent/sessions-archive/**/*.jsonl`. The path must contain `/.prime/agent/sessions/` or `/.prime/agent/sessions-archive/` (or end on that directory), or, for fixtures, `/providers/prime/`. Logs, auth, and `session-artifacts` under `~/.prime` are not walked. `.json` sidecars are indexes and are not ingested.

This rule is applied before the Claude, Codex, and Grok rules. A Prime path does not contain `/.pi/` or `/pi/`.

## What is stored

A `session` line names the session and is stored as that session's metadata. Later lines stay in the same session and do not wipe that metadata. If the session line has no id, the file stem is the native id. `parentId` is the previous event, not another session. `rlmDepth` is not a child session.

Tool calls are `message.content[]` items with `type: toolCall`. A `toolResult` message pairs on `toolCallId`. Its status is `message.details.status` (`ok` or `error`) when that field is present, otherwise `result`.

## Privacy

Live sessions may contain secrets. Fixtures are synthetic. Do not commit a copied Prime session.
