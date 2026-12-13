# Kojo Lessons: procedure

Loaded on demand from `SKILL.md` (v2.0.0 keeps `SKILL.md` under 80 lines, #23). The contract, checks and stop rules in `SKILL.md` win over this page.

## Steps

1. **Find repeats.** Group mistakes into classes. Cite the cards.
2. **Pick the level:** architecture (one owner per state, one way per task) > types > a lint or CI check whose error names what to use instead (fail only new uses if the pattern is common) > a behavior test > prose with one failure example.
3. **Prove it.** Show the new check failing on a real past mistake and passing on the fix. Same command locally and in CI.
4. **Keep the rule table** (rule, what enforces it). A rule nothing enforces is a repeat.
5. **Weekly audit (G12):** owner corrections per card, human PR comments per Kojo PR, zero-human-input cards, delivery time, defect rate; regrade `quality.md` A to D per domain; monthly agent-readiness score (style, build, tests, docs, dev env, observability, security, task discovery). Drops become proposals. A review comment seen twice becomes a proposed rule; gates that repeat across stations get a deletion proposal.
6. **Prune prose.** Delete always-on text that restates code; keep a rule or skill only if it beats an unmodified control on the same tasks, graded blind by another vendor.
7. **Propose, do not apply.** Kojo's own skills, rules, hooks and prompts change through a PR to the Kojo repo that the owner merges.

## v2.0.0 additions

### Feedback hook (#16)
Every Kojo skill ends with a Feedback line. A station that hit wrong or missing guidance posts on the card: skill name, the line, what happened, run link. Recorder collects these weekly; two hits on one line make a lessons class.

### Gate for model-written skills (#28)
SkillsBench measured model-written skills at 8.1 to 11.5 points worse than no skill. So: run `evals/behavioral/` recipes with and without the change on held-out scenarios, k=5 runs each, and report pass^k (all k pass) for both. Ship only if pass^k improves and no held-out case regresses. The owner reviews the diff on the Kojo PR.

### Unused-skill retirement (#33)
Weekly: `kojo-check.py unused --log <usage.jsonl> --days 30` lists Kojo skills with no load in 30 days (exit 18). Each becomes a retirement proposal (fold into a sibling or `KOJO-RULES.md`), never an automatic delete.

### Model releases (#33)
When a station's model changes, rerun the trigger suite and the behavioral recipes (pass^k) before the switch; a drop is a `needs-owner` note with both numbers.
