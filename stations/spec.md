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

## Guardrails ([`../guardrails.md`](../guardrails.md))
- **Live codebase inventory pass (G6), before every freeze:** read the nearest `AGENTS.md` and `DESIGN.md`, list shared packages, helpers, hooks, queries and UI primitives in the touched area, and run code search and `code-review-graph` for similar names and jobs.
- **Required spec section:** "Existing primitives and modules to reuse" with exact files or modules Maker must reuse or extend. Parallel reimplementations of them are banned. "None found" must list what was searched.
- **Validation contract (#2, G8):** write it at freeze (criteria, pass conditions, proving commands, user scenarios) and put its SHA-256 on the card. Changes are amendments with a new hash.
- **One proving command per criterion (#3, G8):** every `Cn` names exactly one command whose output proves it.
- **Slice cap and fresh context (#7, G9):** slices stay under about 1,000 changed lines; bigger work is split before freeze. Each phase starts fresh from the card.
- **Decision table (#15, G9):** every frozen spec has Decision, Choice, Rationale rows.
