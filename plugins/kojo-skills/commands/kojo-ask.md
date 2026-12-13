---
name: kojo-ask
description: Ask which Kojo skill fits the situation. Routes you to the right station skill.
---

Pick the one best skill for the user's situation and say why in one line. Then load it.

- New ask, bug report or alert: `kojo-intake-triage`
- Vague, risky or large idea: `kojo-grill`
- Classified card, needs a spec: `kojo-spec-freeze`
- Spec too big for one lane: `kojo-card-split`
- Frozen spec, build it: `kojo-build`
- Something is broken or slow: `kojo-diagnose`
- Need facts or a prototype: `kojo-inquiry`
- PR SHA to review: `kojo-review`
- Prove criteria on the preview: `kojo-witness-proof`
- Which tokens, primitives or motion for a UI card: `kojo-design-system`
- Building a UI change with all its states: `kojo-ui-craft`
- Reviewing or proving a UI diff (tokens, WCAG AA, dark, mobile): `kojo-design-review`
- All PASS, owner must decide: `kojo-merge-packet`
- Codebase is hard to change: `kojo-architecture-sweep`
- Passing work on: `kojo-handoff`
- Same mistake twice, or a Kojo skill or rule change to prove: `kojo-lessons`
- Parallel subagents wanted: `kojo-fanout`
- PR merged, docs and decisions must be logged: `kojo-docs-pr`
- Fresh repo: `kojo-setup`

Engineering rules and the writing standard are always on in `KOJO-RULES.md`; the full tables are `docs/principles.md` and `docs/writing.md`. A station loads only skills on its menu in KOJO-RULES.md.
