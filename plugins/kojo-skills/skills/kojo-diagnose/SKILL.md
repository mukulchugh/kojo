---
name: kojo-diagnose
description: "Finds and fixes the root cause of broken, flaky or slow behavior by first building a red/green feedback loop, then testing ranked falsifiable hypotheses, then landing a regression test. Use when a route:bug card, a failing check or a Watch signal has a cause that is not obvious. Do not use when the cause is known and specified (use kojo-build), for performance proof on a finished PR (kojo-witness-proof), or against production data."
---

# Kojo Diagnose

Station: Maker (route:bug cards), Watch (evidence for the card), Witness (confirm the fix).
Credit: adapted from mattpocock/skills `diagnosing-bugs` (MIT, (c) 2026 Matt Pocock). Also adapted from pstack `tdd`, `principle-fix-root-causes`, `principle-attack-the-premise` and the `bug-fix`, `perf-issue`, `runtime-forensics` and `trace-forensics` playbooks of `poteto-mode` (MIT, (c) 2026 Lauren Tan).

## Contract

- **Inputs:** a symptom with evidence (card, failing check, redacted trace); a scratch or preview environment.
- **Output:** the loop command, the ranked hypothesis list (posted before testing), the confirmed cause with runtime evidence, and a fix PR (via `kojo-build`) whose regression test went red then green.
- **Invariants:** no loop, no theory; the production database is off limits; every secret and personal detail shown as `<REDACTED>`; temporary production instrumentation needs the owner's yes; every shipped line traces to runtime evidence.
- **Terminal states:** `PASS` (original loop green, regression test passes, debug logs removed) or a `needs-mukul` note listing what was tried and the access or artifact needed (G10).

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

## Checks

```bash
<loop command>; echo "exit=$?"              # nonzero before the fix, 0 after
git grep -n 'DEBUG-a4f2' && echo "remove debug logs" || echo "clean"
git log --format=%s origin/staging..HEAD    # the regression test commit lands before the fix commit
```

## Failure modes

- Theorizing without a loop, then shipping a guard that "might help".
- Fixing a neighbor symptom that is not the reported one.
- Leaving tagged debug logs or a throwaway harness in the PR.
- Pasting an unredacted token or customer record into the card.

## Never

Touch the production database. Merge. Let a subagent write to Linear. Guess when the loop cannot be built: ask.
