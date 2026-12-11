---
name: kojo-lessons
description: "Turns a repeated mistake, correction or review comment (seen twice or more) into a proposed type, lint, test or script, eval-gated with decision cases, and runs the weekly outcome audit (owner corrections per card, human PR comments, quality grades, agent readiness). Use when a mistake class repeats, a card bounced twice, or a Kojo skill, rule or prompt change must be proven before it ships. Do not use for a one-off bug (use kojo-diagnose), for codebase shape (kojo-architecture-sweep), or to apply any change to Kojo itself without the owner's yes."
---

# Kojo Lessons

Station: Foreman (primary), Recorder (finds the repeats and runs the weekly audit).
Credit: adapted from pstack `correct`, `reflect`, `encode-lessons-in-structure`, `no-prose`, `build-the-lever`, `automate-me` and `eval` by Lauren Tan (MIT, (c) 2026 Lauren Tan). Proposals only: the owner approves every change to Kojo.

## Contract

- **Inputs:** recent cards, bounces, reverts, review comments, run logs and the lessons registry.
- **Output:** a lessons card per class: problem, cited cards (at least 2), proposed fix and its level, decision cases, who approves; plus the weekly outcome report.
- **Invariants:** a class counts only after it happened twice (G5); fix at the highest level that works, prose last; every prompt or rule change ships with decision cases in `golden/` that pass before and after (G5); outcome metrics, never PR volume (G12); proposals only; never edit an installed plugin in place.
- **Terminal states:** `PASS` (proposal posted with failing-then-passing proof) or a `needs-mukul` note (the change waits on the owner's yes, as every Kojo change does).

## Steps

1. **Find repeats.** Group mistakes into classes. Cite the cards.
2. **Pick the level:** architecture (one owner per state, one way per task) > types > a lint or CI check whose error names what to use instead (fail only new uses if the pattern is common) > a behavior test > prose with one failure example.
3. **Prove it.** Show the new check failing on a real past mistake and passing on the fix. Same command locally and in CI.
4. **Keep the rule table** (rule, what enforces it). A rule nothing enforces is a repeat.
5. **Weekly audit (G12):** owner corrections per card, human PR comments per Kojo PR, zero-human-input cards, delivery time, defect rate; regrade `quality.md` A to D per domain; monthly agent-readiness score (style, build, tests, docs, dev env, observability, security, task discovery). Drops become proposals. A review comment seen twice becomes a proposed rule; gates that repeat across stations get a deletion proposal.
6. **Prune prose.** Delete always-on text that restates code; keep a rule or skill only if it beats an unmodified control on the same tasks, graded blind by another vendor.
7. **Propose, do not apply.** Kojo's own skills, rules, hooks and prompts change through a PR to the Kojo repo that the owner merges.

## Checks

```bash
python3 scripts/validate.py && python3 scripts/lint_skills.py   # Kojo repo: a skill change must keep 100% pass
<new check> <fixture of the past mistake>; echo "exit=$?"        # must fail (nonzero)
<new check> <fixed version>; echo "exit=$?"                      # must pass (0)
```

## Failure modes

- Writing one more paragraph of prose for a mistake a lint could catch.
- Acting on a single occurrence.
- Weakening a check to make it pass.
- Judging Kojo by PR count.

## Never

Edit Kojo config, hooks, rules or skills without the owner's yes. Create routines or install anything.
