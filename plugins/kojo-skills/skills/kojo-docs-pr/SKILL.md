---
name: kojo-docs-pr
description: "Use when a PR has merged to staging and the docs must be brought in line: writes the docs PR and logs the decisions the merged change made (what, why, alternatives rejected, source) in the repo's own decision log and guides, with a Decisions logged table and Guide changes section in the PR body."
---

# Kojo Docs PR

Station: Scribe.
Credit: Kojo original. Follows the target repo's own doc rules (guardrails G9, decision D-036).

Goal: the docs say what shipped, and the reason behind each choice is written down where the repo keeps decisions.

## Steps

1. **Read the repo's doc map first.** Open its docs index (for example `docs/README.md`), root `AGENTS.md`, and any guide-maintenance doc. The repo's rules win over this skill. For `quivly-app`, see `docs-map-quivly-app.md` in the Kojo config.
2. **Collect the decisions.** Sources only: the frozen spec's Decision, Choice, Rationale rows, the card, the merged PR and its review thread, and the owner's replies. Never invent a decision or a reason; if the reason is unknown write "reason not recorded" and ask Desk. A change with no choice in it (plain fix, rename) logs "none, checked <spec and PR>".
3. **Pick the home for each decision.**
   - Hard to reverse, or a future reader would get it wrong: a new ADR in the repo's decision folder (for `quivly-app`: `docs/decisions/NNNN-<slug>.md` plus its row in `docs/decisions/README.md`). Format: Status, Date, Context, Decision, Consequences, Enforced by. Status is `Proposed`; never write `Accepted`.
   - Behavior or tradeoff of one feature or folder: current truth in that folder's `AGENTS.md` or the matching `.claude/docs/` or feature doc, linking the ADR if there is one. No dates, status, counts or pinned versions.
   - A platform limit: one appended line in the repo's limits file (`docs/decisions/platform-limits.md`).
   - A new doc: add its "read when" line to the docs index.
4. **Never rewrite a decision.** To change an accepted ADR, add a new one that says "Supersedes NNNN", set the old Status to "Superseded by NNNN", and update every guide line that cites the old one.
5. **Keep it small.** One home per fact: link, do not copy. Respect the guide size budgets; overflow goes to `.claude/docs/`. Never touch `CHANGELOG.md` or the release notes.
6. **Write the PR body.**
   - The five plain-language lines: what happened, why, proof link, what's next, what is needed from the owner.
   - **Decisions logged** table: Decision, Choice, Why, Alternatives rejected, Where logged, Source PR or card.
   - **Guide changes:** every `AGENTS.md`, decision and `.claude/docs` edit. Facts fixed directly; any new or changed rule or new or superseding ADR is marked "needs the owner's confirmation". If nothing: "None: checked <paths>".
   - **Tested:** the guide-health test (`bun test apps/quivly-app/gate-baseline/agent-guides.test.ts`) run or not run, and why.
   - Label `agent-authored` and the "Written by Kojo (Scribe)" footer.
7. **Post on the card:** the docs PR link, the decisions logged, and any ADR waiting on the owner.

## Never

Merge, mark an ADR Accepted, edit an accepted ADR's decision, write a rule change as a fact, invent a reason, or document anything not merged to staging.
