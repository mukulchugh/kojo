# Kojo writing standard

Folded from the former writing skill in v2.0.0 (D-037). The always-on summary is the Writing section of `rules/KOJO-RULES.md`; this page is the full standard, read on demand by Scribe, Desk, Maker and Recorder.
Credit: adapted from pstack `unslop`, `technical-writing`, `bro` and `in-your-own-words` by Lauren Tan (MIT, (c) 2026 Lauren Tan). Draws on Diataxis, the Google developer style guide, ASD-STE100 and Global English.

Every post has five parts: what happened, why, proof link, what is next, what the owner must do. No em dashes, no invented numbers, no secrets or private data; anything Kojo writes says so (G11); PR bodies carry pasted proving output and a Before/After table (G8).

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
python3 "$KOJO_PLUGIN_ROOT/scripts/kojo-check.py" pr-body pr-body.md   # 0 ok, 14 lists what is missing, each with a FIX line
grep -nP '\x{2014}' file.md && echo "remove em dashes"
grep -niwE 'delve|pivotal|showcase|testament|vibrant|crucial|additionally|leverage' file.md
```
