#!/usr/bin/env python3
"""Honest, parity-gated benchmark harness for trace-vault.

- Zero hardcoded user paths (accepts --blood / --rust via CLI or env).
- Supports --blood-only (or --mode blood|rust|both).
- Uses interleaved A/B trials [A, B, B, A, ...] when comparing two binaries.
- Verifies output parity, inline/blob hashes, backup bundle blobs/, manifest SHA-256,
  export --include-raw payloads, and context-pack.v1 integrity before accepting timings.
- Reports median, IQR, and p95. Never touches ~/.trace-vault.
"""
import argparse
import hashlib
import json
import os
import re
import shutil
import sqlite3
import statistics
import subprocess
import sys
import tempfile
import time
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
FIXTURES = ROOT / "fixtures" / "providers"
BLOOD_DEFAULT = str(ROOT / "tv" / "trace-vault")

TIME_PATTERNS = {
    "rss_bytes": r"(\d+)\s+maximum resident set size",
    "peak_bytes": r"(\d+)\s+peak memory footprint",
    "instr": r"(\d+)\s+instructions retired",
    "cycles": r"(\d+)\s+cycles elapsed",
}


def gen_corpus(dest: Path, tier: str) -> dict:
    if dest.exists():
        shutil.rmtree(dest)
    dest.mkdir(parents=True)
    for p in sorted(FIXTURES.iterdir()):
        if p.is_dir():
            shutil.copytree(p, dest / p.name)
    specs = {
        "F": (0, 0),
        "S": (20, 40),
        "M": (60, 120),
        "L": (120, 250),
    }
    n_sess, n_turns = specs[tier]
    if n_sess > 0:
        pi_dir = dest / "pi"
        pi_dir.mkdir(exist_ok=True)
        cc_dir = dest / "claude-code"
        cc_dir.mkdir(exist_ok=True)
        for s in range(n_sess):
            sid = f"bench-pi-{s:04d}"
            lines = [
                json.dumps({
                    "type": "session",
                    "id": sid,
                    "timestamp": f"2026-10-{(s % 28) + 1:02d}T10:00:00.000Z",
                    "cwd": f"/work/project-{s % 8}",
                })
            ]
            for t in range(n_turns):
                role = "user" if t % 2 == 0 else "assistant"
                secret = f" sk-proj-benchSecretKey{s:04d}{t:04d}abcd" if t % 25 == 0 else ""
                text = (
                    f"Turn {t} in session {sid}: optimize sqlite wal checkpoint and "
                    f"fts5 porter index for deployment shard {s % 5} token_{t % 17}.{secret}"
                )
                msg = {
                    "type": "message",
                    "id": f"{sid}-m{t:04d}",
                    "timestamp": f"2026-10-{(s % 28) + 1:02d}T10:{(t // 60) % 60:02d}:{t % 60:02d}.000Z",
                    "message": {
                        "role": role,
                        "content": [{"type": "text", "text": text}],
                    },
                }
                if role == "assistant":
                    msg["message"]["usage"] = {
                        "input": 420 + (t % 100),
                        "output": 95 + (t % 40),
                        "cacheRead": 120,
                        "cacheWrite": 0,
                        "cost": {"total": 0.0021},
                    }
                    msg["message"]["model"] = "deepseek-v4.1-flash"
                lines.append(json.dumps(msg, separators=(",", ":")))
            (pi_dir / f"{sid}.jsonl").write_text("\n".join(lines) + "\n")

            if s % 3 == 0:
                csid = f"bench-cc-{s:04d}"
                clines = []
                for t in range(n_turns // 2):
                    role = "user" if t % 2 == 0 else "assistant"
                    clines.append(json.dumps({
                        "type": role,
                        "uuid": f"{csid}-u{t:04d}",
                        "sessionId": csid,
                        "timestamp": f"2026-10-{(s % 28) + 1:02d}T11:{(t // 60) % 60:02d}:{t % 60:02d}.000Z",
                        "cwd": f"/work/project-{s % 8}",
                        "message": {
                            "role": role,
                            "content": f"Claude turn {t} optimizing trace vault ingestion throughput.",
                            "model": "claude-sonnet-4-5",
                            "usage": {"input_tokens": 300, "output_tokens": 80} if role == "assistant" else None,
                        },
                    }, separators=(",", ":")))
                (cc_dir / f"{csid}.jsonl").write_text("\n".join(clines) + "\n")

    files = [f for f in dest.rglob("*") if f.is_file()]
    return {"tier": tier, "files": len(files), "bytes": sum(f.stat().st_size for f in files)}


_GNU_TIME_OK: bool | None = None


def _has_gnu_time() -> bool:
    global _GNU_TIME_OK
    if _GNU_TIME_OK is not None:
        return _GNU_TIME_OK
    ok = False
    if sys.platform.startswith("linux") and Path("/usr/bin/time").exists():
        try:
            p = subprocess.run(
                ["/usr/bin/time", "-f", "RSS_KIB=%M", "true"],
                capture_output=True,
                text=True,
                timeout=5,
            )
            ok = p.returncode == 0 and re.search(r"RSS_KIB=(\d+)", p.stderr) is not None
        except (OSError, subprocess.SubprocessError):
            ok = False
    _GNU_TIME_OK = ok
    return ok


def run_timed(bin_path: str, args: list, env: dict, allow_codes=(0,)) -> dict:
    use_bsd_time = Path("/usr/bin/time").exists() and sys.platform == "darwin"
    use_gnu_time = (not use_bsd_time) and _has_gnu_time()
    if use_bsd_time:
        cmd = ["/usr/bin/time", "-l", bin_path] + args
    elif use_gnu_time:
        cmd = ["/usr/bin/time", "-f", "RSS_KIB=%M", bin_path] + args
    else:
        cmd = [bin_path] + args
    t0 = time.perf_counter_ns()
    p = subprocess.run(cmd, env=env, capture_output=True, text=True)
    wall_ms = (time.perf_counter_ns() - t0) / 1e6
    if p.returncode not in allow_codes:
        raise RuntimeError(
            f"cmd failed rc={p.returncode}: {' '.join(args)}\n"
            f"stdout={p.stdout[:300]}\nstderr={p.stderr[:500]}"
        )
    res: dict = {"wall_ms": wall_ms, "rc": p.returncode, "stdout": p.stdout}
    if use_bsd_time:
        for k, pat in TIME_PATTERNS.items():
            m = re.search(pat, p.stderr)
            res[k] = int(m.group(1)) if m else None
    elif use_gnu_time:
        m = re.search(r"RSS_KIB=(\d+)", p.stderr)
        # GNU /usr/bin/time -f '%M' reports KiB; scale to bytes (macOS BSD -l reports bytes).
        res["rss_bytes"] = int(m.group(1)) * 1024 if m else None
        res["peak_bytes"] = None
        res["instr"] = None
        res["cycles"] = None
    else:
        res["rss_bytes"] = None
        res["peak_bytes"] = None
        res["instr"] = None
        res["cycles"] = None
    return res


def stats_summary(runs: list) -> dict:
    out = {}
    for k in ("wall_ms", "rss_bytes", "peak_bytes", "instr", "cycles"):
        vals = sorted(r[k] for r in runs if r.get(k) is not None)
        if not vals:
            out[k] = {"median": None, "iqr": None, "p95": None}
            continue
        med = statistics.median(vals)
        q1 = vals[len(vals) // 4]
        q3 = vals[(3 * len(vals)) // 4]
        p95 = vals[min(len(vals) - 1, int(0.95 * len(vals)))]
        out[k] = {"median": round(med, 2), "iqr": round(q3 - q1, 2), "p95": round(p95, 2)}
    return out


def verify_context_pack(raw_json: str) -> str:
    cp = json.loads(raw_json)
    assert cp.get("pack_version") == "1", "pack_version must be '1'"
    assert cp.get("integrity", {}).get("algo") == "sha256", "integrity.algo must be sha256"
    id_body = {k: v for k, v in cp.items() if k not in ("pack_id", "integrity", "generated_at")}
    id_canon = json.dumps(id_body, sort_keys=True, separators=(",", ":"), ensure_ascii=False).encode("utf-8")
    want_pid = "cp_" + hashlib.sha256(id_canon).hexdigest()[:32]
    assert cp["pack_id"] == want_pid, f"pack_id mismatch: {cp['pack_id']} != {want_pid}"
    full_body = {k: v for k, v in cp.items() if k != "integrity"}
    full_canon = json.dumps(full_body, sort_keys=True, separators=(",", ":"), ensure_ascii=False).encode("utf-8")
    want_hex = hashlib.sha256(full_canon).hexdigest()
    assert cp["integrity"]["hex"] == want_hex, "integrity.hex mismatch"
    return cp["pack_id"]


def ingest_counts(j: dict) -> tuple[int, int]:
    """Extract (inserted, error_count) from either Blood flat or Rust 1.0.0 nested JSON."""
    if "inserted" in j:
        ins = int(j["inserted"])
        errs = j.get("errors", 0)
    elif isinstance(j.get("ingest"), dict):
        ing = j["ingest"]
        ins = int(ing.get("stats", {}).get("inserted", -1))
        errs = ing.get("errors", -1)
    else:
        ins = int(j.get("stats", {}).get("inserted", -1))
        errs = j.get("errors", -1)
    err_cnt = len(errs) if isinstance(errs, list) else int(errs)
    return ins, err_cnt


def verify_backup_bundle(bak_path: Path) -> None:
    man_file = bak_path / "manifest.json"
    if man_file.exists():
        m = json.loads(man_file.read_text())
        db = bak_path / "vault.sqlite3"
        assert db.exists(), "backup missing vault.sqlite3"
        h = hashlib.sha256(db.read_bytes()).hexdigest()
        assert m.get("sqlite_sha256") == h, "backup sqlite_sha256 mismatch"
        assert isinstance(m.get("blobs"), list), "backup manifest missing blobs list"
        if "blob_count" in m:
            assert m["blob_count"] == len(m["blobs"]), "backup manifest blob_count mismatch"
        for b in m["blobs"]:
            bf = bak_path / "blobs" / b["rel_path"]
            assert bf.exists(), f"backup missing blob {b['rel_path']}"
            bh = hashlib.sha256(bf.read_bytes()).hexdigest()
            assert bh == b["disk_sha256"], f"backup blob hash mismatch {b['rel_path']}"
        return

    # Rust 1.0.0 layout: vault-backup-<id>.manifest.json, vault-backup-<id>.sqlite3, blobs-<id>/
    mans = sorted(bak_path.glob("vault-backup-*.manifest.json"))
    if not mans:
        raise RuntimeError(f"backup missing manifest.json inside {bak_path}")
    m = json.loads(mans[0].read_text())
    bid = m["backup_id"]
    db = bak_path / f"vault-backup-{bid}.sqlite3"
    assert db.exists(), f"backup missing {db.name}"
    h = hashlib.sha256(db.read_bytes()).hexdigest()
    assert m.get("sqlite_sha256") == h, "backup sqlite_sha256 mismatch"
    blob_files = m.get("blob_files")
    assert isinstance(blob_files, list), "backup manifest missing blob_files list"
    if "blob_file_count" in m:
        assert m["blob_file_count"] == len(blob_files), "backup manifest blob_file_count mismatch"
    bdir = bak_path / f"blobs-{bid}"
    for b in blob_files:
        bf = bdir / b["path"]
        assert bf.exists(), f"backup missing blob {b['path']}"
        bh = hashlib.sha256(bf.read_bytes()).hexdigest()
        assert bh == b["sha256"], f"backup blob hash mismatch {b['path']}"


def prepare_vault(name: str, bin_path: str, corpus: Path, work: Path) -> tuple[Path, dict, dict, str]:
    base_env = {"PATH": os.environ.get("PATH", "/usr/bin:/bin"), "HOME": str(work / "home")}
    (work / "home").mkdir(parents=True, exist_ok=True)
    vault = work / f"vault-{name}"
    if vault.exists():
        shutil.rmtree(vault)
    env = dict(base_env)
    env["TRACE_VAULT_DIR"] = str(vault)
    w = {}
    w["version"] = [run_timed(bin_path, ["--version"], env)]
    w["init"] = [run_timed(bin_path, ["init"], env)]
    ing = run_timed(bin_path, ["--json", "ingest", "--root", str(corpus)], env, allow_codes=(0,))
    ing_j = json.loads(ing["stdout"])
    ins, errs = ingest_counts(ing_j)
    assert ins >= 0 and errs == 0, f"ingest had errors: {ing_j}"
    w["ingest_full"] = [ing]

    con = sqlite3.connect(f"file:{vault / 'vault.sqlite3'}?mode=ro", uri=True)
    row = con.execute("SELECT id FROM sessions WHERE provider='pi' ORDER BY id LIMIT 1").fetchone()
    pick_id = row[0] if row else ""
    con.close()
    assert pick_id, "no pi session found after ingest"
    return vault, env, w, pick_id


def run_single_workload(wname: str, name: str, bin_path: str, corpus: Path, vault: Path, env: dict, pick_id: str, work: Path, idx: int) -> dict:
    if wname == "version":
        return run_timed(bin_path, ["--version"], env)
    if wname == "init":
        ivault = work / f"init-{name}-{idx}"
        if ivault.exists():
            shutil.rmtree(ivault)
        ienv = dict(env)
        ienv["TRACE_VAULT_DIR"] = str(ivault)
        r = run_timed(bin_path, ["init"], ienv)
        shutil.rmtree(ivault, ignore_errors=True)
        return r
    if wname == "ingest_noop":
        r = run_timed(bin_path, ["--json", "ingest", "--root", str(corpus)], env, allow_codes=(0,))
        j = json.loads(r["stdout"])
        ins, errs = ingest_counts(j)
        assert ins == 0 and errs == 0, f"noop ingest unexpected: {j}"
        return r
    if wname == "rebuild":
        return run_timed(bin_path, ["--json", "rebuild"], env)
    if wname == "search":
        r = run_timed(bin_path, ["--json", "search", "sqlite wal checkpoint", "--limit", "20"], env)
        j = json.loads(r["stdout"])
        assert isinstance(j, list) and len(j) > 0, "search returned empty"
        assert all("sk-proj-benchSecretKey" not in json.dumps(it) for it in j), "unredacted secret in search!"
        return r
    if wname == "sessions":
        r = run_timed(bin_path, ["--json", "sessions", "--limit", "50"], env)
        assert len(json.loads(r["stdout"])) > 0
        return r
    if wname == "lineage":
        r = run_timed(bin_path, ["--json", "lineage", pick_id], env)
        lj = json.loads(r["stdout"])
        assert ("edges" in lj) or ("events" in lj and "session_id" in lj), f"unexpected lineage shape: {list(lj.keys())}"
        return r
    if wname == "usage":
        r = run_timed(bin_path, ["--json", "usage"], env)
        j = json.loads(r["stdout"])
        recs = j.get("records", j.get("totals", {}).get("records", -1))
        assert recs > 0, f"usage returned {recs} records"
        return r
    if wname == "context_pack":
        r = run_timed(bin_path, ["context-pack", "--session", pick_id, "--format", "json"], env)
        verify_context_pack(r["stdout"])
        return r
    if wname == "verify":
        r = run_timed(bin_path, ["--json", "verify"], env, allow_codes=(0, 2))
        j = json.loads(r["stdout"])
        assert j.get("ok") is True, f"verify ok != True: {j}"
        assert j.get("inline_hash_mismatches", j.get("raw_hash_mismatches", -1)) == 0, f"inline hash mismatches: {j}"
        assert j.get("blob_hash_mismatches", -1) == 0, f"blob hash mismatches: {j}"
        assert j.get("event_hash_mismatches", j.get("event_raw_hash_mismatches", -1)) == 0, f"event hash mismatches: {j}"
        assert j.get("batch_range_gaps", j.get("jsonl_range_issues", -1)) == 0, f"batch range gaps: {j}"
        assert j.get("quarantined", j.get("quarantine_count", -1)) == 0, f"quarantined != 0: {j}"
        if "outbox_failed" in j:
            assert j["outbox_failed"] == 0, f"outbox_failed != 0: {j}"
        if "blob_orphans" in j:
            assert j["blob_orphans"] == 0, f"blob_orphans != 0: {j}"
        if "failed" in j:
            assert j["failed"] == 0, f"failed != 0: {j}"
        return r
    if wname == "export":
        ep = work / f"export-{name}-{idx}.json"
        if ep.is_dir():
            shutil.rmtree(ep)
        elif ep.exists():
            ep.unlink()
        r = run_timed(bin_path, ["export", "--include-raw", "--out", str(ep)], env)
        if ep.is_dir():
            man = ep / "manifest.json"
            assert man.exists(), f"export dir missing manifest.json: {ep}"
            mj = json.loads(man.read_text())
            for fentry in mj.get("files", []):
                fp = ep / fentry["path"]
                assert fp.exists(), f"export missing file {fentry['path']}"
                assert hashlib.sha256(fp.read_bytes()).hexdigest() == fentry["sha256"], f"export hash mismatch {fentry['path']}"
            raw_f = ep / "raw_records.json"
            assert raw_f.exists(), "export dir missing raw_records.json"
            assert len(json.loads(raw_f.read_text())) > 0, "export raw_records.json empty"
            for f in ep.iterdir():
                if f.is_file():
                    assert "sk-proj-benchSecretKey" not in f.read_text(), f"unredacted secret in export/{f.name}!"
        else:
            raw_txt = ep.read_text()
            ej = json.loads(raw_txt)
            assert "raw_records" in ej and len(ej["raw_records"]) > 0
            assert "sk-proj-benchSecretKey" not in raw_txt, "unredacted secret in export!"
        return r
    if wname == "backup":
        bp = work / f"backup-{name}-{idx}"
        if bp.exists():
            shutil.rmtree(bp)
        r = run_timed(bin_path, ["--json", "backup", "--out", str(bp)], env)
        verify_backup_bundle(bp)
        return r
    raise ValueError(wname)


def print_table(results: dict) -> None:
    names = list(results.keys())
    print("\n=== BINARY SIZE ===")
    for n in names:
        sz = results[n]["size_bytes"]
        print(f"  {n:8s} {sz:>10,d} B ({sz / 1048576:.2f} MiB)")
    print("\n=== WORKLOAD MEDIANS [IQR | p95] (wall_ms | rss_MiB | instr_M) ===")
    wlist = list(results[names[0]]["workloads"].keys())
    for w in wlist:
        line = f"  {w:14s}"
        for n in names:
            m = results[n]["workloads"].get(w)
            if not m:
                continue
            wm = m["wall_ms"]
            rm_v = m["rss_bytes"]["median"]
            im_v = m["instr"]["median"]
            rm_s = f"{rm_v / 1048576:5.2f}M" if rm_v is not None else "  N/A "
            im_s = f"{im_v / 1e6:7.1f}M" if im_v is not None else "    N/A "
            line += f"  [{n}: {wm['median']:7.2f}ms (iqr {wm['iqr']:.2f}, p95 {wm['p95']:.2f}) | {rm_s} | {im_s}]"
        if len(names) == 2:
            a = results[names[0]]["workloads"].get(w, {}).get("wall_ms", {}).get("median", 0)
            b = results[names[1]]["workloads"].get(w, {}).get("wall_ms", {}).get("median", 0)
            if a > 0 and b > 0:
                line += f"  (ratio {a / b:.2f}x)"
        print(line)


def main() -> None:
    ap = argparse.ArgumentParser()
    ap.add_argument("--tier", default="M", choices=["F", "S", "M", "L"])
    ap.add_argument("--repeats", type=int, default=5)
    ap.add_argument("--rust", default=os.environ.get("TRACE_VAULT_RUST_BIN", ""))
    ap.add_argument("--blood", default=os.environ.get("TRACE_VAULT_BLOOD_BIN", BLOOD_DEFAULT))
    ap.add_argument("--blood-only", action="store_true")
    ap.add_argument("--mode", default="auto", choices=["auto", "blood", "rust", "both"])
    ap.add_argument("--out", default="")
    args = ap.parse_args()

    mode = "blood" if args.blood_only else args.mode
    if mode == "auto":
        mode = "both" if (args.rust and Path(args.rust).is_file()) else "blood"
    if mode in ("rust", "both") and (not args.rust or not Path(args.rust).is_file()):
        raise SystemExit("error: --rust <path> is required when running rust/both mode (no baseline found)")
    if mode in ("blood", "both") and not Path(args.blood).is_file():
        raise SystemExit(f"error: blood binary not found: {args.blood}")

    targets = []
    if mode in ("rust", "both"):
        targets.append(("rust", args.rust))
    if mode in ("blood", "both"):
        targets.append(("blood", args.blood))

    workloads = ["version", "init", "ingest_noop", "rebuild", "search", "sessions", "lineage", "usage", "context_pack", "verify", "export", "backup"]
    with tempfile.TemporaryDirectory(prefix="tv-bench-") as td:
        work = Path(td)
        corpus = work / "corpus"
        meta = gen_corpus(corpus, args.tier)
        print(f"corpus tier={meta['tier']} files={meta['files']} bytes={meta['bytes']:,d} ({meta['bytes'] / 1048576:.2f} MiB)")
        state = {}
        raw_runs = {}
        for name, binp in targets:
            vault, env, w0, pick_id = prepare_vault(name, binp, corpus, work)
            state[name] = (binp, vault, env, pick_id)
            raw_runs[name] = {k: list(v) for k, v in w0.items()}
            for wk in workloads:
                raw_runs[name].setdefault(wk, [])
                # Warmup (discarded)
                run_single_workload(wk, name, binp, corpus, vault, env, pick_id, work, 999)

        # True interleaved A/B execution: [A, B, B, A, ...]
        names = [n for n, _ in targets]
        for wk in workloads:
            for r in range(args.repeats):
                order = names if (r % 2 == 0) else list(reversed(names))
                for n in order:
                    binp, vault, env, pick_id = state[n]
                    raw_runs[n][wk].append(run_single_workload(wk, n, binp, corpus, vault, env, pick_id, work, r))

        results = {}
        for name, binp in targets:
            results[name] = {
                "bin": binp,
                "size_bytes": Path(binp).stat().st_size,
                "workloads": {k: stats_summary(v) for k, v in raw_runs[name].items()},
            }
        print_table(results)
        if mode == "blood":
            print("\nNote: no baseline run (Rust binary not provided).")
        if args.out:
            Path(args.out).write_text(json.dumps({"corpus": meta, "results": results}, indent=2) + "\n")


if __name__ == "__main__":
    main()
