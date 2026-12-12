# Worked example: grill the design skills ask

> **A/B:** loaded on demand, never inline (#35 supersedes #13). Recorder compares runs with and without this file on the skill's eval before keeping it.
> **Status:** illustrative. The owner asks: "adopt all and add comprehensive design skills" for a Kojo install used across several repos.


**Round 1 (whole frontier at once):**

Q1. Scope: should design skills target one product's design system or any repo Kojo adopts?
Recommended: any repo. The skills discover each repo's own design doc, token file and component library at run time, and repo-only rules live in the repo's `kojo.json`, because one hardcoded design system would mislead every other repo.

Q2. Overlap: fold the existing ui-quality skill into the new ones?
Recommended: yes, fold it, because look-alike skills drop routing accuracy (arXiv 2605.16508) and its floor fits the craft and review skills.

Q3. Proof bar: require screenshots in dark mode too?
Recommended: yes, desktop and mobile in light and dark, because the repo ships both themes and a missing dark pair is the most common visual bug.

Q4. Who measures contrast, Critic or Witness?
Recommended: Witness on the preview (blind), Critic audits tokens in the diff, because G8 keeps Witness away from the code.

**Facts looked up, not asked:** where tokens live (the repo's `globals.css` or token file), whether React Compiler is on (read `next.config.js`).
**For the log (D-036):** Q2 is hard to reverse in routing terms, so it is a decision-table row.
**What did not run:** no glossary change needed.
