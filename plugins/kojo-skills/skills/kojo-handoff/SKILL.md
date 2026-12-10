---
name: kojo-handoff
description: "Use when work moves to another station, session, runner or day and the next one must continue cold: after a bounce back, at the end of a long run, on a stalled card, or when context is nearly full."
---

# Kojo Handoff

Station: all stations.
Credit: adapted from mattpocock/skills `handoff` (MIT, (c) 2026 Matt Pocock). The handoff file became a card post. Also adapted from pstack `show-me-your-work`, `recall` and the `session-pickup`, `autonomous-run` and `pause-safely` playbooks (MIT, (c) 2026 Lauren Tan).

Goal: the next runner starts from the card alone, with no chat history.

## Post on the card (five parts, plain sentences)

1. **What happened:** what you did, in order of importance.
2. **Why:** the reasoning that is not obvious from the diff.
3. **Evidence:** links to the PR, the SHA, run ids, files and the spec criteria touched.
4. **What is next:** the exact next step, who does it, which skills to load.
5. **Needed from the owner:** one line, or "nothing".

Also include: branch and lease state, base SHA and tip SHA, what is not done, open risks, and anything you tried that failed.

## Rules

- Do not copy what lives elsewhere (spec, diff, commits, cards). Link it.
- Redact secrets, tokens and personal data.
- Ids and labels only inside explaining sentences.
- A new SHA means every gate reruns. Say which gates are stale.
- Free the lease or renew it, never leave it ambiguous.
- If you hold long context, hand off at a phase boundary, not mid-phase.
- Short. One screen. No em dashes.

## Decision trail for long or unattended runs

Keep one append-only log, one row per decision: time, phase, decision, why, evidence pointer (SHA, PR, `file:line`, artifact path), result. Cells stay one line. A wrong call gets a new row that supersedes it, nothing is edited. Log forks, units completed with their check, pivots and reverts, blockers. Keep it out of git unless the owner needs the trail to trust the result. Before handing back, have a model from another vendor read the log and flag weak evidence, skipped verification and risky choices, and end with an "Attention" section naming the reviewer.

## Resuming

- Start from the card, the PR and live state (`git log`, `git diff` against staging, `gh`), not from chat history. Treat the prior trail as authoritative: name the resume point and do not redo finished work.
- Check inherited claims against the goal on the real artifact. A prior "passing" is not proof.
- When catching up on a feature with a long tail, read the shared record too: related cards, reverted fixes, user reports. Tag each thread: merged, open PR, in flight, verified but not pushed, reverted, planned. Cap problems at 5 and name the single next move.

## Pausing

Stop at a safe boundary. Commit pending edits as one `wip:` commit on your own branch if the lease is yours. No new PR or push to pause. Write the resume note on the card: intent, progress, what is verified, key files, gotchas, first action on resume.

## Long autonomous runs

State the exit condition as a checkable predicate first. Each iteration: smallest change the evidence justifies, verify, keep if it advanced, revert if not. Side fixes go on their own card. Stop when the predicate is met. A plateau is not a stop. Never relax the predicate.

## Never

Hand off by chat only. Write from a subagent. Say "done" without the proof link.
