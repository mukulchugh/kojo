# Worked example: packet for the breadcrumbs fix

> **A/B:** loaded on demand, never inline. Recorder compares runs with and without this file on the skill's eval before keeping it.
> **Status:** illustrative. A typical Next.js monorepo (`apps/web`, `packages/ui`) whose folder `AGENTS.md` lists known gaps; names and numbers are examples.


`kojo check ready --pr <n> --sha <head> --verdicts verdicts.json` exits 0 (the Maker verdict with `actor.station` `"maker"`, its `session` and `modelFamily`, plus Critic and Witness PASS verdicts on `<head>`, each from its own session). WIP count is 2 of 5.

**1. What and why:** Breadcrumbs no longer flash a loading skeleton when you go back to a page you already opened. Labels were thrown away when the crumb unmounted; now they are kept per page and cleared on workspace switch.
**2. Proof:** PR link, head SHA, Witness verdict link, preview link.
**3. Criteria:** C1 PASS, C2 PASS, C3 PASS (links).
**4. Risk:** tier:1 (computed, `tier0` exit 13 only because it is the first change in this store). Blast radius low, complexity low, damage low. Roll back by reverting the PR.
**5. Must-look files:** none flagged (rules ran: env var, dependency, persisted state, auth, public API).
**6. Migrations:** none.
**7. What did not run:** mobile Safari; sign-out followed by revisit.
**8. Needed from you:** merge to the base branch, then move the card to Done when you release.
