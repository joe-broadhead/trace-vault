# Changelog

All notable changes to `trace-vault` (Blood `0.0.25` edition) are documented here.

Historical Rust `1.0.0` and pre-1.0 releases are preserved on branch `rust-archive`.

## [0.0.0] — Initial Blood `0.0.25` Release

- Fresh Blood `0.0.25` port (`tv/`) with zero third-party Blood package dependencies (no `deps` field in `tv/package.blood`) and a thin `< 1,000`-line `-Werror` C11 shim (`tv/c/{tv_abi.h,tv_sqlite.c,tv_crypto.c,tv_zstd.c,tv_posix.c}`).
- Explicit `caps`/`test_caps: [.Env, .Stdio, .Process]` (zero `.Net` capability) and CI-enforced zero-network symbol seal (`scripts/check_seal.sh` using `nm -u` on macOS and `nm -Du`/`readelf --dyn-syms` on Linux).
- Streaming 256 KiB pinned-`dfd` `cmd_export`, zero-alloc redactor hot paths, 64-slot prepared-statement LRU cache, `CommitUnknown`/`Poisoned` durability guard, and `std.SecureMap` HashDoS protection.
- Crash-safe staged `encrypt-key --migrate`, linear-time typed redactor (`TV-08`), 10-invariant `verify` with per-generation JSONL byte-range continuity (`scripts/check_verify_json.py`), transitive dual-provenance `delete`, manifest-verified bundle `backup`/`restore`, `enroll` throttling & `launchd`/`systemd` unit templates, `banner`, and 3 seeded property tests (`29/29` native + `--asan` + `--ubsan` + `--tsan`, `12/12` conformance).
- Tag-triggered `.github/workflows/release.yml` with Ubuntu `lld` full LTO (`#3422`), `SHA256SUMS.txt`, and `actions/attest-build-provenance`, plus MkDocs Material Pages site.
