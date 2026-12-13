# Kojo Spec Freeze: procedure

Loaded on demand from `SKILL.md` (v2.0.0 keeps `SKILL.md` under 80 lines, #23). The contract, checks and stop rules in `SKILL.md` win over this page.

## Steps

1. **Live inventory (G6), before any design.** Read the nearest `AGENTS.md` and `DESIGN.md`, list shared packages, helpers, hooks, queries and UI primitives in the touched area, run code search (and `code-review-graph` if present). Fill "Existing primitives and modules to reuse", including the search terms when nothing was found.
2. **Pick test seams.** Prefer one existing, high seam. Maker tests only at these seams.
3. **Write the criteria table inside the contract block.** `C1..Cn`, each with a pass condition, exactly one proving command (test, script, curl or Playwright spec) and its expected output. Add user scenarios for Witness.
4. **Fill the decision table** (Decision, Choice, Rationale). Unknown reasons say "reason not recorded".
5. **Set allowed paths and flags.** Paths are the only place file paths belong. Say why for each flag.
6. **Size it.** Over one slice: stop and run `kojo-card-split`.
7. **Freeze with code,** then post both hashes and the time (Asia/Calcutta unless the repo says otherwise).
8. **Gate.** `tier:2`, `route:large` and `route:product` wait for the owner's plan approval before `station:maker`.

Crossing a function boundary or `route:large`: sketch two shapes (types, signatures, module boundaries) and keep the one where each piece of state has one owner. Contested one-way door: bakeoff with `kojo-fanout` (2 to 3 runners, rubric first, judge from another vendor).

## Amend, never edit

Use [`templates/spec-amend.md`](../templates/spec-amend.md): what changed, why, criteria moved, new hashes. Any change inside the contract block changes the contract hash, and every gate reruns.
