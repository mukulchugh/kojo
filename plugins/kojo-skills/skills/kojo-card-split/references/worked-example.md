# Worked example: split the filter stack merge

> **A/B:** loaded on demand, never inline (#35 supersedes #13). Recorder compares runs with and without this file on the skill's eval before keeping it.
> **Status:** illustrative. A typical Next.js monorepo (`apps/web`, `packages/ui`) whose folder `AGENTS.md` lists known gaps; names and numbers are examples.


Estimated total: about 2,600 changed lines, so over the 1,000-line cap (G9). Expand, migrate, contract:

| # | Slice | Blocked by | Criteria | Est. lines | Delivers |
|---|---|---|---|---|---|
| 1 | Add `FilterBar` and `FilterPopover` variants to `@app/ui` driven by a field schema, with tests | none | C1, C2 | 650 | new primitives, nothing switched yet |
| 2 | Move customers and projects screens to `FilterBar` | 1 | C3 | 700 | two screens on the new stack |
| 3 | Move dashboard filters (`dashboard/filters/*`) | 1 | C4 | 800 | dashboards on the new stack |
| 4 | Delete the old stack and the `searchable-field-select.tsx` copy | 2, 3 | C5 | 450 | one filter stack |

Slices 2 and 3 can run in parallel: no shared files (checked with `git grep` on the import sites). Every `Cn` is in exactly one slice. Route is `route:large`, so Desk asks the owner for the plan gate before creating cards.

**What did not run:** line estimates come from `git grep -c` on call sites, not a prototype.
