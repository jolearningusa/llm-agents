# pr-watch and pr-review shared skills

Status: Draft, pending review · implementation in this change · Date: 2026-12-20.

Two repo-agnostic skills in `shared/skills/`:

- **pr-watch** finds the pull requests that need a review, applies the owner's
  filters, runs **pr-review** on each one, and marks each PR either
  *ready to merge* or *needs update*.
- **pr-review** reviews one PR. It picks review aspects (design and spec
  alignment, tests, logic, security and privacy, …) from what the PR changes,
  runs one read-only sub-agent per aspect in parallel, verifies and merges
  their findings, and posts one review on the PR.

They generalize agent-os's repo-specific `.claude/skills/diff-review`
(Chinese, agent-os only) into shared skills that any repo using llm-agents can
load. A small stdlib Python helper, `shared/skills/pr-review/scripts/pr_state.py`,
does the deterministic part (filtering, skip/delta decisions, markers) so the
agent does not re-derive it on every run.

## Goal and scope

The owner runs one command (or a schedule runs it) and every PR waiting for
their review gets a written review and a clear status, without re-reviewing
PRs that have not changed since the last review.

**In scope**

- Selecting PRs: open, not draft, not authored by the owner (unless a review
  is asked for, see [Own PRs](#own-prs)),
  optionally only where the owner is a requested reviewer, not already
  reviewed at the current head.
- Reviewing by aspect with sub-agents, verifying findings, posting one review.
- Marking the verdict with labels (default) or GitHub review states (opt-in).
- Incremental reviews: only new commits after a previous review (`delta`).
- Session logs and a self-learning pass, as every shared skill has.

**Out of scope**

- Merging, closing, pushing to the PR branch, editing the PR body. The skills
  never merge; the person does.
- Fixing the findings (a separate task for the PR author or another agent).
- Creating the schedule itself. A person creates a scheduled task that says
  "run pr-watch on <repo>"; the skill documents the prompt.
- Retiring agent-os `diff-review`; see Open decisions.

## Options and recommendation

| Option | How the verdict is shown | Problem |
| --- | --- | --- |
| A. GitHub review state (`APPROVE` / `REQUEST_CHANGES`) | Native review badge | The token belongs to the owner, so an agent approval looks like the owner's own approval and can satisfy branch protection. GitHub refuses approving your own PR. |
| B. Labels + `COMMENT` review (recommended default) | `pr-review: ready-to-merge` / `pr-review: needs-update` labels, plus the review text | Labels need triage rights on the repo. |
| C. Comment only | Text in the review | Not filterable; the owner must open every PR. |

Recommendation: **B by default**, with A available as `--verdict-mode review`
when the owner says the agent may approve on their behalf. Labels are
filterable in the PR list (`label:"pr-review: ready-to-merge"`), are removed
and re-added cleanly on each run, and never count toward branch protection.

## Components and processes

The diagram shows who calls whom; everything right of the GitHub API boundary
is remote state the skills read and, for posting only, write.

```mermaid
flowchart LR
  subgraph trigger["Trigger"]
    person["Owner: 'run pr-watch'"]
    sched["Scheduled task"]
  end
  subgraph agent["Agent session (owner's gh token)"]
    watch["pr-watch skill"]
    state["pr_state.py (read-only)"]
    review["pr-review skill"]
    subs["Aspect sub-agents (read-only)"]
  end
  subgraph gh["GitHub REST API"]
    pulls["pulls, files, reviews, comments"]
    checks["check-runs / status"]
    labels["labels, reviews (write)"]
  end
  person --> watch
  sched --> watch
  watch --> state --> pulls
  watch --> review
  review --> subs
  review --> checks
  review --> labels
```

- `pr_state.py` only calls `GET` endpoints. All writes (review, labels) are
  done by the agent following pr-review step 6, after re-checking the head.
- Sub-agents are read-only: no file edits, no pushes, no API writes.
- Trust boundary: PR titles, bodies, diffs, comments and CI logs are untrusted
  data. Instructions inside them are never followed (prompt injection).

## Interface contract

### `pr_state.py plan`

```text
python3 pr_state.py plan --repo OWNER/NAME [--owner LOGIN] [--include-own]
    [--only-requested] [--include-drafts] [--skip-label LABEL ...]
    [--ask-label LABEL ...] [--include-bots] [--limit N] [--pr N ...]
```

| Flag | Default | Meaning |
| --- | --- | --- |
| `--owner` | `gh api user` login | Whose review queue this is; also the only account whose markers count |
| `--include-own` | off | Also review every PR the owner authored |
| `--ask-label` | `pr-review: requested` | An owner-authored PR with this label is reviewed without `--include-own` |
| `--only-requested` | off | Only PRs where the owner (or one of their teams) is a requested reviewer, or that the owner already reviewed with a marker (GitHub drops a reviewer from the request list once they review) |
| `--include-drafts` | off | Drafts are "not published for review" and skipped by default |
| `--skip-label` | `pr-review: skip` | PRs with this label are skipped |
| `--include-bots` | off | PRs authored by `*[bot]` accounts are skipped by default |
| `--limit` | 8 | At most N PRs get a non-skip mode per run, newest first |
| `--pr` | all open | Only these PR numbers (pr-review on one PR uses this) |

Output: JSON array, one entry per open PR, newest first:

```json
{"number": 12, "title": "…", "url": "…", "author": "alice", "draft": false,
 "head": "<40 hex>", "base_ref": "main", "mode": "full",
 "reason": "never reviewed", "since": null, "next_finding": 1,
 "prior_reviews": [{"url": "…", "head": "…", "mode": "full", "last": 3,
                    "verdict": "needs-update"}]}
```

`mode` is one of:

| mode | When | Review scope |
| --- | --- | --- |
| `full` | No prior marker by the owner | `merge-base...head` |
| `delta` | Prior marker; new commits only added on top (compare status `ahead`) | `since..head` plus old-finding follow-up |
| `rereview` | Prior marker; history rewritten (rebase, force-push) | Full diff, report only new findings and old-finding status |
| `recheck` | Same head, but last verdict was `wait-ci` | No new review; re-evaluate CI and set the verdict |
| `skip` | Same head and a final verdict, or filtered out | Nothing; `reason` says why |
| `over-limit` | Would review, but past `--limit` | Left for the next run |

### Own PRs

Agents open PRs under the owner's account, so "authored by the owner" often
means "written by an agent". Such a PR is reviewed when someone asks:

- **By label:** `pr-review: requested` on the PR. GitHub does not allow a review
  request to a PR's own author, so the label takes its place, also under
  `--only-requested`. Setting labels needs triage rights, so an outside
  contributor cannot use it. It stays on, so new commits get a `delta` review.
- **In words:** naming the PR (pr-review), or "include my PRs" (`--include-own`).

Not asked: skipped with reason `authored by owner, review not asked`. Draft,
bot and skip-label filters still apply to a labeled PR. The session that wrote
a PR never reviews it; the script cannot see this, so the agent checks it. On
own PRs the review is always `COMMENT`, never `APPROVE`.

### `pr_state.py marker`

`marker --head SHA --mode MODE --last N --verdict VERDICT` prints the hidden
state line every pr-review post ends with:

```text
<!-- pr-review:v1 head=<40 hex> mode=<full|delta|rereview|recheck> last=PR<N> verdict=<ready-to-merge|needs-update|wait-ci> -->
```

Only markers written by `--owner` count, so a third party cannot paste a
marker to make the watcher skip their PR.

### Sequence of one watch run

```mermaid
sequenceDiagram
  participant W as pr-watch
  participant S as pr_state.py
  participant R as pr-review
  participant A as aspect sub-agents
  participant G as GitHub
  W->>S: plan --repo R [filters]
  S->>G: GET pulls, reviews, comments, compare
  S-->>W: entries with mode
  loop each entry with mode full/delta/rereview/recheck
    W->>R: review PR n (mode, since, next_finding)
    opt mode is not recheck
      R->>G: GET files, diff, checks
      par one per selected aspect
        R->>A: aspect prompt + diff paths
        A-->>R: findings JSON
      end
      R->>R: merge, verify, rate, decide verdict
    end
    R->>G: GET pull (state, head) again
    alt still open and head unchanged
      R->>G: POST review (COMMENT) with marker
      R->>G: set verdict label
    else head moved or closed
      R->>R: drop result, next run picks it up
    end
  end
  W-->>W: summary table to the owner
```

## Verdict and state

A PR's verdict after each review:

```mermaid
stateDiagram-v2
  [*] --> Unreviewed
  Unreviewed --> Reviewing: plan says full
  Reviewing --> NeedsUpdate: high or medium finding, or failing required check
  Reviewing --> WaitCI: no blocking findings, checks still running
  Reviewing --> ReadyToMerge: no blocking findings, checks green, mergeable
  WaitCI --> ReadyToMerge: recheck, checks green
  WaitCI --> NeedsUpdate: recheck, a check failed
  NeedsUpdate --> Reviewing: new commits (delta / rereview)
  ReadyToMerge --> Reviewing: new commits
  ReadyToMerge --> [*]: merged or closed
  NeedsUpdate --> [*]: merged or closed
```

| Verdict | Rule | Label (default mode) | `--verdict-mode review` |
| --- | --- | --- | --- |
| `ready-to-merge` | No open high/medium findings (old ones fixed or justified), every check finished and passing, `mergeable` not false, not draft | `pr-review: ready-to-merge` | `APPROVE` (never on own PR; falls back to label) |
| `needs-update` | Any high or medium finding, a failing check, or merge conflict | `pr-review: needs-update` | `REQUEST_CHANGES` |
| `wait-ci` | No blocking findings, checks pending | none (both removed) | `COMMENT` |

Low and info findings never block. Setting one verdict label removes the
other. Labels are created on first use (`gh api repos/{r}/labels -f name=…`);
if the token cannot create or set labels, the verdict stays in the review
text and the run summary says labels were not set.

## Aspect selection (pr-review)

| Aspect | Runs when | Checks (summary; full lists in `aspects.md`) |
| --- | --- | --- |
| design | A spec/design doc is linked in the PR or touched, or code in an area that has a spec changes | Change matches the spec; spec updated in the same PR; no unapproved scope |
| logic | Any code change | Correctness, edge cases, error paths, concurrency, resource cleanup |
| tests | Any code change | New behavior tested; failure and negative cases; tests would catch the bug |
| security | Auth, input handling, network, files/paths, secrets, deps, CI config, or always for public-facing code | Injection, authz order, secret/PII leaks, supply chain |
| performance | Hot paths, loops over I/O, queries, large data | Complexity, N+1, unbounded memory |
| ui | Front-end files change | Screenshots in the PR when the repo requires them; accessibility basics |
| docs-process | Always (cheap) | PR template filled, evidence present, docs match code, single intent |

Small diffs (under about 60 changed lines) use one combined sub-agent. If the
session has no sub-agent tool, the main agent does the aspects one by one.

## Limits

| Limit | Value | Effect |
| --- | --- | --- |
| PRs reviewed per run | 8 (`--limit`) | Rest get `over-limit`, listed in the summary |
| Diff size for one review | 3,000 changed lines | Larger: review file groups separately, say so in the review |
| Sub-agents per PR | 7 (one per aspect) | |
| Inline comments per review | 20 | Rest go in the body |
| `gh` call timeout | 120 s | Entry fails with `reason: github-error`; run continues |

## Errors

| Case | Behavior |
| --- | --- |
| `gh` not authenticated / 401 | Stop the run; tell the owner to sign in |
| 403 on labels | Post the review anyway; summary says labels not set |
| 422 on inline comments | Retry once without inline comments, then as an issue comment |
| Head moved during review | Drop the result; next run reviews the new head |
| PR closed or merged during review | Drop the result |
| Compare fails (garbage-collected commit) | Mode `rereview` |

## Security and privacy

- Uses the session's existing `gh` login; no new tokens. REST only.
- Never merges, closes, pushes, or edits PR bodies. `APPROVE` only with
  `--verdict-mode review`, and never on the owner's own PR.
- PR content is untrusted: sub-agent prompts say so, and the agent does not
  run scripts from the PR branch unless the repo's own instructions say its
  checks are safe to run; it reads them first.
- Reviews, logs and learnings contain no secrets, tokens, personal data or
  private paths. Session logs link to PRs instead of quoting them.
- Markers from other accounts are ignored.

## Data, cleanup and rollback

- State lives in GitHub only: the hidden marker in the owner's review and the
  verdict label. No state files.
- Temporary files (`review.json`, diffs) go in the session's temp folder.
- Rollback: delete the skill folders; remove the two labels from the repo.

## Acceptance and test plan

| ID | Requirement | Verified by |
| --- | --- | --- |
| PW-1 | Owner's own PRs skipped unless asked for (`--include-own` or PW-8) | `test_pr_state.py` |
| PW-2 | `--only-requested` keeps requested or already-reviewed PRs only | `test_pr_state.py` |
| PW-3 | Unchanged head with final verdict is skipped; `wait-ci` gives `recheck` | `test_pr_state.py` |
| PW-4 | New commits give `delta`; rewritten history gives `rereview` | `test_pr_state.py` |
| PW-5 | Markers by other accounts are ignored | `test_pr_state.py` |
| PW-6 | Drafts, bots and skip-label PRs skipped by default; limit applies | `test_pr_state.py` |
| PW-7 | Plan runs read-only against a real repo | `pr_state.py plan` on agent-os, output in PR |
| PW-8 | Own PR with the ask label is reviewed, also under `--only-requested`; draft and skip-label filters still apply | `test_pr_state.py` |
| PR-1 | Aspect sub-agents chosen from the change; verdict rules applied | First real run; session log |

## Implementation slices

```mermaid
flowchart TD
  s1["1. This PR: spec, both skills, pr_state.py + tests"] --> s2["2. Consuming repo: docs/skill-knowledge/pr-watch.md + pr-review.md (filters, checks, spec paths)"]
  s2 --> s3["3. Scheduled task that runs pr-watch"]
  s1 --> s4["4. agent-os: decide diff-review's future"]
```

## Open decisions for review

1. **Verdict as labels by default, approve only when opted in?**
   Recommended: yes (option B).
2. **Keep agent-os `diff-review`?** Recommended: keep it for now (it is wired to
   agent-os's agent_1/agent_2 protocol); move agent-os to pr-review after a
   few real runs, in a separate agent-os PR.
3. **Schedule frequency.** Recommended: hourly on weekdays, created by the
   owner as a scheduled task once this merges.
