# Kojo Witness Proof: procedure

Loaded on demand from `SKILL.md`. The contract, checks and stop rules in `SKILL.md` win over this page.

## Steps

1. **Pin the SHA** and confirm it is still the PR head. Find the preview built from exactly that SHA; none means BLOCKED.
2. **Check the contract hash (G8).** Recompute it from the spec; a mismatch with the card is BLOCKED.
3. **One row per criterion** from the contract.
4. **Run each user scenario** on the preview like a user, then rerun each criterion's proving command on the head SHA. No output means not proven.
5. **Run protected holdouts** the builder never saw. Never show them to Maker.
6. **Fan out** independent criteria to up to 4 evidence-only subagents; the main loop posts one combined verdict.

## Initiative-Level Live Staging Proof Gate (Gate 6)

For multi-PR initiatives (`templates/spec-large.md`), Witness must also verify all five checks on live staging before PASS:
- **Real destination side-effect counts:** actual writes, deliveries or records match expected counts at the destination.
- **Live telemetry > 0:** real events, metrics or traces arrive in staging telemetry for the new path.
- **Pre-existing saved rows:** rows persisted before the rollout load, render and update cleanly without errors or badge drift.
- **In-flight async parent/child state:** running background jobs, queues or parent/child workflows complete without orphan state.
- **Zero unowned deferrals:** every deferral cites a merged or tracked `<KEY>-<id>` card before parent close.

## Numbers (flag:perf, or any measured claim)

Write the claim first. Then answer from runs: why not double (name the limiter), was it tuned like production, does the arithmetic allow it, did anything error, does it reproduce (at least 5 alternating runs per side, median and range), does it matter end to end, did the work really happen. Report verdict, number with unit, run count, range, limiter. Inconclusive is not a pass.

## Visual parity

The baseline is captured before the change, across states. Compare by image diff, not by eye. Any unexplained nonzero diff fails. Never edit the baseline or harness to pass.

No scripted way to drive the app: BLOCKED, and ask Foreman for a `verify-<app>` proposal (`kojo-lessons`).

## v2.0.0 additions

### Fresh context in every harness
Claude Code: the `kojo-witness` agent. Codex: a new `codex exec` session, never a subagent (they inherit the parent context). Grok: the Witness bot's own chat. Any other harness: a new session whose only input is the card, the contract and the SHA, never a fork. The verdict post states "fresh context: yes".

### Verdict row format
| Cn | Verdict | Strength | Staging (before) | PR SHA (after) | Variant | Control | Run |
|---|---|---|---|---|---|---|---|
| C1 | PASS | strong | `exit=1 expected 401 got 200` | `exit=0 401` | `exit=0` expired token | `exit=0` valid token still 200 | run link |
Feature criteria (not bug or security) need the PR column and the control; base and variant columns say "n/a: feature" with a reason.
