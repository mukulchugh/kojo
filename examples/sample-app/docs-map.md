# sample-app doc map (for Scribe)

**Source:** `your-org/sample-app` on `staging`, read 2026-12-12. Read-only. If the repo changes this layout, the repo wins: re-read `docs/README.md` and `AGENTS.md` before each docs PR.

## Where each kind of doc lives

| Kind | Home | Rule |
|---|---|---|
| Repo-wide rules | `AGENTS.md` (root) | Authority when another doc disagrees. `CLAUDE.md` only imports it. |
| Folder rules and gaps | `<folder>/AGENTS.md` plus one-line `CLAUDE.md` containing only `@AGENTS.md` | Loads when working in that folder. New source folders need one. |
| Procedures and deep detail | `.claude/docs/*.md` (for example `architecture.md`, `engineering-rules.md`, `testing.md`, `gotchas.md`, `slack-coverage.md`) | Never `@`-import. Overflow from a full guide goes here with a "read before you change" pointer. |
| Decisions that are hard to reverse | `docs/decisions/NNNN-<slug>.md`, indexed in `docs/decisions/README.md` | ADRs. Latest at read time: 0085. |
| Platform limits found along the way | `docs/decisions/platform-limits.md` | One line per limit, append only. |
| Feature and domain docs | `docs/*.md`, `apps/sample-app/docs/*.md` | Each has a "read when" line in `docs/README.md`. |
| Retired docs | `docs/archive/` | Mirrors the original paths. |
| UI rules and tokens | `DESIGN.md` | Read when building UI. |
| Terms | `GLOSSARY.md` | |
| Review rules | `.claude/review-rules/*.md` (rule 15 covers guides and ADRs) | |
| PR text | `.github/pull_request_template.md` (Kojo PRs: `.github/PULL_REQUEST_TEMPLATE/merge-packet.md`) | "Guide changes" section is required. |
| Release notes | GitHub Release, one line per PR, written by the Release workflow | `CHANGELOG.md` stops at 1.40.x. Scribe never writes it. |

Index of everything: `docs/README.md` ("read when ..." per doc, plus Folder guides, Agents and AI and other sections).

## ADR format (repo's own, `docs/decisions/README.md`)

```
# ADR-NNNN: <decision in one line>

**Status:** Proposed | Accepted (who decided, date) | Superseded by NNNN
**Date:** YYYY-MM-DD
**Supersedes:** (only when it does)

## Context
## Decision
## Consequences
## Enforced by    (tests, lint, hooks that hold it)
## Not decided here  (optional)
```

Rules from the repo:
- Never rewrite an accepted ADR's decision. A new ADR says "Supersedes NNNN"; the old Status becomes "Superseded by NNNN". Typo and link fixes are fine.
- Take the next number when the PR merges. Two open PRs on one number: the later merge renumbers.
- In the same PR, update every guide line that cites the old ADR and list those edits under "Guide changes".
- The person who asked for the work confirms a new or superseding ADR before merge.
- Guides state current truth only: no dates, "in progress", status, pinned versions or counts. Status goes in the PR, decisions in `docs/decisions/`, history in git.
- Facts (paths, names, closed gaps) are fixed directly. A new or changed rule is proposed under "Guide changes" and applied after confirmation.
- Size budgets (test `apps/sample-app/gate-baseline/agent-guides.test.ts`): root 10,000 characters, app guide 5,000, other guides 8,000, pointer guides 600, each chain under 24,000 bytes.

## What Scribe did before D-036 (checked on #5009, #5006, #4997)

- Edited one or two files: `.claude/docs/*.md` or a folder `AGENTS.md`.
- PR body used only the five Kojo lines (What happened, Why, Proof, What's next, Needed from the Owner).
- No "Guide changes" section, no decision record, no `agent-authored` label, no "Written by Kojo (Scribe)" footer on those PRs.
- Result: behavior changes were documented, but the decision and its reason were not logged, and the repo's required PR section was missing.
