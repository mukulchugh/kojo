# Kojo Diagnose: procedure

Loaded on demand from `SKILL.md`. The contract, checks and stop rules in `SKILL.md` win over this page.

## Phases

1. **Build a loop:** one command that goes red on this bug and green when fixed. Try in order: failing test at the right seam, curl or CLI script with a fixture, headless browser script, trace replay, throwaway harness, fuzz loop, bisect harness, differential run. Raise the repro rate of flaky bugs until it is debuggable.
2. **Reproduce and minimise.** Confirm it matches the reported symptom, then cut inputs until every piece is load-bearing.
3. **Hypothesise:** 3 to 5 ranked, falsifiable guesses ("if X is the cause, changing Y removes it"). Post them before testing.
4. **Instrument one variable at a time.** Debugger first, then logs tagged with a unique prefix like `[DEBUG-a4f2]`. For slowness, measure a baseline and bisect.
5. **Fix with a regression test** at a seam that exercises the real pattern: red, fix, green, rerun the loop. No correct seam is a finding: open an `origin:proactive` card for `kojo-architecture-sweep`.
6. **Clean up.** Remove tagged logs and throwaways. Put the confirmed cause in the PR.

## Rules of evidence

- Binary-search the cause: pick the split that removes the most problem space. Seed hypotheses with the area's history (`kojo-inquiry` why mode).
- Two fixes failed on one premise: write the premise down and test it before a third.
- Root cause, not symptom: if the triggering state should never exist, find what produced it, and every place with the same fault.
- Verify on the surface the bug was seen on. Wrong surface or inconclusive is not a pass.
- Artifact forensics (profile, heap, trace): load it into a queryable form, narrow to the hot frame, map to source. Without a paired capture it is the strongest hypothesis, not a cause.
- Performance numbers follow the seven questions in `kojo-witness-proof`.

## v2.0.0 additions

### Flaky-test fail rate before and after
1. Before touching code: `python3 $KOJO_PLUGIN_ROOT/scripts/kojo-check.py flaky --runs 20 -- <test command>` (not yet in the `kojo` CLI). It runs the command N times and prints `fail rate k/N` and the failing run numbers. Raise N (50, 100) until at least 2 failures show, or report "not reproduced in N runs" as an inconclusive result.
2. After the fix: the same command and N. Report both rates in the PR (`before 6/20, after 0/20`). A rate of 0/N with N under 3 times the before-denominator-per-failure is "improved, not proven".
3. Never mark a test flaky-skipped to get green; `kojo check ratchet` blocks new skips.
