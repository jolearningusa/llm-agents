# spec-writer knowledge sources

Read only the sections that match the task. Add a section when a session needed a
source that is not listed here.

## Always

- The target repo's `AGENTS.md` / `CLAUDE.md`: where specs live, design-before-code
  rules, PR template, branch and review rules.
- The repo's plan or roadmap doc: acceptance IDs, prerequisites, slice order.
- One or two recent design docs in the same folder: language, headings, tone, length.
- The code the feature extends (services, lifecycle, workers, configs): existing
  seams, process model, limits already enforced.
- Open PRs: which files are already owned by other work.

## Comparing "reuse an existing product vs build our own"

- The repo's privacy, network-isolation and data-retention rules: hosted chat tools
  (Slack, Discord, Telegram) usually conflict with them.
- Whether the candidate bypasses the project's own adapter layer (e.g. a UI that
  talks to the model server directly).
- The dependency policy: pinning, hashes, install audit.

## Web UI and HTTP API specs

- Reference web stack across jolearningusa repos is `jolearningusa/zhao5`: FastAPI backend
  (`backend/app`, route → service → repository, Pydantic schemas, OpenAPI as the
  contract) and Vue 3 + Vite + TypeScript frontend (`frontend/`, Vitest, Playwright
  E2E), with `make check`.
- The repo's existing auth/CSRF/Origin design, if any; reuse it rather than
  inventing a new one.

## Repo-specific knowledge

Shared skills stay repo-agnostic. Each consuming repo keeps its own sources in
`docs/skill-knowledge/spec-writer.md` (where specs live, plan doc and acceptance-ID
format, doc checks, example specs). Read it if it exists; if a session needed a
repo-specific source that isn't there, add it to that repo's file, not here.
