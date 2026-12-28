# Governance

## Authority

- Product owner: Repository maintainer (`@joe-broadhead`)
- Release publication and repository visibility: Repository owner only

## Decision records

Architecture decisions live in `docs/adr/`.

## Release process

1. CI green on `master` (Ubuntu and macOS, including `ASan`/`UBSan`/`TSan`, `check_seal.sh`, and `check_verify_json.py`).
2. `make ci` builds `./tv/trace-vault` (`--release --opt z --lto full --strip-blame`) and runs all gates.
3. Evidence checked against `docs/release/RC_GATE.md`.
4. The repository owner accepts or rejects the candidate.
5. Only the repository owner may set repository visibility public and publish packages.

## Bots and agents

Automation may build private candidates and open docs. Automation must **never** change GitHub visibility or publish the first public release.
