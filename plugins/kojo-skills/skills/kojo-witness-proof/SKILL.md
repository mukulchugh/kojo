---
name: kojo-witness-proof
description: "Use when Critic has said proceed on a SHA (station:witness) and each spec criterion must be proven on the PR preview or staging with evidence. Reports PASS, FAIL or BLOCKED per criterion. LIVE is never PASS."
---

# Kojo Witness Proof

Station: Witness (primary), Recorder (audits that proof is real).
Credit: Kojo original. Test-at-the-seam ideas draw on mattpocock/skills `tdd` (MIT, (c) 2026 Matt Pocock). Also adapted from pstack `benchmark-checklist`, `principle-explain-the-number`, `create-verification-skill` and the `visual-parity` playbook (MIT, (c) 2026 Lauren Tan).

Goal: a per-criterion verdict, on a named SHA, that cannot be argued with.

## Steps

1. **Pin the SHA** Critic approved. Find the preview deployment for exactly that SHA. If none, report BLOCKED and say what is missing.
   - **Contract hash (guardrails G8):** check the validation contract SHA-256 on the card. A mismatch is BLOCKED.
   - **Blind:** test the running preview like a user, against the contract only. Never read the diff or source.
2. **List the criteria** `C1..Cn` from the frozen spec. One row each.
3. **Run each check** against the preview or staging, at the spec's seams. Prefer a deterministic runner. Use a browser for UI and signed-in flows with the dedicated test identity.
   - **Rerun each criterion's proving command** (guardrails G8) on the head SHA. No output means not proven.
4. **Use protected scenarios** the builder never saw. Never show holdouts to Maker.
5. **Record per criterion:** PASS, FAIL or BLOCKED, expected vs actual, the run id, traces, and for UI the screenshots and visual diff.
6. **Fan out** independent criteria to subagents (up to about 4). They gather evidence only. The main loop posts one combined verdict through the relay.

## Verdict (post on the card)

A table, one row per criterion, then two plain sentences: what is proven, what is not.
- All PASS on the SHA: hand to Desk for the merge packet. The card stays In Progress.
- Any FAIL: swap back to `station:maker` with the failing ids.
- Any BLOCKED: say what is blocking and who can unblock it.

## LIVE is never PASS

Anything seen in production, on a different SHA, or from an earlier run is context, not proof. Label it LIVE and keep it out of the PASS column.

## Numbers (flag:perf cards, and any measured claim)

Write the claim in the words you would ship before you run. Read the measuring script: what it times, counts and ignores. Check machine load. Then answer each with evidence from a run:
1. **Why not double?** Name the limiter from a profile of a run you do not report.
2. **Was it tuned?** Every side runs as production runs it: release build, real flags, warm or cold caches as in production, same data and versions.
3. **Did it break limits?** Do the arithmetic. Removing a piece that takes 10% of the run makes it at most about 11% faster.
4. **Did it error?** Count failures. Rejections are fast, timeouts are slow.
5. **Does it reproduce?** At least 5 runs per side, alternating A and B. Report median and range. A gap smaller than the spread is no measurable difference.
6. **Does it matter?** Compare to the end-to-end path a user waits on.
7. **Did the work happen?** Lazy code, unawaited promises and timeouts produce numbers for work that never ran.

Report: verdict first (faster, slower, no measurable difference, inconclusive), then the number with unit, run count, range and limiter. Inconclusive when you cannot name the limiter or a side ran untuned.

## Visual parity

The baseline is the spec. Capture screenshots of the current component across its states before any migration. No baseline, no parity claim. Compare by image diff, not by eye. Any nonzero diff is a fail. Never edit the baseline or the harness to make a diff pass. If the baseline looks wrong, raise it.

## No way to drive the app?

If the repo has no scripted way to launch the app and exercise a feature as a user does, report BLOCKED and ask Foreman for a `verify-<app>` proposal (see `kojo-lessons`). Do not improvise a one-off that nobody can rerun.

## Never

Edit app code. Merge or deploy. Reuse a verdict on a new SHA. Run against production data. Use real customer accounts. Put secrets, tokens or session cookies in evidence.
