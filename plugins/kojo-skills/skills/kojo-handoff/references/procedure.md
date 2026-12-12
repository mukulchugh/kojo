# Kojo Handoff: procedure

Loaded on demand from `SKILL.md` (v2.0.0 keeps `SKILL.md` under 80 lines, #23). The contract, checks and stop rules in `SKILL.md` win over this page.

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
