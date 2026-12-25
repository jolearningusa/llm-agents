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
- **Browse page:** `GET /browse` serves a read-only static page (TypeScript
  source in `browse/`, built script committed at `browse/dist/app.js` and
  embedded in the binary). It calls the read APIs above. Rebuild with
  `npm ci --ignore-scripts && npm run build` in `browse/` after editing
  `browse/src/app.ts`.
- **C1b:** `POST /people/{id}/enable` and `/disable`, `GET /people/{id}/enabled`,
  compatibility `POST`/`DELETE /people/{id}/skills/{name}`, `.catalog-skills`
  links when `CATALOGD_USERS_DIR` is set, and the install-request queue
  (`POST /requests`, `GET /requests`), which an admin approves or denies
  (`POST /requests/{id}/approve`, `/deny`).
- **C2:** admin `GET`/`POST /sources`, `DELETE /sources/{id}`,
  `POST /sources/{id}/refresh`, `GET /sources/{id}/plugins`,
  `POST /sources/{id}/install`, `GET /updates`,
  `POST /plugins/{name}/upgrade` and `/rollback`. Registry adapters write
  Zone 2 snapshots under `discovery/`. Installs pin a 40-character commit and
  run `CATALOGD_UNPACKER`.
- **C3:** Path B team publishing. `GET`/`POST /teams/{team}/plugins`,
  `PUT`/`DELETE /teams/{team}/plugins/{name}`,
  `POST /teams/{team}/plugins/{name}/rollback` and `/approve`. Maintainers
  are identified by `X-Agent-OS-Maintainer-Teams`. Revisions live under
  `teams/<team>/plugins/<name>/v<N>/` with an `active` link. Hooks,
  `.mcp.json`, and harness plugins stay quarantined until an admin approves.

```bash
cargo test --locked
CATALOGD_ADDR=127.0.0.1:8075 CATALOGD_CATALOG_DIR=/tmp/catalog CATALOGD_TOKEN=dev cargo run
curl -s http://127.0.0.1:8075/healthz
curl -s -H "Authorization: Bearer dev" "http://127.0.0.1:8075/entries?lifecycle=all"
```

Checks before a push are in [AGENTS.md](../AGENTS.md#checks).
