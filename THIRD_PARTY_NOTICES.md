# Third-Party Notices

`trace-vault` (Blood `0.0.25` edition) has **no `deps` field in `tv/package.blood` (zero third-party Blood package dependencies)** and dual-licenses its own source under **MIT OR Apache-2.0** (see `LICENSE-MIT` and `LICENSE-APACHE`).

At build/runtime, the thin C shim (`tv/c/`, strictly `< 1,000` LOC) dynamically links only audited system/native libraries:

| Library | Role | License |
|---|---|---|
| **Blood `0.0.25` toolchain & stdlib** | Language compiler, runtime, and standard library | Apache-2.0 / MIT (upstream `anomalyco/blood`) |
| **SQLite 3 (`libsqlite3` + FTS5)** | Canonical store, transactions, online backup, FTS5 search | Public Domain |
| **OpenSSL `libcrypto` (`EVP`)** | `TV02` AES-256-GCM AEAD, HKDF-SHA256, streaming SHA-256, `RAND_bytes`, `OPENSSL_cleanse`, `CRYPTO_memcmp` | Apache-2.0 |
| **Zstandard (`libzstd`)** | Streaming decompression for checksummed `.jsonl.zst` inputs | BSD-3-Clause |
| **POSIX libc / `libSystem`** | `openat`, `O_NOFOLLOW`, `flock`, `fsync`/`F_FULLFSYNC`, `lstat`, `realpath`, signals | Platform OS license |

Documentation is built with **MkDocs Material** (MIT) using the exact pinned versions in `docs/requirements.txt`.

The historical Rust `1.0.0` dependency tree is preserved on branch `rust-archive` (tag `rust-archive-9431342`).
