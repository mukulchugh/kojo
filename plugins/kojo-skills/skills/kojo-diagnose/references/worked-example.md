# Worked example: find why breadcrumbs flash

> **A/B:** loaded on demand, never inline (#35 supersedes #13). Recorder compares runs with and without this file on the skill's eval before keeping it.
> **Status:** illustrative. A typical Next.js monorepo (`apps/web`, `packages/ui`) whose folder `AGENTS.md` lists known gaps; names and numbers are examples.


1. **Loop:** Playwright script on a preview: open customer A, open customer B, go back to A, fail if a `Skeleton` appears in the breadcrumb within 500 ms. Red on staging.
2. **Hypotheses (posted first):**
   1. Labels are deleted on unmount (AGENTS.md known gap). Test: log store size around navigation.
   2. The query for the label refetches on mount with no cached data. Test: check the query cache entry on return.
   3. The breadcrumb remounts because its key changes. Test: React devtools highlight.
3. **Result:** H1 confirmed (store empty after unmount, tagged log `[DEBUG-b7c1]`); H2 false (cache has the entity); H3 false.
4. **Flaky check (#15):** not flaky, 20 of 20 runs red before the fix, 0 of 20 after.
5. **Regression test** at the store seam, red then green; tagged logs removed; fix goes through `kojo-build`.

**What did not run:** no profile on low-end devices.
