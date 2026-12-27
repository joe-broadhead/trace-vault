# Platform Matrix

| Platform | Architecture | Build & CI Status | System Libraries |
| --- | --- | --- | --- |
| macOS (arm64) | `aarch64-apple-darwin` | Required CI (`blood (macos-latest)`) | `libsqlite3`, OpenSSL `libcrypto`, `libzstd`, `libSystem` |
| Linux (x86_64) | `x86_64-unknown-linux-gnu` | Required CI (`blood (ubuntu-latest)`) | `libsqlite3`, OpenSSL `libcrypto`, `libzstd`, `libc` |

Windows is not currently a CI-verified target for the POSIX `openat`/`O_NOFOLLOW`/`flock` shim.
