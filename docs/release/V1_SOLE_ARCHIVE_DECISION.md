# Sole-Archive Policy

`trace-vault` is **not** a sole archive or replacement for native coding-agent stores. It opens native stores read-only (`file:...?mode=ro` with `SQLITE_DBCONFIG_DEFENSIVE=1` and `trusted_schema=OFF`) and builds a private, verifiable evidence vault alongside them. Keep native provider histories and back up your vault with `trace-vault backup --out <dir>`.
