# catalogd: the Agent OS catalog service

Status: Draft · slices C0 + C1a + C1b + C2 + C3 implemented (`catalogd/`, `catalog/`),
plus a read-only browse page at `GET /browse` · W5 harness index generation is
specified in [`harness-index.md`](harness-index.md) · Owner: Claude (agent-os
thread "Move Catalogd to llm-agents in Rust") · Date: 2026-12-18.

Platform spec (how Agent OS uses the catalog: layers, workspaces,
specialists, mounts, the `/__gate/catalog` page and the acceptance criteria
AC-1..AC-16): agent-os
[`docs/dsh_specs/dsh-workspaces-specialists.md`](https://github.com/jolearningusa/agent-os/blob/main/docs/dsh_specs/dsh-workspaces-specialists.md). This document owns
`catalogd` itself: its API, storage, sources, publishing, build and CI. Where
the two overlap, this one wins for `catalogd`'s behavior and the platform spec
wins for everything around it.

## Terms

Same glossary as the platform spec. **Plugin** = a Claude Code / OpenAI Codex
style bundle (skills, MCP servers, hooks, subagents). **Harness plugin** = a
DSH Cordis plugin. **Skill** = a `SKILL.md` folder. **W0..W6** are the
platform spec's slices; `catalogd`'s own slices C0..C4 (below) deliver its
part of W2 and W5.

## In short

- `catalogd` is a small **Rust** HTTP service, in this repo under
  `catalogd/`, with its own CI (user decision 2026-12-18).
- It serves the catalog (this repo, checked out on the Agent OS server at
  `<data>/catalog/repo`) to people's DSH containers, lets each person switch
  catalog items on or off for themselves, lets admins add outside plugin repos
  and upgrade plugins explicitly, and lets team maintainers publish team
  skills and plugins.
- agent-os gets it through its `llm-agents` submodule and runs it as a Docker
  service built from that submodule, later and only if needed.
- The API is internal (Agent OS server networks only) and uses a bearer token
  like agent-os's `userd`. The person's id and roles always come from the
  gate, never from the request body.

## Where it lives, build and CI

| Topic | Decision |
|---|---|
| Source | `catalogd/`: Cargo crate (`Cargo.toml`, `Cargo.lock` committed, `rust-toolchain.toml` pinning Rust 1.97.0), unit tests in `src/`, HTTP tests in `tests/`, `Dockerfile`, `deny.toml` |
| CI | `.github/workflows/catalogd.yml`, on changes under `catalogd/`: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --locked`, `cargo deny check` (licenses, RustSec advisories, crate sources), `docker build`, and a smoke test of the image (`/healthz` up, missing index answers 404). Harness index CI is `.github/workflows/harness-index.yml` (see [`harness-index.md`](harness-index.md)). agent-os CI does not build or test `catalogd` |
| Crates | Few and common: `tokio` and `axum` (HTTP), `serde` (with `derive`) + `serde_json` (API, `catalog.json`, `registries.json`, discovery snapshots), `tracing` + `tracing-subscriber` (content-free logs). C2 adds `yaml-rust2` (YAML 1.2 parse, no tag evaluation) for Docker MCP `server.yaml`, and `reqwest` with `rustls` for HTTP registries so the runtime image stays a single binary. C3 adds `sha2` for revision content hashes. Git work shells out to the `git` CLI, as agent-os's `fetch-catalog.sh` does, instead of linking libgit2. New crates need a reason in the PR and must pass `cargo deny`. C2 also allows the extra licenses those crates pull in (`ISC`, `Zlib`, `MIT-0`, `CDLA-Permissive-2.0`). The browse page adds no crate |
| The browse page | Static files under `catalogd/browse/` (`index.html`, `app.css`, `src/app.ts`). The TypeScript compiler (`typescript` on npm, dev-only, pinned in `catalogd/browse/package-lock.json`) writes `catalogd/browse/dist/app.js`. That built script, the HTML and the CSS are compiled into the binary with `include_str!` and served from `catalogd`. No Node process at runtime. The product page `/__gate/catalog` stays in agent-os's gate |
| Image | Two stages: `rust:1.97.0-slim-trixie` builds, `debian:trixie-slim` runs as a non-root user (uid 10075) with `git`, `python3` and CA certificates. Listens on `8075`. The build stage copies `browse/index.html`, `browse/app.css` and `browse/dist/app.js` next to the crate so they can be embedded. The runtime image still contains only the binary |
| How agent-os gets it | Its `llm-agents` submodule pin is the `catalogd` version it runs; bumping it is a normal agent-os PR. That pin is separate from `CATALOG_REF`, the branch of catalog content agent-os's deploy checks out into `<data>/catalog/repo` |
| Running it | Later, and only if needed: agent-os adds a `catalogd` service to its `compose.yaml` with `build: ./llm-agents/catalogd` (image `${STACK:-agent-os}-catalogd:local`, built on the server like the DSH image), `<data>/catalog` mounted at `/data/catalog`, and the people networks. agent-os `deploy.sh` then also runs `git submodule update --init llm-agents`. Until then, deploy works from `fetch-catalog.sh` alone (platform slice W0) |
| The page | `/__gate/catalog` stays in agent-os's gate (Node, like the other gate pages) and calls `catalogd` over the internal network for enable, install requests and admin actions. A separate read-only page is served by `catalogd` itself at `/browse` (see [Browse page](#browse-page)) |

### Configuration

| Variable | Default | Meaning |
|---|---|---|
| `CATALOGD_ADDR` | `0.0.0.0:8075` | Listen address (the container binds its own network only) |
| `CATALOGD_CATALOG_DIR` | `/data/catalog` | The server catalog folder (`<data>/catalog` on the host) |
| `CATALOGD_TOKEN` (C1a) | none | Bearer token the gate and `userd` send; every route except `/healthz`, `/index.json` and the static browse assets (`/browse`, `/browse/`, `/browse/app.js`, `/browse/app.css`) refuses requests without it (returns `503` if unset, `401` if missing or wrong). The browse assets contain no catalog data |
| `CATALOGD_USERS_DIR` (C1b) | none | Host folder of people homes (`<data>/users`). When set, enable/disable reconciles `<users>/<id>/home/.catalog-skills/`. When unset, `enabled.json` is still written and link reconciliation is skipped (homes are not mounted until agent-os wires the service) |
| `CATALOGD_MOUNT_ROOT` (C1b) | `/opt/agent-os/catalog` | Path of the catalog as seen inside a person's DSH container. `.catalog-skills` links point here, not at `catalogd`'s own filesystem paths |
| `CATALOGD_REFRESH_INTERVAL` (C2) | `6h` | How often configured sources are fetched for update checks |
| `CATALOGD_UNPACKER` (C2) | `/opt/agent-os/scripts/unpack_plugins.py` | Path of the plugin unpacker |
| `RUST_LOG` | `info` | Log filter |

### Plugin validation

`catalogd` runs agent-os's existing
[`scripts/platform/unpack_plugins.py`](https://github.com/jolearningusa/agent-os/blob/main/scripts/platform/unpack_plugins.py)
for every install, upgrade and team publish, so deploy and `catalogd` apply
one set of rules (manifest check, path safety with no symlink escape, plain
YAML with no `!!js` tags). The image ships `python3`; the server mounts the
agent-os checkout's `scripts/platform/` read-only at `/opt/agent-os/scripts`.
Whether to port it to Rust is open question 1.

## Server catalog folder (Three-Zone Hybrid)

`catalogd` organizes catalog data into three distinct zones so people can browse
a unified view across first-party and external public directories without ever
weakening container isolation (AC-8) or explicit admin approval (AC-12):

1. **Zone 1 — Curated git truth (`repo/`):** Checked out from `llm-agents`
   (`shared/skills/`, `catalog/catalog.json`, `catalog/registries.json`,
   `catalog/plugins/`, `catalog/harness-plugins/`, `catalog/index.json`).
   First-party bundles made only of `shared/skills/` folders (for example
   `coding`) are listed by path in the root `.claude-plugin/marketplace.json`
   (`strict: false`, no copies) and have a `kind: plugin` entry in
   `catalog/catalog.json`; `scripts/check-plugins` keeps the two in sync.
   PR review is the approval gate; portable to DSH, Hermes, OpenClaw, Claude
   Code, Codex, and Cursor.
2. **Zone 2 — Scheduled read-only discovery cache (`discovery/`):** Server-local
   normalized JSON snapshots synced from external directories and registries
   (Anthropic Official, OpenAI Plugins, Official MCP Registry, Docker MCP
   Catalog, optional Skills.sh, optional Glama). **Never mounted into people's
   DSH containers** and never committed to public git (preserving provider data
   licenses such as Glama's attribution/redistribution terms).
3. **Zone 3 — Approved unpacked runtime (`skills/`, `plugins/`, `plugins.patch.yml`, `teams/`):**
   Only pinned, validated, admin-approved (or team-published) artifacts enter
   these folders, which `userd` mounts read-only into `dsh-<id>` containers.
   There is **zero live federation** on user page loads.

```text
<data>/catalog/                  mounted at /data/catalog in catalogd (read-write)
  repo/                          Zone 1: this repo at CATALOG_REF (agent-os fetch-catalog.sh)
    shared/skills/<name>/SKILL.md
    catalog/catalog.json         v2 unified manifest (backward-compatible with v1)
    catalog/registries.json      declarative external directory/registry configuration
    catalog/index.json           DSH market index of harness plugins (served as /index.json)
  skills/  plugins/              Zone 3: unpacked, valid skills and plugins (mounted RO into people containers)
  plugins.patch.yml              Zone 3: generated Cordis overlay for unpacked MCP servers, hooks, agents
  sources.json                   (C2) registered sources and pinned installs, no secrets
  sources/<source-id>/           (C2) read-only git mirror per source (NOT mounted into people containers)
  installed.json                 (C2) Zone 3 installed entries from pinned unpacks
  discovery/                     Zone 2: normalized external discovery snapshots (NOT mounted into people containers)
    <registry-id>.json           per-registry normalized CatalogEntry[] snapshot
    merged-index.json            optional pre-merged deduplicated cache (atomic swap)
  teams/<team-id>/plugins/<name>/v<N>/   (C3) immutable team revisions, plus an `active` link
  people/<id>/enabled.json       (C1b) what each person switched on or off
  requests.json                  (C1b) non-admin install-request queue, no secrets
```

Each person's DSH home holds `.catalog-skills/`, a folder of links that
`catalogd` keeps in step with what the person enabled (C1b). People's
containers see only Zone 3 unpacked folders read-only, never `catalogd`'s write
access, `sources/`, or `discovery/`.

## Unified Catalog Schema (`CatalogEntry` v2)

Per the platform Compatibility Rule, `catalogd` adds **no custom fields** to
native files (`SKILL.md`, `plugin.json`, `.mcp.json`, `catalog/index.json`).
All unified organization metadata lives in `catalog/catalog.json` (version 2,
with seamless v1 reader compatibility) and `<data>/catalog/discovery/*.json`.

**Decisions (2026-12-18):**
- **Deduplicated logical entries:** When the same integration (for example
  Linear or Playwright) appears in multiple external directories/registries,
  `catalogd` merges them by canonical `id`, normalized `canonical_repo`, or
  `aliases` into one logical `CatalogEntry` with selectable `distributions[]`
  and multi-source `sources[]`. A shared `canonical_repo` merges two entries
  only when they come from different registries and sit at the same folder
  of that repo (`sources[].path`, empty for the repo root): one registry
  lists many plugins from its own repo (OpenAI plugins, `anthropics/skills`),
  and monorepos such as `modelcontextprotocol/servers` hold many servers.
  The merge looks candidates up by id, alias,
  `registry:entry` source key and repo instead of scanning every entry, so
  a catalog with tens of thousands of discovered entries still answers
  `GET /entries` in well under a second; the result is the same as a scan
  (first earlier match wins).
- **End-user discovery + request-install:** Regular users on `/__gate/catalog`
  can browse and search the unified view (including Zone 2 `discovered` items)
  with trust and compatibility badges, and submit an install request for
  unapproved external items; only server admins can pin and unpack them.
- **Registry inclusion policy:** Official directories (Anthropic Official,
  OpenAI Plugins) and open registries (Official MCP Registry, Docker MCP
  Catalog, plus curated/optional Skills.sh) are enabled in
  `catalog/registries.json`. **Glama** is omitted/disabled initially (optional
  server-local-only cache with `GLAMA_API_KEY` via `auth_env`, mandatory
  visible credit + listing backlink, and `no-git-redist`). **Smithery** is
  manual repo/URL import only (its documented public API shut down on
  2026-10-31).

### Logical Entry Fields

| Field | Type / Values | Purpose |
|---|---|---|
| `id` | string | Stable canonical ID: `first-party/<kind>/<slug>`, `team/<team>/<kind>/<slug>`, `mcp/<reverse-dns>`, or `<kind>/<publisher>/<slug>` |
| `slug` | kebab-case string | Local folder/identifier name when unpacked (`[a-z0-9]+(-[a-z0-9]+)*`) |
| `name` | string (optional, v1 compat) | Mirrors `slug` in `catalog/catalog.json` so v1 consumers (`unpack_plugins.py`) keep working |
| `title`, `description` | string | Display name and summary |
| `kind` | `skill` \| `mcp_server` \| `plugin` \| `harness_plugin` \| `specialist` | Top-level catalog item category |
| `categories`, `aliases` | `string[]` | Discovery tags and former/registry-specific IDs (e.g. Anthropic `renames`, `docker:mcp/<slug>`) |
| `canonical_repo` | string (optional) | Normalized git repo URL used for cross-registry deduplication |
| `origin` | `first_party` \| `team_git` \| `team_managed` \| `official_directory` \| `public_registry` \| `custom_git` | Where the entry came from |
| `scope` | `platform` \| `team:<team-id>` \| `external` | Visibility & layer scope (`external` = discovered, not yet installed) |
| `lifecycle` | `discovered` \| `staged` \| `quarantined` \| `installed` \| `deprecated` \| `withdrawn` | Installation and review state |
| `default_for` | `everyone` \| `opt-in` \| `none` | Default enablement for installed entries |
| `trust_tier` | `first_party` \| `team_reviewed` \| `official_directory` \| `registry_verified` \| `community_unverified` | 5-tier verification model orthogonal to `lifecycle` |
| `components` | `{ skills[], mcp_servers[], hooks: { format, count }, subagents[], lsp_servers[], cordis_bundle }` | Distinguishes skills-only, remote-MCP-only, and combined bundles |
| `distributions[]` | `{ id, mode, transport, runtime, auth, egress }` | Selectable runtime variants: `mode` is `static_files` \| `remote_http` \| `local_stdio` \| `container_oci` \| `in_process_harness`; `auth.scheme` covers `none` \| `env_secret` \| `api_key_header` \| `oauth2_1` plus typed `env_vars` and `config_schema` |
| `sources[]` | `{ registry_id, registry_entry_id, upstream_kind, repo?, path?, ref?, pinned_ref?, latest_ref?, content_sha256?, listing_url?, fetched_at?, attribution?, license_policy? }` | Multi-source provenance, exact commit/digest pins, and provider attribution requirements |
| `security_signals` | `{ has_executable_code, has_hooks, has_skill_scripts, requires_network_egress, sbom_verified, is_duplicate, is_promoted_listing, deprecated }` | Surfaced as review badges in `/__gate/catalog` |
| `compatibility` | Map of harness (`dsh`, `claude_code`, `codex`, `chatgpt`, `cursor`, `hermes`, `openclaw`) → `{ status: native \| adapted \| partial \| unsupported, distribution_id?, notes? }` | Deterministically computed from `kind`, `components`, and `distributions[]` when not explicitly overridden |

### Gate Identity Headers

Protected routes read caller identity strictly from gate-injected headers
(never from the request body):

| Header | Meaning |
|---|---|
| `Authorization: Bearer <token>` | Shared secret matching `CATALOGD_TOKEN` |
| `X-Agent-OS-User` | Authenticated person ID / email |
| `X-Agent-OS-Teams` | Comma-separated list of team slugs the caller belongs to |
| `X-Agent-OS-Role` | `admin` or `user` (default `user` when omitted) |
| `X-Agent-OS-Maintainer-Teams` (C3) | Comma-separated team slugs the caller maintains. Write routes for Path B require this or `admin` |

Entries with `scope: team:<team-id>` are returned only when `X-Agent-OS-Role`
is `admin` or `<team-id>` is listed in `X-Agent-OS-Teams`.

## HTTP API

| Call | Who | Result |
|---|---|---|
| `GET /index.json` | People containers | DSH market index (no token; read-only, on the people networks only) |
| `GET /browse`, `GET /browse/`, `GET /browse/app.js`, `GET /browse/app.css` | Anyone who can open catalogd's port | Read-only browse page (no token). The HTML, CSS and script contain no catalog entries. Any other `/browse/...` path is `404` `{"error":"not found"}`. See [Browse page](#browse-page) |
| `GET /entries?kind=&scope=&lifecycle=&trust=&harness=&hosting=&source=&q=&limit=&offset=` | Any user (filtered to platform + own teams + external when `lifecycle` includes `discovered`) | Deduplicated `CatalogEntry` v2 list (`lifecycle` defaults to `installed` for backward compatibility) |
| `GET /entries/{*id}` | Any user (same team-scope check) | Single `CatalogEntry` v2 detail with all distributions, provenance, security signals, compatibility, and attribution (`404` if missing or outside caller's scope) |
| `GET /registries` | Any user | Configured external directories/registries from `catalog/registries.json` plus local discovery snapshot status (counts, freshness; no secrets) |
| `POST /people/{id}/enable {name}` / `POST /people/{id}/disable {name}` | Self (id from gate) | `204`; updates `people/<id>/enabled.json` and the links in the person's `.catalog-skills`. See [Per-person enable and install requests](#per-person-enable-and-install-requests) |
| `GET /people/{id}/enabled` | Self | `{enabled, disabled, skills}`: stored prefs plus the skill slugs that would currently be linked |
| `POST /people/{id}/skills/{name}` / `DELETE /people/{id}/skills/{name}` | Self | Compatibility aliases of enable / disable (`204`), matching the shipped `dsh-catalog` plugin and the agent-os loopback forwarder |
| `POST /requests {entry_id, distribution_id?, reason?}` | Any user | `201` with the queued request (`status: pending`). Does not install |
| `GET /requests` | Any user (own rows); admin sees every row | `{requests: [...]}` |
| `POST /requests/{id}/approve {commit?, confirm_hooks?}` | Server admin only | Installs the requested entry, pinned, and marks the request `installed`. See [Approve and deny](#approve-and-deny) |
| `POST /requests/{id}/deny {reason?}` | Server admin only | Marks the request `denied` |
| `GET /sources`, `POST /sources`, `DELETE /sources/{id}` | Server admin only (W2) | List, register (`source_type`, `trust_ceiling`), or remove configured external sources. Team maintainers cannot register a source |
| `POST /sources/{id}/refresh` | Admin | Fetches latest upstream refs or discovery snapshots for the source and refreshes update status |
| `GET /sources/{id}/plugins` | Admin | Browse plugins/skills/MCP servers discovered in the source with install & pin status |
| `POST /sources/{id}/install {entry_id\|plugin, distribution_id?, commit\|pinned_ref, default_for?, confirm_hooks?}` | Admin | Validates and unpacks the item at the pinned commit/digest onto the server. See [C2 sources, sync, and pinned install](#c2-sources-sync-and-pinned-install) |
| `GET /updates` | Admin | Lists installed plugins with newer upstream commits, diff summary, and hook/MCP change flags |
| `POST /plugins/{name}/upgrade {commit}` / `POST /plugins/{name}/rollback` | Admin | Explicitly upgrades an installed plugin to a reviewed commit, or rolls back to `previous_commit` |
| `GET /teams/{team}/plugins`, `POST /teams/{team}/plugins`, `PUT /teams/{team}/plugins/{name}`, `DELETE /teams/{team}/plugins/{name}` | Team maintainer (admin may act for any team) | List, publish, update (new immutable revision), or unpublish `catalogd`-managed team plugins. See [C3 team publishing](#c3-team-publishing) |
| `POST /teams/{team}/plugins/{name}/rollback {version}` | Team maintainer | Switches the team plugin's `active` pointer to a previous approved revision |
| `POST /teams/{team}/plugins/{name}/approve {version?}` | Server admin | Approves a quarantined Path B revision that added hooks or `.mcp.json` |

`GET /healthz` (no token) answers `{"status":"ok"}` for the container
healthcheck.

## Per-person enable and install requests

C1b. A person switches installed catalog skills on or off for themselves.
`catalogd` records that choice and keeps `.catalog-skills` in step. A person
can also ask an admin to install a discovered external entry. C1b does not
pin, unpack, or approve that install (C2).

The browse page stays read-only and never calls these routes.

### Identity and names

- Path `{id}` is the person. It must equal `X-Agent-OS-User`. The body never
  carries the person id, teams, or role.
- `{id}` is a single path segment: non-empty, at most 256 bytes, no `/`, `\`,
  NUL, `.` or `..`. Emails such as `alice@example.com` are allowed.
- `{name}` / body `name` is a skill slug: kebab-case
  (`[a-z0-9]+(-[a-z0-9]+)*`, at most 64 bytes).
- Missing `X-Agent-OS-User`, or a path id that is not the caller, is `403`
  `{"error":"forbidden"}`. An admin still changes only their own list.
- Invalid id or slug is `400`.

### Enablement

Only `kind: skill` entries with `lifecycle: installed` that the caller can
see (`platform`, or `team:<id>` for a member or admin) can be enabled.

| `default_for` | Linked when |
|---|---|
| `everyone` | The person has not disabled the slug |
| `opt-in` | The person has enabled the slug |
| `none` | Never. Enable answers `404` `{"error":"catalog entry not found"}` |

A discovered, staged, quarantined, deprecated, or withdrawn entry cannot be
enabled (`404`). A skill the caller cannot see because of team scope is
`404`, same as a missing entry.

`enabled.json`:

```json
{ "enabled": ["tax-helper"], "disabled": ["spec-writer"] }
```

Enable adds the slug to `enabled` and removes it from `disabled`. Disable
does the reverse. Writes are atomic (temporary file, then rename).

When two visible skills share a slug, the team copy wins over the platform
copy in `.catalog-skills`.

### `.catalog-skills` links

When `CATALOGD_USERS_DIR` is set, after each enable or disable `catalogd`
reconciles `<users>/<id>/home/.catalog-skills/`:

- Creates `home/` and `.catalog-skills/` if needed, without following a
  symlink that escapes the users folder.
- Each link is named with the skill slug. The target is an absolute path
  under `CATALOGD_MOUNT_ROOT`, preferring Zone 3 `skills/<slug>`, then
  `repo/shared/skills/<slug>`, then a team skill folder under
  `teams/<team-id>/`.
- The skill folder on disk must stay inside the catalog folder (no symlink
  escape). A missing folder is skipped; the preference is still stored.
- Stale links are removed. Reconciliation writes a staging directory, then
  replaces `.catalog-skills`.

People's containers never see `people/` or `requests.json`. They see only
the read-only catalog mount and their own `.catalog-skills`.

When `CATALOGD_USERS_DIR` is unset, enable/disable still returns `204` and
updates `enabled.json`. Link reconciliation is skipped.

### Install-request queue

`POST /requests` queues admin review of an entry the caller can see whose
`lifecycle` is `discovered`. It does not install, pin, or unpack.

| Field | Rule |
|---|---|
| `entry_id` | Required. Canonical id of a visible entry |
| `distribution_id` | Optional. Must match a distribution on that entry |
| `reason` | Optional. At most 500 characters. Stored, never logged |

`201` body: `{id, entry_id, distribution_id?, reason?, status: "pending", requested_by, requested_at}`.
`requested_by` is `X-Agent-OS-User`. `id` is `req-` plus a unique suffix.

An already `installed` entry is `409` `{"error":"already installed"}`. Any
other non-discovered lifecycle is `400` `{"error":"entry is not requestable"}`.
A missing or out-of-scope entry is `404` `{"error":"catalog entry not found"}`.
A second pending request from the same person for the same `entry_id`
returns the existing row with `200`.

`GET /requests` returns `{requests: [...]}`. A non-admin sees only their own
rows. Queue file: `<catalog>/requests.json`, atomic replace.

A row's `status` is `pending`, `installed` or `denied`. Decided rows carry
`decided_at`, an optional `decision_reason`, and `decided_by`, which only
admins see. Any C2 install of the same `entry_id` also marks its pending
requests `installed`.

### Approve and deny

User request 2026-12-25: a request stayed pending with no way to approve it.

`POST /requests/{id}/approve` installs the entry from the registry that lists
it, through the same validation, unpacker and pin records as
`POST /sources/{id}/install`. The admin does not register a source first.

- **Commit:** the `sha` the marketplace pins, or, for a plugin that lives in
  the marketplace's own repo, that repo's current commit.
- **Folder:** exactly the `path` in the listing, for example
  `external_plugins/github`. A path with `..` or a symlink is refused.
- **Another repo:** a listing may name another repo (`https://…` or
  `owner/name` on GitHub). It is mirrored at
  `<catalog>/sources/ext.<registry>.<name>/`. No other scheme is accepted.
- **Hooks or MCP:** the first call answers `409`
  `{"error":"confirmation required","commit":…,"mcp":…,"hooks":…}`. The
  second sends that `commit` with `confirm_hooks: true`, so what is installed
  is what the admin reviewed. `confirm_hooks` without `commit` is `400`.
- **Result:** `200` with the install record. The plugin is opt-in: it loads
  only in workspaces that allow it.

`POST /requests/{id}/deny` takes an optional `reason` (at most 500
characters), shown to the requester. The person may request the entry again.

| Failure | Behavior |
|---|---|
| Caller is not an admin | `403` `{"error":"forbidden"}` |
| Unknown request id | `404` `{"error":"request not found"}` |
| Request already installed or denied | `409` `{"error":"request already decided"}` |
| Entry no longer listed | `404` `{"error":"catalog entry not found"}`; the request stays pending |
| Entry has no plugin or skill folder with a manifest (MCP registry servers, manifest-less bundles) | `422` `{"error":"not installable"}`; the request stays pending |
| Another source's plugin already uses the name | `409` `{"error":"name already installed"}`; upgrade or roll back that one instead |
| Fetch or unpack fails | `503` / `400` as for an install; the request stays pending |

### Failures

| Failure | Behavior |
|---|---|
| Caller is not the path person, or user header missing | `403` `{"error":"forbidden"}` |
| Bad person id, skill slug, JSON body, or request field | `400` |
| Skill or entry missing, not enable-able, or outside scope | `404` `{"error":"catalog entry not found"}` |
| Request for an installed entry | `409` `{"error":"already installed"}` |
| Users folder unreadable while reconciling links | `503` `{"error":"catalog unavailable"}`; `enabled.json` is left as written only if the preference write had not finished; a failed reconcile after a successful preference write still returns `503` so the caller can retry |
| Catalog folder unreadable | `503` `{"error":"catalog unavailable"}` |

## Browse page

A person who can reach `catalogd` can open `http://<host>:8075/browse` and
look through the catalog. The page is read-only. It does not install, pin,
enable, disable, publish, or register a source. Those actions stay on
`/__gate/catalog` in the gate (and on the write APIs, which this page never
calls).

Decided 2026-12-17. Compared with leaving browse only on the gate page (which
cannot run until agent-os wires it) and with a Vue/Vite app (the stack in
`jolearningusa/zhao5`, and more than this repo's one service needs), the page
is one TypeScript script with no framework and no new Rust crate.

| Piece | Behavior |
|---|---|
| What it loads | On "Load", `GET /entries` and `GET /registries` together. Opening a row calls `GET /entries/{*id}` with the entry id (slashes kept, the rest percent-encoded). Search, kind and lifecycle are the existing query parameters. Lifecycle defaults to `installed`; `all` is offered. The list asks for `limit=100` and can request the next offset |
| Credentials | The person types the bearer token, and optionally `X-Agent-OS-User`, `X-Agent-OS-Teams` and `X-Agent-OS-Role` (`user` or `admin`). The page stores them in `sessionStorage` for that tab only (`catalogd.browse.token`, `catalogd.browse.user`, `catalogd.browse.teams`, `catalogd.browse.role`) and sends them only to the same origin. They are never put in the URL or in a log line |
| Rendering | Catalog fields are text nodes. A link is rendered only when the value starts with `https://`. No `innerHTML` of API data. `auth_env` is not shown (it is only an environment-variable name, and the page does not need it). Source `attribution` text is shown when present. A distribution's transport and auth are omitted when they are `none`. A registry `license_policy` of `open` is omitted; any other policy is shown |
| Headers on every browse response | `Content-Security-Policy: default-src 'none'; script-src 'self'; style-src 'self'; connect-src 'self'; img-src 'none'; base-uri 'none'; form-action 'none'; frame-ancestors 'none'`, `X-Content-Type-Options: nosniff`, `Referrer-Policy: no-referrer`, `X-Frame-Options: DENY`, `Cache-Control: no-store` |
| Assets | Allow-list only: `app.js` and `app.css`. The handler does not read the request path from disk |
| Build check | `catalogd/tests/browse_build.rs` runs `npm ci --ignore-scripts` and `tsc`, and fails when `dist/app.js` is not the compiler output. `cargo test --locked` runs it. The GitHub `ubuntu-24.04` runner already has Node.js, so the catalogd workflow does not need a Node setup step |

| Failure the person can hit | What the page shows |
|---|---|
| Token missing or wrong | The API body `unauthorized` |
| `CATALOGD_TOKEN` unset | `authentication not configured` |
| Catalog folder unreadable | `catalog unavailable` |
| Bad filter | `invalid query parameter: <name>` |
| Entry outside the caller's scope, or missing | `catalog entry not found` |
| Registries or entries request fails | That region shows the error; the other region still renders if its request succeeded |

## C2 sources, sync, and pinned install

C2. Admins register git sources, sync enabled registries into Zone 2, browse
what a source contains, and pin-install an exact commit through the unpacker.
Nothing is installed or upgraded without that admin step. The browse page
stays read-only and never calls these routes.

### Authorization

Every C2 route requires the bearer token and `X-Agent-OS-Role: admin`.
A non-admin, including a team maintainer, gets `403` `{"error":"forbidden"}`.
Identity still comes from gate headers, never the body.

### `sources.json`

```json
{
  "sources": [
    {
      "id": "acme-plugins",
      "url": "https://github.com/acme/plugins.git",
      "ref": "main",
      "subpath": null,
      "scope": "platform",
      "source_type": "git_plugins",
      "trust_ceiling": "community_unverified",
      "auth_env": null,
      "last_fetched_at": null,
      "last_commit": null,
      "last_error": null
    }
  ],
  "installs": []
}
```

`POST /sources` body: `id` (kebab-case slug), `url`, optional `ref` (default
`main`), optional `subpath`, optional `scope` (default `platform`), optional
`source_type` (default `git_plugins`), optional `trust_ceiling`, optional
`auth_env` (environment-variable name only). Duplicate `id` is `409`.
`DELETE /sources/{id}` removes the source record and its mirror; installed
pins stay until an admin upgrades or the files are removed by a later
rollback path. `GET /sources` returns `{sources, installs}` with no secrets.

Allowed `url` schemes: `https://`, `ssh://`, `git@host:path`, and `file://`
(local mirrors and tests). Any other scheme is `400`.

A git mirror lives at `<catalog>/sources/<id>/` as a bare repo. Fetch uses
`git fetch`. When `auth_env` is set, the token is read from that environment
variable and passed through `GIT_ASKPASS`; it is never written to
`sources.json` or logs.

### Registry sync

On process start, every `CATALOGD_REFRESH_INTERVAL` (default 6 hours), and
when an admin calls `POST /sources/{id}/refresh`:

- If `{id}` is a registered custom source, fetch its mirror.
- If `{id}` is an enabled registry in `catalog/registries.json`, sync that
  registry.
- `POST /sources/{id}/refresh` with an unknown id is `404`.

The periodic job also syncs every enabled registry. Disabled registries and
`manual_only` (Smithery) are skipped. A failed fetch leaves the previous
snapshot and installed plugins in place and records `last_error` (registries
surface the error on the next `GET /registries` via missing freshness only
when no snapshot exists; custom sources store `last_error` on the source).

Adapters write `<catalog>/discovery/<registry-id>.json` as a
`DiscoverySnapshot`. Zone 2 sanitizing still forces `lifecycle: discovered`
and `scope: external`.

| Adapter | Sync |
|---|---|
| `git_plugins` | Walk the mirror for `.claude-plugin/plugin.json`, `.codex-plugin/plugin.json`, root Agent Plugins 1.0 `plugin.json`, or loose `SKILL.md` |
| `claude_marketplace_git` | Parse `.claude-plugin/marketplace.json` (`local`, `url`, `git-subdir` + `sha`, `renames`). `lspServers` → DSH `unsupported`. A skill-bundle plugin's `skills` list (`strict: false`, as in `anthropics/skills`) fills `components.skills` with the folder names |
| `openai_marketplace_git` | Parse `.agents/plugins/marketplace.json`, root `plugin.json` / `mcp.json`, and `.codex-plugin/plugin.json` |
| `docker_mcp_git` | Parse `servers/*/server.yaml` with `yaml-rust2`. Use `source.commit` and OCI `image`. No Docker Hub scrape |
| `mcp_registry_http` | `GET` with `version=latest&include_deleted=true&limit=100`, then follow `metadata.nextCursor` (`&cursor=`) until it is absent, at most 200 pages (20,000 servers; a warning is logged when the cap is hit). A failed page fails the sync, so the previous snapshot stays. Keep only servers whose status is `active`, read from `_meta["io.modelcontextprotocol.registry/official"].status` (v0.1), falling back to a top-level `status`. The slug is the whole server name (`io.github.acme/mcp` → `io-github-acme-mcp`), because thousands of servers share a last segment such as `mcp` |
| `skills_sh_http` | Optional. Honor `auth_env`. Drop `isDuplicate`. Cap trust at `community_unverified`. Skills with `scripts/` get `has_skill_scripts` |
| `glama_http` | Disabled unless the registry is enabled. Requires `auth_env`. Snapshot stays server-local |
| `manual_only` | No automated sync |

HTTP uses `reqwest` with rustls. Response bodies are not logged.

### Browse, install, updates, upgrade, rollback

`GET /sources/{id}/plugins` lists items from the latest fetched commit (or
from the registry snapshot when `{id}` is a registry): name, description,
contents summary, latest commit, installed flag, pinned commit.

`POST /sources/{id}/install` requires an exact 40-character hex `commit` or
`pinned_ref` (never a branch name) and `plugin` or `entry_id`. `catalogd`
checks out that commit into a staging folder, runs `CATALOGD_UNPACKER`
(`unpack_plugins.py <staging-repo> <staging-catalog> --mount-root …`) for
plugin folders, copies validated loose skills, then atomically swaps into
Zone 3. Provenance (`source_id`, `commit`, `installed_by`, `installed_at`,
`previous_commit`) is stored on the install record. The installed
`CatalogEntry` is written to `installed.json` with `lifecycle: installed`.
Matching pending C1b requests for that `entry_id` become `status: installed`.

For a custom source the plugin is looked up by folder name, first in the
usual places (`<name>/`, `plugins/<name>/`), then anywhere the browse list
finds it. For a registry it is the listed repo and path (see
[Approve and deny](#approve-and-deny)). An installed plugin is `opt-in`
unless `default_for` is `everyone`, and stays so when a later install
rebuilds the unpacked tree. Installs run one at a time.

If the plugin has `hooks/hooks.json`, `.mcp.json`, `hooks` or `mcpServers` in
its manifest, or is a harness plugin,
install returns `409` `{"error":"confirmation required", ...}` with the hook
commands and MCP definitions unless `confirm_hooks` is true. The unpacker
writes `plugins.patch.yml` only after that confirmation.

If the unpacker is missing or validation fails, staging is discarded, the
previous tree and pin stay, and the response is `503` or `400` with
`{"error":"unpack failed"}`.

`GET /updates` lists installs whose tracked ref has a newer commit touching
the plugin path: installed SHA, available SHA, commit subjects, changed
files, and flags if hooks or `.mcp.json` changed.

`POST /plugins/{name}/upgrade {commit}` re-runs the same validation and
unpack at the new pin and keeps `previous_commit`. `POST /plugins/{name}/rollback`
restores `previous_commit`. Neither happens automatically.

`installed.json` is loaded as Zone 3 after Zone 1, so installed external
items appear in `GET /entries` as `lifecycle: installed`. Discovery
snapshots cannot mark themselves installed.

### Failures

| Failure | Behavior |
|---|---|
| Non-admin on a C2 route | `403` `{"error":"forbidden"}` |
| Bad source id, URL, commit, or body | `400` |
| Unknown source, plugin, or install | `404` |
| Duplicate source id | `409` `{"error":"source already exists"}` |
| Hooks/MCP without `confirm_hooks` | `409` `{"error":"confirmation required"}` plus review payload |
| Unpacker missing or source fetch failed | `503`; previous install stays |

## External directories, public registries, browsing, unpacking and update notifications

In addition to first-party items in `llm-agents`, `catalogd` supports
declarative external directories and registries (`catalog/registries.json`)
plus admin-registered custom sources (`sources.json`) through generalized
source adapters (`source_type`):

| Adapter (`source_type`) | Target Directory / Registry | Sync & Pinning Mechanism | Notes / Constraints |
|---|---|---|---|
| `git_plugins` | Custom admin git repos | `git fetch` mirror; walks `.claude-plugin/plugin.json`, `.codex-plugin/plugin.json`, Agent Plugins 1.0 `plugin.json`, or loose `SKILL.md` | Existing C2 behavior |
| `claude_marketplace_git` | Anthropic Official (`anthropics/claude-plugins-official`, `claude.ai/plugins`) and Anthropic Agent Skills (`anthropics/skills`, registry id `anthropic-skills`) | `git fetch` mirror + parse `.claude-plugin/marketplace.json` (`local`, `url`, `git-subdir` + `sha`, `renames`, `strict: false` / `lspServers`) | Target third-party repos cloned lazily on admin inspect/install at pinned `sha`; `lspServers` marked `unsupported` on DSH |
| `openai_marketplace_git` | OpenAI Plugins (`openai/plugins`, `chatgpt.com/plugins`, `.agents/plugins/marketplace.json`) | `git fetch` mirror + parse `.agents/plugins/marketplace.json`, portable Agent Plugins 1.0 root `plugin.json` / `mcp.json`, and legacy `.codex-plugin/plugin.json` | Covers skills-only, remote Streamable HTTP + OAuth 2.1, and combined bundles |
| `docker_mcp_git` | Docker MCP Catalog (`docker/mcp-registry`, `hub.docker.com/u/mcp`) | `git fetch` mirror + parse `servers/*/server.yaml` (`source.commit`, OCI `image`, `config.{parameters,secrets}`, `remote`/`oauth`) | No Docker Hub scraping; DSH execution requires a host/sandbox MCP gateway (native on VM harnesses) |
| `mcp_registry_http` | Official MCP Registry (`registry.modelcontextprotocol.io/v0.1/servers`) | Full paged REST sync (`version=latest&include_deleted=true&limit=100&cursor=<nextCursor>`) into `discovery/mcp-registry.json`; `updated_since` incremental sync is a later optimization | Must filter `status == "active"` (deprecated versions can still have `isLatest: true`); about 20,000 servers as of 2026-12 |
| `skills_sh_http` | Skills.sh / Agent Skills (`skills.sh/api/v1/skills`, `github.com/agentskills`) | Optional auth-gated REST sync (`auth_env`) alongside curated git mirrors | Capped at `community_unverified`; filter `isDuplicate != true`; quarantine skills containing `scripts/` |
| `glama_http` | Glama (`glama.ai/api/mcp/v1/{servers,connectors}`) | **Disabled by default**; optional server-local-only sync (`GLAMA_API_KEY` via `auth_env`) into `discovery/glama.json` | **API Data License:** requires visible Glama attribution + backlink; `license_policy: display-only-no-git-redist` (never committed to git) |
| `manual_only` | Smithery (`smithery.ai`) | No automated HTTP sync or live federation; admin imports underlying GitHub repo or remote URL manually | Documented public Smithery API shut down on 2026-10-31 |

**Source configuration and pinning:**

- Decided 2026-12-16: registering a source is server-admin-only in W2.
  Team maintainers cannot call `POST /sources`. They still publish through
  `catalogd` (Path B) or by checking into `llm-agents` or a repo an admin
  has already registered (Path A).
- An admin registers a source via `/__gate/catalog` (`POST /sources`) with:
  `id` (slug), `url` (`https://`, `ssh://`, `git@host:path`, or `file://`),
  `ref` (branch or tag to track, default `main`), optional `subpath` (for
  marketplace monorepos), `scope` (`platform` or `team:<team-id>`), and
  optional `auth_env` (name of an environment variable holding a read-only
  deploy key or token; secrets are never stored in `sources.json`).
  `scope: team:<team-id>` limits who can see the unpacked plugins; it does
  not let that team register the source.
- `catalogd` maintains a read-only git mirror per source under
  `<data>/catalog/sources/<source-id>/` and records source metadata and pinned
  installs in `<data>/catalog/sources.json`.
- Only `catalogd` (on the server, subject to the host egress policy) contacts
  configured git remotes. People's DSH containers never fetch from git or the
  internet.

**Browsing and unpacking:**

- `GET /sources/{id}/plugins` scans the mirror's latest fetched commit for valid
  Claude Code (`.claude-plugin/plugin.json`) and OpenAI Codex
  (`.codex-plugin/plugin.json`) plugin folders (and loose `SKILL.md` folders if
  configured), returning each plugin's name, description, contents summary
  (skills, hooks, MCP servers, agents), latest upstream commit SHA, and whether
  it is currently installed on the server (and at what pinned commit).
- Installing/unpacking a plugin (`POST /sources/{id}/install`) takes an
  explicit `plugin` name and `commit` SHA (never a floating branch name).
  `catalogd` checks out that exact commit into a staging directory, runs
  the unpacker (`unpack_plugins.py`, see [Plugin validation](#plugin-validation)) (manifest validation, path-safety /
  no-symlink-escape checks, plain-YAML patch generation with no `!!js` tags),
  and atomically swaps the unpacked files into `<data>/catalog/` while
  recording provenance (`source_id`, `commit`, `installed_by`, `installed_at`,
  `previous_commit`).
- **Approval boundary:** Plugins containing executable `hooks/hooks.json`,
  `.mcp.json`, or harness plugins require explicit admin confirmation showing
  the hook commands / MCP server definitions before `catalogd` writes them to
  `plugins.patch.yml`.

**Update notifications (no silent upgrades):**

- `catalogd` periodically (configurable interval, default every 6 hours) and on
  manual admin refresh (`POST /sources/{id}/refresh`) runs `git fetch` on each
  configured source and compares every installed plugin's pinned `commit`
  against the latest upstream commit touching that plugin's path on `ref`.
- When newer commits exist, `catalogd` exposes them via `GET /updates` and
  `/__gate/catalog` displays an update badge and summary (installed SHA vs
  available SHA, commit subjects, changed file list, and a flag if
  `hooks/hooks.json` or `.mcp.json` changed). Decided 2026-12-16: that page
  is the only notice in W2. `catalogd` does not send Slack, email, or any
  other push.
- **No silent unreviewed code execution:** `catalogd` never auto-unpacks or
  auto-upgrades installed plugins. An admin must explicitly trigger
  `POST /plugins/{name}/upgrade {commit}`, which re-runs validation and
  `unpack_plugins.py`, updates the pin, and retains `previous_commit` for
  one-click rollback (`POST /plugins/{name}/rollback`).

## C3 team publishing

C3. Team maintainers publish Path B skills and plugins through `catalogd`.
Each publish writes an immutable revision. Hooks or `.mcp.json` stay
quarantined until a server admin approves them. The browse page stays
read-only and never calls these routes.

### Authorization

Every C3 route requires the bearer token. `{team}` is a kebab-case team slug.

| Call | Who |
|---|---|
| `GET /teams/{team}/plugins` | Admin, or a member of `{team}` (`X-Agent-OS-Teams`) |
| `POST` / `PUT` / `DELETE` / rollback | Admin, or a maintainer of `{team}` (`X-Agent-OS-Maintainer-Teams`) |
| approve | Admin only |

A non-member listing another team's plugins gets `404` `{"error":"not found"}`.
A member who is not a maintainer gets `403` `{"error":"forbidden"}` on writes.
Identity still comes from gate headers, never the body. Missing
`X-Agent-OS-User` on a write is `403`.

### Publish body

`POST /teams/{team}/plugins` and `PUT /teams/{team}/plugins/{name}`:

| Field | Rule |
|---|---|
| `name` | Required on POST. Kebab-case slug. PUT uses the path name; a body `name` if present must match |
| `kind` | `skill` (default) or `plugin` |
| `skill_md` | Required for `kind: skill`. `SKILL.md` text whose frontmatter `name` equals the slug |
| `files` | Optional map of relative paths to UTF-8 text. Paths cannot be absolute, contain `..`, or escape the revision folder |
| `default_for` | `everyone`, `opt-in` (default), or `none` |

A skill publish stores `SKILL.md` at the revision root. Extra `files` may add
references. A plugin publish requires a Claude, Codex, or Agent Plugins 1.0
manifest in `files`. `catalogd` runs the same path-safety checks as C2
(no symlink escape). Invalid names, bodies, or files are `400`.

`POST` of a name that already has revisions is `409` `{"error":"plugin already exists"}`.
`PUT` of a missing name is `404`.

### Responses

`GET /teams/{team}/plugins` returns `{ "plugins": [ ... ] }`. Each plugin has
`name`, `kind`, `active_version` (or `null`), `lifecycle`, `default_for`, and
`revisions` (`version`, `lifecycle`, `published_by`, `published_at`,
`content_sha256`).

`POST` returns `201` with the new revision (`name`, `version`, `kind`,
`lifecycle`, `default_for`, `published_by`, `published_at`, `content_sha256`,
`active_version`). `PUT`, rollback, and approve return `200` with the same
shape. `DELETE` returns `204`.

Approve body is `{ "version": N }`. When `version` is omitted, the latest
quarantined revision is approved. Rollback body is `{ "version": N }`.

A harness plugin is detected by `cordis.yml` in the revision. That revision
is quarantined the same way as hooks or `.mcp.json`.

### Storage

```text
teams/<team-id>/plugins/<name>/v<N>/     immutable revision files
teams/<team-id>/plugins/<name>/v<N>/revision.json
teams/<team-id>/plugins/<name>/active    symlink to the approved revision
```

`revision.json`:

```json
{
  "version": 1,
  "published_by": "alice@example.com",
  "published_at": "2026-12-18T00:00:00Z",
  "content_sha256": "<hex>",
  "kind": "skill",
  "lifecycle": "installed",
  "default_for": "opt-in"
}
```

`content_sha256` is SHA-256 over the sorted relative paths and file bytes.
Writes stage in a temporary folder, then rename. A failed write leaves the
previous `active` revision in place. Revisions are never overwritten.

If the revision contains `hooks/hooks.json`, `.mcp.json`, or is a harness
plugin, `lifecycle` is `quarantined` and `active` is not flipped. The previous
approved revision stays active. `POST .../approve` sets that revision to
`installed` and flips `active`. Approving a missing or already installed
revision is `404` or `409`.

`DELETE` removes the `active` link and marks the plugin withdrawn. Revision
folders stay on disk. `POST .../rollback` `{ "version": 2 }` flips `active`
to that approved revision. A quarantined or missing version is `400` or `404`.

### Catalog view and clash rule

`catalogd` loads each team's `active` revision as a Zone 3 `CatalogEntry`:
`id` `team/<team-id>/<kind>/<name>`, `scope` `team:<team-id>`,
`origin` `team_managed`, `trust_tier` `team_reviewed`. Quarantined plugins
with no active revision appear as `lifecycle: quarantined` to team members
and admins, and cannot be enabled.

Within the same team, an installed Path A (git-backed) entry wins. A Path B
publish whose slug matches an active Path A skill or plugin in that team is
`409` `{"error":"name clashes with a git-backed entry"}`. Path A is a Zone 1
or C2 installed entry with `scope: team:<team-id>` and origin other than
`team_managed`.

C1b `.catalog-skills` links resolve a team skill from
`teams/<team-id>/skills/<slug>`, from `teams/<team-id>/plugins/<name>/active/`
when that folder holds `SKILL.md`, or from `active/skills/<slug>`.

### Failures

| Failure | Behavior |
|---|---|
| Non-member GET, or unknown team plugin | `404` `{"error":"not found"}` |
| Member who is not a maintainer on a write | `403` `{"error":"forbidden"}` |
| Bad team slug, plugin name, body, or file path | `400` |
| POST of an existing Path B name | `409` `{"error":"plugin already exists"}` |
| Clash with a git-backed team name | `409` `{"error":"name clashes with a git-backed entry"}` |
| Catalog folder unreadable | `503` `{"error":"catalog unavailable"}` |

## Team skill and plugin publishing

Teams can publish and maintain their own skill sets and plugins through **two
complementary paths** that share the same DSH formats and validation pipeline:

| Path | How it works | Best for | Executable hooks / MCP / harness plugins |
|---|---|---|---|
| **Path A: Git-backed (recommended for shared/reviewed bundles)** | Team members check skills (`shared/skills/<name>/`) or plugins (`catalog/plugins/<name>/`) directly into `llm-agents`, or into another git repo a server admin has registered as a `catalogd` source (`scope: team:<team-id>` or `platform`). Team maintainers do not register that source in W2. PR merge is the review step; `catalogd` syncs and unpacks it. | Version-controlled team standards, PR code review, CI checks, cross-team reuse, or any plugin with hooks/MCP servers. | Allowed after PR review and admin approval when unpacking. |
| **Path B: `catalogd`-managed self-service** | Team maintainers upload, edit, and version team skill sets or plugins directly via `/__gate/catalog` (`POST /teams/{team}/plugins`, `PUT /teams/{team}/plugins/{name}`). `catalogd` validates and stores immutable revisions under `<data>/catalog/teams/<team-id>/plugins/<name>/v<N>/` with an `active` pointer. | Fast iteration on prompt/skill workflows by non-git users or small teams without waiting on repo PRs. | **Skill-only by default** (`SKILL.md` + references). Revisions adding hooks or `.mcp.json` are quarantined until a server admin approves them. |

**Ownership, scoping, permissions and precedence:**

- **Ownership & permissions:** Team membership and maintainer roles come from
  the gate's authenticated identity (never from the request body). Only a
  team's maintainers can publish, update, roll back, or unpublish that team's
  `catalogd`-managed plugins. Only server admins can register a git repo
  source or promote a team plugin to `platform` (server-wide) scope. In W2 a
  team maintainer cannot register a source.
- **Scoping:** Team-scoped plugins (`team:<team-id>`) are visible and
  enable-able only to members of that team; `catalogd` links only the person's
  enabled platform + own-team skills into `/data/dsh-home/.catalog-skills`.
- **Storage & versioning:** Every `catalogd`-managed publish writes a new
  immutable revision (`v1`, `v2`, ...) with `published_by`, `published_at`, and
  content hash, then flips the `active` symlink. Running threads keep what they
  loaded; maintainers can roll back to any prior revision in one click.
- **Precedence & clash rule:** Layer order is `platform` (rank 600) →
  `team` (overrides platform in `.catalog-skills`) → `person` (rank 400) →
  `workspace` (rank 100). Within the same team, **git-backed entries (Path A)
  take precedence** over `catalogd`-managed entries (Path B): `catalogd`
  refuses a Path B publish whose name clashes with an active Path A entry in
  the same team (prompting the maintainer to update the git repo or choose a
  distinct name).

## Security and privacy

- Only agent-os's `fetch-catalog.sh` (on deploy) and `catalogd` (for
  registered sources) contact git remotes. People's DSH containers never fetch
  from git or the internet for the catalog (platform AC-8).
- Every installed entry is pinned to an exact commit SHA or immutable revision
  and validated by the unpacker before it is written.
- Plugins with hooks or `.mcp.json`, and harness plugins, run with the full
  authority of a person's container: an admin must see and confirm the hook
  commands and MCP definitions first. `catalogd` never auto-installs or
  auto-upgrades.
- Person id, team membership and roles come from the gate's authenticated
  headers, never from the request body. A person changes only their own
  enabled list. Enable and disable refuse a path id that is not the caller.
- `.catalog-skills` link targets stay under `CATALOGD_MOUNT_ROOT`. Skill
  folders used as sources must resolve inside the catalog folder. Person
  ids cannot contain path separators.
- Install-request `reason` is stored for the admin reviewer and is never
  written to logs.
- Source credentials are named by `auth_env` (an environment variable name);
  `sources.json` never holds a secret.
- Writes are atomic: stage in a temporary folder, validate, then rename or
  flip the `active` link, so a failed step leaves the previous state intact.
- Logs are content-free: ids, entry names, commit SHAs, status, timings.
- The browse page is unauthenticated because a browser navigation cannot send
  the bearer token, and because the three static files contain no catalog
  data. Catalog reads from that page still go through `GET /entries`,
  `GET /entries/{*id}` and `GET /registries`, which keep the bearer-token and
  team-scope checks. The token stays in `sessionStorage`, not in the URL and
  not in logs. Catalog text is inserted as text, under the content-security
  policy above, so a description cannot run as HTML.

## Failure modes

| Failure | Behavior |
|---|---|
| `catalogd` down | People's containers keep the mounted catalog; the market index, enable/disable, sources and publishing fail with "catalog unavailable" on the page |
| `catalog/index.json` missing | `GET /index.json` answers 404 `{"error":"catalog index not found"}`; DSH's Discover tab shows no catalog entries |
| Catalog folder unreadable | 503 `{"error":"catalog unavailable"}`, error kind logged |
| Source fetch fails | Installed plugins stay; the error is recorded on the source and shown on the page |
| Unpack or upgrade validation fails | Staging folder is discarded; the previous plugin and pin stay; the page shows the error |
| `CATALOGD_TOKEN` unset on protected route | `503 Service Unavailable` `{"error":"authentication not configured"}` (fail closed; `/healthz`, `/index.json` and the browse assets keep working) |
| Unknown `/browse/...` path | `404` `{"error":"not found"}`. The path is not used to read a file |
| Missing or invalid bearer token | `401 Unauthorized` `{"error":"unauthorized"}` |
| Enable/disable for another person, or missing `X-Agent-OS-User` | `403` `{"error":"forbidden"}` |
| Install request for an already installed entry | `409` `{"error":"already installed"}` |
| Malformed or path-escaping discovery snapshot | Skipped with a content-free warning log; remaining valid snapshots and Zone 1 entries are still served |
| Team publish clashes with a git-backed name | `409` `{"error":"name clashes with a git-backed entry"}` |
| Path B write by a team member who is not a maintainer | `403` `{"error":"forbidden"}` |

## Slices

| Slice | What | Platform ACs |
|---|---|---|
| C0 (done) | Crate, `GET /healthz`, `GET /index.json` from the catalog folder, Dockerfile, CI with image smoke test | Serves the index for AC-15 |
| C1a (done) | `CATALOGD_TOKEN` bearer auth, gate identity headers, `CatalogEntry` v2 unified schema + v1 compatibility, `catalog/registries.json` + `catalog/catalog.json`, Zone 1 + Zone 2 loader/deduplicator, `GET /entries` (with unified filters & team scoping), `GET /entries/{*id}`, `GET /registries` | Foundation for AC-2, unified catalog view |
| C1b (done) | Per-person enable/disable (`POST /people/{id}/enable`, `disable`), `.catalog-skills` links, and non-admin install-request queue (`POST /requests`, `GET /requests`) | AC-2 |
| C2 (done) | Generalized sources & discovery sync (`git_plugins`, `claude_marketplace_git`, `openai_marketplace_git`, `docker_mcp_git`, `mcp_registry_http`, optional `skills_sh_http` / `glama_http`), pinned install through the unpacker (including Agent Plugins 1.0), update checks, explicit upgrade and rollback | AC-8, AC-12, AC-13 |
| C3 (done) | Team publishing (Path B) with immutable revisions, quarantine of hooks/MCP, clash rule | AC-14 |
| C5 (done) | Admin approve and deny for install requests; installs from any registry folder or listed repo; opt-in kept across installs | AC-8 |
| W5 index (this change) | `catalog/index.json` generated from harness plugins; see [`harness-index.md`](harness-index.md). `GET /index.json` already serves that file (C0) | AC-16 (index half) |
| C4 | agent-os wiring (compose service, deploy submodule init), only if needed | — |

Each slice is one PR here (spec change first when behavior changes), then an
agent-os PR that bumps the submodule pin.

## Verification

```bash
cd catalogd
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked   # includes the browse-page HTTP tests and the tsc build check
cargo deny --locked check
docker build -t catalogd:dev . && docker run --rm -p 127.0.0.1:8075:8075 catalogd:dev
curl -s http://127.0.0.1:8075/healthz     # {"status":"ok"}
curl -s -o /dev/null -w '%{http_code}\n' http://127.0.0.1:8075/browse   # 200
```

Rebuild the page script after editing `catalogd/browse/src/app.ts`:

```bash
cd catalogd/browse
npm ci --ignore-scripts
npm run build
```

## Open questions

1. Port the plugin unpacker to Rust inside `catalogd`, so the image needs no
   Python and no agent-os mount? Recommended: not in C2. Reuse
   `unpack_plugins.py` first; port it only if the mount or Python causes
   trouble, and then switch `fetch-catalog.sh` to the Rust one too, so there is
   still one validator.
2. Publish a prebuilt image to GHCR from this repo's CI instead of building on
   the server? Recommended: not until agent-os wires the service (C4); the
   server already builds the DSH image locally.
3. The official MCP Registry lists about 100,000 active servers (2026-12-19),
   so the 200-page cap keeps only the first 20,000 by name. Search the rest
   live (`GET …/servers?search=`) when a person searches the catalog, instead
   of snapshotting everything? Recommended: yes, as a later slice; the
   curated Docker MCP Catalog covers the common servers meanwhile.
