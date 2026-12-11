# Shared skills

Cross-platform agent skills. Product repos (for example `agent-os`) include this repo
as a submodule at `llm-agents/` and point their `AGENTS.md` at `llm-agents/shared/skills/`.
Repo-specific skills stay in the product repo; only common LLM-agent skills live here.

| Skill | Use it for |
|-------|-----------|
| [spec-writer](spec-writer/SKILL.md) | Write a design spec (and engineering doc) before code; PR summary with CLI/web evidence |

## Skill anatomy (required for every skill)

Copy [`_template/`](_template/) to start a new skill. Every skill folder has:

```text
<skill>/
├── SKILL.md       # front matter (name, description) + the steps below
├── knowledge.md   # knowledge-gathering sources, grouped by section
├── learnings.md   # rules learned from past sessions, with sources and stats
└── logs/          # one session log per run (logs/TEMPLATE.md is the format)
```

Every `SKILL.md` has these steps, in this order:

1. **Knowledge gathering.** Before doing the work, read the sections of
   `knowledge.md` that match the task, then the rules in `learnings.md`.
   Only read the relevant sections, not everything.
2. **The procedure.** The skill's own steps.
3. **Session log.** At the end of every run, write
   `logs/YYYY-MM-DD-<repo>-<topic>.md` from `logs/TEMPLATE.md`: inputs read,
   decisions, user corrections, review findings, outcome, links. Commit it to
   this repo (a small PR; several logs may share one PR).
4. **Self-learning pass.** When `learnings.md` shows 5 or more unreviewed logs,
   or 14 days since the last pass, or the user asks: read the unreviewed logs
   and the PR review comments they link, turn repeated or high-impact lessons
   into rules in `learnings.md` (each with its source log/PR), change `SKILL.md`
   or `knowledge.md` when a step itself was wrong, then mark those logs reviewed.
   Open a PR; never merge your own.

Shared skills are repo-agnostic: no repo-specific paths, commands or rules in the
skill folder. A consuming repo puts its own sources in
`docs/skill-knowledge/<skill>.md`, which step 1 reads when present. Lessons that only
apply to one repo go there too; lessons that apply across repos go in `learnings.md`.

Logs and learnings never contain secrets, credentials, personal data or private
paths. Link to PRs and comments instead of copying their content.
