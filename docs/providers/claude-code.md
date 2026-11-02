# Provider: Claude Code

| Field | Value |
|-------|--------|
| Adapter | `claude-code` |
| Source kind | `jsonl_file` |
| Fingerprint | `claude-code-jsonl-v1` |
| Parser | `0.3.0` |
| Fixture | `fixtures/providers/claude-code/session.jsonl` |
| Support state | **tested** |

## Discovery
`~/.claude/projects/**/*.jsonl`, including subagent logs under
`<session>/subagents/agent-*.jsonl`. Outside a `.claude` store, a path below the
walk root that contains `claude` (see [How discovery classifies a file](SUPPORT_MATRIX.md#how-discovery-classifies-a-file)).

## Semantics
- Claude Code 2.1.296 on 2026-10-20 matched the existing fixture shape. The GA class was not re-qualified.
- UUID / sessionId / type-driven normalization
- A subagent (`isSidechain: true`) is its own session, linked by `parent_session_id`
  to the `sessionId` session. Its native id is `<sessionId>/agent/<agentId>`, the
  `agent-<id>.jsonl` file name when `agentId` is absent, or `<sessionId>/sidechain`
  for older inline logs that carry neither. Parser `0.3.0`; lines ingested by
  `0.2.0` keep their parent-session rows until re-ingested.
- Events order by `timestamp`, then byte offset, so a session spread over several
  files reads in time order. A line without a timestamp orders by byte offset.
- Only a line the user typed can carry a handoff marker: not a tool result
  (`toolUseResult` or a `tool_result` block), not `isMeta`, not a compaction
  summary, not a subagent prompt.
- Tool use and results are emitted by the adapter when a content block has `tool_use` or `tool_result` and an id
- Malformed lines quarantine / fail closed without drop of other lines

## Privacy
Transcripts often include paths and code — use redacted search; exclude roots if needed.
