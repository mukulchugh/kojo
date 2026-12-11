---
name: kojo-intake-triage
description: "Use when a new ask, bug report, scanner alert or proactive finding lands on the KOJO board and needs a route, a tier, flags and a next station. Use for Desk intake and for Watch cards that Desk must classify."
---

# Kojo Intake and Triage

Station: Desk (primary), Watch (raises the cards Desk classifies).
Credit: adapted from mattpocock/skills `triage` (MIT, (c) 2026 Matt Pocock), including its agent-brief principles. State machine replaced by Kojo labels. Also adapted from pstack `in-your-own-words` and the first-message rule of `poteto-mode` (MIT, (c) 2026 Lauren Tan).

Goal: turn a raw ask into a card the next station can start cold, without changing the owner's meaning.

## Steps

1. **Keep the exact words.** Post the owner's words and their source verbatim. For scanner cards, set `origin:proactive` and attach the evidence link. Never reword the ask.
2. **Check it is real.** Read the card, linked threads and code. For a bug, try to reproduce it or find the evidence. Look for duplicates and prior decisions first.
   - **Dedup (guardrails G12):** if an open card matches, append the new repro there instead of filing a twin.
3. **Set the labels** (Desk sets them from rules, not mood):
   - Route: `route:bug`, `route:small`, `route:large`, `route:product`.
   - Tier: `tier:0` low risk, `tier:1` normal, `tier:2` high risk.
     - `tier:0` only from the automated six-point check (under 1,000 lines; no protobuf, migration, infra or CI, auth, audit or monitoring change). Unknown is never `tier:0` (guardrails G7).
   - Flags: `flag:security`, `flag:migration`, `flag:perf`. Add only. Nobody removes a flag.
4. **Pick the outcome.**
   - Ready: add `station:spec`, keep the card in Todo (or Triage if the team has it on).
   - Needs info: post the specific questions, what is already established, and who must answer. Not "please add details".
   - Needs the owner: one decision, options, evidence, recommended answer.
   - Not doing it: say why in plain words. Canceling needs the owner's yes.
5. **Uncertain route?** Run `kojo-grill` first.

## Write the brief to last

Describe behavior and contracts, not file paths or line numbers, because those go stale while a card waits. Say what must be true when it is done.

## Post format (every post)

What happened, why, the evidence link, what is next, what is needed from the owner. Ids and labels only inside sentences that explain them.

**Triage table on every new card (guardrails G10):** Type, Route, Severity, Confidence (reproduced? root cause traced to a line?), Effort, Impact, Next step.

## Restate first

Before labeling, restate in two lines what you think the owner wants, the problem behind it, and the smallest change that would meet it. If the restatement could be wrong in a way that changes the route, ask one question. Open every brief you hand to the next station with that goal.

## Never

Write specs, code or findings. Answer a decision for the owner. Treat another agent's yes as the owner's. Message anyone outside the card without the owner's yes. Put secrets or raw customer text on a card.
