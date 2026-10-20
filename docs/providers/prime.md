# Provider: Prime

| Field | Value |
|-------|--------|
| Adapter | `prime` |
| Source kind | `jsonl_file` |
| Fingerprint | `prime-jsonl-v1` |
| Parser | `0.2.0` |
| Fixture | `fixtures/providers/prime/sess-prime-1.jsonl` |
| Support state | **Experimental** |

## Discovery

`~/.prime/agent/sessions/**/*.jsonl` and `~/.prime/agent/sessions-archive/**/*.jsonl`. The path must contain `/.prime/agent/sessions` (the archive path includes that prefix) or, for fixtures, `/providers/prime/`. The rest of `~/.prime` is not a session store.

This rule is applied before the `pi` rule. A Prime path does not contain `/.pi/` or `/pi/`.

## What is stored

A `session` line names the session. Later lines in the file are events in that session. If the session line has no id, the file stem is the native id. `parentId` is the previous event, not another session. `rlmDepth` is not a child session.

Tool calls are `message.content[]` items with `type: toolCall`. A `toolResult` message pairs on `toolCallId`.

## Privacy

Live sessions may contain secrets. Fixtures are synthetic. Do not commit a copied Prime session.
