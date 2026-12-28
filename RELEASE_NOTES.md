# trace-vault `0.0.0` (Blood `0.0.25` Release)

Initial fresh `v0.0.0` release of `trace-vault` built in **Blood `0.0.25`** with zero third-party Blood package dependencies over a thin `< 1,000`-line `-Werror` C11 shim (`tv/c/`).

- **Zero `.Net` capability and zero network symbols** (`caps`/`test_caps: [.Env, .Stdio, .Process]`, enforced by `scripts/check_seal.sh`).
- **Full `TV02` payload encryption** (OpenSSL `EVP_aes_256_gcm` + HKDF-SHA256 + AAD) including crash-safe staged **`encrypt-key --migrate`**. Operational metadata (`cwd`, `file_effects.path`, repo/source paths, hostname, username, tool names, model names, timestamps) remains plaintext in SQLite.
- **Performance:** streaming 256 KiB pinned-`dfd` `export --include-raw`, 64-slot statement LRU cache, zero-alloc redactor hot paths, `std.SecureMap` HashDoS defense.
- **Verification & durability:** 10-invariant `verify` (including per-generation JSONL byte-range continuity), `CommitUnknown`/`Poisoned` guard, transitive dual-provenance `delete`, manifest-verified bundle `backup`/`restore`, 13 registered adapters (`12/12` conformance), and 3 seeded property tests.
- **Not a sole archive:** keep native coding-agent stores alongside your vault. Historical Rust `1.0.0` source is preserved on branch `rust-archive`.
- **Release binary runtime requirements:** Linux `x86_64` archives are built on Ubuntu `24.04` (`glibc 2.39+`) with `BLOOD_CPU=generic` (no AVX2 required) and need system `libsqlite3`, `libcrypto`, and `libzstd`. macOS `arm64` archives link Homebrew `openssl` and `zstd` (`brew install openssl zstd`) alongside SDK `libsqlite3`.
