# Schema & contract compatibility (M1)

- `CONTRACT_VERSION` (semver string) describes public domain contracts.
- `SCHEMA_USER_VERSION` (integer) is SQLite `PRAGMA user_version`.
- Opening a vault with a **newer** user_version than this binary supports fails without mutation.
- Migrations are ordered and transactional; v1 is the only migration in M1.
- Adapters declare `schema_fingerprint` strings; tool version alone is not schema identity.
- Compatibility tiers (tested / compatible / partial / unknown / unsupported) are reported via capability manifests and conformance reports; full provider matrices land with M2.

## JSON / NDJSON

CLI `--json` output is a stability surface for automation. Fields may be added; removals require a major contract bump.
