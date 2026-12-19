---
name: spec-writer
description: Write a design spec (and, when needed, an engineering implementation doc) before any code for a feature, API, UI, data, privacy or architecture change. Use when asked to design, spec, or plan a feature, or when a repo requires design-before-code. Not for copy, styling, or pure refactors.
---

# Spec writer

Use this skill to turn a feature request into a reviewable spec before code is written.
It is shared across repos and stays repo-agnostic; repo-specific sources live in each
repo's `docs/skill-knowledge/spec-writer.md`. The repository's own `AGENTS.md` and
templates always win over this skill.

## 1. Knowledge gathering

1. Read the sections of [knowledge.md](knowledge.md) that match the task (the
   "Always" section plus the ones for this kind of feature), then the target repo's
   `docs/skill-knowledge/spec-writer.md` if it exists.
2. Read the rules in [learnings.md](learnings.md) and apply them.
3. From those sources, collect: the acceptance IDs the spec must cover (don't invent
   IDs the plan already defines), prerequisites, the code paths the feature will
   extend, existing docs to match (language, location, naming, tone), and open PRs
   that touch the same files. A spec PR normally adds one new file.
4. Note which sections you read; they go in the session log.

## 2. Write the spec

### Spec structure

Keep each section short and decisive. Prefer tables for contracts, limits and errors.

1. **Header**: date, status (`设计草案，待评审` / `Draft, pending review`), source plan
   link, acceptance IDs covered, and "no implementation code in this change".
2. **Goal and scope**: user-visible behavior in 2–3 sentences; explicit in-scope and
   out-of-scope lists.
3. **Options and recommendation**: when the user asks "reuse X or build our own?",
   compare 2–4 real options in a table (constraint conflicts, cost, lock-in) and
   recommend one with the reason. Name the long-term path (e.g. adapters later).
4. **Components and processes**: a Mermaid diagram (see Diagrams below); who owns
   which process, how it starts/stops, trust boundaries.
5. **Interface contract**: endpoints/commands/events with method, path, purpose,
   success code; request/response shapes; ID format; idempotency keys.
6. **State machine and concurrency**: a Mermaid `stateDiagram-v2` of the states,
   transitions and terminal states; then what is persisted on each, concurrency caps,
   cancel semantics, retry policy.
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

### Diagrams

Every spec has diagrams, written as Mermaid fenced code blocks (```` ```mermaid ````).
GitHub renders them in Markdown files, PR descriptions, issues and comments, so
reviewers see the picture and the diff stays plain text. Don't use ASCII art or
image files for anything Mermaid can draw.

| Spec content | Diagram |
| --- | --- |
| Components, processes, trust boundaries (section 4) | `flowchart LR` with a `subgraph` per host, container or trust zone |
| A request or job crossing components (section 5) | `sequenceDiagram`, one per main flow, errors as `alt`/`opt` |
| Lifecycle of a job, session or record (section 6) | `stateDiagram-v2` |
| Stored data and relations (section 10) | `erDiagram` |
| Options compared (section 3), when the shapes differ | one small `flowchart` per option |
| Implementation slices and dependencies (section 12) | `flowchart TD` (or `gantt` when dates matter) |

Rules:

- At least one diagram per spec: a component `flowchart`, plus a `sequenceDiagram`
  for every API or multi-step flow and a `stateDiagram-v2` for anything with states.
- Put each diagram next to the text it explains, with one sentence saying what to
  look at. The diagram illustrates the text; contracts, limits and errors still live
  in tables.
- Keep one diagram readable: about 15 nodes at most; split it rather than grow it.
- Use the same names as the text and code (service names, endpoints, states).
- Quote labels that contain spaces, slashes, parentheses or non-ASCII text
  (`A["catalogd (Rust)"]`), and don't use `end` as a bare node id.
- Stick to types GitHub renders reliably (flowchart, sequence, state, ER, class,
  gantt). Skip styling, themes and `click` links; GitHub ignores or blocks them.
- Before pushing, check each diagram renders: open the file on GitHub (or the PR's
  rich diff), or run `npx -y @mermaid-js/mermaid-cli -i <file>.md -o /tmp/out.md`
  when available. A Mermaid syntax error shows as a red error box, not a picture.

When the repo separates design and engineering docs, put sections 1–3 and 9 in the design
doc and 4–8, 10–12 in the engineering implementation doc, both in the same PR as each
other and before code.

### Rules

- Design only: no application code in a spec PR. Reference existing code by path.
- Don't turn an upstream/vendor interface into the project's public contract; define
  project-owned interfaces and treat external runtimes as adapters.
- Be concrete: numbers for limits, names for error codes, exact header values.
  Write "TBD in review" only in the open-decisions section.
- Prefer zero new dependencies; if one is proposed, state source, version pinning,
  hash/audit needs and why the stdlib or existing stack is not enough.
- Run the repo's doc checks (e.g. `python3 scripts/check_docs.py`, `make check`).

### PR description

Open the PR body with a plain-language section before the repo template headings:

- **What this PR is**: one sentence a non-author can understand.
- **What changed**: the files touched, plus a `git diff --stat` block.
- **What it decides**: 3–5 numbered decisions.
- **Diagram**: repeat the spec's main Mermaid diagram so the PR page shows the design
  at a glance.
- **Evidence**: commands run with their real output (CLI results), CI run link, and
  screenshots or page results for UI work. For a docs-only spec, show the doc-check
  output and say which later PR will bring CLI/web evidence.

Then fill the repo's PR template (scope, design decisions, privacy/security,
validation, operations/rollback, limitations, prompt history with dated user asks).

## 3. Session log

At the end of the run, including after follow-up asks on the same PR, write
`logs/YYYY-MM-DD-<repo>-<topic>.md` from [logs/TEMPLATE.md](logs/TEMPLATE.md):
knowledge sections read, decisions, every user correction or follow-up ask, review
findings, and lessons. Increase "Unreviewed logs" in learnings.md by one and commit
both to llm-agents. No secrets or personal data; link to PRs instead of copying.

## 4. Self-learning pass

Run it when learnings.md shows 5 or more unreviewed logs, 14 days have passed since
the last pass, or the user asks:

1. Read the unreviewed logs and the PR review comments they link.
2. Count user corrections and review findings by kind. A kind that appears twice, or
   once with high impact (rework of the whole spec, security or privacy gap), becomes
   a numbered rule in learnings.md with its sources.
3. If a step in this file or a source in knowledge.md was wrong or missing, fix that
   instead of adding a downstream rule.
4. Mark the logs reviewed, update the stats, last-pass date and changelog, and open a
   PR in llm-agents. Never merge your own PR.
