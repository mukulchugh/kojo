# Kojo Grill: procedure

Loaded on demand from `SKILL.md` (v2.0.0 keeps `SKILL.md` under 80 lines, #23). The contract, checks and stop rules in `SKILL.md` win over this page.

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
