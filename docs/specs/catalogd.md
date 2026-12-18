# catalogd: the Agent OS catalog service

Status: Draft · slice C0 implemented (`catalogd/`) · Owner: Claude (agent-os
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
| CI | `.github/workflows/catalogd.yml`, on changes under `catalogd/`: `cargo fmt --check`, `cargo clippy --all-targets -- -D warnings`, `cargo test --locked`, `cargo deny check` (licenses, RustSec advisories, crate sources), `docker build`, and a smoke test of the image (`/healthz` up, missing index answers 404). agent-os CI does not build or test `catalogd` |
| Crates | Few and common: `tokio` and `axum` (HTTP), `serde_json` (API, `catalog.json`; `serde` derive when the API grows), `tracing` + `tracing-subscriber` (content-free logs). C2 adds a YAML parser with no tag-evaluation feature. Git work shells out to the `git` CLI, as agent-os's `fetch-catalog.sh` does, instead of linking libgit2. New crates need a reason in the PR and must pass `cargo deny` |
| Image | Two stages: `rust:1.97.0-slim-trixie` builds, `debian:trixie-slim` runs as a non-root user (uid 10075) with `git`, `python3` and CA certificates. Listens on `8075` |
| How agent-os gets it | Its `llm-agents` submodule pin is the `catalogd` version it runs; bumping it is a normal agent-os PR. That pin is separate from `CATALOG_REF`, the branch of catalog content agent-os's deploy checks out into `<data>/catalog/repo` |
| Running it | Later, and only if needed: agent-os adds a `catalogd` service to its `compose.yaml` with `build: ./llm-agents/catalogd` (image `${STACK:-agent-os}-catalogd:local`, built on the server like the DSH image), `<data>/catalog` mounted at `/data/catalog`, and the people networks. agent-os `deploy.sh` then also runs `git submodule update --init llm-agents`. Until then, deploy works from `fetch-catalog.sh` alone (platform slice W0) |
| The page | `/__gate/catalog` stays in agent-os's gate (Node, like the other gate pages) and calls `catalogd` over the internal network |

### Configuration

| Variable | Default | Meaning |
|---|---|---|
| `CATALOGD_ADDR` | `0.0.0.0:8075` | Listen address (the container binds its own network only) |
| `CATALOGD_CATALOG_DIR` | `/data/catalog` | The server catalog folder (`<data>/catalog` on the host) |
| `CATALOGD_TOKEN` (C1) | none | Bearer token the gate and `userd` send; every route except `/healthz` and `/index.json` refuses requests without it |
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

## Server catalog folder

```text
<data>/catalog/                  mounted at /data/catalog in catalogd (read-write)
  repo/                          this repo at CATALOG_REF (agent-os fetch-catalog.sh)
    catalog/index.json           DSH market index of harness plugins (served as /index.json)
  skills/  plugins/              unpacked, valid skills and plugins (read-only for people)
  plugins.patch.yml              generated Cordis overlay for unpacked MCP servers, hooks, agents
  sources.json                   (C2) registered sources and pinned installs, no secrets
  sources/<source-id>/           (C2) read-only git mirror per source
  teams/<team-id>/plugins/<name>/v<N>/   (C3) immutable team revisions, plus an `active` link
  people/<id>/enabled.json       (C1) what each person switched on
```

Each person's DSH home holds `.catalog-skills/`, a folder of links that
`catalogd` keeps in step with what the person enabled (C1). People's
containers see `<data>/catalog` read-only, never `catalogd`'s write access.

## HTTP API

| Call | Who | Result |
|---|---|---|
| `GET /index.json` | People containers | DSH market index (no token; read-only, on the people networks only) |
| `GET /entries?kind=&scope=` | Any user (filtered to platform + own teams) | Catalog entries with pins, provenance, and who has enabled them |
| `POST /people/{id}/enable {name}` / `POST /people/{id}/disable {name}` | Self (id from gate) | `204`; updates the links in the person's `.catalog-skills` |
| `GET /sources`, `POST /sources`, `DELETE /sources/{id}` | Server admin only (W2) | List, register, or remove configured external git plugin repo sources. Team maintainers cannot register a source |
| `POST /sources/{id}/refresh` | Admin | Fetches latest upstream refs for the source and refreshes update status |
| `GET /sources/{id}/plugins` | Admin | Browse plugins/skills discovered in the source with install & pin status |
| `POST /sources/{id}/install {plugin, commit, default_for?}` | Admin | Validates and unpacks the plugin at the pinned commit onto the server |
| `GET /updates` | Admin | Lists installed plugins with newer upstream commits, diff summary, and hook/MCP change flags |
| `POST /plugins/{name}/upgrade {commit}` / `POST /plugins/{name}/rollback` | Admin | Explicitly upgrades an installed plugin to a reviewed commit, or rolls back to `previous_commit` |
| `GET /teams/{team}/plugins`, `POST /teams/{team}/plugins`, `PUT /teams/{team}/plugins/{name}`, `DELETE /teams/{team}/plugins/{name}` | Team maintainer | List, publish, update (new immutable revision), or unpublish `catalogd`-managed team plugins |
| `POST /teams/{team}/plugins/{name}/rollback {version}` | Team maintainer | Switches the team plugin's `active` pointer to a previous revision |

`GET /healthz` (no token) answers `{"status":"ok"}` for the container
healthcheck.

## External plugin repo sources, browsing, unpacking and update notifications

In addition to the default `llm-agents` repo fetched on deploy, admins can
register external git plugin repo sources in `catalogd` so they can browse
available plugins, unpack chosen plugins onto the DSH server at pinned commits,
and receive update notifications when upstream moves—without rebuilding images
or letting user containers reach the internet.

**Source configuration and pinning:**

- Decided 2026-12-16: registering a source is server-admin-only in W2.
  Team maintainers cannot call `POST /sources`. They still publish through
  `catalogd` (Path B) or by checking into `llm-agents` or a repo an admin
  has already registered (Path A).
- An admin registers a source via `/__gate/catalog` (`POST /sources`) with:
  `id` (slug), `url` (https or ssh git URL), `ref` (branch or tag to track,
  default `main`), optional `subpath` (for marketplace monorepos), `scope`
  (`platform` or `team:<team-id>`), and optional `auth_env` (name of an
  environment variable holding a read-only deploy key or token; secrets are
  never stored in `sources.json`). `scope: team:<team-id>` limits who can
  see the unpacked plugins; it does not let that team register the source.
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
  enabled list.
- Source credentials are named by `auth_env` (an environment variable name);
  `sources.json` never holds a secret.
- Writes are atomic: stage in a temporary folder, validate, then rename or
  flip the `active` link, so a failed step leaves the previous state intact.
- Logs are content-free: ids, entry names, commit SHAs, status, timings.

## Failure modes

| Failure | Behavior |
|---|---|
| `catalogd` down | People's containers keep the mounted catalog; the market index, enable/disable, sources and publishing fail with "catalog unavailable" on the page |
| `catalog/index.json` missing | `GET /index.json` answers 404 `{"error":"catalog index not found"}`; DSH's Discover tab shows no catalog entries |
| Catalog folder unreadable | 503 `{"error":"catalog unavailable"}`, error kind logged |
| Source fetch fails | Installed plugins stay; the error is recorded on the source and shown on the page |
| Unpack or upgrade validation fails | Staging folder is discarded; the previous plugin and pin stay; the page shows the error |
| Team publish clashes with a git-backed name | `409 Conflict` |

## Slices

| Slice | What | Platform ACs |
|---|---|---|
| C0 (done) | Crate, `GET /healthz`, `GET /index.json` from the catalog folder, Dockerfile, CI with image smoke test | Serves the index for AC-15 |
| C1 | Bearer token, gate identity headers, `GET /entries`, enable/disable, `.catalog-skills` links | AC-2 |
| C2 | Sources: register, mirror, browse, pinned install through the unpacker, update checks, explicit upgrade and rollback | AC-8, AC-12, AC-13 |
| C3 | Team publishing (Path B) with immutable revisions, quarantine of hooks/MCP, clash rule | AC-14 |
| C4 | agent-os wiring (compose service, deploy submodule init), only if needed | — |

Each slice is one PR here (spec change first when behavior changes), then an
agent-os PR that bumps the submodule pin.

## Verification

```bash
cd catalogd
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo deny --locked check
docker build -t catalogd:dev . && docker run --rm -p 127.0.0.1:8075:8075 catalogd:dev
curl -s http://127.0.0.1:8075/healthz     # {"status":"ok"}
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
