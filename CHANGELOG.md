# Changelog

All notable changes to `trace-vault` are documented in this file.

The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [0.0.0]

Initial public-ready Blood `0.0.25` release.

- Pure Blood `0.0.25` vault (`tv/`) with zero third-party Blood package dependencies over a thin `< 1,000`-line C11 shim (`tv/c/{tv_abi.h,tv_sqlite.c,tv_crypto.c,tv_zstd.c,tv_posix.c}`, `932` lines, `-Werror`).
- Explicit `caps`/`test_caps: [.Env, .Stdio, .Process]` (zero `.Net` capability) and CI-enforced zero-network symbol seal (`scripts/check_seal.sh` using `nm -u` on macOS and `nm -Du`/`readelf --dyn-syms` on Linux).
- Streaming 256 KiB pinned-`dfd` `cmd_export`, zero-alloc redactor hot paths, 64-slot prepared-statement LRU cache, `CommitUnknown`/`Poisoned` durability guard, and `std.SecureMap` HashDoS defense.
- OpenSSL `EVP_aes_256_gcm` + HKDF-SHA256 `TV02` payload encryption (including crash-safe staged `encrypt-key --migrate`), linear-time typed redactor (`TV-08`), 10-invariant `verify` with per-generation JSONL byte-range continuity (`scripts/check_verify_json.py`), transitive dual-provenance `delete`, manifest-verified bundle `backup`/`restore`, `enroll` throttling & `launchd`/`systemd` templates, `banner`, and 13 registered adapters (`12/12` conformance).
- Full-suite `ASan`, `UBSan`, and `TSan` CI (including 3 seeded property tests), Ubuntu `lld` full LTO, `blood-scanner` advisory report, portable `ubuntu-24.04` + `BLOOD_CPU=generic` tag-triggered release workflow with `SHA256SUMS.txt` and public SLSA provenance attestations, and MkDocs Material documentation site.
