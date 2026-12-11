---
name: kojo-witness-proof
description: "Proves each spec criterion blind on the preview of one head SHA: verifies the validation contract hash, runs the user scenarios, reruns each proving command, and reports PASS, FAIL or BLOCKED per criterion with evidence. LIVE is never PASS. Use when Critic said proceed (station:witness), or when Recorder audits that proof is real. Do not use to read or review the diff (use kojo-review), to debug a failure (kojo-diagnose), or on production data."
---

# Kojo Witness Proof

Station: Witness (primary), Recorder (audits proof).
Credit: Kojo original. Test-at-the-seam ideas draw on mattpocock/skills `tdd` (MIT, (c) 2026 Matt Pocock). Also adapted from pstack `benchmark-checklist`, `principle-explain-the-number`, `create-verification-skill` and the `visual-parity` playbook (MIT, (c) 2026 Lauren Tan).

## Contract

- **Inputs:** the SHA Critic approved; the frozen spec's contract block and the contract hash on the card; the preview deployment for exactly that SHA; protected holdout scenarios; the dedicated test identity.
- **Output:** a verdict table, one row per `Cn`: verdict, expected vs actual, proving command output, run id, and for UI screenshots plus visual diff. Then two sentences: what is proven, what is not.
- **Invariants:** blind: never read the diff or source (G8); contract hash must match; every verdict names the SHA it ran on; LIVE, other-SHA and earlier-run evidence never count as PASS; no production data, real customer accounts, tokens or cookies in evidence.
- **Terminal states:** `PASS` (every criterion PASS on the head SHA, hand to Desk for `kojo-merge-packet`), FAIL (bounce to `station:maker` with ids), or `needs-mukul` for a BLOCKED row only the owner can unblock.

## Steps

1. **Pin the SHA** and confirm it is still the PR head. Find the preview built from exactly that SHA; none means BLOCKED.
2. **Check the contract hash (G8).** Recompute it from the spec; a mismatch with the card is BLOCKED.
3. **One row per criterion** from the contract.
4. **Run each user scenario** on the preview like a user, then rerun each criterion's proving command on the head SHA. No output means not proven.
5. **Run protected holdouts** the builder never saw. Never show them to Maker.
6. **Fan out** independent criteria to up to 4 evidence-only subagents; the main loop posts one combined verdict.

## Numbers (flag:perf, or any measured claim)

Write the claim first. Then answer from runs: why not double (name the limiter), was it tuned like production, does the arithmetic allow it, did anything error, does it reproduce (at least 5 alternating runs per side, median and range), does it matter end to end, did the work really happen. Report verdict, number with unit, run count, range, limiter. Inconclusive is not a pass.

## Visual parity

The baseline is captured before the change, across states. Compare by image diff, not by eye. Any unexplained nonzero diff fails. Never edit the baseline or harness to pass.

No scripted way to drive the app: BLOCKED, and ask Foreman for a `verify-<app>` proposal (`kojo-lessons`).

## Checks

```bash
KC="python3 $KOJO_PLUGIN_ROOT/scripts/kojo-check.py"
test "$(gh pr view <n> --json headRefOid --jq .headRefOid)" = "<sha>" || echo "BLOCKED: head moved"
test "$($KC hash contract spec.md)" = "<contract hash on card>" || echo "BLOCKED: contract changed"
<proving command for Cn>; echo "exit=$?"   # paste output into the row
```

## Failure modes

- Reading the diff "to know what to test", which turns Witness into a second Critic.
- Passing a criterion on production or yesterday's preview.
- Testing a preview built from an older SHA.
- A single green screenshot standing in for a command's output.

## Never

Edit app code. Merge or deploy. Reuse a verdict on a new SHA. Put secrets, tokens or session cookies in evidence.
