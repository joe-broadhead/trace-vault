#!/usr/bin/env python3
"""Reproducible Rust-vs-Blood benchmark harness for trace-vault.

Measures wall time, user/sys, max RSS, peak memory footprint, instructions
retired, cycles elapsed (via /usr/bin/time -l on macOS), and binary size.
Never touches ~/.trace-vault — always operates in isolated temp directories.
"""
import argparse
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
RUST_DEFAULT = "/Users/joe.broadhead/.local/bin/trace-vault"
BLOOD_DEFAULT = str(ROOT / "tv" / "trace-vault")

TIME_PATTERNS = {
    "rss_bytes": r"(\d+)\s+maximum resident set size",
    "peak_bytes": r"(\d+)\s+peak memory footprint",
    "instr": r"(\d+)\s+instructions retired",
    "cycles": r"(\d+)\s+cycles elapsed",
}


def gen_corpus(dest: Path, tier: str) -> dict:
    """Generate a synthetic multi-provider corpus (never touches real homes)."""
    if dest.exists():
        shutil.rmtree(dest)
    dest.mkdir(parents=True)
    # Copy committed fixtures into provider subdirs so all adapters are exercised.
    for p in sorted(FIXTURES.iterdir()):
        if p.is_dir():
            shutil.copytree(p, dest / p.name)
    # Scale synthetic JSONL sessions by tier for meaningful ingest/rebuild/search timing.
    specs = {
        "F": (0, 0),
        "S": (20, 40),    # 800 events
        "M": (60, 120),   # 7,200 events
        "L": (120, 250),  # 30,000 events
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
                secret = f" sk-benchSecretKey{s:04d}{t:04d}abcd" if t % 25 == 0 else ""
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

    files = list(dest.rglob("*"))
    total_bytes = sum(f.stat().st_size for f in files if f.is_file())
    return {"tier": tier, "files": sum(1 for f in files if f.is_file()), "bytes": total_bytes}


def run_timed(bin_path: str, args: list, env: dict, allow_codes=(0,)) -> dict:
    use_bsd_time = Path("/usr/bin/time").exists() and sys.platform == "darwin"
    cmd = ["/usr/bin/time", "-l", bin_path] + args if use_bsd_time else [bin_path] + args
    t0 = time.perf_counter_ns()
    p = subprocess.run(cmd, env=env, capture_output=True, text=True)
    wall_ms = (time.perf_counter_ns() - t0) / 1e6
    if p.returncode not in allow_codes:
        raise RuntimeError(f"cmd failed rc={p.returncode}: {' '.join(args)}\nstdout={p.stdout[:300]}\nstderr={p.stderr[:500]}")
    res = {"wall_ms": wall_ms, "rc": p.returncode, "stdout": p.stdout}
    if use_bsd_time:
        for k, pat in TIME_PATTERNS.items():
            m = re.search(pat, p.stderr)
            res[k] = int(m.group(1)) if m else 0
    return res


def bench_binary(name: str, bin_path: str, corpus: Path, work: Path, tier: str, repeats: int) -> dict:
    out = {"name": name, "bin": bin_path, "size_bytes": Path(bin_path).stat().st_size, "workloads": {}}
    base_env = {"PATH": os.environ.get("PATH", "/usr/bin:/bin"), "HOME": str(work / "home")}
    (work / "home").mkdir(parents=True, exist_ok=True)
    vault = work / f"vault-{name}"
    if vault.exists():
        shutil.rmtree(vault)
    env = dict(base_env)
    env["TRACE_VAULT_DIR"] = str(vault)

    # 1. Cold start --version
    runs = [run_timed(bin_path, ["--version"], env) for _ in range(max(3, repeats))]
    out["workloads"]["version"] = summarize(runs)

    # 2. init
    out["workloads"]["init"] = summarize([run_timed(bin_path, ["init"], env)])

    # 3. Full ingest (fresh vault)
    out["workloads"]["ingest_full"] = summarize([run_timed(bin_path, ["ingest", "--root", str(corpus)], env, allow_codes=(0, 2))])

    # 4. Incremental no-op ingest
    runs = [run_timed(bin_path, ["ingest", "--root", str(corpus)], env, allow_codes=(0, 2)) for _ in range(repeats)]
    out["workloads"]["ingest_noop"] = summarize(runs)

    # 5. rebuild
    runs = [run_timed(bin_path, ["rebuild"], env) for _ in range(repeats)]
    out["workloads"]["rebuild"] = summarize(runs)

    # 6. search FTS5
    runs = [run_timed(bin_path, ["--json", "search", "sqlite wal checkpoint", "--limit", "20"], env) for _ in range(repeats)]
    out["workloads"]["search"] = summarize(runs)

    # 7. sessions
    runs = [run_timed(bin_path, ["--json", "sessions", "--limit", "50"], env) for _ in range(repeats)]
    sess_out = runs[0]["stdout"]
    out["workloads"]["sessions"] = summarize(runs)

    # Pick a session id for lineage + context-pack
    pick_id = ""
    try:
        data = json.loads(sess_out)
        items = data if isinstance(data, list) else data.get("sessions", [])
        for it in items:
            if it.get("provider") == "pi":
                pick_id = it.get("id", "")
                break
        if not pick_id and items:
            pick_id = items[0].get("id", "")
    except Exception:
        pass
    if not pick_id and (vault / "vault.sqlite3").exists():
        con = sqlite3.connect(f"file:{vault / 'vault.sqlite3'}?mode=ro", uri=True)
        row = con.execute("SELECT id FROM sessions WHERE provider='pi' LIMIT 1").fetchone() or con.execute("SELECT id FROM sessions LIMIT 1").fetchone()
        if row:
            pick_id = row[0]
        con.close()

    # 8. lineage
    if pick_id:
        runs = [run_timed(bin_path, ["--json", "lineage", pick_id], env) for _ in range(repeats)]
        out["workloads"]["lineage"] = summarize(runs)

    # 9. usage
    runs = [run_timed(bin_path, ["--json", "usage"], env) for _ in range(repeats)]
    out["workloads"]["usage"] = summarize(runs)

    # 10. context-pack
    if pick_id:
        runs = [run_timed(bin_path, ["context-pack", "--session", pick_id, "--format", "json"], env) for _ in range(repeats)]
        out["workloads"]["context_pack"] = summarize(runs)

    # 11. verify
    runs = [run_timed(bin_path, ["verify"], env, allow_codes=(0, 2)) for _ in range(repeats)]
    out["workloads"]["verify"] = summarize(runs)

    # 12. export
    runs = []
    for idx in range(repeats):
        exp_path = work / f"export-{name}-{idx}.json"
        runs.append(run_timed(bin_path, ["export", "--out", str(exp_path)], env))
    out["workloads"]["export"] = summarize(runs)

    # 13. backup
    runs = []
    for idx in range(repeats):
        bak_path = work / f"backup-{name}-{idx}.sqlite"
        runs.append(run_timed(bin_path, ["backup", "--out", str(bak_path)], env))
    out["workloads"]["backup"] = summarize(runs)

    return out


def summarize(runs: list) -> dict:
    keys = ["wall_ms", "rss_bytes", "peak_bytes", "instr", "cycles"]
    out = {}
    for k in keys:
        vals = [r.get(k, 0) for r in runs]
        out[k] = round(statistics.median(vals), 2) if vals else 0
    return out


def print_table(results: list):
    print("\n=== BINARY SIZE ===")
    for r in results:
        print(f"  {r['name']:8s} {r['size_bytes']:>10,d} B ({r['size_bytes']/1048576:.2f} MiB)")
    names = [r["name"] for r in results]
    workloads = list(results[0]["workloads"].keys())
    print("\n=== WORKLOAD MEDIANS (wall_ms | rss_MiB | peak_MiB | instr_M) ===")
    for w in workloads:
        line = f"  {w:14s}"
        for r in results:
            m = r["workloads"].get(w)
            if not m:
                continue
            line += f"  [{r['name']}: {m['wall_ms']:7.2f}ms | {m['rss_bytes']/1048576:5.2f}M | {m['peak_bytes']/1048576:5.2f}M | {m['instr']/1e6:7.1f}M]"
        if len(results) == 2:
            a, b = results[0]["workloads"].get(w), results[1]["workloads"].get(w)
            if a and b and b["wall_ms"] > 0 and b["rss_bytes"] > 0:
                line += f"  (speed {a['wall_ms']/b['wall_ms']:.2f}x, rss {a['rss_bytes']/b['rss_bytes']:.2f}x)"
        print(line)


def main():
    ap = argparse.ArgumentParser()
    ap.add_argument("--tier", default="M", choices=["F", "S", "M", "L"])
    ap.add_argument("--repeats", type=int, default=3)
    ap.add_argument("--rust", default=RUST_DEFAULT)
    ap.add_argument("--blood", default=BLOOD_DEFAULT)
    ap.add_argument("--mode", default="both", choices=["rust", "blood", "both"])
    ap.add_argument("--out", default="")
    args = ap.parse_args()

    with tempfile.TemporaryDirectory(prefix="tv-bench-") as td:
        work = Path(td)
        corpus = work / "corpus"
        meta = gen_corpus(corpus, args.tier)
        print(f"corpus tier={meta['tier']} files={meta['files']} bytes={meta['bytes']:,d} ({meta['bytes']/1048576:.2f} MiB)")
        results = []
        if args.mode in ("rust", "both"):
            results.append(bench_binary("rust", args.rust, corpus, work, args.tier, args.repeats))
        if args.mode in ("blood", "both"):
            results.append(bench_binary("blood", args.blood, corpus, work, args.tier, args.repeats))
        print_table(results)
        if args.out:
            Path(args.out).write_text(json.dumps({"corpus": meta, "results": results}, indent=2) + "\n")


if __name__ == "__main__":
    main()
