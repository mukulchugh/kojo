---
name: kojo-handoff
description: "Writes the five-part card post that lets the next station, runner or session continue cold, and sets the rules for leases, resuming, pausing, decision trails and long unattended runs. Use when work moves between stations, a session or day ends, context is nearly full, a card stalls, or a run resumes. Do not use as the owner's merge packet (use kojo-merge-packet) or as a docs PR (kojo-docs-pr)."
---

# Kojo Handoff

Station: all stations.
Credit: adapted from mattpocock/skills `handoff` (MIT, (c) 2026 Matt Pocock). Also adapted from pstack `show-me-your-work`, `recall` and the `session-pickup`, `autonomous-run` and `pause-safely` playbooks (MIT, (c) 2026 Lauren Tan).

## Contract

- **Inputs:** the card, the PR (if any), live repo state, and your own run.
- **Output:** one card post, one screen: what happened, why, evidence (PR, base and head SHA, run ids, criteria touched), what is next (who, which skills), what is needed from the owner; plus lease state, what is not done, open risks, and what failed.
- **Invariants:** the card alone is enough to resume (no chat history); link, never copy, what lives elsewhere; secrets and personal data redacted; a new SHA names the gates that are now stale; every run ends visibly (G10).
- **Terminal states:** `PASS` (handoff posted, lease freed or renewed) or a `needs-mukul` note (what was tried, what failed, proof links, what is needed). Never a silent stop.

## Rules

- Hand off at a phase boundary, not mid-phase. Each phase starts fresh from the card (G9).
- Free the lease or renew it; never leave it ambiguous.
- Ids and labels only inside sentences that explain them.

## Resuming

- Start from the card, the PR and live state (`git log`, `git diff origin/staging...`, `gh pr view`), never from memory.
- Name the resume point. Do not redo finished work. Recheck inherited "passing" claims on the real artifact.
- Long-tail features: tag each thread merged, open PR, in flight, verified not pushed, reverted or planned. Cap problems at 5 and name the single next move.

## Pausing

Stop at a safe boundary. If the lease is yours, commit pending edits as one `wip:` commit on your own branch. Write the resume note: intent, progress, what is verified, key files, gotchas, first action.

## Long autonomous runs

State the exit condition as a checkable predicate first. Each iteration: smallest change the evidence justifies, verify, keep or revert. Stop when the predicate holds. A plateau is not a stop; never relax the predicate. Keep an append-only decision trail (time, phase, decision, why, evidence pointer, result); a wrong call gets a superseding row. Before handing back, have a model from another vendor read the trail and flag weak evidence.

## Checks

```bash
for h in "What happened" "Why" "Evidence" "What is next" "Needed from the owner"; do grep -q "$h" handoff.md || echo "missing: $h"; done
git status --porcelain | grep -q . && echo "uncommitted work: commit wip or say so"
test "$(gh pr view <n> --json headRefOid --jq .headRefOid)" = "<sha in post>" || echo "post names a stale SHA"
```

## Failure modes

- Handing off by chat only, so the next runner starts blind.
- Saying "done" without the proof link.
- Pasting the spec or diff into the post instead of linking it.
- Leaving a lease held by a runner that stopped.

## Never

Write from a subagent. Leave a run without a visible end state.
