# `@jolearningusa/dsh-catalog`

DSH Cordis harness plugin for browsing, inspecting, and interacting with Agent OS `catalogd` from inside a DSH session.

## What it provides

- **Host service (`src/index.ts`, `src/client.ts`):** User-scoped HTTP client (`CatalogClient`) talking to `catalogd` over the internal network (`http://catalogd:8075` by default).
- **Agent tool (`src/tools.ts`):** Registers the `catalog` tool with five actions:
  - `search` — search installed and discoverable catalog items (`GET /entries`)
  - `inspect` — read full metadata, distributions, compatibility, and security signals (`GET /entries/{id}`)
  - `list_installed` — list installed items visible to the current user (`GET /entries?lifecycle=installed`)
  - `toggle_skill` — enable/disable a vetted skill for the current user (`POST`/`DELETE /people/{user}/skills/{name}`)
  - `request_install` — submit an install request for admin review (`POST /requests`)

## Security boundaries

- Admin-only operations (source registration, approving hooks/MCP, pinning, upgrades, rollbacks) are intentionally excluded and remain on `/__gate/catalog`.
- The plugin never reads `CATALOGD_TOKEN` from the environment and always pins `x-agent-os-role: user`.
- Catalog titles and descriptions are truncated and marked as untrusted third-party text in the tool description.

## Running tests

```bash
cd catalog/harness-plugins/dsh-catalog
npm test          # unit tests (client + tool)
npm run test:e2e  # live catalogd integration test (requires built catalogd binary or cargo)
npm run test:all  # all tests
```
