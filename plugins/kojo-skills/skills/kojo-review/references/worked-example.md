# Worked example: review the breadcrumbs PR

> **A/B:** loaded on demand, never inline (#35 supersedes #13). Recorder compares runs with and without this file on the skill's eval before keeping it.
> **Status:** illustrative. A typical Next.js monorepo (`apps/web`, `packages/ui`) whose folder `AGENTS.md` lists known gaps; names and numbers are examples.


Fresh context: Critic gets the card, frozen spec and head SHA only (#31).

**Spec axis:** C1 to C3 covered. **Standards axis:** one finding.

| File | Criterion | Note |
|---|---|---|
| `components/breadcrumbs.tsx` | C1 | |
| `lib/stores/breadcrumb-labels.ts` | C1, C3 | |
| `components/__tests__/breadcrumbs-labels.test.tsx` | C1 to C3 | |

**Finding (serious, all instances):** labels are keyed by route id but never cleared on workspace switch, so a label from workspace A could show in workspace B for the same id shape. `breadcrumb-labels.ts:18`, `:31`. Not caught by types or tests because no test switches workspace; proposed check: a test that switches workspace and asserts an empty store. Block.

**Pre-existing (not a block):** `breadcrumbs.tsx:52` renders a raw `<span>` separator that predates this PR. Follow-up card via Desk.

**Round 2** (new SHA after the fix): only the new diff, new reviewer. Result: `Clean on <sha>`.

**What did not run:** no adversarial pass (tier:1, not tier:2).
