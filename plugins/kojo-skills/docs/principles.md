# Kojo engineering principles

Folded from the former principles skill in v2.0.0 (D-037). The always-on summary is the Engineering section of `rules/KOJO-RULES.md`; this page is the full table, read on demand by Maker, Critic and Spec.
Credit: condensed from the 22 `principle-*` skills in pstack by Lauren Tan, https://github.com/cursor/plugins/tree/main/pstack (MIT, (c) 2026 Lauren Tan). Two principles ADAPTED to Kojo's gates.

The frozen spec and documented repo standards outrank this table. A principle never widens scope or skips a Kojo gate. Critic cites one only when the diff breaks it and nothing more specific does, and applies its test.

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
| Outcome-oriented execution | ADAPTED: intermediate breakage only on an owner-approved integration branch. Every PR into the base branch stays green. |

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

## TypeScript checklist

Credit: condensed from pstack `typescript-best-practices` by Lauren Tan (MIT, (c) 2026 Lauren Tan). Rewritten as a short checklist. Apply the type system discipline row above first.

| Rule | Check |
|---|---|
| Discriminated unions | Variants carry a `kind` literal. No bags of optional fields. |
| Brand primitives | Same primitive, different meaning: give each its own branded type. A brand comes from a verifying guard, never from `as`. |
| Build it so the bad value cannot exist | `[T, ...T[]]` for non-empty. Start plus duration for a range. Not a runtime guard. |
| `unknown`, not `any` | External data is `unknown` until parsed. |
| Schemas before hand-written guards | Use the repo's runtime schema library and infer the type from it. |
| No `as` casts | Cast only after validation. Prefer `satisfies`. |
| Narrowing order | Discriminant switch, then `in`, then `typeof` or `instanceof`, then a user guard, then `as`. |
| Guards tell the truth | A guard that lies is worse than a cast. Name them `isX` or `hasX`. |
| Exhaustive switches | `const _exhaustive: never = x;` in default arms. |
| Derive, do not redeclare | `Pick`, `Omit`, `Parameters`, `ReturnType`, `Awaited`, `typeof` before a new interface. |
| Object arguments | Objects over positional arguments. Skip on hot paths. |
| Real tests | Run real code where you can. Mock only what cannot run locally. |
| Structured logs | A logger with context. No `console.log` in shipped code. |
