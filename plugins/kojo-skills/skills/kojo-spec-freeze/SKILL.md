---
name: kojo-spec-freeze
description: "Writes and freezes a Kojo spec: live primitives inventory, numbered criteria each with one proving command, user scenarios, decision table, allowed paths, flags, a spec hash and a validation contract hash. Use when a card carries station:spec, or when a frozen spec needs an amendment. Do not use while owner questions are open (use kojo-grill), when the work exceeds one slice (kojo-card-split first), or to write code (kojo-build)."
---

# Kojo Spec Freeze

Station: Spec.
Credit: adapted from mattpocock/skills `to-spec` (MIT, (c) 2026 Matt Pocock). Also adapted from pstack `architect` and `arena` (MIT, (c) 2026 Lauren Tan).

## Contract

- **Inputs:** a classified card (route, tier, flags, triage table) with no open owner questions; glossary and recorded decisions.
- **Output:** a spec from [`templates/spec.md`](templates/spec.md) posted on the card, with `Spec hash` and `Contract hash` written by code.
- **Invariants:** primitives first (G6): the reuse section lists exact files and what was searched; one proving command per criterion (G8); decision table filled (G9); each slice under about 1,000 changed lines (G9); flags add-only; a frozen spec is never edited, only amended.
- **Terminal states:** `PASS` (hashes on the card, `station:maker` set, or plan approval requested for gated routes) or a `needs-mukul` note for auth, permissions, money, or a gate decision.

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

Use [`templates/spec-amend.md`](templates/spec-amend.md): what changed, why, criteria moved, new hashes. Any change inside the contract block changes the contract hash, and every gate reruns.

## Checks

```bash
KC="python3 $KOJO_PLUGIN_ROOT/scripts/kojo-check.py"
$KC hash spec spec.md        # write as **Spec hash:**
$KC hash contract spec.md    # write as **Contract hash:**; exit 1 means the contract markers are missing
grep -c '^| C[0-9]' spec.md  # criteria rows; each row has a non-empty proving command cell
```

## Failure modes

- Freezing without the live inventory, so Maker forks an existing helper.
- A criterion with no command, or two commands, or "works well".
- Hashing by hand or editing the spec after the hash.
- Interviewing the owner here instead of running `kojo-grill` first.

## Never

Write code. Drop a flag. Include secrets. Skip the plan gate.
