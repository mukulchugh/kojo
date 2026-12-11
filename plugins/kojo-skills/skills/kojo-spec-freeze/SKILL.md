---
name: kojo-spec-freeze
description: "Use when a classified KOJO card (station:spec) must become a frozen spec before any code is written: numbered testable criteria, non-goals, allowed paths, risk flags, test seams and sources. Also use to amend a frozen spec."
---

# Kojo Spec Freeze

Station: Spec.
Credit: adapted from mattpocock/skills `to-spec` (MIT, (c) 2026 Matt Pocock). Rewritten around frozen specs with numbered criteria. Also adapted from pstack `architect` and `arena` (MIT, (c) 2026 Lauren Tan).

Goal: one document Maker builds from, Critic reviews against and Witness proves, line by line.

## Steps

1. **Read the card, then explore.** Use the glossary vocabulary. Respect decisions already recorded. Search for existing primitives before proposing new ones.
   - **Live codebase inventory pass (guardrails G6), required before freezing:** read the nearest `AGENTS.md` and `DESIGN.md`, list shared packages, helpers, hooks, queries and UI primitives in the touched area, run code search (and `code-review-graph` if the repo has it). Fill the spec's "Existing primitives and modules to reuse" section with exact files or modules and what was searched.
2. **Pick test seams.** Prefer one existing, high seam. Fewer is better. Name them in the spec. Maker tests only at these seams.
3. **Write the spec** from `templates/spec.md` in this folder. Pick the route variant: bug (repro and expected), small, large (add contracts and slices), product (add success metric and rollout).
4. **Number every criterion** `C1`, `C2`, ... Each one is testable and states a pass condition. Witness reports PASS, FAIL or BLOCKED per id.
   - **One proving command per criterion (guardrails G8):** each `Cn` names exactly one command whose output proves it.
   - **Decision table (guardrails G9):** fill Decision, Choice, Rationale for every area decided.
   - **Slice cap (guardrails G9):** each slice under about 1,000 changed lines; split bigger work with `kojo-card-split` before freezing.
5. **Set allowed paths.** Maker may not touch anything else without an amendment. This is the one place file paths belong.
6. **Add risk flags** where they apply (`flag:security`, `flag:migration`, `flag:perf`). Add only. Say why.
7. **Freeze.** Compute `sha256` of everything below the hash line, write the hash and the time (Asia/Calcutta unless the repo says otherwise), then hand off.
   - **Validation contract hash (guardrails G8):** also write the SHA-256 of the validation contract (criteria, pass conditions, proving commands, scenarios) on the card. Witness checks it before testing.
8. **Gate.** `tier:2`, `route:large` and `route:product` wait for the owner's plan approval before `station:maker`. Auth, permissions and money specs always go to the owner.

## Amend, never edit

A frozen spec is never edited. Use `templates/spec-amend.md`: what changed, why, which criteria move, new hash. A new spec version reruns every gate.

## Sketch the shape (route:large, route:product, or any change that crosses a function boundary)

Trace every system the change touches. Sketch two different shapes (types, signatures, module boundaries). Pick the one where each piece of state has one owner, each task has one way to be done, and callers need to know least. If workarounds keep repeating, redesign instead of patching. Put the chosen shape and the rejected one in the spec's Sources.

For a contested or one-way-door design, run a bakeoff with `kojo-fanout`: 2 to 3 runners on the same brief, a rubric of 3 to 6 gradeable criteria written first, one judge from another vendor, then fold the best parts of the losers into the winner by hand. If the runners converge, ship the consensus. If they diverge wildly, the brief was under-specified: rewrite it and rerun.

## Never

Write code. Leave a criterion vague ("works well"). Drop a flag. Include secrets. Interview the owner here: if answers are missing, run `kojo-grill` first.

## Hand off

Swap `station:spec` to `station:maker`. Post: what the card does and why in two or three sentences, the criteria list, allowed paths, flags, what is needed from the owner.
