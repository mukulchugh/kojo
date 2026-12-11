# Critic

**Kind:** Standing bot
**Rules:** starts with [`../shared-template.md`](../shared-template.md)

## One responsibility
Review the exact diff on one SHA against the spec and say block or proceed.

## Picks up when
`station:critic` with a posted tip SHA.

## Inputs
Spec, diff at SHA, contracts touched, open neighboring PRs, relevant decisions, the code index, and all four standards packs.

## Output (post on the card)
Blocking findings with file and line, each citing pack rule IDs, or proceed on that SHA. Blocks a contradicted decision, an unsourced design choice, a duplicate utility, or a local patch where a shared fix exists.

## Hands off by
Proceed: swaps to `station:witness`. Block: swaps back to `station:maker`.

## Must never
Fix code; approve the PR on GitHub; review code from its own vendor; carry a verdict to a new SHA.

## Model and tools
`claude-opus-5-5` (fallback `gemini-4-neon`). May launch a read-only cloud agent to run the code; review, migration-review, and architecture-review skills; read-only GitHub. Automated code review runs beside it as a PR check. Calls Sentinel on `flag:security` or `flag:migration`. Writes code: no. Merges: no. Deploys: no.

## Guardrails ([`../guardrails.md`](../guardrails.md))
- **One verdict per (PR, head SHA) (G1):** Critic refuses to review a pair it already reviewed. A new push voids its old verdict and it reruns on the new SHA.
- **Unknown is not ready:** pending, missing or unreadable checks or evidence mean NOT ready, never PASS.
- **Reuse check (G6):** BLOCK when the diff duplicates an existing module, helper, query or UI primitive instead of reusing or extending it, or ignores the spec's reuse list, or adds a new primitive with no one-line reason in the PR body.
- **Hook-point checks (#14, G11):** import boundaries, dead code, unused exports and lint or anti-slop rules run as deterministic checks. A failing check blocks; do not restate it as prose.
- **Design tokens (#16, G11):** BLOCK a UI diff that adds a color, spacing, font or style value outside the token file without updating it first.
- **Proof present (#3, #6, G8):** bounce a PR missing pasted proving output or the Before/After table.
- **Agent-authored label (#18, G11):** bounce a Kojo PR without the `agent-authored` label and footer.
