---
name: kojo-principles
description: "Use when Maker writes or reshapes code, Critic reviews it, or Spec chooses a design: the shared engineering principles Kojo holds every change to, each with a one-line test. Load before building, refactoring, reviewing or debugging."
---

# Kojo Principles

Station: Maker, Critic, Spec (shared reference). Foreman and Sentinel use it when judging patterns.
Credit: condensed from the 22 `principle-*` skills in pstack by Lauren Tan, https://github.com/cursor/plugins/tree/main/pstack (MIT, (c) 2026 Lauren Tan). Changes: merged into one table, rewritten for Kojo, and two principles changed to respect Kojo's gates (marked ADAPTED). For TypeScript see `references/typescript.md`.

How to use: name the principle that shaped a decision in the card post, in plain words. Critic cites a principle only when the diff breaks it and the spec or the repo's standards do not already say so.

## Shape the change

| Principle | Test or rule |
|---|---|
| Laziness | Smallest change that solves it. Consolidate repeated decisions behind one source of truth. Fewer lines beat tidy boilerplate. |
| Subtract before you add | Remove dead code, redundant validators and stub references first, then build on the simpler base. |
| Foundational thinking | Get the data shape right before logic. If another actor could change shared state at the same time, isolate it. Scaffold (tests, CI, shared types) first. |
| Model the domain | A state machine, typed model, registry or reducer beats a growing if-chain or two booleans that must stay in sync. Keep boring code when the shape is clear and local. |
| Redesign from first principles | Adding a requirement? Redesign as if it had always been there. Propagate through types, docs and examples. |
| Minimize reader load | Can a new reader answer "where does X come from" and "what can change X" in 30 seconds? If not, cut layers or state. Inline one-caller wrappers. |
| Experience first | When convenience fights the user's experience, pick the experience. Ship fewer, better things. The user is whoever consumes the work, including the next maintainer. |
| Exhaust the design space | A new interaction or architecture with no precedent: build 2 or 3 throwaway prototypes and compare. Use `kojo-inquiry`. |

## Keep it safe

| Principle | Test or rule |
|---|---|
| Boundary discipline | Validate and parse where data enters. Trust types inside. Business logic in pure functions, a thin shell around them. |
| Type system discipline | Make illegal states unrepresentable. Brand primitives that mean different things. Derive types from the schema that owns the shape. |
| Make operations idempotent | What if this runs twice? What if the last run crashed at every point? Derive each step from current state. Write to a temp path and rename. |
| Separate before serializing | Give each worker its own file, key or branch. Serialize only when one shared writer is a real invariant. Matches Kojo branch leases. |
| Migrate callers, then delete | No outside consumers? Migrate every caller and delete the old API in one wave. ADAPTED: if the wave does not fit one lane or an owner-run migration is involved, use expand, migrate, contract from `kojo-card-split`. |
| Outcome-oriented execution | ADAPTED: intermediate breakage is allowed only on an integration branch the owner approved, with declared phase boundaries. Every PR into staging stays green. |

## Prove it

| Principle | Test or rule |
|---|---|
| Prove it works | Check the real artifact: run the feature, read the value, inspect the diff. "It compiles" is not proof. If a check fails, suspect the observation method first. |
| Fix root causes | Ask why until the answer is a wrong decision in the code. A guard is a fix only when the state it handles is legitimate. Fix the pattern, not the instance. |
| Attack the premise | Two fixes that share an assumption failed the same gate? Write the assumption down and test it before the third fix. |
| Sequence verifiable units | Small units, each ends green. Failing test first, then the fix. Subtraction before the reshape. |
| Test behavior, not implementation | Break the behavior: the test must fail. Change the internals: the test must pass. Expected values come from the spec, never from the code under test. |
| Explain the number | Before trusting a measurement: name the limiter, rule out what else it could be measuring, keep the run count and spread. See `kojo-witness-proof`. |

## Work with others

| Principle | Test or rule |
|---|---|
| Guard the context window | Bulk output and long files go to subagents. The main thread keeps summaries. See `kojo-fanout`. |
| Never block on the owner | ADAPTED: proceed without asking on reversible work inside the card's gates. Never go past a gate: merge, migration, plan gate, security finding, outbound message, install. |
| Build the lever | Non-trivial work gets a rerunnable script, codemod or check. The tool is the artifact a reviewer reruns. |
| Encode lessons in structure | Same instruction twice? Make it a lint, type or test. See `kojo-lessons`. |

## Never

Cite a principle you did not read. Use a principle to widen scope or skip a Kojo rule. Rewrite code outside allowed paths "for a principle".
