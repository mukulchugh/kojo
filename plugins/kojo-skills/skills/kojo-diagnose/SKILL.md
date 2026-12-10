---
name: kojo-diagnose
description: "Use when a route:bug card, a failing check or a production signal reports something broken, throwing, flaky or slow and the cause is not obvious. Builds a tight pass/fail feedback loop first, then finds and fixes the cause with a regression test."
---

# Kojo Diagnose

Station: Maker (route:bug cards), Watch (evidence for the card), Witness (confirm the fix).
Credit: adapted from mattpocock/skills `diagnosing-bugs` (MIT, (c) 2026 Matt Pocock). Safety limits added for shared and production systems. Also adapted from pstack `tdd`, `principle-fix-root-causes`, `principle-attack-the-premise` and the `bug-fix`, `perf-issue`, `runtime-forensics` and `trace-forensics` playbooks of `poteto-mode` (MIT, (c) 2026 Lauren Tan).

The skill is the feedback loop. No loop, no theory.

## Redact first

Replace every secret, token and personal detail with `<REDACTED>` in anything you show or post. Build loops against environment variables so credentials never appear.

## Phases

1. **Build a loop.** One command you have already run that goes red on this bug and green when fixed. Try, in order: a failing test at the right seam, a curl or CLI script with a fixture, a headless browser script, a replay of a captured trace, a throwaway harness, a fuzz loop, a bisect harness, a differential run. Make it fast, deterministic and agent-runnable. For flaky bugs raise the repro rate until it is debuggable.
2. **Reproduce and minimise.** Confirm it matches the owner's symptom, not a neighbor. Cut inputs and steps one at a time until every remaining piece is load-bearing.
3. **Hypothesise.** Write 3 to 5 ranked, falsifiable guesses: "If X is the cause, then changing Y removes the bug." Post the list on the card before testing.
4. **Instrument.** One variable at a time. Debugger first, then targeted logs tagged with a unique prefix like `[DEBUG-a4f2]`. For slowness, measure a baseline and bisect instead of logging.
5. **Fix with a regression test** at a seam that exercises the real bug pattern. Test first, watch it fail, fix, watch it pass, rerun the original loop. If no correct seam exists, that is a finding: open an `origin:proactive` card for the architecture sweep.
6. **Clean up.** Original repro gone, regression test passes, every tagged log removed (grep the prefix), throwaways deleted. Put the confirmed cause in the PR message.

## Kojo limits

- The production database is off limits. Use captured, redacted evidence and a scratch or preview database.
- Temporary production instrumentation needs the owner's yes.
- If you cannot build a loop, say so, list what you tried, and ask for access, a redacted artifact or permission. Do not guess.
- Branch `kojo/KOJO-<id>-<slug>` from the latest origin/staging, PR to staging, never merge. Subagents read and test only, they never write to Linear.

## Pstack additions

- **Every shipped line traces to runtime evidence.** A guard that "might help" is a hypothesis, not a fix. When evidence refutes a hypothesis, revert what it motivated.
- **Binary-search the cause.** Pick the split that cuts the most remaining problem space, get runtime evidence, eliminate. Seed hypotheses with the history of the area (use `kojo-inquiry` why mode). Confirm the surviving mechanism before designing the fix.
- **Two fixes failed on the same premise?** Write the premise down and test it directly before a third (attack the premise).
- **Root cause, not symptom.** Ask whether the state that triggered the symptom is legitimate. If it should never exist, find what produced it. Fix the pattern, not the instance, and find every place with the same fault.
- **Verify on the same surface** the bug was seen on. Wrong surface or inconclusive is not a pass.
- **Forensics from an artifact** (profile, heap snapshot, trace): load it into a queryable form (for example one SQLite row per sample), narrow to the hot frame or retainer chain, map it to source. Parse big artifacts in a subagent. A frame with no source mapping is not yet a diagnosis. Without a paired capture, call the finding the strongest hypothesis, not a confirmed cause.
- **Performance:** capture a baseline first and vet every number with the benchmark questions in `kojo-witness-proof`. Try cheapest first: do not do it, do not do it again, do it less, do it later, do it when nobody is looking, do it concurrently, do it cheaper.
