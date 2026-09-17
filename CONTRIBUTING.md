# Contributing to trace-vault

## Principles
- Prefer small, evidenced changes over broad rewrites.
- Never mutate native provider stores.
- Do not claim provider support without fixtures + conformance.
- Do not put real user traces or secrets into the repository.

## Workflow
1. Branch from `master` (or worktree).
2. `cargo test --workspace --locked`
3. `cargo clippy --workspace --all-targets --locked -- -D warnings`
4. `cargo fmt --all`
5. Update docs/fixtures when contracts change.
6. Direct push to `master` is allowed for the owner during private RC velocity.
7. Branch protection on `master` is already applied; see `docs/release/BRANCH_PROTECTION.md`.

## Evidence gates
- Claim matrix: `docs/architecture/CLAIM_MATRIX.md`
- Soak: `./scripts/soak.sh`
- Dogfood: `./scripts/dogfood-qualify.sh`
- Sign: `./scripts/sign-release.sh`

## Adding a provider
See [`docs/providers/ADAPTER_AUTHORING.md`](https://github.com/joe-broadhead/trace-vault/blob/master/docs/providers/ADAPTER_AUTHORING.md).

## Architecture decisions
Record ADRs under `docs/adr/`.

## License
Contributions are dual-licensed Apache-2.0 OR MIT.
