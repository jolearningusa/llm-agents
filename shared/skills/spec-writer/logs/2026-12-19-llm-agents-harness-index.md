# 2026-12-19 · llm-agents · harness plugin market index

- Skill: spec-writer
- Task / PR: W5 llm-agents slice (`catalog/index.json`, generator, CI)
- Knowledge sections read: Always
- Learnings rules applied: 2, 3, 4

## What was produced

A spec at `docs/specs/harness-index.md` for the llm-agents half of platform slice W5: registration files, `scripts/gen-harness-index`, committed `catalog/index.json`, and CI that fails when the index is stale or fails `parseMarketIndex`.

## Decisions

- llm-agents owns the generator and index; agent-os owns the Discover overlay and AC-15 screenshots.
- Folder plugins pin to the last commit that changed the folder. `--check` reuses the pin already stored in the committed index so squash merges do not make `main` red.
- Categories follow the Management UI groups named in the platform spec.
- The generator inlines small icons so this slice does not add `catalogd` icon routes.

## User corrections and follow-up asks

- Implement only W5 in llm-agents. Do not start W1, W3, W4, or W6.

## Review findings

- None yet.

## Lessons (candidates for learnings.md)

- none

Reviewed in self-learning pass: no
