---
name: kojo-inquiry
description: "Use when a KOJO card needs facts or a design answer before a spec: research a question against primary sources and write a cited brief, or build a throwaway prototype to answer a state, logic or UI question."
---

# Kojo Inquiry

Station: Inquiry (primary), Spec and Maker (when they need a quick prototype).
Credit: adapted from mattpocock/skills `research` and `prototype` (MIT, (c) 2026 Matt Pocock). Two modes in one skill. Prototype branch rules changed to fit Kojo. Also adapted from pstack `how`, `why`, `teach`, `investigation` and `prototype` playbook (MIT, (c) 2026 Lauren Tan).

Goal: an answer the owner can trust, with the evidence attached, in plain words.

## Pick the mode

- **Brief:** the question is about facts (an API, a library, a competitor, a regulation, a cost, how the code works).
- **Prototype:** the question needs something runnable (does this state model feel right, what should this UI look like).

## Brief mode

1. State the question and what decision it feeds.
2. Go to **primary sources**: official docs, source code, specs, first-party APIs, the repo itself. Follow each claim back to the source that owns it.
3. Read-only connectors are fine (PostHog, Vercel, Linear, GitHub, Granola, docs). Never change anything with them. Slack is read only.
4. Write one cited Markdown file where the repo keeps such notes (match the convention). Every claim carries its source, with date or version. Mark anything unverified as unverified.
5. Post on the card: the answer first in two lines, the confidence, the file link, what is next, what is needed from the owner. End with a `Sources:` line.

## Prototype mode

1. Name the one question it answers. Say it at the top of the prototype.
2. **Logic question:** one self-contained HTML file with buttons that push the state through hard cases and print the full state after each step. **UI question:** several radically different variants on one route, switched by a URL param.
3. Throwaway from day one: clearly named as a prototype, in memory only, no polish, no tests. If a database is involved, use a scratch one named for wiping. Never production.
4. Keep it as a primary source on branch `kojo/KOJO-<id>-proto-<slug>` cut from the latest origin/staging. **Never open a PR to merge it.** Fold the validated decision into the real work (via Spec), and link the branch from the card.
5. Post the verdict and the question it settled in plain words.

## Explain mode (how, why, teach)

Read-only. Produces a cited explanation, not a code change.
- **How:** how does X work, where should this live, which layer owns it. One read-only subagent explores and writes an explanation a senior engineer new to the area can use to start working. Present it with light edits only. If scope is ambiguous, state your reading and go.
- **Why:** answer from the record, not the code. Read the commits and PR discussions that introduced the thing and each later change. Cite what the authors wrote, mark your own inferences as inferences, say what the record does not answer.
- **Teach:** blend how and why into one plain account at the reader's pace: what it is, how it works, why it is built that way. Define the thing first, build up with a series of small diagrams, no quizzes. Keep the confidence words from the why findings.
- A recommendation between options gets a trade-offs table and your honest pick. Push back if the premise is wrong.
- No PR. If the answer leads to a code change, hand back to Desk to route a card.

## Never

Present a secondary write-up as primary evidence. Read raw customer text without the redacted brief. Ship prototype code to staging. Let subagents write to Linear. Put secrets in the file.
