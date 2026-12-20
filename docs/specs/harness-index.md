# Harness plugin market index (W5, llm-agents)

Status: Draft · implementation in this change · Date: 2026-12-19.

Platform spec (register, search, install; AC-15, AC-16): agent-os
[`docs/dsh_specs/dsh-workspaces-specialists.md`](https://github.com/jolearningusa/agent-os/blob/main/docs/dsh_specs/dsh-workspaces-specialists.md),
section **Harness plugins: register, search, install (W5)**. DSH market index
format 1: `dsh-plugin-market-index` (`parseMarketIndex`). `catalogd` already
serves `<data>/catalog/repo/catalog/index.json` at `GET /index.json` (C0).
This document owns the llm-agents half of W5: registration files, the
generator, the committed index, and CI.

## Goal and scope

A reviewed harness plugin in this repo appears in `catalog/index.json` as a
DSH market index format 1 entry, pinned to a git commit. CI fails when that
file is stale or fails `parseMarketIndex` (AC-16).

**In scope (this repo)**

- `catalog/harness-plugins/<name>/` folder plugins (already present:
  `dsh-catalog`)
- `catalog/harness-plugins.json` for bundles that live elsewhere
- `scripts/gen-harness-index` (Node, DSH validator only)
- committed `catalog/index.json`
- CI that regenerates, validates, and fails on drift

**Out of scope (later PRs, other slices)**

- W1 workspaces, W3 specialists, W4 delegation / picker, W6 memory
- agent-os overlay that turns Discover on, sets the index URL, and clears
  fallback registries
- AC-15 deploy screenshots (agent-os, after this index is on `main`)
- `catalogd` icon routes (relative icons). This generator inlines icons or
  uses `https:` URLs so Discover does not need a new `catalogd` path
- Local npm registry (only if a non-git harness plugin is adopted)
- Changing `catalogd` serve behavior; C0 already returns the file or 404

## Components

```mermaid
flowchart LR
  subgraph llm["llm-agents"]
    folders["catalog/harness-plugins/name/"]
    listed["catalog/harness-plugins.json"]
    gen["scripts/gen-harness-index"]
    index["catalog/index.json"]
    ci["CI: --check + parseMarketIndex"]
    folders --> gen
    listed --> gen
    gen --> index
    index --> ci
    gen --> ci
  end
  subgraph aos["agent-os later"]
    serve["catalogd GET /index.json"]
    discover["DSH Discover"]
  end
  index --> serve --> discover
```

The generator reads the two registration sources and writes one JSON file.
CI rebuilds that file and compares. Deploy copies the checkout; `catalogd`
serves the committed bytes.

## Registration

| Source | What it is |
|---|---|
| Folder `catalog/harness-plugins/<name>/` | Bundle Creator mode writes: `package.json` with `name`, `version`, `dsh.bundle`, `engines.dsh`; `cordis.patch.yml`; optional `locale/`, icon, `README.md` |
| `catalog/harness-plugins.json` | `{ "plugins": [ ... ] }`. Each entry is a bundle that lives elsewhere: npm `name@version`, or git URL + 40-hex commit + optional `path`. Display fields that a folder would take from `package.json` live on the entry, because the generator does not fetch the network |

Folder `<name>` is the directory name (`dsh-catalog`), not the npm package
name. Skip directories whose name starts with `_`. A folder without
`package.json` is an error.

### `harness-plugins.json` entry

| Field | Required | Rule |
|---|---|---|
| `name` | yes | npm package name; unique with folder plugins |
| `version` | yes | Exact SemVer |
| `source` | yes | `{ "type": "npm", "registry"? }` or `{ "type": "git", "url", "commit", "path"? }` |
| `engines.dsh` | yes | SemVer range copied into the index |
| `publishTimestamp` | yes | Unix seconds. npm: registry publish time. git: committer time of `commit` |
| `title`, `description`, `icon`, `author`, `homepage`, `repository` | no | Same rules as format 1 |
| `category` | no | Declared category id; default `harness` |
| `labels` | no | Extra declared labels. Every entry still gets `reviewed` |
| `agentOs` | no | `true` adds label `agent-os` |
| `experimental` | no | `true` adds label `experimental` |
| `keywords` | no | Copied to `metadata.keywords` |

An empty `{ "plugins": [] }` is valid.

## Index contents

Root:

| Field | Value |
|---|---|
| `format` | `1` |
| `title` | `{ "en": "Agent OS" }` |
| `description` | `{ "en": "Reviewed harness plugins for Agent OS." }` |
| `metadata.categories` | Management UI groups: `catalog`, `workspaces`, `specialists`, `plugins`, `harness` |
| `metadata.labels` | `reviewed`, `agent-os`, `experimental` |
| `plugins` | Sorted by `name` |

Folder plugin → one index plugin, one version (the folder's current
`package.json` version):

| Index field | Source |
|---|---|
| `name`, `version` | `package.json` |
| `title`, `description` | `locale/<lang>.json` if present, else `package.json` `title` / `description`. Omit `title` when neither exists |
| `icon` | `package.json` `icon` if it is a `data:` or `https:` URL; else `icon.svg` / `icon.png` / `icon.jpeg` / `icon.webp` in the folder, inlined as a data URL when the file is at most 32 KiB |
| `author` | npm author `name` (object or shorthand string); omit contact fields |
| `homepage` | `package.json` `homepage` |
| `repository` | `{ "url": "https://github.com/jolearningusa/llm-agents", "directory": "catalog/harness-plugins/<name>" }` |
| `engines.dsh` | `package.json` `engines.dsh` unchanged |
| `source` | git `https://github.com/jolearningusa/llm-agents`, commit pin below, `path`: `catalog/harness-plugins/<name>` |
| `publishTimestamp` | committer time of the pin, Unix seconds |
| `dist-tags.latest` | that version |
| `metadata.labels` | `reviewed`, `agent-os`, plus `experimental` when `package.json` `dsh.experimental` is `true` |
| `metadata.category` | `package.json` `dsh.category` if declared, else `catalog` for `dsh-catalog`, else `harness` |
| `metadata.keywords` | `package.json` `keywords` |

A folder missing `dsh.bundle`, a valid `name`/`version`, or a valid
`engines.dsh` fails the generator. The catalog is reviewed; dropping an
entry silently would hide a bad merge.

Locale files: `locale/en.json` (required if `locale/` exists) and optional
other language ids. Each file is `{ "title"?: string, "description"?: string }`.
Localized objects always include `en`.

## Git pin (squash merges)

Platform text says folder plugins are pinned to the merge commit. This repo
squash-merges to `main`, so a pull-request HEAD or GitHub merge-commit SHA is
not on `main` after merge. A pin that CI recomputed from current `HEAD` would
make `main` red after every squash.

**Write** (`scripts/gen-harness-index`): pin each folder to the last commit
that changed that folder (`git log -1 --format=%H -- <folder>`). The working
tree of that folder must match that commit.

**Check** (`scripts/gen-harness-index --check`, CI):

1. Parse the committed index with `parseMarketIndex` using index URL
   `http://catalogd:8075/index.json`.
2. For each folder plugin, read the git `commit` already stored in the
   committed index. That commit must exist (fetch it from `origin` if the
   clone is shallow). The folder tree at that commit must equal the working
   tree. `publishTimestamp` must equal that commit's committer time.
3. Rebuild the index using those stored pins and the current registration
   files. Canonical JSON (two-space indent, trailing newline) must equal the
   committed file.

A squash that leaves plugin files unchanged keeps the old pin valid: the
pinned tree still matches. A later plugin edit makes the tree differ, so CI
fails until the author regenerates and commits the index.

```mermaid
sequenceDiagram
  participant Author
  participant Gen as gen-harness-index
  participant CI
  Author->>Author: commit plugin folder
  Author->>Gen: write index (pin last folder commit)
  Author->>Author: commit catalog/index.json
  CI->>Gen: --check
  Gen->>Gen: parseMarketIndex
  Gen->>Gen: pinned tree equals working tree
  Gen->>Gen: rebuilt JSON equals committed file
```

## CLI

```text
scripts/gen-harness-index           write catalog/index.json
scripts/gen-harness-index --check   exit 1 if stale or invalid
```

Run from the repo root. Node 22. The only npm dependency is
`@deepseek-ai/dsh-plugin-market-index` (pinned; brings `semver` and
`dsh-package-manifest`). Install with `npm ci --prefix scripts/harness-index`.

Environment for tests: `HARNESS_INDEX_ROOT` (repo root),
`HARNESS_INDEX_GIT_URL` (canonical https git URL).

## CI

Workflow `.github/workflows/harness-index.yml` on pull request and on `main`
when these paths change: `catalog/harness-plugins/**`,
`catalog/harness-plugins.json`, `catalog/index.json`,
`scripts/gen-harness-index`, `scripts/harness-index/**`, the workflow file.

Steps: checkout with full history, Node 22, `npm ci`, generator unit tests,
`scripts/gen-harness-index --check`.

`catalogd` image smoke still expects `/index.json` 404: the image does not
mount the catalog checkout.

## Errors

| Case | Result |
|---|---|
| `--check` and committed file missing or different | exit 1, `catalog/index.json is stale` |
| `parseMarketIndex` throws | exit 1, validator path and reason |
| Folder dirty vs pin / last commit | exit 1 |
| Missing `engines.dsh` or `dsh.bundle` | exit 1 |
| Duplicate plugin `name` | exit 1 |
| Invalid `harness-plugins.json` | exit 1 |

Logs and diagnostics name paths, plugin names, and commit SHAs. They do not
print tokens or personal data.

## Acceptance mapping

| ID | How this repo verifies it |
|---|---|
| AC-16 (index half) | CI `--check` and `parseMarketIndex`; unit tests for stale file, invalid index, missing engines, dirty folder |
| AC-16 (Discover URL lock) | agent-os overlay, not this PR |
| AC-15 | After deploy: plugin in Discover, install from pin, screenshots. Needs agent-os overlay and submodule/`CATALOG_REF` update |

## Out of this change, remaining platform work

W1, W3, W4, W6. W5 remainder in agent-os: Discover overlay, no extra index
URL, no fallback registries, AC-15 screenshots.
