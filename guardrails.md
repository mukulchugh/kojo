# Kojo guardrails (from open-source factories)

**What:** 6 rules Kojo copied from real open-source factory code on 2026-12-11.
**Why:** each one closes a gap that caused loops, double work or false "ready" claims elsewhere.
**Source:** [examples/quivly/research/oss-software-factories.md](examples/quivly/research/oss-software-factories.md) (commit-pinned links).
**Status:** part of the generic core. Quivly adopted these as D-024 to D-029 ([examples/quivly/decisions.md](examples/quivly/decisions.md)).
**Never changes:** no auto-merge, PRs target `staging`, the Owner alone merges, releases and runs migrations, LIVE is never PASS.

---

## G1. Ready means proven on one head SHA

- **One rule decides:** `readyForOwner(card, sha)`. Desk sends a merge packet only when it is true.
- **True only when all hold on the same `sha`:**
  - `sha` is the PR's current head, and the PR base is `staging`.
  - The branch contains the latest staging HEAD.
  - Critic proceed, Sentinel clear (when flagged), Witness PASS on every criterion.
  - Every required check finished green.
  - No unresolved review threads, no merge conflict, no stop flag (G4).
- **Unknown counts as NOT ready.** Pending, missing or unreadable CI is a blocker. LIVE is never PASS.
- **Reviews key on (PR, head SHA).** Critic, Witness and Sentinel refuse to review the same pair twice.
- **A new push kills old verdicts.** Every gate reruns on the new SHA.
- **Copied from:** Composio Agent Orchestrator `MergeReadiness.ReadyToMerge` and `ErrHeadAlreadyReviewed`.

## G2. Maker's PR shepherd exits with a reason code

- **What:** after opening the PR, Maker runs a watcher bound to the head SHA. It polls checks and reviews (about every 10s) and exits with one code.
- **Exit codes and next step:**
  - **0** all checks green on the SHA: hand off to gates (never merge).
  - **2** review feedback (human or bot): fix it, counts toward the review budget (G3).
  - **3** checks failed, or no checks appeared after 120s: fix CI, counts toward the CI-fix cap (G3).
  - **4** head SHA changed: stop, restart every gate on the new SHA.
  - **5** merge conflict: rebase on latest staging by intent (kojo-build step 4).
- **Checks are deduped by name,** latest run wins. GitHub calls retry with backoff on rate limits.
- **No merge step.** Symphony's watcher squash-merges at the end. Kojo removed that part. the Owner is the only merge gate.
- **Copied from:** OpenAI Symphony `land_watch.py`.

## G3. Each failure is sent once, with hard caps

- **Failure signature:** (check name, commit SHA, status, log tail). Dedup key = card + SHA + signature.
- **Re-send only when the signature changes.** The same failure never wakes Maker twice.
- **State is saved per PR,** so a restart does not resend. Send first, then save: a crash costs one extra nudge, never a lost one.
- **Caps (per PR):**
  - Review-comment fix rounds: **3**.
  - `[ci-fix]` commits: **3**.
- **At a cap:** Maker stops and posts a plain "needs the Owner" note: what failed, the 3 tries, the proof links, what it needs.
- **Why both:** a new signature on each push could loop forever without a cap.
- **Copied from:** Composio `ciFailureSignature` and `sendOnce`; Ona Memo's `[ci-fix]` cap of 3.

## G4. Durable queue guards

- **Backoff:** retries wait 10s, then double each time, capped at 5 min.
- **Stall kill:** a run with no agent activity for 5 min (suggested, unmeasured) is stopped and retried.
- **Re-read before dispatch:** Conveyor re-reads the Linear card state right before every dispatch. A moved, canceled or held card is skipped.
- **Respawn cap:** a respawn count per card and station is saved durably (not in memory). At **3**, stop and tell Desk for the needs-you digest.
- **Kojo-wide stop flag:** one stop flag halts all new dispatch. Only the Owner sets or clears it. Running work finishes its current step, then waits.
- **Copied from:** Symphony orchestrator (backoff, stall, refresh); Gas Town `spawn_count.go` and `safety_stop`.

## G5. Weekly self-audit, gated by evals

- **Recorder (weekly report):** per-station success rate, repeated `[ci-fix]` and review rounds, duplicate actions, label hygiene. Re-grades `quality.md` from real code and runs, not from claims.
- **Foreman (weekly):** changes station instructions only for a **repeated** failure (twice or more), one rule per problem, with the cards cited.
- **Eval gate:** every station prompt or rule change ships with a few decision cases in `golden/` that must pass before and after.
- **Proposals only:** Foreman opens a PR for the Owner. Nothing changes live. the Owner approves every rule change.
- **Not copied:** agate's auto-applied skill edits (no review).
- **Copied from:** Ona Memo automation auditor; Gas Town `gt-model-eval`.

## G6. Primitives first, reuse first

- **Know what exists before building.** Before designing or coding, Spec, Maker and Critic inspect the live codebase:
  - `AGENTS.md` and `DESIGN.md` (nearest to the change, then repo root).
  - Shared packages, helpers, hooks, queries and UI primitives.
  - Code search and `code-review-graph` for anything with a similar name, shape or job.
- **Reuse or extend, never fork.** Prefer reusing or extending an existing primitive or module over a new parallel one.
- **The spec names what to reuse.** Every frozen spec has an "Existing primitives and modules to reuse" section with exact files or modules. Parallel reimplementations of those are banned.
- **New needs a reason.** Every new helper, component, query or pattern gets a one-line reason in the PR body: why no existing primitive fit.
- **Critic blocks duplicates.** A diff that duplicates an existing module, helper, query or UI primitive instead of reusing or extending it is a BLOCK.
- **The map stays true.** When a merged PR adds or changes a reusable module, helper or UI primitive, Scribe updates the nearest `AGENTS.md`, `DESIGN.md` or primitives index.
- **Why:** the factory must know what already exists and what can be reused, and build primitives first.

---

## Where each rule lives

| Rule | Files |
|---|---|
| G1 | stations/critic.md, witness.md, sentinel.md, desk.md; upstash-plan.md (packet topic); kojo-merge-packet skill |
| G2 | stations/maker.md; kojo-build skill |
| G3 | stations/maker.md; upstash-plan.md (dedup key) |
| G4 | upstash-plan.md; stations/desk.md |
| G6 | stations/spec.md, maker.md, critic.md, scribe.md; spec templates; kojo-spec-freeze, kojo-build, kojo-review skills |
| G5 | stations/foreman.md, recorder.md; kojo-lessons skill |

## Not verified

- Thresholds (5 min stall, cap 3, 5 min backoff cap) come from the source repos, not Kojo runs. Recorder tunes them after 20 cards.
- Where the stop flag and respawn counts are stored depends on your queue account (see upstash-plan.md).
