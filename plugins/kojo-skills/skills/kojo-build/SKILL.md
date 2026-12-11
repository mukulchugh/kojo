---
name: kojo-build
description: "Use when Maker holds a frozen spec (station:maker) and must build it: take the branch lease, branch from the latest origin/staging, work test-first at the spec's seams, open a PR to staging, and resolve rebase or merge conflicts by intent."
---

# Kojo Build

Station: Maker.
Credit: adapted from mattpocock/skills `implement`, `tdd` and `resolving-merge-conflicts` (MIT, (c) 2026 Matt Pocock). Merged and rewritten for the Kojo belt. Also adapted from pstack `architect`, `tdd`, and the `feature`, `refactoring` and `opening-a-pr` playbooks plus `worker.md` of `poteto-mode` (MIT, (c) 2026 Lauren Tan).

Goal: the smallest change that satisfies every criterion, on its own PR branch, ready for Critic.

## 1. Take the lease

- `git fetch origin`, then branch from the latest `origin/staging`: `kojo/KOJO-<id>-<slug>` (lowercase slug, under 40 chars; lanes use the sub-issue id).
- Post on the card, in a sentence: branch, base SHA, runner id, model and vendor. That post is the lease. One runner per branch. It expires after 2 hours unless renewed by a progress post.
- Read the frozen spec, allowed paths and the glossary. Search for existing primitives before writing one.
- **Primitives first (guardrails G6):** reuse or extend everything in the spec's "Existing primitives and modules to reuse" list. Before adding any helper, component, query or pattern, run a quick live search. No parallel reimplementations. Each net-new primitive gets a one-line reason in the PR body: why nothing existing fit.

## Before you write

- Load `kojo-principles`. Name the data shape first. If the change crosses a function boundary, sketch the types and signatures before code, as in `kojo-spec-freeze`.
- **Refactor cards:** pin the behavior first with a characterization test, snapshot or equivalence check (type check and lint are not a pin). Then subtract (dead code, one-caller wrappers), reshape in small steps that keep the pin green, and migrate every caller in the same wave. Keep the change only if it lowers reader load. Behavior must not change. A found bug or missing feature becomes its own card.
- **Bug cards:** the failing check lands before the fix in the commit history. If a cheap local test exists, write it first and watch it fail for the right reason. If not, use the closest executable check and say so. Prefer no new test over a bad one (mostly mocks, current-implementation details, timing).
- **Subagents:** use `kojo-fanout`. Fresh subagent for each new round, with the original brief, later directives and the prior report. Point at files, do not paste context. You own every subagent's diff: read it and write your own summary.
- Work to the bar in the card. Add no gate above it. With no bar stated, the change must be no worse than staging and pass its own tests.

## 2. Build test-first, in vertical slices

- A good test checks behavior through a public seam, not internals. It reads like a spec line and survives refactors.
- Use only the seams the spec names. If the spec has none, stop and bounce to Spec. Do not invent a seam.
- Red before green. One test, one minimal change, repeat. Never write all tests first.
- Avoid tautological tests: expected values come from the spec or a worked example, not from recomputing the code.
- Run typecheck and single test files often. Run the full suite once at the end.
- Refactor after green, not inside the loop.
- Stay inside allowed paths. Need more? Ask Spec for an amendment.
- **Slice cap (guardrails G9):** if the slice grows past about 1,000 changed lines, stop and ask Spec for a split. Start each slice with fresh context from the card.

## PR body

Use the 40-line format in `kojo-writing`: Why, What changed, Scope, Tradeoffs, Blast Radius, Verification, plus card and tip SHA. Open the PR ready for review, not as a draft, with base `staging`.

- **Proving output (guardrails G8):** paste the real output of each criterion's proving command. No output means not done.
- **Before/After table (guardrails G8):** Criterion, Before (failing test or error captured while reproducing), After (passing result on the head SHA), Proof (run link, screenshot or demo for UI).
- **Agent-authored (guardrails G11):** add the `agent-authored` label and a "Written by Kojo (Maker)" footer.

## 3. Open the PR

- Base is `staging`. Never main. Never auto-merge. Do not enable auto-merge.
- Post on the card: PR link, base SHA, tip SHA, tests run and results, what was not tested, blast radius, the primitive search you ran, a changeset line. Then swap `station:maker` to `station:critic`.
- Migrations: write and test on the PR's preview or branch database only (apply, rollback, re-apply). Never run one on staging or prod. The owner does.

## 3b. Shepherd the PR (guardrails G2, G3)

- Run a watcher bound to the head SHA. Poll checks and reviews about every 10s. Dedupe checks by name, latest wins.
- Exit codes: 0 green (hand off, never merge); 2 review feedback; 3 checks failed or none after 120s; 4 head SHA changed (restart every gate); 5 merge conflict (step 4).
- Act on a failure only when its signature (check, commit, status, log tail) changed.
- Caps per PR: 3 review-fix rounds, 3 `[ci-fix]` commits. At a cap, stop and post a plain "needs the owner" note with what failed and the links.

## 4. Conflicts and rebases

- See the state first. For each conflict find the primary source of both sides (commit messages, PRs, cards) and resolve by intent. Keep both intents when possible. If they clash, take the side that matches the card's goal and note the trade-off. Do not invent behavior.
- Run typecheck, tests and format. Finish the rebase. Push your own branch with `--force-with-lease` only (it is yours by lease).
- A new SHA reruns every gate. Say so on the card.
- If the intent is unclear, stop and post BLOCKED with the question. Do not guess.

## Never

Merge, deploy or tag. Touch protected tests or CI. See holdout scenarios. Edit outside allowed paths. Read raw customer text. Install anything without the owner's yes. Write to Linear from a subagent. Put secrets in code or logs.
