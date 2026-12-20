# Architecture — llm-agents

## Summary

Central store for **agentics** assets used across OpenClaw, Hermes, Cursor, and similar environments. Product and infra repos stay separate; this repo answers “how should agents behave and what context do they load?”

## Context

```text
[mothership]
    ├── llm-agents/     ← agent config (this repo)
    ├── infra/          ← deploy / edge
    ├── tianshu/        ← applications
    └── web, api, …
```

## Responsibilities

- Shared skills, prompts, and rules (`shared/`)
- Platform-specific trees (`openclaw/`, `hermes/`, …)
- Documentation for wiring each agentic OS/VM to this repo
- The Agent OS catalog (`shared/skills/`, `catalog/`) and `catalogd`, the Rust
  service that serves it (`catalogd/`, spec in `docs/specs/catalogd.md`)

## Non-goals

- Running agents as a service (that lives on the host VM / OpenClaw / Hermes)
- Storing application source or Terraform; `catalogd` is the one service here
  because it only serves this repo's catalog

## Key decisions

| Date | Decision | Rationale |
|------|----------|-----------|
| 2026-05 | Dedicated repo under mothership | Version agent config independently from apps and infra |
| 2026-12-17 | This repo is the Agent OS catalog (`catalog/` beside `shared/skills/`) | One reviewed place for skills, plugins and harness plugins |
| 2026-12-18 | `catalogd` lives here, in Rust, with its own CI; agent-os runs it from its submodule | Keep the service next to the catalog it serves |
| 2026-12-20 | Coding skills are also bundled as the `coding` plugin via root `.claude-plugin/marketplace.json` (paths only, `strict: false`) and a `first-party/plugin/coding` catalog entry | One install for DSH, Claude Code and other harnesses without copying skills |
| 2026-12-19 | Harness plugins are listed in generated `catalog/index.json` (W5) | DSH Discover reads one format-1 market index; CI keeps it in sync |

## Operations

- Sync: submodule clone or bind-mount into agent host workspace
- CI: `.github/workflows/catalogd.yml` (format, lint, tests, cargo-deny, image build);
  `.github/workflows/harness-index.yml` (generator, `parseMarketIndex`, stale index)
- No deploy pipeline here; agent-os builds and runs `catalogd` from its submodule
