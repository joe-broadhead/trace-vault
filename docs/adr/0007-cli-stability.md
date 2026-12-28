# ADR 0007 — CLI and structured output stability

## Decision
CLI supports human, `--json`, and `--ndjson` modes with stable exit codes (0/1/2/3/4/5). Breaking machine output requires a major version.

## Consequences
- Scripts can rely on exit codes and top-level JSON keys for core commands
