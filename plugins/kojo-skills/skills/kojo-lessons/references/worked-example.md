# Worked example: Scribe docs PRs missing Guide changes

> **A/B:** loaded on demand, never inline (#35 supersedes #13). Recorder compares runs with and without this file on the skill's eval before keeping it.
> **Status:** illustrative. A typical Next.js monorepo (`apps/web`, `packages/ui`) whose folder `AGENTS.md` lists known gaps; names and numbers are examples.


1. **Repeat found:** 3 Scribe PRs in a row skipped the repo's required Guide changes section and logged no decisions. Class: "docs PR body misses required repo sections". Count 3, so it qualifies (G5).
2. **Level:** a check, not prose. `kojo-check.py pr-body --docs` now fails on a missing Decisions logged table or Guide changes section.
3. **Proof:** run the check on the body of #801: exit 14 with "missing: section Guide changes". Run it on a fixed body: exit 0.
4. **Decision cases (G5):** the three real bodies are the failing fixtures; one compliant body is the passing fixture, all in `golden/`.
5. **Model-written gate (#28):** the rule text was model-drafted, so it shipped only after the owner reviewed the Kojo PR and the eval showed the check catching 3 of 3 bad bodies with 0 false alarms on the good one.

**What did not run:** no check yet for the `agent-authored` label on docs PRs; candidate for the next class.
