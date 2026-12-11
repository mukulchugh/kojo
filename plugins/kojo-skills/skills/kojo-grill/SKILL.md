---
name: kojo-grill
description: "Interviews the owner in numbered rounds, each question with a recommended answer, until every branch of the design tree is settled; sharpens the glossary and flags hard decisions for the log. Use when, before any spec, an ask is vague, large, risky or has fuzzy or clashing terms, or when the owner says grill me or stress-test this. Do not use for facts you can look up (use kojo-inquiry), for cards whose answers are settled (kojo-spec-freeze), or for logging decisions after merge (kojo-docs-pr)."
---

# Kojo Grill

Station: Desk, Spec, Scribe (glossary upkeep).
Credit: adapted from mattpocock/skills `grilling`, `grill-me`, `grill-with-docs` and `domain-modeling` (MIT, (c) 2026 Matt Pocock). Also adapted from pstack `sharpen` and `reframe` (MIT, (c) 2026 Lauren Tan).

## Contract

- **Inputs:** a card with the verbatim ask; the repo glossary (`CONTEXT.md`) and decision log if they exist.
- **Output:** one card post per round; a final "settled" post listing every decision and its owner answer; glossary edits; candidate decision rows for the spec's decision table (G9).
- **Invariants:** facts are looked up, never asked; decisions are the owner's, never assumed; subagents gather facts only and never write to Linear; no secrets in the glossary, card or log.
- **Terminal states:** `PASS` (frontier empty and the owner confirmed, card handed to Spec) or `needs-mukul` (open questions parked on the card; settled branches keep moving).

## How it runs

1. **Map the design tree.** Each decision branches into the decisions that hang off it.
2. **Ask the whole frontier at once.** The frontier is every question whose prerequisites are settled. Number each one and give your recommended answer.
3. **Look up facts in parallel.** A question that needs code, docs, data or a card goes to a read-only subagent (`kojo-fanout`). Never ask the owner what you can read.
4. **One round, one post.** Wait for answers, recompute the frontier, repeat until it is empty.
5. **Done** when every branch is visited, nothing is silently assumed, and the owner says so.

```
Q1. <short title>: <the question, with options if any>
Recommended: <your answer> because <one-line reason>
```

## Sharpen the language

- A term that clashes with `CONTEXT.md`: say so at once and ask which meaning is right.
- One word doing two jobs: propose two precise words.
- Probe edges with one concrete scenario. Surface any place the code disagrees with the owner.
- Update `CONTEXT.md` the moment a term settles. Glossary only: no implementation notes.
- Thin ask: name what a top professional would add, the raw source they would start from, and what would prove the result right. Experiment-settled choices go to `kojo-inquiry`.
- Several possible problems: list each with the expert term that names it and the sign that tells it apart.

## Hard decisions (D-036)

Mark a decision "for the log" only when all three hold: hard to reverse, surprising without context, a real trade-off. It becomes a decision-table row in the spec; Scribe files the ADR after merge with `kojo-docs-pr`. Never invent the reason: write the owner's words.

## Checks

```bash
grep -cE '^Q[0-9]+\. ' round.md          # questions in the round
grep -cE '^Recommended: .+ because ' round.md   # must equal the count above
```

## Failure modes

- Asking one question per message: rounds take days. Ask the full frontier.
- Asking the owner for a fact in the repo or a dashboard.
- Treating silence as yes and freezing a spec on an assumption.
- Turning the glossary into a design doc.

## Never

Write the spec here. Answer a gate decision for the owner. Let a subagent post. Use another agent's yes as the owner's.
