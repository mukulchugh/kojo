# Worked example: three view bars

> **A/B:** loaded on demand, never inline (#35 supersedes #13). Recorder compares runs with and without this file on the skill's eval before keeping it.
> **Status:** illustrative. A typical Next.js monorepo (`apps/web`, `packages/ui`) whose folder `AGENTS.md` lists known gaps; names and numbers are examples.


**Evidence:** the three files are named in the guide's traps list; `git log --since=90.days` churn shows them among the files changed together most often (count pasted in the card).

**Proposal 1 (recommended first):**
- **Module:** the three view bars.
- **Friction:** a change to view saving must be made three times; tests exist for none of the shared behavior.
- **Deeper shape:** one `ViewBar` in `@app/ui` taking field metadata (`fields`, `value`, `onChange`), per the guide's target.
- **Seam:** the field-metadata prop; screens become adapters (three adapters make the seam real).
- **Deletion test:** deleting the copies moves no complexity to callers once the metadata exists.
- **Blast radius:** three list screens; split with `kojo-card-split` (expand, migrate, contract).

Filed through Desk as one `origin:proactive` card (`cap --station foreman`: 1 of 3 today).
**What did not run:** no measurement of how often the three files diverged in bug fixes.
