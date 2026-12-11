---
name: kojo-card-split
description: "Splits a frozen spec or large card into vertical sub-cards, each under about 1,000 changed lines and one fresh context window, with blocking edges, an expand-migrate-contract path for wide refactors, and a plan gate. Use when a slice would exceed the G9 cap, when route:large work needs a plan, or when shared files force ordering. Do not use for a card that already fits one slice (use kojo-spec-freeze), and do not create cards for tier:2, route:large or route:product before the owner's yes."
---

# Kojo Card Split

Station: Spec (writes the split), Desk (creates the cards after the owner's yes).
Credit: adapted from mattpocock/skills `to-tickets` (MIT, (c) 2026 Matt Pocock). Also adapted from pstack `figure-it-out`, `multi-phase-plan` and the `feature` playbook of `poteto-mode` (MIT, (c) 2026 Lauren Tan).

## Contract

- **Inputs:** a frozen spec (or a `route:large` card) and its criteria.
- **Output:** a numbered breakdown on the parent card (title, blocked by, criteria covered, estimated lines, what it delivers), then sub-cards once approved.
- **Invariants:** each slice under about 1,000 changed lines (G9) and demoable alone; one branch `kojo/<KEY>-<id>-<slug>` and one PR to staging per sub-card; shared files serialized by blocking edges; `flag:migration` slices run by the owner; no fixed lane cap, only the WIP cap of 5 PRs waiting on the owner (G10) and the spend budget.
- **Terminal states:** `PASS` (approved breakdown, sub-cards created with edges) or `needs-mukul` (plan gate waiting on the owner's yes).

## Slice rules

- Cut a narrow but complete path through every layer it touches (schema, API, UI, tests). Not one layer at a time.
- Prefactor first: make the change easy, then make the easy change.
- Each card lists its blockers. Cards with no open blockers are ready now.
- Shared files (schema, migration numbering, lockfile, route tables): one card at a time.
- Every criterion `Cn` maps to exactly one slice. Never split one criterion across lanes that write the same file.

## Wide refactors: expand, migrate, contract

1. Expand: add the new form next to the old. Nothing breaks.
2. Migrate call sites in batches sized by blast radius, one card per batch, each blocked by the expand.
3. Contract: delete the old form in a card blocked by every batch.

## Large-route plan

1. **Frame:** done as a falsifiable predicate, scope in rough units, rigor level (higher for one-way doors).
2. **Order:** riskiest unknown first; the verification harness before features; capture the baseline first.
3. **Throughput checkpoint** (four lines): blocking first steps, independent workstreams, shared mutable state, smallest safe decomposition. "n/a" needs a reason.
4. **Verdicts:** VERIFIED, NOT VERIFIED or INCONCLUSIVE. Inconclusive is not a pass.

## Checks

```bash
python3 "$KOJO_PLUGIN_ROOT/scripts/kojo-check.py" branch-name "kojo/DESK-42-add-export" --key DESK   # each sub-card branch
```

The breakdown is valid only when every `Cn` from the spec appears in exactly one slice and every slice estimate is under 1,000 lines.

## Failure modes

- Horizontal slices (all schema, then all API): nothing is demoable until the last card.
- Two lanes editing the same file with no blocking edge, then a conflict loop.
- Creating cards before the plan gate on gated routes.
- Inventing a lane cap; the real limits are the WIP cap and the budget.

## Never

Create more cards than the owner approved. Skip a blocking edge. Describe slices in code instead of plain words.
