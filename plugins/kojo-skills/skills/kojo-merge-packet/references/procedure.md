# Kojo Merge Packet: procedure

Loaded on demand from `SKILL.md`. The contract, checks and stop rules in `SKILL.md` win over this page.

## Before writing

1. Run the readiness check below. Exit 1 or 3: post the listed reasons and send the card back. Never write a partial packet. Even when Critic and Sentinel reviewed in parallel with GitHub CI, `kojo check ready` requires every required check green on that same head SHA (G1).
2. **Gate 3 (Zero Untracked Deferrals):** verify every deferral `<KEY>-<id>` card listed in the spec is tracked, and block closing a parent initiative card while any deferral card remains unmerged.
3. Count Kojo PRs waiting on the owner. At 5, queue this packet and pause new Maker dispatch.

## Packet

1. **What this does** and why, in two or three sentences.
2. **Proof:** PR link, head SHA, Witness verdict link, preview link.
3. **Criteria:** C1 to Cn, all PASS, a link each.
4. **Risk:** computed tier, flags, the three axes (blast radius, complexity, potential damage), what could go wrong, how to roll back.
5. **Files you must look at (G7):** each file a code-run rule flagged (env var read, dependency added or bumped, persisted state, auth, public API change without docs) with the reason, or "none flagged" plus the rules that ran.
6. **Migrations:** each in order with the exact command, expected result and rollback, for the owner to run. "None" if none.
7. **Not tested.**
8. **Needed from the owner:** merge to the base branch, run migrations (if any), later promote to production, move the card to Done.

## Daily decisions digest

Open with one sentence naming what waits on the owner, or that nothing does. Then each call only the owner can make: card link, what it changes for users, evidence, risk, your pick. Under 100 words of narrative. Say "the tests pass", not "CI is green".

## While waiting

Approval is a wait, never a go. A new push or base branch move reruns every gate and voids the packet. A flaky check earns one fresh run. Never rebase, retarget or force-push while the owner reviews.
