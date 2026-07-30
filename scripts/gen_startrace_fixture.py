#!/usr/bin/env python3
"""Generate StarTrace journal fixtures matching upstream contract.

Hash domain: startrace.session.event.v1
Session columns: created_ts_ms, updated_ts_ms, has_plan, head_*, event_count, byte_count
Event columns: ts_ms, schema_version, payload/previous_hash/event_hash BLOBs
"""
from __future__ import annotations

import hashlib
import json
import shutil
import sqlite3
import struct
import sys
from pathlib import Path

DOMAIN = b"startrace.session.event.v1"
GENESIS = b"\x00" * 32


def put_lp(h: hashlib._hashlib.HASH, data: bytes) -> None:
    h.update(struct.pack(">Q", len(data)))
    h.update(data)


def event_hash(
    schema_version: int,
    session_id: str,
    sequence: int,
    entry_id: str,
    parent_entry_id: str | None,
    ts_ms: int,
    payload: bytes,
    previous_hash: bytes,
) -> bytes:
    h = hashlib.sha256()
    put_lp(h, DOMAIN)
    put_lp(h, struct.pack(">I", schema_version))
    put_lp(h, session_id.encode())
    put_lp(h, struct.pack(">Q", sequence))
    put_lp(h, entry_id.encode())
    put_lp(h, (parent_entry_id or "").encode())
    put_lp(h, struct.pack(">q", ts_ms))
    put_lp(h, payload)
    put_lp(h, previous_hash if previous_hash else GENESIS)
    return h.digest()


def init_db(path: Path) -> sqlite3.Connection:
    if path.exists():
        path.unlink()
    conn = sqlite3.connect(path)
    conn.executescript(
        """
        PRAGMA user_version = 1;
        CREATE TABLE sessions (
          session_id TEXT PRIMARY KEY,
          created_ts_ms INTEGER NOT NULL,
          updated_ts_ms INTEGER NOT NULL,
          head_entry_id TEXT,
          head_hash BLOB,
          event_count INTEGER NOT NULL DEFAULT 0,
          byte_count INTEGER NOT NULL DEFAULT 0,
          parent_session_id TEXT,
          has_plan INTEGER NOT NULL DEFAULT 0
        );
        CREATE TABLE events (
          session_id TEXT NOT NULL,
          sequence INTEGER NOT NULL,
          entry_id TEXT NOT NULL UNIQUE,
          parent_entry_id TEXT,
          ts_ms INTEGER NOT NULL,
          schema_version INTEGER NOT NULL,
          payload BLOB NOT NULL,
          previous_hash BLOB NOT NULL,
          event_hash BLOB NOT NULL,
          PRIMARY KEY (session_id, sequence)
        );
        """
    )
    return conn


def append_chain(conn: sqlite3.Connection, session_id: str, events: list[dict], parent_session=None, has_plan=0):
    prev = GENESIS
    last_entry = None
    total_bytes = 0
    base_ts = 1_700_000_000_000
    for i, ev in enumerate(events):
        payload = json.dumps(ev, separators=(",", ":"), ensure_ascii=False).encode()
        entry_id = f"{session_id}-e{i}"
        parent = f"{session_id}-e{i-1}" if i > 0 else None
        ts = base_ts + i
        eh = event_hash(3, session_id, i, entry_id, parent, ts, payload, prev)
        conn.execute(
            """INSERT INTO events(session_id, sequence, entry_id, parent_entry_id, ts_ms,
               schema_version, payload, previous_hash, event_hash)
               VALUES (?,?,?,?,?,?,?,?,?)""",
            (session_id, i, entry_id, parent, ts, 3, payload, prev, eh),
        )
        prev = eh
        last_entry = entry_id
        total_bytes += len(payload)
    conn.execute(
        """INSERT INTO sessions(session_id, created_ts_ms, updated_ts_ms, head_entry_id,
           head_hash, event_count, byte_count, parent_session_id, has_plan)
           VALUES (?,?,?,?,?,?,?,?,?)""",
        (
            session_id,
            base_ts,
            base_ts + len(events),
            last_entry,
            prev,
            len(events),
            total_bytes,
            parent_session,
            has_plan,
        ),
    )


def main() -> int:
    root = Path(__file__).resolve().parents[1]
    out_dir = root / "fixtures" / "providers" / "startrace"
    out_dir.mkdir(parents=True, exist_ok=True)
    good = out_dir / "journal.sqlite3"
    bad = out_dir / "journal-corrupt.sqlite3"

    conn = init_db(good)
    append_chain(
        conn,
        "sess-main",
        [
            {"type": "SessionStarted"},
            {"type": "UserMessageCommitted", "text": "hello"},
            {"type": "ModelRequestStarted"},
            {"type": "ProviderAttemptStarted"},
            {"type": "ProviderAttemptAbandoned", "reason": "timeout"},
            {"type": "ProviderAttemptStarted"},
            {"type": "AssistantMessageCommitted", "text": "hi"},
            {"type": "ActionRequested", "tool": "read"},
            {"type": "ActionEvidence", "ok": True},
            {"type": "EvaluatorReceipt", "score": 1},
            {"type": "Checkpoint"},
            {"type": "SessionTerminated"},
            {"type": "UserMessageCommitted", "text": "again"},
        ],
        has_plan=1,
    )
    append_chain(
        conn,
        "sess-b",
        [
            {"type": "SessionStarted"},
            {"type": "UserMessageCommitted", "text": "other"},
            {"type": "AssistantMessageCommitted", "text": "ok"},
        ],
        parent_session="sess-main",
    )
    conn.commit()
    conn.close()

    shutil.copy(good, bad)
    c2 = sqlite3.connect(bad)
    row = c2.execute(
        "SELECT session_id, sequence, event_hash FROM events WHERE sequence=3 LIMIT 1"
    ).fetchone()
    sid, seq, eh = row
    flipped = bytearray(eh)
    flipped[0] ^= 0xFF
    c2.execute(
        "UPDATE events SET event_hash=? WHERE session_id=? AND sequence=?",
        (bytes(flipped), sid, seq),
    )
    c2.commit()
    c2.close()
    print(f"wrote {good} and {bad} domain={DOMAIN!r}")
    return 0


if __name__ == "__main__":
    sys.exit(main())
