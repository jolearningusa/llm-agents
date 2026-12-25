# AGENTS.md — llm-agents

Instructions for AI coding agents (Claude Code, Cursor, Codex and others)
working in this repository. `CLAUDE.md` points here.

## Purpose

**llm-agents** stores agentics configuration for jolearningusa: prompts,
skills, rules, and platform-specific overlays for **OpenClaw**, **Hermes**,
and other agent OS / VM hosts. It is also the **catalog** of the Agent OS
platform ([`jolearningusa/agent-os`](https://github.com/jolearningusa/agent-os))
and holds the one service that serves that catalog, **`catalogd`** (Rust).

Submodule path: `llm-agents/` in
[agent-os](https://github.com/jolearningusa/agent-os) and in
[mothership](https://github.com/jolearningusa/mothership).

## Boundaries

- **In scope:** agent behavior, skills, hooks, MCP notes, OpenClaw/Hermes
  config trees; the Agent OS catalog (`shared/skills/`, `catalog/`); the
  `catalogd` service in `catalogd/` with its tests, Dockerfile and CI.
- **Out of scope:** any other service or application code (`web`, `api`,
  `tianshu`, Agent OS's gate, `userd`, DSH images); deploy and compose files
  (they stay in agent-os; GCP/nginx in `infra`).
- **Secrets:** never commit keys, tokens, `.env` files, or real personal data,
  including in fixtures, logs and skill session logs.

## Source of truth

- `catalogd`: [`docs/specs/catalogd.md`](docs/specs/catalogd.md). How the
 platform uses the catalog (workspaces, specialists, mounts, the
 `/__gate/catalog` page): agent-os
 `docs/dsh_specs/dsh-workspaces-specialists.md`.
- GitHub App connector harness plugin (`catalog/harness-plugins/github-app/`):
 [`docs/specs/github-app-connector.md`](docs/specs/github-app-connector.md).
- Harness plugin market index (W5 in this repo):
  [`docs/specs/harness-index.md`](docs/specs/harness-index.md).
- GitHub App connector harness plugin (`catalog/harness-plugins/github-app/`):
  [`docs/specs/github-app-connector.md`](docs/specs/github-app-connector.md).
- `pr-watch` / `pr-review` skills:
  [`docs/specs/pr-watch-review.md`](docs/specs/pr-watch-review.md).
- Shared skills layout: [`shared/skills/README.md`](shared/skills/README.md)
  and `shared/skills/_template/`.
- Repo layout and decisions: [`docs/ARCHITECTURE.md`](docs/ARCHITECTURE.md).

When documentation and code disagree, reconcile them in the same change. For
behavior, API, security or persistent-data changes to `catalogd`, update
`docs/specs/catalogd.md` first, then the code.

## Layout

```text
llm-agents/
├── AGENTS.md / CLAUDE.md   # this file / pointer to it
├── shared/skills/          # repo-agnostic skills (knowledge, logs, learnings)
├── .claude-plugin/         # marketplace.json: first-party plugin bundles of shared skills (e.g. coding)
├── catalog/                # Agent OS catalog: plugins, harness plugins, MCP, specialists (as it grows)
├── catalogd/               # catalogd service: Rust crate, tests, Dockerfile
├── scripts/                # small utilities
├── docs/                   # ARCHITECTURE.md, specs/
└── .github/                # CI workflows, PR template
```

## Workflow

Trunk-based. `main` is the only long-lived branch and must stay releasable.

1. Fetch `origin/main`, then check open PRs for files you would touch. Do not
   overlap files another open PR changes; wait for it to merge.
2. Branch from latest `origin/main` (`feature/*`, `fix/*`, `docs/*`,
   `chore/*`, or the session branch name you were given).
3. One intent per branch and PR. Small PRs, each straight to `main`; never
   stack a PR on another feature branch.
4. Spec before code (see Source of truth).
5. Run the checks below locally and fix every failure before pushing. CI is
   the second run, not the place to find failures. Never skip, mute or weaken
   a check or test to get green.
6. Before each push, check whether the branch's PR already merged; if so,
   start a fresh branch from `main`. Keep up with `main` by rebasing on
   `origin/main`, never by merging `main` into the branch.
7. Open a Draft PR with the template; mark it ready once checks are green.
8. Merges are squash merges, done by the user (or under a standing
   authorization the user gave). An agent never merges its own PR.
9. Changes here reach agent-os when its `llm-agents` submodule pin is bumped,
   in a separate agent-os PR after this repo's PR merges.

## Checks

```bash
# catalogd (CI: .github/workflows/catalogd.yml runs the same, plus a Docker build)
cd catalogd
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo test --locked
cargo deny --locked check        # licenses, RustSec advisories, crate sources

# harness plugin index (CI: .github/workflows/harness-index.yml)
npm ci --prefix scripts/harness-index
node --test scripts/harness-index/*.test.mjs
scripts/gen-harness-index --check

# GitHub App connector (CI: .github/workflows/github-app.yml)
cd catalog/harness-plugins/github-app
node --test test/*.test.ts
npm ci --prefix test/dsh && node --test test/dsh/*.test.ts   # activation in DSH

# shared skill scripts (CI: .github/workflows/shared-skills.yml)
ls -d shared/skills/*/scripts | xargs -I{} python3 -m unittest discover -s {} -p 'test_*.py'
scripts/check-plugins            # plugin bundles in .claude-plugin/ match shared/skills and catalog.json
```

Skill docs have no automated checks yet; follow the skill layout rules in
`shared/skills/README.md`.

## Rust conventions (`catalogd`)

- Toolchain pinned in `catalogd/rust-toolchain.toml`; `Cargo.lock` committed;
  build and test with `--locked`.
- Keep dependencies few and common (the spec lists them). Adding a crate is a
  spec-level decision: say why in the PR, and it must pass `cargo deny`.
- No `unsafe`. No `unwrap`/`expect` on request or file data in non-test code;
  return an HTTP error instead.
- Logs are content-free: ids, names, commit SHAs, status and timings, never
  file contents, tokens or personal data.
- Unit tests next to the code (`#[cfg(test)]`), HTTP tests in
  `catalogd/tests/` against the router in-process. Cover failure,
  authorization and path-safety cases, not only the happy path.

## Pull requests

- Open the description with a plain-language **Summary** a person can read in
  a minute: what the PR is about, then what changed, one line per file or area.
- Add an **Evidence** section with the real output of the commands that show
  it working (for a bug fix, also failing before). Paste trimmed output, not
  "tests pass". Mark anything you did not run yourself.
- A PR that changes anything a person sees in a web page must include
  screenshots of the running page, not only tests.
- Include dated user requests in Prompt history; no secrets or personal data.
- Reviews are comments on the PR under review, never separate review PRs or
  review files.

## Shared skills

Skills are repo-agnostic. Every skill has a knowledge-gathering step
(`knowledge.md`, relevant sections only), a session log per run (`logs/`), and
a self-learning pass over logs into `learnings.md`. Repo-specific knowledge
lives in the using repo (`<repo>/docs/skill-knowledge/<skill>.md`), not here.

## Related repos

| Repo | Role |
|------|------|
| [agent-os](https://github.com/jolearningusa/agent-os) | Agent OS platform; runs `catalogd` and mounts the catalog |
| [mothership](https://github.com/jolearningusa/mothership) | Parent meta-repo |
| [infra](https://github.com/jolearningusa/infra) | GCP / nginx edge, host bootstrap |
| [tianshu](https://github.com/jolearningusa/tianshu) | Tianshu apps |
