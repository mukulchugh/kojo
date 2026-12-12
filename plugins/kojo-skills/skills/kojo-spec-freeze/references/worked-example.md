# Worked example: freeze the breadcrumbs flash fix

> **A/B:** loaded on demand, never inline (#35 supersedes #13). Recorder compares runs with and without this file on the skill's eval before keeping it.
> **Status:** illustrative. A typical Next.js monorepo (`apps/web`, `packages/ui`) whose folder `AGENTS.md` lists known gaps; names and numbers are examples.


**Card (verbatim ask):** "breadcrumbs flash a spinner on every navigation, fix it"

**Live inventory (G6):** read `apps/web/components/AGENTS.md` (known gap: labels in `lib/stores/breadcrumb-labels.ts` are removed on unmount; fix by keeping labels by key or seeding from the query cache), `breadcrumbs.tsx`, the query cache helpers in `lib/query-cache/`. Search terms: `breadcrumb-labels`, `setBreadcrumbLabel`, `useQueryClient`.

**Seam:** the breadcrumb label store (one module, one owner of label state).

<!-- contract:begin -->
| Cn | Pass condition | Proving command | Expected |
|---|---|---|---|
| C1 | Navigating between two customer pages shows the cached label, no skeleton | `bun test apps/web/components/__tests__/breadcrumbs-labels.test.tsx` | `1 pass` |
| C2 | A first visit with no cached label still shows the skeleton until the label loads | same file, second case | `2 pass` |
| C3 | Labels for 2 different ids do not overwrite each other | same file, third case | `3 pass` |
<!-- contract:end -->

**Decision table (G9):**
| Decision | Choice | Rationale |
|---|---|---|
| Where labels live | keyed by route id, kept after unmount | the AGENTS.md known gap names this fix |
| Cache seeding | not in this slice | reason not recorded; second card if C1 is not enough |

**Allowed paths:** `apps/web/components/breadcrumbs.tsx`, `apps/web/lib/stores/breadcrumb-labels.ts`, `apps/web/components/__tests__/breadcrumbs-labels.test.tsx`. **Flags:** none (no auth, data or migration).

**Freeze:** `kojo-check.py hash spec spec.md` and `hash contract spec.md`, both pasted under the spec. Size estimate 120 lines, one slice. `station:maker`, Skills: `kojo-build`.

**What did not run:** no repro on mobile Safari yet; Witness covers it.
