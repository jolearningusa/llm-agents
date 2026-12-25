# pr-review learnings

Last self-learning pass: none · Logs reviewed through: none
Unreviewed logs: 0

## Stats

| Period | PRs reviewed | Findings | Useful | False positives | Missed |
| --- | --- | --- | --- | --- | --- |
| 2026-12 | 0 | 0 | 0 | 0 | 0 |

## Calibration rules (fewer false positives)

Seed rules carried over from agent-os `diff-review`; confirmed or removed in
the first self-learning pass.

1. A repo's deliberate compact style (one-line ifs, short names) is not a
   readability finding. (agent-os diff-review learnings, rule 1)
2. A repo's agreed status wording in docs ("Draft, pending review") is not an
   incomplete-doc finding. (agent-os diff-review learnings, rule 2)

## Often missed (add to aspect prompts)

1. A pipe or compound command swallows the exit code of the command that
   matters. (agent-os diff-review, E8, E34)
2. Path ownership compared before both sides are normalized. (E10)
3. Renumbered lists end up with duplicate numbers. (E11, E15)

## Changelog

- 2026-12-20: initial version, generalized from agent-os `diff-review`.
- 2026-12-24: the owner's own PRs are reviewed when asked (label
  `pr-review: requested` or in words), never by the session that wrote them.
