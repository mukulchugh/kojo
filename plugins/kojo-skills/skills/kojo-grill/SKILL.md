---
name: kojo-grill
description: "Use when a Kojo ask is vague, large, risky or full of fuzzy terms, before any spec is written. Also use when the owner says grill me, stress-test this, or when one word means two things. Interviews in rounds, sharpens the glossary, records hard decisions."
---

# Kojo Grill

Station: Desk, Spec, Scribe (glossary and decision upkeep).
Credit: adapted from mattpocock/skills `grilling`, `grill-me`, `grill-with-docs` and `domain-modeling` (MIT, (c) 2026 Matt Pocock). Merged into one skill and rewritten for Kojo. Also adapted from pstack `sharpen` and `reframe` (MIT, (c) 2026 Lauren Tan).

Goal: reach a shared understanding with the owner before Spec freezes anything. Nothing is acted on until the owner confirms it.

## How it runs

1. **Map the design tree.** Every decision branches into the decisions that hang off it.
2. **Work in rounds.** The frontier is every question whose prerequisites are settled. Ask the whole frontier at once. Number each question and give your recommended answer.
3. **Facts are yours, decisions are the owner's.** If a question needs a fact (code, docs, data, a Linear card), send a read-only subagent to find it. Never ask the owner for something you can look up. Ask the rest of the frontier while it runs.
4. **One round, one post.** Post the round on the KOJO card in plain words. Wait for answers. Recompute the frontier. Repeat until it is empty.
5. **Done** when every branch is visited and nothing is silently assumed. The owner says so. Then hand to Spec.

Round format:

```
Q1. <short title>: <the question, with options if any>
Recommended: <your answer and the one-line reason>
```

## Sharpen the language

- If a term clashes with the glossary (`CONTEXT.md`), say so at once and ask which meaning is right.
- If one word does two jobs, propose two precise words.
- Stress-test with a concrete scenario that probes an edge.
- If the code disagrees with what the owner said, surface it.
- Update `CONTEXT.md` the moment a term is settled. It is a glossary only: no implementation notes, no specs.

## Record hard decisions

Offer a decision entry (the repo's decision log or `docs/adr/`) only when all three hold: hard to reverse, surprising without context, a real trade-off. Otherwise skip it.

## Kojo limits

- Subagents (up to about 4) gather facts only. They never write to Linear. Only the station's main loop posts, through the relay.
- One decision at a time to the owner when it is a gate. Options, evidence, recommended answer.
- If the owner is away, do not guess: park the open questions on the card as `needs-owner` and keep working on the settled branches.
- No secrets in the glossary, the card or the log. No em dashes. Short replies.

## Make it deeper, not bigger

When an ask is thin, before rewriting it say: what a top professional would do that the ask does not mention, the rawest source material they would start from, the methods and tools they would use, and what other than you or the owner would show the result is right. Rewrite the ask to request exactly that. Prototype any choice an experiment can settle (use `kojo-inquiry`) and leave product and preference choices to the owner.

## Name the problem

If the owner's description could mean two or three different problems, list them, each with the one term that names it and the sign that tells it apart. Teach the expert word for the likely one in a plain sentence, with one real source, then restate the ask with it. Drop any term or link you cannot confirm.
