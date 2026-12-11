---
name: kojo-lessons
description: "Use when the same mistake, correction or instruction shows up twice, after a card is Done or bounced more than once, or when a Kojo skill, rule or prompt change must be proven before it ships. Turns repeats into types, lints, tests and scripts before prose."
---

# Kojo Lessons

Station: Foreman (primary), Recorder (finds the repeats).
Credit: adapted from pstack `correct`, `reflect`, `encode-lessons-in-structure`, `no-prose`, `build-the-lever`, `automate-me` and `eval` by Lauren Tan (MIT, (c) 2026 Lauren Tan). Rewritten for Kojo: proposals only, the owner approves every change to Kojo itself.

Goal: the next agent cannot make the same mistake.

## Steps

1. **Find the repeats.** Read recent cards, bounces, reverts, review findings and the lessons registry. Group mistakes into classes. A class counts once it has happened twice. Cite the cards.
2. **Fix each class at the highest level that works.**
   1. Architecture: one owner per piece of state, one supported way per task, delete the old way an agent would copy.
   2. Types: make the bad state impossible to write.
   3. A lint or CI check whose error names the file, type or function to use instead. If the bad pattern is already common, fail only on new uses.
   4. A test that fails when the behavior breaks and passes when only internals change.
   5. Prose last, only for judgment calls nothing can enforce. Make it prominent and add one example of the failure.
3. **Prove it.** Every change to a station prompt or rule ships with a few decision cases (input, expected decision) that pass before and after the change ([guardrails G5](../../../../guardrails.md)). Show each new check failing on a real past mistake. Run the same command locally and in CI. Exceptions go on the offending line with a reason, an expiry date and the owner's approval.
4. **Keep a rule table** (rule, what enforces it). A rule nothing enforces is a repeat: fix it one level higher. Drop a rule once its mistake cannot happen.
   - **PR comments to rules (guardrails G12):** a review comment seen twice or more becomes a proposed rule or linter. Also propose deleting gates that repeat across stations.
   - **Outcome metrics (guardrails G12):** judge Kojo by the owner's corrections per card, human PR comments per Kojo PR, zero-human-input cards, delivery time and defect rate, not PR volume.
   - **Quality grades and readiness (guardrails G12):** regrade `quality.md` A to D per domain weekly; score each repo's agent readiness monthly (style, build, tests, docs, dev env, observability, security, task discovery). Drops become proposals.
5. **Prune prose.** For always-on instruction files: delete claims that restate code or types, convert enforceable ones, keep only what checks cannot catch. To justify what is left, compare the change against an unmodified control on the same tasks, blinded, graded by a model from another vendor. A rule or skill that does not beat the control is deleted.
6. **Propose, do not apply.** Post the findings as a lessons card for the registry: problem, evidence, proposed change, level, who approves. Changes to Kojo's own skills, rules, hooks and prompts need the owner's yes. Never edit an installed plugin in place: edit the source repo copy via a PR to staging.

## Also

- Build the lever: for any non-trivial recurring job, propose a small rerunnable script or skill instead of hand work.
- If a repo has no scripted way to drive the app the way a user does, open a proposal card for a `verify-<app>` skill so Witness can prove criteria.

## Never

Add prose where a check can do the job. Edit Kojo config, hooks or rules without the owner's yes. Weaken a check to make it pass. Create routines or install anything.
