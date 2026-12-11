---
name: kojo-writing
description: "Applies Kojo's plain-language, anti-slop and structure rules to anything a person reads: PR bodies (40 lines, Before/After table, pasted proof, agent-authored footer), card posts, docs, READMEs and packets, and restates text plainly on request. Use when writing or editing human-facing text, or when asked to say something plainly. Do not use for decision logging in docs PRs (use kojo-docs-pr) or for the merge packet's content rules (kojo-merge-packet)."
---

# Kojo Writing

Station: Scribe (primary), Desk, Maker (PR bodies), Recorder.
Credit: adapted from pstack `unslop`, `technical-writing`, `bro` and `in-your-own-words` by Lauren Tan (MIT, (c) 2026 Lauren Tan). Its standards draw on Diataxis, the Google developer style guide, ASD-STE100 and Global English.

## Contract

- **Inputs:** the facts to say and the reader.
- **Output:** text that passes the checks below; a PR body in the format below.
- **Invariants:** every post has the five parts (what happened, why, proof link, what is next, what the owner must do); no em dashes; no invented numbers; no secrets or private data; anything Kojo writes says so (G11); PR bodies carry pasted proving output and a Before/After table (G8).
- **Terminal states:** `PASS` (checks pass) or `needs-mukul` when a fact needed for the text is unknown and only the owner has it.

## Always

- Plain words, short sentences, one idea each. Active voice; name the actor.
- Real names: the actual file, flag, command, card.
- Say what is unverified. Be specific ("a column rename fails the build", not "schema changes can cause issues").
- ADHD-scannable: urgent item first, short bold titles, one next step per item, detail collapsed or linked.

## Cut these AI tells

Trailing "-ing" phrases with no fact. Vague attributions. Additionally, crucial, delve, enhance, foster, landscape, pivotal, showcase, testament, vibrant. "Serves as" for "is". "Not just X but Y". Forced groups of three. Em dashes. Chatbot openers and closers. Praise openers. Generic conclusions. Stacked hedges. Metaphor nouns (substrate, north star, flywheel). Bold labels that repeat their line. Decorative emoji.

## Docs: one mode per page

Tutorial (learn by doing), how-to (steps to a goal), reference (facts for lookup), explanation (why and trade-offs). Split and link instead of mixing. Every count or tree claim is true at the commit that lands it.

## PR body (40 lines at most)

Title `type(scope): subject`. Headings in order, empty ones dropped: Why, What changed, Scope, Tradeoffs, Blast Radius, Verification. Then:

```
| Criterion | Before | After | Proof |
|---|---|---|---|
| C1 | <failing output captured while reproducing> | <passing output on the head SHA> | <run link or screenshot> |
```

Paste each proving command's real output in a fenced block. Card link and head SHA. Footer `Written by Kojo (<Station>)` and the `agent-authored` label. Long logs go in a linked file or comment.

## Checks

```bash
python3 "$KOJO_PLUGIN_ROOT/scripts/kojo-check.py" pr-body pr-body.md   # 0 ok, 14 lists what is missing
grep -nP '\x{2014}' file.md && echo "remove em dashes"
grep -niwE 'delve|pivotal|showcase|testament|vibrant|crucial|additionally|leverage' file.md
```

## Failure modes

- A 120-line PR body that hides the one risk.
- "Tests pass" with no pasted output.
- Rewording a technical name into a friendlier synonym the reader cannot search for.

## Never

Put secrets or private data in public text. Invent a number. Paste raw logs into a post.
