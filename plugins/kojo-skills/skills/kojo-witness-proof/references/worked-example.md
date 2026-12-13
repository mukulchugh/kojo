# Worked example: prove the breadcrumbs fix blind

> **A/B:** loaded on demand, never inline (#35 supersedes #13). Recorder compares runs with and without this file on the skill's eval before keeping it.
> **Status:** illustrative. A typical Next.js monorepo (`apps/web`, `packages/ui`) whose folder `AGENTS.md` lists known gaps; names and numbers are examples.


Witness gets only: card, spec contract block, contract hash, PR head SHA, preview URL. It never opens the diff.

1. Head SHA matches `gh pr view`; the Vercel preview was built from that SHA; contract hash recomputed and equal.
2. Bug proof (#6) for C1:

| Cn | Verdict | Strength | Staging (before) | PR SHA (after) | Variant | Control | Run |
|---|---|---|---|---|---|---|---|
| C1 | PASS | strong | Playwright: skeleton visible on return to customer A (screenshot, exit 1) | same script, exit 0 | return via browser Back instead of a link: exit 0 | first visit to customer C still shows the skeleton until loaded (C2 behavior unchanged) | run link |
| C2 | PASS | strong | n/a: feature | `2 pass` rerun on SHA | n/a | n/a | run link |
| C3 | PASS | medium | n/a: feature | scripted browser run, two ids, labels distinct | n/a | n/a | screenshots |

3. Holdout: a deep link straight to a project page under a customer; label resolves without a flash.

**Proven:** labels persist across navigation on this SHA. **Not proven:** behavior after sign-out and workspace switch.
**What did not run:** mobile Safari (no device in the harness); flagged for Recorder.
