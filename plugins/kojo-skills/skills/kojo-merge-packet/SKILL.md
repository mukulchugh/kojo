---
name: kojo-merge-packet
description: "Builds the one-screen merge packet for the owner only when readyForMukul is true on the PR's current head SHA: proof links, criteria, tier and three risk axes, must-look files, ordered migrations with rollback, and the steps only the owner takes. Also writes the owner's daily decisions digest. Use when Witness reports every criterion PASS. Do not use while any gate, check, thread or conflict is pending (send the card back instead), to merge, or for release notes (kojo-docs-pr, kojo-writing)."
---

# Kojo Merge Packet

Station: Desk (writes it), Recorder (audits it after the owner moves the card to Done).
Credit: Kojo original. Also adapted from pstack `ketchup` and the `babysit` playbook (MIT, (c) 2026 Lauren Tan).

## Contract

- **Inputs:** PR number, head SHA, the SHAs of Critic proceed, Sentinel clear (when flagged) and Witness PASS from the card; must-look rule output; migration list.
- **Output:** one packet post (plain sentences, one screen), and the `needs-mukul` label on the card and the PR (that label is the WIP count).
- **Invariants:** one readiness rule decides (G1): `kojo-check.py ready` exits 0 or there is no packet; pending or unknown is not ready; base is `staging`; WIP cap of 5 PRs waiting on the owner (G10); tier comes from code, unknown is never `tier:0` (G7); the owner alone merges, runs migrations, promotes and moves the card to Done.
- **Terminal states:** `PASS` (packet posted, card waits on the owner with `needs-mukul`) or a send-back to Maker with the readiness reasons; at the WIP cap, the packet is queued and new Maker dispatch pauses.

## Before writing

1. Run the readiness check below. Exit 1 or 3: post the listed reasons and send the card back. Never write a partial packet.
2. Count Kojo PRs waiting on the owner. At 5, queue this packet and pause new Maker dispatch.

## Packet

1. **What this does** and why, in two or three sentences.
2. **Proof:** PR link, head SHA, Witness verdict link, preview link.
3. **Criteria:** C1 to Cn, all PASS, a link each.
4. **Risk:** computed tier, flags, the three axes (blast radius, complexity, potential damage), what could go wrong, how to roll back.
5. **Files you must look at (G7):** each file a code-run rule flagged (env var read, dependency added or bumped, persisted state, auth, public API change without docs) with the reason, or "none flagged" plus the rules that ran.
6. **Migrations:** each in order with the exact command, expected result and rollback, for the owner to run. "None" if none.
7. **Not tested.**
8. **Needed from the owner:** merge to staging, run migrations (if any), later promote to main, move the card to Done.

## Daily decisions digest

Open with one sentence naming what waits on the owner, or that nothing does. Then each call only the owner can make: card link, what it changes for users, evidence, risk, your pick. Under 100 words of narrative. Say "the tests pass", not "CI is green".

## While waiting

Approval is a wait, never a go. A new push or staging move reruns every gate and voids the packet. A flaky check earns one fresh run. Never rebase, retarget or force-push while the owner reviews.

## Checks

```bash
KC="python3 $KOJO_PLUGIN_ROOT/scripts/kojo-check.py"
$KC ready --pr <n> --sha <head> --critic-sha <sha> --witness-sha <sha> [--flagged --sentinel-sha <sha>]   # 0 ready, 1 not ready, 3 unknown
gh pr list --base staging --label agent-authored --label needs-mukul --json number --jq length          # WIP count, cap 5
```

## Failure modes

- Writing the packet while a check is pending or a thread is open.
- Gates on three different SHAs presented as one verdict.
- "Ready to ship" without proof links.
- A migration listed without its rollback.

## Never

Merge, run a migration, tag or deploy. Enable auto-merge. Write on the owner's behalf in any outside channel. Treat another agent's yes as the owner's.
