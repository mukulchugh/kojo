# Worked example: Maker hands the breadcrumbs PR to Critic

> **A/B:** loaded on demand, never inline (#35 supersedes #13). Recorder compares runs with and without this file on the skill's eval before keeping it.
> **Status:** illustrative. A typical Next.js monorepo (`apps/web`, `packages/ui`) whose folder `AGENTS.md` lists known gaps; names and numbers are examples.


**What happened:** I opened the PR that keeps breadcrumb labels per page so going back no longer flashes a skeleton. All three criteria pass in CI.
**Why:** labels were deleted when the crumb unmounted (the known gap in `components/AGENTS.md`).
**Evidence:** PR link, base SHA, head SHA, CI run link, Before/After table in the PR.
**What is next:** Critic reviews head SHA <sha> with `kojo-review` (and `kojo-design-review` for the token audit). Gates on any older SHA are stale.
**Needed from the owner:** nothing.
**Lease:** freed. **Open risk:** workspace switch was not tested by me.
**What did not run:** mobile Safari, sign-out then revisit.
