# pr-review knowledge sources

Read only the sections that match the PR. Add a section when a review needed a
source that is not listed here.

## Always

- The repo's `AGENTS.md` / `CLAUDE.md` / `CONTRIBUTING.md`: PR rules, checks to
  run, branch and review protocol, language of reviews.
- The PR template (`.github/pull_request_template.md`): what the body must have.
- The using repo's `docs/skill-knowledge/pr-review.md`: spec locations, check
  commands, labels it uses, other reviewers or protocols to stay out of.

## Design and spec alignment

- Specs and design docs the PR links or that cover the changed folders
  (commonly `docs/specs/`, `docs/design/`, ADRs); the plan with acceptance IDs.
- The project glossary, if any, for names.

## Tests

- The repo's test layout and the command CI runs (workflow files under
  `.github/workflows/`).

## Security

- The repo's security, privacy and data-retention rules; dependency policy
  (lockfiles, `cargo deny`, `npm audit`, hash pinning).

## UI

- The repo's screenshot / evidence rule for web changes.
