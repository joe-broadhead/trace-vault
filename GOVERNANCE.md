# Governance

## Maintainers
trace-vault is maintained by [@joe-broadhead](https://github.com/joe-broadhead).
`.github/CODEOWNERS` lists who reviews each part of the repository.

## Decisions
- Maintainers review and merge pull requests, and decide on scope
  (`docs/concepts/vision.md`) and on releases.
- Architecture decisions are recorded as ADRs in `docs/adr/`.
- Disagreements are worked through in the relevant issue or pull request; the
  maintainers make the final call.

## Release process
1. CI green on `master`.
2. A maintainer sets `VERSION`, updates `CHANGELOG.md`, and pushes a `v<VERSION>` tag.
3. `.github/workflows/release.yml` gates, builds and signs the archives and opens
   a draft GitHub release.
4. A maintainer reviews the draft and publishes it.

The details are in `docs/contributing/releasing.md`.

## Bots and agents
Automation (CI, Dependabot, coding agents) may build, test, open pull requests
and draft releases. It never changes repository settings or visibility, and it
never publishes a release: a maintainer publishes each one by hand.
