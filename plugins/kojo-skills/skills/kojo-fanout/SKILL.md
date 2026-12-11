---
name: kojo-fanout
description: "Runs independent work in up to 4 parallel subagents with standalone briefs, separate outputs, PASS, ISSUES or BLOCKED reports, and one aggregated post by the station's main loop. Use for coverage across slices, a race between approaches, a multi-vendor review panel, or bulk reading that would flood the context window. Do not use for coupled work (one migration, one feature on shared files: give it one owner), and never let a worker write to Linear or post anywhere."
---

# Kojo Fanout

Station: all stations (up to about 4 parallel workers each, one browser per bot).
Credit: adapted from pstack `swarm`, `guard-the-context-window` and `separate-before-serializing-shared-state` by Lauren Tan (MIT, (c) 2026 Lauren Tan). Rewritten for Kojo's relay rule.

## Contract

- **Inputs:** a done predicate, the report shape, and N independent slices or N racers on one brief; SHAs and method when workers verify commits.
- **Output:** one combined card post: a results table (worker, slice, verdict, evidence), one line per issue, gaps, and the race rule used.
- **Invariants:** at most 4 workers; each worker has its own branch, worktree or scratch folder (never two writers on one file); workers are read-only unless the brief grants their own branch; workers never touch Linear, Slack, secrets or merges; a gap is not a pass; spend stays inside the owner's budget.
- **Terminal states:** `PASS` (every required slice returned PASS or ISSUES with evidence, aggregated and posted) or a `needs-mukul` note naming each gap after one respawn (G10).

## Steps

1. **Frame:** done predicate, report shape, and the shape of the fanout (split, race, or both). For a race decide up front: first pass, rank all, or best-of.
2. **Separate outputs** before spawning.
3. **Write standalone briefs:** goal, scope, slice, how to verify, what to report, Kojo limits. Point at files; do not paste them.
4. **Spawn all at once, in the background.** Review panels use a different vendor than the builder.
5. **Collect** PASS, ISSUES or BLOCKED with evidence. A worker that proves a defect lists every defect it can prove.
6. **Aggregate:** drop a report missing the SHAs or method its brief named and respawn once. A second miss is a gap. A dropout means N minus 1, said out loud.
7. **Post once,** from the main loop only.

## Checks

Before posting, every required slice has exactly one row with a verdict and an evidence link:

```bash
grep -cE '^\| *[^|]+ *\| *[^|]+ *\| *(PASS|ISSUES|BLOCKED) *\|' results.md   # must equal the number of required slices
```

## Failure modes

- Two workers editing one file, then a merge mess.
- Counting a silent worker as a pass.
- Pasting raw worker dumps into the card.
- Fanning out a migration or a shared-file feature.

## Never

Let a worker write to Linear or post anywhere. Exceed the owner's spend budget.
