# Kojo Inquiry: procedure

Loaded on demand from `SKILL.md` (v2.0.0 keeps `SKILL.md` under 80 lines, #23). The contract, checks and stop rules in `SKILL.md` win over this page.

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
