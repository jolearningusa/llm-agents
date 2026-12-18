# catalogd

The Agent OS catalog service, in Rust. Spec:
[`docs/specs/catalogd.md`](../docs/specs/catalogd.md).

Implemented slices:
- **C0:** `GET /healthz` and `GET /index.json` (the DSH harness-plugin market
  index from `<CATALOGD_CATALOG_DIR>/repo/catalog/index.json`).
- **C1a:** `CATALOGD_TOKEN` bearer auth, gate identity headers
  (`X-Agent-OS-User`, `X-Agent-OS-Teams`, `X-Agent-OS-Role`), unified
  `CatalogEntry` v2 schema (with v1 compatibility), Zone 1 + Zone 2 loading and
  cross-registry deduplication, `GET /entries`, `GET /entries/{*id}`, and
  `GET /registries`.

```bash
cargo test --locked
CATALOGD_ADDR=127.0.0.1:8075 CATALOGD_CATALOG_DIR=/tmp/catalog CATALOGD_TOKEN=dev cargo run
curl -s http://127.0.0.1:8075/healthz
curl -s -H "Authorization: Bearer dev" "http://127.0.0.1:8075/entries?lifecycle=all"
```

Checks before a push are in [AGENTS.md](../AGENTS.md#checks).
