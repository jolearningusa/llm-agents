---
name: spec-writer
description: Write a design spec (and, when needed, an engineering implementation doc) before any code for a feature, API, UI, data, privacy or architecture change. Use when asked to design, spec, or plan a feature, or when a repo requires design-before-code. Not for copy, styling, or pure refactors.
---

# Spec writer

Use this skill to turn a feature request into a reviewable spec before code is written.
It distills the design-first workflow used in jolearningusa repos (for example
`agent-os` design docs and `zhao5` design + engineering docs). The repository's own
`AGENTS.md` and templates always win over this skill.

## Before writing

1. Read the repo's `AGENTS.md` (or `CLAUDE.md`), its plan/roadmap doc, and 1–2 existing
   design docs. Match their language (e.g. Chinese `*.zh-CN.md`), location
   (`docs/design/`, `docs/`, `docs/dsh_specs/` …), file naming and tone.
2. Find the acceptance IDs the spec must cover (e.g. `CHAT-01`, `L43`) and the
   prerequisites it depends on. Do not invent new IDs where the plan defines them.
3. Read the code paths the feature will extend (services, lifecycle, workers, configs).
   A spec that ignores existing seams gets rewritten in review.
4. Check open PRs for files you would touch; a spec PR normally adds one new file.

## Spec structure

Keep each section short and decisive. Prefer tables for contracts, limits and errors.

1. **Header**: date, status (`设计草案，待评审` / `Draft, pending review`), source plan
   link, acceptance IDs covered, and "no implementation code in this change".
2. **Goal and scope**: user-visible behavior in 2–3 sentences; explicit in-scope and
   out-of-scope lists.
3. **Options and recommendation**: when the user asks "reuse X or build our own?",
   compare 2–4 real options in a table (constraint conflicts, cost, lock-in) and
   recommend one with the reason. Name the long-term path (e.g. adapters later).
4. **Components and processes**: a small ASCII diagram; who owns which process,
   how it starts/stops, trust boundaries.
5. **Interface contract**: endpoints/commands/events with method, path, purpose,
   success code; request/response shapes; ID format; idempotency keys.
6. **State machine and concurrency**: states, transitions, terminal states, what is
   persisted on each, concurrency caps, cancel semantics, retry policy.
7. **Limits**: a table of sizes, counts and timeouts with the error each one produces.
8. **Errors**: a table of stable error codes, when they occur, and what the user sees.
   Never surface upstream exception text.
9. **Security and privacy**: authn/authz, CSRF/Origin/Host, CSP and rendering rules,
   secrets handling, what is logged (content-free by default), data retention.
10. **Data, cleanup and rollback**: what is stored where, migrations (or "none"),
    shutdown/cleanup order, rollback steps.
11. **Acceptance mapping and test plan**: one row per acceptance ID with how it is
    verified (unit, real socket, browser, real-model smoke) and which evidence is kept.
12. **Implementation slices**: ordered PRs, each independently verifiable; mark what
    stays blocked on prerequisites.
13. **Open decisions for review**: 1–3 questions, each with the recommended answer.

When the repo separates documents (e.g. zhao5), put sections 1–3 and 9 in the design
doc and 4–8, 10–12 in the engineering implementation doc, both in the same PR as each
other and before code.

## Rules

- Design only: no application code in a spec PR. Reference existing code by path.
- Don't turn an upstream/vendor interface into the project's public contract; define
  project-owned interfaces and treat external runtimes as adapters.
- Be concrete: numbers for limits, names for error codes, exact header values.
  Write "TBD in review" only in the open-decisions section.
- Prefer zero new dependencies; if one is proposed, state source, version pinning,
  hash/audit needs and why the stdlib or existing stack is not enough.
- Run the repo's doc checks (e.g. `python3 scripts/check_docs.py`, `make check`).

## PR description

Open the PR body with a plain-language section before the repo template headings:

- **What this PR is**: one sentence a non-author can understand.
- **What changed**: the files touched, plus a `git diff --stat` block.
- **What it decides**: 3–5 numbered decisions.
- **Evidence**: commands run with their real output (CLI results), CI run link, and
  screenshots or page results for UI work. For a docs-only spec, show the doc-check
  output and say which later PR will bring CLI/web evidence.

Then fill the repo's PR template (scope, design decisions, privacy/security,
validation, operations/rollback, limitations, prompt history with dated user asks).
