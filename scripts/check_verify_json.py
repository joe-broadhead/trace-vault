#!/usr/bin/env python3
"""Validate `trace-vault --json verify` output and exit code strictly."""

import json
import sys

ZERO_FIELDS = (
    "inline_hash_mismatches",
    "blob_hash_mismatches",
    "event_hash_mismatches",
    "foreign_key_errors",
    "fts_drift",
    "tombstone_leaks",
    "encryption_leaks",
    "batch_range_gaps",
    "handoff_cycles",
    "failed",
    "quarantined",
    "quarantine_count",
    "blob_missing",
    "blob_ref_missing",
    "blob_orphans",
    "blob_row_orphans",
    "cursor_mismatch",
    "edge_orphans",
    "handoff_origin_orphans",
    "outbox_failed",
    "tool_half_orphans",
    "tool_ref_orphans",
)


def main() -> int:
    if len(sys.argv) != 2:
        print("usage: check_verify_json.py <exit-code>", file=sys.stderr)
        return 1

    try:
        rc = int(sys.argv[1])
    except ValueError:
        print(f"ERROR: invalid verify exit code: {sys.argv[1]!r}", file=sys.stderr)
        return 1

    raw = sys.stdin.read()
    try:
        data = json.loads(raw)
    except json.JSONDecodeError as exc:
        print(f"ERROR: verify output is not valid JSON (rc={rc}): {exc}", file=sys.stderr)
        print(raw, file=sys.stderr)
        return 1

    if not isinstance(data, dict):
        print(f"ERROR: verify JSON must be an object, got {type(data).__name__}", file=sys.stderr)
        return 1

    errors: list[str] = []

    if rc not in (0, 2):
        errors.append(f"exit code {rc} not in (0, 2)")

    if data.get("ok") is not True:
        errors.append(f"ok={data.get('ok')!r} (expected True)")

    if data.get("sqlite_ok") is not True:
        errors.append(f"sqlite_ok={data.get('sqlite_ok')!r} (expected True)")

    for field in ZERO_FIELDS:
        val = data.get(field)
        if type(val) is not int or val != 0:
            errors.append(f"{field}={val!r} (expected int 0)")

    unknown = data.get("unknown")
    if type(unknown) is not int or not (0 <= unknown <= 1):
        errors.append(f"unknown={unknown!r} (expected int in 0..1)")
    else:
        if rc == 2 and unknown == 0:
            errors.append("exit code 2 with unknown=0 (unexpected warning condition)")
        if rc == 0 and unknown != 0:
            errors.append(f"exit code 0 with unknown={unknown} (expected rc=2 when unknown > 0)")

    if errors:
        print("ERROR: verify JSON invariant check failed:", file=sys.stderr)
        for err in errors:
            print(f"  - {err}", file=sys.stderr)
        return 1

    print(
        f"verify JSON invariants OK (rc={rc}, ok=True, sqlite_ok=True, "
        f"unknown={unknown}, events={data.get('event_count')}, raw={data.get('raw_records')})"
    )
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
