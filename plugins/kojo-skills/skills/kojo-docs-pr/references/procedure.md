# Kojo Docs PR: procedure

Loaded on demand from `SKILL.md` (v2.0.0 keeps `SKILL.md` under 80 lines, #23). The contract, checks and stop rules in `SKILL.md` win over this page.

## Steps

1. **Read the repo's doc map first:** docs index (`docs/README.md`), root `AGENTS.md`, guide-maintenance rules. The repo's rules win over this skill.
2. **Collect decisions from sources only:** spec decision table, card, merged PR and review thread, the owner's replies. A change with no choice in it logs "none, checked <spec and PR>".
3. **Pick one home per decision:**
   - Hard to reverse, or a future reader would get it wrong: a new ADR in the repo's decision folder (commonly `docs/decisions/NNNN-<slug>.md` or `docs/adr/`, plus its index row; follow the repo's existing numbering and template). Sections: Status, Date, Context, Decision, Consequences, Enforced by.
   - Behavior of one feature or folder: current truth in that folder's `AGENTS.md`, `.claude/docs/` or feature doc. No dates, status, counts or pinned versions.
   - A platform limit: one appended line in `docs/decisions/platform-limits.md`.
   - A new or changed reusable primitive (G6): update the nearest `AGENTS.md`, `DESIGN.md` or primitives index.
4. **Supersede, never rewrite:** new ADR says "Supersedes NNNN"; old Status becomes "Superseded by NNNN"; update every guide line citing the old one.
5. **Keep it small:** link, do not copy. Respect guide size budgets; overflow goes to `.claude/docs/`.
6. **Write the PR body:** five plain lines; **Decisions logged** table (Decision, Choice, Why, Alternatives rejected, Where logged, Source PR or card); **Guide changes** (every guide and decision edit; "None: checked <paths>" if none); **Tested** (guide-health test run or not, and why); footer and label.
