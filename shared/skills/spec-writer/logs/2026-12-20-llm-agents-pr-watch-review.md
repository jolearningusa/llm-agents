# 2026-12-20 · llm-agents · pr-watch and pr-review skills

- Skill: spec-writer (with the skill-creator approach for the skills themselves)
- Task / PR: llm-agents PR adding `docs/specs/pr-watch-review.md` and the two skills
- Knowledge sections read: Always
- Learnings rules applied: 3 (plain summary and evidence), 4 (Mermaid diagrams)

## What was produced

A spec for two shared skills (pr-watch selects PRs, pr-review reviews one PR by
aspect with sub-agents) plus the skills and a read-only planning script with tests.

## Decisions

- Generalize agent-os `diff-review` instead of starting from scratch; keep it in
  agent-os for now.
- Verdict as labels plus a COMMENT review by default; approving is opt-in, because
  the token is the owner's own.
- Spec and implementation in one PR: the skills are docs plus a small script.

## User corrections and follow-up asks

- Put the skills in llm-agents so DSH and other harnesses can use them.
- Skills must log their sessions and self-improve like spec-writer.
- Asked whether to bundle coding skills as a "coding" plugin; put to the user as a
  decision (recommended: a follow-up PR).

## Review findings

- <filled in when known>

## Lessons (candidates for learnings.md)

- When a repo already has a repo-specific version of a requested skill, start
  from it and say so in the spec.

Reviewed in self-learning pass: no
