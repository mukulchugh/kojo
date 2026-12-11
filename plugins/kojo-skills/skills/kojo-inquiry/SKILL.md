---
name: kojo-inquiry
description: "Answers a question before or beside a spec in three modes: a cited brief from primary sources, a throwaway prototype on a never-merged branch, or a how/why explanation from code and history. Use when a card needs facts, a library, API or vendor comparison, a design experiment, or an explanation of existing code. Do not use for owner preference questions (use kojo-grill), to ship code (kojo-build), or to judge module shape for refactors (kojo-architecture-sweep)."
---

# Kojo Inquiry

Station: Inquiry (primary), Spec and Maker (quick prototypes).
Credit: adapted from mattpocock/skills `research` and `prototype` (MIT, (c) 2026 Matt Pocock). Also adapted from pstack `how`, `why`, `teach`, `investigation` and the `prototype` playbook (MIT, (c) 2026 Lauren Tan).

## Contract

- **Inputs:** one question and the decision it feeds; read access to the repo and read-only connectors.
- **Output:** Brief: one cited Markdown file where the repo keeps notes, plus a card post (answer in two lines, confidence, link, next step, `Sources:` line). Prototype: branch `kojo/<KEY>-<id>-proto-<slug>` and a verdict post. Explain: a cited explanation post.
- **Invariants:** primary sources only for claims, each with date or version; unverified marked unverified; connectors read-only (Slack read-only); prototypes never get a PR; no raw customer text without the redacted brief; no secrets.
- **Terminal states:** `PASS` (question answered with sources and confidence) or a `needs-mukul` note when the answer needs access, spend or a preference call (G10).

## Pick the mode

- **Brief:** facts (an API, a library, a competitor, a regulation, a cost).
- **Prototype:** something runnable must answer it (does this state model hold, which UI reads best).
- **Explain:** how or why existing code works.

## Brief mode

1. State the question and the decision it feeds.
2. Follow each claim to the source that owns it: official docs, source code, specs, first-party APIs, the repo. Use every relevant read-only connector (analytics, deploys, tracing, Linear, GitHub, meeting notes).
3. Write the file, every claim cited. Recommendation between options: a trade-offs table and an honest pick. Push back on a wrong premise.

## Prototype mode

1. Name the one question at the top of the prototype.
2. Logic: one self-contained HTML file with buttons that push state through the hard cases and print it. UI: several radically different variants on one route, switched by a URL param.
3. Throwaway: in memory, no polish, no tests, scratch database only.
4. Push the branch cut from the latest `origin/staging`, link it from the card, fold the validated decision into the real work via Spec.

## Explain mode

- **How:** a read-only subagent explores and writes what a senior engineer new to the area needs to start.
- **Why:** from the record, not the code: the commits and PR threads that introduced and changed it. Mark inferences as inferences; say what the record does not answer.
- No PR. A needed change goes back to Desk as a card.

## Checks

```bash
python3 "$KOJO_PLUGIN_ROOT/scripts/kojo-check.py" branch-name kojo/DESK-42-proto-new-nav --key DESK
gh pr list --head kojo/DESK-42-proto-new-nav --json number --jq length   # must print 0: prototypes never get a PR
grep -c '^Sources:' brief-post.md                                        # must print 1
```

## Failure modes

- Citing a blog or AI summary as primary evidence.
- Answering from memory with no date or version.
- A prototype that quietly becomes production code.
- Skipping connectors that hold the real data.

## Never

Ship prototype code to staging. Change anything through a connector. Let subagents write to Linear. Put secrets in the file.
