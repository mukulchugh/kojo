---
name: kojo-writing
description: "Use when writing or editing anything a person will read: PR descriptions, card posts, docs, READMEs, release notes, merge packets, or when a message needs restating in plain words. Applies plain-language, structure and anti-slop rules."
---

# Kojo Writing

Station: Scribe (primary), Desk, Maker (PR bodies), Recorder.
Credit: adapted from pstack `unslop`, `technical-writing`, `bro` and `in-your-own-words` by Lauren Tan (MIT, (c) 2026 Lauren Tan). Rewritten for Kojo. Technical writing standards in that source draw on Diataxis, the Google developer style guide, ASD-STE100 and Global English.

Goal: a tired reader understands it on the first read.

## Always

- The five parts: what happened, why, the proof link, what is next, what the owner must do.
- Plain words, short sentences, one idea each. Use "use", not "utilize". Active voice, name the actor.
- Real names: the actual file, flag, command, card. Not a synonym.
- Say what is unverified. Be specific: not "schema changes can cause issues", but "a column rename fails the build".
- Restate when asked ("say that plainly"): same facts, no jargon, like one person talking to another.

## Cut these AI tells

Trailing "-ing" phrases that add no fact. Vague attributions ("experts say"). Words like additionally, crucial, delve, enhance, foster, landscape, pivotal, showcase, testament, vibrant. "Serves as" for "is". "Not just X but Y". Forced groups of three. Em dashes (Kojo bans them). Chatbot openers and closers. Praise openers. Generic conclusions. Stacked hedges (one "may" at most). Metaphor nouns (substrate, surface, harness, north star, flywheel). Bold labels that repeat their line. Decorative emoji.

## Docs: pick one mode

- **Tutorial:** learning by doing, every step shows a result.
- **How-to:** steps to a goal, action only.
- **Reference:** dry facts for lookup.
- **Explanation:** why, with context and trade-offs.

Do not mix modes in one page. Split and link. Docs must match what shipped: every count or tree claim is true at the commit that lands it, and says the command that regenerates it.

## Instructions

One instruction per sentence. Put the condition before the step. Keep "the" and "a". One word per thing. Numbered lists for sequences, bullets otherwise. Sentence case headings.

## PR body (40 lines at most)

Title `type(scope): subject`. Headings in order, empty ones dropped: `Why`, `What changed`, `Scope`, `Tradeoffs` (only alternatives a reviewer would ask about), `Blast Radius`, `Verification`. Add the card link and tip SHA. Long logs go in a file or a comment, linked.
Also required: a Before/After evidence table with pasted proving output (guardrails G8), and a "Written by Kojo (station)" footer plus the `agent-authored` label (guardrails G11).

## ADHD-scannable

Urgent item first. Short bold titles. One next step per item. Detail collapsed or linked.

## Never

Put secrets or private data in public text. Invent a number. Paste raw logs into a post.
