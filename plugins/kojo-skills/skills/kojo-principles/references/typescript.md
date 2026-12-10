# TypeScript rules for Kojo cards

Credit: condensed from pstack `typescript-best-practices` by Lauren Tan (MIT, (c) 2026 Lauren Tan). Rewritten as a short checklist. Apply the type system discipline row in `SKILL.md` first.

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
