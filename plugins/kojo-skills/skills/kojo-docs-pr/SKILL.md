---
name: kojo-docs-pr
description: "Writes the Scribe docs PR after a Kojo PR merges to staging and logs every decision that change made in the repo's own homes (Proposed ADR plus index row, folder AGENTS.md or guides, platform-limits file), with Decisions logged and Guide changes sections in the PR body. Use when a PR merged to staging, or when a merged change added or changed a reusable primitive and the map must stay true. Do not use for unmerged work, to edit an accepted ADR, CHANGELOG or release notes, or for general prose edits (use kojo-writing)."
---

# Kojo Docs PR

Station: Scribe.
Credit: Kojo original. Follows the target repo's own doc rules (G9, decision D-036).

## Contract

- **Inputs:** the merged PR and its review thread; the frozen spec's decision table; the card and the owner's replies; the repo's doc map (for `quivly-app`: `docs-map-quivly-app.md` in the Kojo config).
- **Output:** one docs PR into `staging` from `kojo/<KEY>-<id>-docs-<slug>`, and a card post with the PR link, decisions logged, and any ADR waiting on the owner.
- **Invariants:** decision logging in every docs PR (D-036); reasons come only from sources, never invented ("reason not recorded" otherwise); new or superseding ADRs are `Proposed`, never `Accepted`; accepted ADRs are never edited, only superseded; the primitives map stays true (G6); `agent-authored` label and "Written by Kojo (Scribe)" footer (G11); never touch `CHANGELOG.md` or release notes.
- **Terminal states:** `PASS` (docs PR open, body check exit 0) or `needs-mukul` (any new rule or ADR marked "needs the owner's confirmation").

## Steps

1. **Read the repo's doc map first:** docs index (`docs/README.md`), root `AGENTS.md`, guide-maintenance rules. The repo's rules win over this skill.
2. **Collect decisions from sources only:** spec decision table, card, merged PR and review thread, the owner's replies. A change with no choice in it logs "none, checked <spec and PR>".
3. **Pick one home per decision:**
   - Hard to reverse, or a future reader would get it wrong: a new ADR in the decision folder (`quivly-app`: `docs/decisions/NNNN-<slug>.md` plus its row in `docs/decisions/README.md`). Sections: Status, Date, Context, Decision, Consequences, Enforced by.
   - Behavior of one feature or folder: current truth in that folder's `AGENTS.md`, `.claude/docs/` or feature doc. No dates, status, counts or pinned versions.
   - A platform limit: one appended line in `docs/decisions/platform-limits.md`.
   - A new or changed reusable primitive (G6): update the nearest `AGENTS.md`, `DESIGN.md` or primitives index.
4. **Supersede, never rewrite:** new ADR says "Supersedes NNNN"; old Status becomes "Superseded by NNNN"; update every guide line citing the old one.
5. **Keep it small:** link, do not copy. Respect guide size budgets; overflow goes to `.claude/docs/`.
6. **Write the PR body:** five plain lines; **Decisions logged** table (Decision, Choice, Why, Alternatives rejected, Where logged, Source PR or card); **Guide changes** (every guide and decision edit; "None: checked <paths>" if none); **Tested** (guide-health test run or not, and why); footer and label.

## Checks

```bash
KC="python3 $KOJO_PLUGIN_ROOT/scripts/kojo-check.py"
$KC pr-body --docs pr-body.md                          # 0 ok, 14 missing Decisions logged, Guide changes or footer
git diff --name-only origin/staging...HEAD | grep -x 'CHANGELOG.md' && echo "remove CHANGELOG edit"
git diff origin/staging...HEAD -- 'docs/decisions/*.md' | grep -E '^\+.*Status: *Accepted' && echo "ADR must stay Proposed"
bun test apps/quivly-app/gate-baseline/agent-guides.test.ts   # quivly-app guide budgets
```

## Failure modes

- Inventing a plausible reason for a decision nobody recorded.
- Editing an accepted ADR instead of superseding it.
- Skipping the Guide changes section because "nothing changed" (write "None: checked <paths>").
- Documenting work that has not merged to staging.

## Never

Merge. Mark an ADR Accepted. Write a rule change as settled fact. Touch `CHANGELOG.md`.
