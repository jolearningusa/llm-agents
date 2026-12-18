# catalogd

The Agent OS catalog service, in Rust. Spec:
[`docs/specs/catalogd.md`](../docs/specs/catalogd.md).

Slice C0: `GET /healthz` and `GET /index.json` (the DSH harness-plugin market
index from `<CATALOGD_CATALOG_DIR>/repo/catalog/index.json`).

```bash
cargo test --locked
CATALOGD_ADDR=127.0.0.1:8075 CATALOGD_CATALOG_DIR=/tmp/catalog cargo run
curl -s http://127.0.0.1:8075/healthz
```

Checks before a push are in [AGENTS.md](../AGENTS.md#checks).
