# Worked example: Scribe docs PR after PR #812 (current-user lookup rule)

> **A/B:** loaded on demand, never inline (#35 supersedes #13). Recorder compares runs with and without this file on the skill's eval before keeping it.
> **Status:** illustrative. A typical Next.js monorepo (`apps/web`, `packages/ui`) whose folder `AGENTS.md` lists known gaps; names and numbers are examples.


**Branch:** `kojo/APP-<id>-docs-resolve-me` from the latest `origin/staging`.

**Decisions logged:**
| Decision | Choice | Why | Alternatives rejected | Where logged | Source PR or card |
|---|---|---|---|---|---|
| How code resolves the current user | `resolveUserIdByAuthId` with its 30 s cache | reason as written in the source PR; "reason not recorded" if the PR does not say | reading the user from a client-side `currentUser` store | folder `AGENTS.md` | source PR link |

**Guide changes:** one rule line added to the folder guide; it is a new rule, so it is listed here and waits on the owner's confirmation (repo rule: apply after the requester confirms).
**Tested:** guide tests 7 of 7 pass (`agent-guides.test.ts`).
Footer: `Written by Kojo (Scribe)`; label `agent-authored`.

**What did not run:** none.
