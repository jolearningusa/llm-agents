## Summary

In plain language, for a human reader: what this PR is about (two or three
sentences), then what changed, one line per file or area.

## Evidence

Paste the actual output of the commands that show the change working, trimmed
to the relevant lines (for `catalogd`: `cargo fmt --check`, `cargo clippy`,
`cargo test --locked`, `cargo deny check`). For a bug fix, also show it failing
before the fix. If a web page changes, attach screenshots of it running.
Mark author-reported or unrun evidence.

## Purpose and scope

The problem and the resulting behavior. Link the spec (`docs/specs/...`).

## Design decisions

Interfaces, compatibility, trade-offs, new dependencies and why.

## Privacy and security

Authorization, isolation, secrets, sensitive data, side effects.

## Validation

Commands and results, negative cases, checks that could not run. Name the
tests added or updated.

## Operations, data, and rollback

Deployment (agent-os submodule bump?), data changes, rollback.

## Limitations

Deferred work and open decisions.

## Prompt history

Dated user requests that led to this PR. Redact secrets and personal data.
