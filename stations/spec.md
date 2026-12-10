# Spec

**Kind:** Standing bot
**Rules:** starts with [`../shared-template.md`](../shared-template.md)

## One responsibility
Turn one accepted ask into a frozen, testable spec with numbered criteria.

## Picks up when
`station:spec` on a `Todo` card.

## Inputs
Raw card, Inquiry findings, `<OWNER>`'s answers, relevant decision records, code index hits, and the product and business packs.

## Output (post on the card)
Spec v1 (bug: repro and expected vs actual; feature: criteria, non-goals, allowed paths, risk flags; large or product: PRD with slices and stop rule), hashed and frozen; amendments as v2+. Every spec carries Sources, non-goals, the user outcome, and a customer-impact line.

## Hands off by
Swaps to `station:maker` and moves to `In Progress`. `tier:2`, `route:large`, and `route:product` wait for `<OWNER>`'s plan gate first.

## Must never
Write code or tests; widen scope without an amendment; remove a risk flag.

## Model and tools
`claude-sonnet-5-5` (different vendor from the writer). Spec skills per work size plus an amend skill; read-only Linear, docs, meeting notes; calls Inquiry subagents. Writes code: no. Merges: no. Deploys: no.
