# Kojo Spec Freeze: procedure

Loaded on demand from `SKILL.md`. The contract, checks and stop rules in `SKILL.md` win over this page.

## Steps

1. **Live inventory (G6) and Gate 4 audit, before any design.** Read the nearest `AGENTS.md` and `DESIGN.md`, list shared packages, helpers, hooks, queries and UI primitives in the touched area, run code search (and `code-review-graph` if present). Audit every sibling sender or execution path, pre-existing persisted rows, and badge consistency so one fixed path never leaves siblings or stored rows inconsistent. Fill "Existing primitives and modules to reuse", including search terms when nothing was found.
2. **Gate 2 (Parent-Design Diff) and Gate 7 (Staging Finding Intake).** Compare older repo code and ADRs against the newer approved design (`python3 $KOJO_PLUGIN_ROOT/scripts/kojo-check.py parent-diff --spec spec.md`). Older code or ADRs never silently override a newer approved design: stop and escalate contradictions to Desk or the owner before freezing. Before freezing any later wave of a rollout, check open staging findings and fold fixes into this wave or cite a tracked `<KEY>-<id>` card.
3. **Gate 3 (Zero Untracked Deferrals).** List every deferred item in the Deferred Items section with a real `<KEY>-<id>` card before freeze (`python3 $KOJO_PLUGIN_ROOT/scripts/kojo-check.py deferrals --spec spec.md`). Never hide prose deferrals inside Non-goals.
4. **Pick test seams.** Prefer one existing, high seam. Maker tests only at these seams.
5. **Write the criteria table inside the contract block.** `C1..Cn`, each with a pass condition, exactly one proving command (test, script, curl or Playwright spec) and its expected output. Add user scenarios for Witness.
6. **Fill the decision table** (Decision, Choice, Rationale). Unknown reasons say "reason not recorded".
7. **Set allowed paths and flags.** Paths are the only place file paths belong. Say why for each flag.
8. **Size it.** Over one slice: stop and run `kojo-card-split` (3 to 4 cohesive file-disjoint vertical PRs max for multi-part work).
9. **Freeze with code,** then post both hashes and the time with its UTC offset (the owner's zone unless the repo says otherwise).
10. **Gate.** `tier:2`, `route:large` and `route:product` wait for the owner's plan approval before `station:maker`.

Crossing a function boundary or `route:large`: sketch two shapes (types, signatures, module boundaries) and keep the one where each piece of state has one owner. Contested one-way door: bakeoff with `kojo-fanout` (2 to 3 runners, rubric first, judge from another vendor).

## Amend, never edit

Use [`templates/spec-amend.md`](../templates/spec-amend.md): what changed, why, criteria moved, new hashes. Any change inside the contract block changes the contract hash, and every gate reruns.
