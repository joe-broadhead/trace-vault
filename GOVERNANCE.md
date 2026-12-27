# Governance

## Authority
- Product owner: Joseph Broadhead
- Release publication and repository visibility: Joseph only

## Decision records
Architecture decisions live in `docs/adr/`.

## Release process
1. CI green on `master`
2. `make ci` builds `./tv/trace-vault` (`--release --opt z --lto full --strip-blame`) and runs all gates
3. Evidence filled in `docs/release/RC_GATE.md`
4. Joseph accepts or rejects the candidate
5. Only Joseph may set repository public and publish packages

## Bots and agents
Automation may build private candidates and open docs. Automation must **never** change GitHub visibility or publish the first public release.
