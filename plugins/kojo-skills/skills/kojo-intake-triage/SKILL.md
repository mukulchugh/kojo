---
name: kojo-intake-triage
description: "Classifies a new ask, bug report, scanner alert or Watch signal into a Kojo card: verbatim ask, dedup against open cards, route, computed tier, add-only flags, triage table and next station. Use when anything new lands on the Kojo Linear team or its Triage inbox. Do not use to interview the owner about a vague ask (use kojo-grill), to write a spec (kojo-spec-freeze) or to debug (kojo-diagnose)."
---

# Kojo Intake and Triage

Station: Desk (primary), Watch (raises the cards Desk classifies).
Credit: adapted from mattpocock/skills `triage` (MIT, (c) 2026 Matt Pocock), including its agent-brief principles. Also adapted from pstack `in-your-own-words` and the first-message rule of `poteto-mode` (MIT, (c) 2026 Lauren Tan).

## Contract

- **Inputs:** the raw ask or signal with its source link; read access to open cards, linked threads and code.
- **Output:** one card (or an appended repro on an existing card) carrying the verbatim ask, a two-line restatement, labels, the G10 triage table and the next station label.
- **Invariants:** the owner's words are never reworded; `tier:0` comes only from code (G7), unknown is never `tier:0`; flags are add-only; no secrets or raw customer text on a card; another agent's yes is never the owner's.
- **Terminal states:** `PASS` (card labeled and handed to `station:spec` or `station:inquiry`) or a `needs-mukul` note with one decision, options, evidence and a recommended answer.

## Steps

1. **Keep the exact words.** Post the owner's words and their source verbatim. Scanner cards get `origin:proactive` and the evidence link.
2. **Restate in two lines:** what the owner wants, the problem behind it, the smallest change that meets it. If a wrong reading would change the route, ask one question.
3. **Dedup (G12).** Search open cards for the same symptom. On a match, append the new repro to that card and stop. Rerun the repro on staging and record whether it matched.
4. **Check it is real.** For a bug, reproduce it or attach evidence. Read prior decisions in the area first.
5. **Label from rules, not mood:**
   - Route: `route:bug`, `route:small`, `route:large`, `route:product`.
   - Tier (G7): `tier:0` only when `kojo-check.py tier0` exits 0 on a diff. Before a diff exists, set `tier:1`, or `tier:2` for auth, money, data loss or migrations.
   - Flags: `flag:security`, `flag:migration`, `flag:perf`. Add only.
6. **Post the triage table (G10):** Type, Route, Severity, Confidence (reproduced? root cause traced to a line?), Effort, Impact, Next step.
7. **Pick the outcome:** ready (`station:spec`), needs facts (`station:inquiry`), vague or contested (run `kojo-grill`), needs the owner (`needs-mukul`), or not doing it (reason in plain words; canceling needs the owner's yes).

Write the brief to last: behavior and contracts, not file paths or line numbers, which go stale while a card waits.

## Checks

```bash
python3 "$KOJO_PLUGIN_ROOT/scripts/kojo-check.py" tier0 --base origin/staging; echo "exit=$?"   # 0 = tier:0, 13 = not tier:0
```

Every new card has all seven triage columns filled; an empty cell says "unknown" and why.

## Failure modes

- Filing a twin of an open card instead of appending the repro (G12).
- Setting `tier:0` by judgment, or because the change "looks small".
- "Please add details" instead of the exact questions and who must answer.
- Rewording the ask so the next station builds the wrong thing.

## Never

Write specs, code or findings. Decide for the owner. Message anyone outside the card without the owner's yes. Remove a flag.
