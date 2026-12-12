# Worked example: build the breadcrumbs flash fix

> **A/B:** loaded on demand, never inline (#35 supersedes #13). Recorder compares runs with and without this file on the skill's eval before keeping it.
> **Status:** illustrative. A typical Next.js monorepo (`apps/web`, `packages/ui`) whose folder `AGENTS.md` lists known gaps; names and numbers are examples.


1. **Lease:** `git fetch origin && git switch -c kojo/APP-41-breadcrumb-labels origin/staging`, card post with base SHA and runner.
2. **Versions (#11):** the fix touches Zustand state; read the installed version from `bun.lock` and that version's `persist` and selector docs before writing a selector.
3. **Red:** C1 test navigates customer A to B to A and asserts no `Skeleton` on the return. It fails on the base SHA (labels deleted on unmount). Commit `test: pin breadcrumb label loss (C1)`.
4. **Green:** keep labels keyed by route id; remove the delete-on-unmount effect. C1, C2, C3 pass.
5. **Gates:** `kojo-check.py fresh` 0, `slice-size` 96 lines, `ratchet` 0, `scope --spec spec.md` 0.
6. **Pre-PR judge (#29):** fresh-context judge maps `breadcrumbs.tsx` to C1, `breadcrumb-labels.ts` to C1 and C3, the test to C1 to C3. No drift.
7. **PR** to `staging` with the Before/After table:

| Criterion | Before | After | Proof |
|---|---|---|---|
| C1 | `expected no skeleton, found 1` | `1 pass` | CI run link |

8. **Shepherd:** `watch --pr <n>` exit 0 on the head SHA, swap to `station:critic`.

**What did not run:** no manual check on mobile; Witness owns it. No Safari run locally.
