# Soak Testing

Run multi-cycle incremental ingest, verify, and rebuild soak tests against synthetic fixtures with:

```bash
TRACE_VAULT_BIN=./tv/trace-vault SOAK_CYCLES=20 ./scripts/soak.sh
```

Never run automated soak scripts against `~/.trace-vault` or live private agent stores.
