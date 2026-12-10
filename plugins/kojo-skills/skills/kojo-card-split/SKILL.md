---
name: kojo-card-split
description: "Use when a frozen spec is too big for one Maker lane or one fresh context window and must be split into KOJO sub-cards with blocking edges, so many Maker lanes can run in parallel."
---

# Kojo Card Split

Station: Spec (writes the split), Desk (creates the cards after the owner's yes).
Credit: adapted from mattpocock/skills `to-tickets` (MIT, (c) 2026 Matt Pocock). Tickets became Linear KOJO sub-issues. The interactive quiz became a plan gate. Also adapted from pstack `figure-it-out`, `multi-phase-plan` and the `feature` playbook of `poteto-mode` (MIT, (c) 2026 Lauren Tan).

Goal: tracer-bullet slices that each ship alone, so Maker can run as many lanes as there are ready cards.

## Slice rules

- Each slice cuts a narrow but complete path through every layer it touches (schema, API, UI, tests). Not one layer at a time.
- Each slice is demoable or verifiable on its own and fits one fresh context window.
- Prefactor first: make the change easy, then make the easy change.
- Each slice gets its own sub-issue, its own branch `kojo/KOJO-<id>-<slug>` (the sub-issue id) and its own PR to staging.

## Blocking edges

- Each card lists the cards that block it. No blockers means ready now.
- Cards with no open blockers are ready. Their count sets how many Maker lanes can start. There is no fixed lane cap, only the spend budget.
- Shared files (schema, migration numbering, lockfile, route tables): one card at a time. Add a blocking edge so later cards wait.
- Mark any slice that needs a migration with `flag:migration`. The owner runs it.

## Wide refactors

One mechanical change that fans across the codebase (rename a column, retype a shared symbol) does not fit a vertical slice. Use expand, migrate, contract:
1. Expand: add the new form next to the old. Nothing breaks.
2. Migrate call sites in batches sized by blast radius, one card per batch, each blocked by the expand.
3. Contract: delete the old form in a card blocked by every batch.

## Plan gate

Post the breakdown on the parent card as a numbered list: title, blocked by, what it delivers. For `tier:2`, `route:large` and `route:product` wait for the owner's yes before creating cards. Smaller work may proceed.

## Large-route plan (route:large, or work a person reviews after stepping away)

1. **Frame:** the definition of done as a falsifiable predicate, the scope in rough units, and the rigor level (higher for one-way doors and wide blast radius). Rigor means gates and artifacts, not "try harder".
2. **Order:** riskiest unknown first. Scaffold and the verification harness come before features. Capture the baseline from the pre-change state so the check reads "old value vs new value".
3. **Throughput checkpoint,** four lines on the parent card: blocking first steps, independent workstreams, shared mutable state (split it, serialize only for real invariants), and the smallest safe decomposition. A dimension that does not apply says "n/a" and why.
4. **Per card:** one change, its own evidence. Boxes for what it depends on, the paths it edits, the result you see, and its verification (unit, live and, for flag:perf, the metric with its trunk baseline).
5. **Verdicts:** VERIFIED, NOT VERIFIED or INCONCLUSIVE. Inconclusive is not a pass. Do not hide a negative result.
6. Code-coupled work (one feature, one migration) goes to one owner who fans out after the blocking phase.

## Never

Create more cards than the owner approved. Split one criterion across lanes that write the same file. Skip the blocking edge. Post in code: say in plain words what each slice delivers.
