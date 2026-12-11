---
name: kojo-principles
description: "Holds Kojo's shared engineering principles, each with a one-line test, plus a TypeScript checklist in references/. Use when Maker designs or reshapes code, when Critic needs a principle to cite for a finding, or when Spec chooses between designs. Do not use as the review procedure (use kojo-review), to widen a card's scope, or to override a frozen spec or a documented repo standard."
---

# Kojo Principles

Station: Maker, Critic, Spec (shared reference). Foreman and Sentinel use it when judging patterns.
Credit: condensed from the 22 `principle-*` skills in pstack by Lauren Tan, https://github.com/cursor/plugins/tree/main/pstack (MIT, (c) 2026 Lauren Tan). Merged into one table, rewritten for Kojo, two principles ADAPTED to Kojo's gates. TypeScript: [references/typescript.md](references/typescript.md).

## Contract

- **Inputs:** a design choice, a diff, or a finding that needs a reason.
- **Output:** the principle named in plain words in the card post or finding, with its test applied (pass or fail).
- **Invariants:** the frozen spec and documented repo standards outrank this table; reuse before new (G6); a principle never widens scope or skips a Kojo gate; Critic cites one only when the diff breaks it and nothing more specific does.
- **Terminal states:** `PASS` (the decision or finding cites a principle whose test was applied) or `needs-mukul` when two principles conflict on a one-way door.

## Shape the change

| Principle | Test or rule |
|---|---|
| Primitives first (G6) | Searched before building? Reuse or extend the existing module; a new one needs a one-line reason. |
| Laziness | Smallest change that solves it. One source of truth for repeated decisions. |
| Subtract before you add | Dead code, redundant validators and stub references go first. |
| Foundational thinking | Data shape before logic. Isolate state another actor can change. Scaffold (tests, CI, shared types) first. |
| Model the domain | A state machine, typed model or reducer beats a growing if-chain or two booleans that must stay in sync. |
| Redesign from first principles | A new requirement is designed in as if it had always been there, through types, docs and examples. |
| Minimize reader load | Can a new reader say where X comes from and what changes it in 30 seconds? Inline one-caller wrappers. |
| Experience first | When convenience fights the user's experience, pick the experience. |
| Exhaust the design space | No precedent: 2 or 3 throwaway prototypes via `kojo-inquiry`. |

## Keep it safe

| Principle | Test or rule |
|---|---|
| Boundary discipline | Parse where data enters; trust types inside; logic in pure functions. |
| Type system discipline | Illegal states unrepresentable. Brand primitives with different meanings. Derive types from the owning schema. |
| Idempotent operations | What if it runs twice, or crashed at every point? Write to a temp path and rename. |
| Separate before serializing | Each worker gets its own file, key or branch (matches branch leases). |
| Migrate callers, then delete | ADAPTED: if the wave exceeds one slice or needs an owner-run migration, use expand, migrate, contract (`kojo-card-split`). |
| Outcome-oriented execution | ADAPTED: intermediate breakage only on an owner-approved integration branch. Every PR into staging stays green. |

## Prove it

| Principle | Test or rule |
|---|---|
| Prove it works | Check the real artifact. "It compiles" is not proof. A failing check: suspect the observation first. |
| Fix root causes | Ask why until the answer is a wrong decision in code. Fix the pattern, not the instance. |
| Attack the premise | Two fixes on one assumption failed: test the assumption before a third. |
| Sequence verifiable units | Small units, each green. Failing test first. |
| Test behavior | Break behavior: test fails. Change internals: test passes. |
| Explain the number | Name the limiter, keep run count and spread (`kojo-witness-proof`). |

## Work with others

| Principle | Test or rule |
|---|---|
| Guard the context window | Bulk output goes to subagents (`kojo-fanout`); the main thread keeps summaries. |
| Never block on the owner | ADAPTED: proceed on reversible work inside the card's gates. Never past a gate: merge, migration, plan gate, security finding, outbound message, install. |
| Build the lever | Non-trivial work gets a rerunnable script or check a reviewer can rerun. |
| Encode lessons in structure | Same instruction twice: make it a lint, type or test (`kojo-lessons`). |

## Checks

```bash
python3 "$KOJO_PLUGIN_ROOT/scripts/kojo-check.py" slice-size   # Laziness and slice cap: 0 under 1,000 lines
```

## Failure modes

- Citing a principle without applying its test.
- Using "redesign from first principles" to rewrite outside allowed paths.
- Treating "never block on the owner" as license to pass a gate.

## Never

Cite a principle you did not read. Use one to skip a Kojo rule.
