# Shared skills

Cross-platform agent skills. Each skill is a folder with a `SKILL.md` that has
YAML front matter (`name`, `description`) and the instructions.

| Skill | Use it for |
|-------|-----------|
| [spec-writer](spec-writer/SKILL.md) | Write a design spec (and engineering doc) before code; PR summary with CLI/web evidence |

Product repos (for example `agent-os`) include this repo as a submodule at
`llm-agents/` and point their `AGENTS.md` at `llm-agents/shared/skills/`.
Repo-specific skills stay in the product repo; only common LLM-agent skills live here.
