# 2026-12-11 · agent-os · local web chat (C1)

- Skill: spec-writer (written by hand in this session; this log is back-filled)
- Task / PR: https://github.com/jolearningusa/agent-os/pull/72
- Knowledge sections read: Always; Comparing reuse vs build; agent-os; later Web UI (zhao5)
- Learnings rules applied: none (first session)

## What was produced

Design spec for a local chat page with Hermes on Ollama, plus its message and
cancel API, covering CHAT-01..05.

## Decisions

- Build our own chat page; don't use Discord/Slack, the Hermes gateway or Open WebUI
  (privacy, network isolation, bypassing the adapter layer).
- One sandboxed worker process per turn; cancel kills the process group.
- Only completed turns enter history; one active turn per instance.

## User corrections and follow-up asks

- Asked for evidence (CLI or web results) and a plain-language summary in every PR body.
- Asked to check zhao5's web stack; the spec first used stdlib only, then the user
  chose the full zhao5 stack (FastAPI + Vue 3/Vite/TS).
- Asked for the code to live in a `web-ui/` subdirectory.

## Review findings

- None yet.

## Lessons (candidates for learnings.md)

- Look for the user's existing stacks before recommending a minimal one.
- State the code location in the spec.
- Lead the PR body with the summary and evidence.

Reviewed in self-learning pass: no
