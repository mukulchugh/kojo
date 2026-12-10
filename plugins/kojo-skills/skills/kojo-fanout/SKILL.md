---
name: kojo-fanout
description: "Use when a station wants to run independent work in parallel subagents: coverage across slices, a race between approaches, review panels, or bulk reading. Gives the brief, report and aggregation protocol. Workers never write to Linear."
---

# Kojo Fanout

Station: all stations (up to about 4 parallel workers each, one browser per bot).
Credit: adapted from pstack `swarm`, plus `guard-the-context-window` and `separate-before-serializing-shared-state`, by Lauren Tan (MIT, (c) 2026 Lauren Tan). Rewritten for Kojo's relay rule.

Goal: faster and wider coverage with one trustworthy report, and no worker touching the card.

## Steps

1. **Frame.** State the done predicate and the report the fanout must return. Pick the shape: split into slices, race N workers on the same brief, or both. For a race, decide up front: first pass, rank all, or best-of.
2. **Give each worker its own output.** Its own branch, worktree or scratch folder. Never two writers on one file. If workers measure or verify commits, the brief names the exact SHAs and the method.
3. **Write standalone briefs.** Each brief has the goal, scope, its slice, how to verify, what to report, and the Kojo limits: read-only unless its brief says it writes to its own branch, no Linear, no Slack, no secrets, no merge. Point at files, do not paste them.
4. **Spawn all workers at once, in the background.** Use a different vendor for a review panel so one model's blind spot does not decide.
5. **Collect reports** as PASS, ISSUES or BLOCKED with evidence. A worker that can prove a defect lists every defect it can prove.
6. **Aggregate.** Drop a report that lacks the SHAs or method its brief named, and respawn that worker once. A second miss is a gap, and a gap is not a pass. A dropout means proceed with N minus 1 and say so. Every required slice needs a result.
7. **Post once.** Only the station's main loop posts the combined verdict on the card, through the relay, one write at a time. Include a table of results, one line per issue, gaps and the race rule.

## Never

Let a worker write to Linear or post anywhere. Paste raw worker dumps into the card. Count a gap as a pass. Fan out coupled work, such as one migration or one feature on shared files: give it one owner. Fan out more than the owner's spend budget allows.
