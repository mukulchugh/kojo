---
name: kojo-merge-packet
description: "Use when Witness reports every criterion PASS on a SHA and the owner must decide whether to merge: builds the one-screen merge packet with proof links, risks, migrations to run, and the exact steps only the owner takes."
---

# Kojo Merge Packet

Station: Desk (writes it), Recorder (audits it after the owner moves the card to Done).
Credit: Kojo original. Also adapted from pstack `ketchup` and the `babysit` playbook (MIT, (c) 2026 Lauren Tan).

Goal: the owner can merge or not in under a minute, knowing exactly what is being merged.

## Before writing

- Rebase check: the branch is on the latest `origin/staging`. If staging moved, send it back to Maker. A new SHA reruns every gate.
- All three gates are on the same SHA: Critic proceed, Sentinel clear when flagged, Witness all PASS.
- One readiness rule decides ([guardrails G1](../../../../guardrails.md)): that SHA is the PR's current head, required checks finished green, no open threads, no conflict, no stop flag. Pending or unknown means not ready. Do not write the packet.
- The PR base is `staging`. If it is not, stop and raise it.
- **WIP cap (guardrails G10):** if 5 Kojo PRs already wait on the owner, queue this packet and pause new Maker dispatch.

## Packet (plain sentences, one screen)

1. **What this does** and why, in two or three sentences.
2. **Proof:** PR link, tip SHA, Witness verdict link, preview link.
3. **Criteria:** C1 to Cn, all PASS, with the link for each.
4. **Risk:** tier, flags, blast radius, what could go wrong, how to roll back.
   - Tier comes from the automated six-point check only; unknown is never `tier:0` (guardrails G7). Show the three risk axes: blast radius, complexity, potential damage.
   - **Files you must look at** (guardrails G7): each file the code-run rules flagged (env var, dependency, persisted state, auth, undocumented API change) with the reason, or "none flagged" plus the rules that ran.
5. **Migrations:** each one, in order, with the exact command, the expected result, and the rollback. The owner alone runs them. Say "none" if none.
6. **What was not tested.**
7. **Needed from the owner:** merge to staging, run migrations (if any), later promote to main, move the card to Done.

## Decisions for the owner (daily digest and packets)

- Open with one sentence that names what waits on the owner, or says nothing does.
- Then each call that only the owner can make: a choice, an approval, an irreversible step, access you lack. Work you can still do yourself is not a call.
- Per call: the card link, what it changes for users, the evidence behind your pick, the risk (even if low), and your pick. Calls between options list each option's gain and cost.
- Name things the owner would know, not labels you invented. Leave out hashes, paths and test counts unless needed to act. Say "the tests pass", not "CI is green".
- Keep what happened under 100 words. Never cut items to hit a count.

## While waiting

The owner's approval is a wait, never a go. Order of attention: conflicts, review threads, CI. Report a conflict with the branch that needs rebasing and stop. A flaky check earns one fresh run. Do not rebase, retarget or force-push someone else's branch while the owner reviews.

## Never

Merge, run a migration, tag or deploy. Enable auto-merge. Say "ready to ship" without the proof links. Write on the owner's behalf in any outside channel. Put secrets in the packet. Treat another agent's yes as the owner's.
