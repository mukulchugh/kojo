# OSS software factories: code patterns for Kojo

**Brief:** Inquiry for Desk, asked by the Owner. Read the real code of open-source software factories and pull out patterns Kojo should copy.
**Decision it informs:** what Kojo builds next in Conveyor, Maker's PR loop, Critic and Witness verdicts, Recorder and Foreman.
**Date:** 2026-12-11 (IST). **Depth:** shallow clones at pinned SHAs, code read file by file. **Overall confidence:** High on what the code does; Medium on how it maps to Kojo.

---

## Top 5 patterns to adopt now

### 1. Ready-to-merge is a proven fact tied to one head SHA
- **What:** a single pure function decides "waiting only on the human's merge click". Unknown or pending CI counts as a blocker. Reviews are stored per (PR, head SHA); a second review of the same head is refused.
- **Code:**
  - [domain/pr.go L354-367 `MergeReadiness.ReadyToMerge`](https://github.com/OrchestratorInc/agent-orchestrator/blob/10ce70b2524c2b9dc651a240a699c5893c814bf4/backend/internal/domain/pr.go#L354-L367) ("AO only claims readiness it can actually prove")
  - [review/review.go L36 `ErrHeadAlreadyReviewed`](https://github.com/OrchestratorInc/agent-orchestrator/blob/10ce70b2524c2b9dc651a240a699c5893c814bf4/backend/internal/review/review.go#L36)
  - [review/planner.go `latestRunsByPRAndSHA`](https://github.com/OrchestratorInc/agent-orchestrator/blob/10ce70b2524c2b9dc651a240a699c5893c814bf4/backend/internal/review/planner.go#L128-L140)
- **Kojo mapping:** merge packet. Write one `readyForOwner(card, sha)` rule: Critic PASS, Witness PASS per criterion, Sentinel PASS when flagged, CI green, no unresolved threads, all on the same SHA. Anything unknown means NOT ready. Matches D-006 and "verdicts never carry over".
- **Confidence:** High

### 2. A PR watcher that exits with a reason code, bound to the head SHA
- **What:** a script polls checks and reviews every 10s and exits with a distinct code: 2 = human or bot review feedback, 3 = checks failed or no checks after 120s, 4 = head SHA changed, 5 = merge conflict. Check runs are deduped by name, latest wins. `gh` calls retry with backoff on rate limits.
- **Code:** [.codex/skills/land/land_watch.py L547-L606 `wait_for_checks`, `watch_pr`](https://github.com/openai/symphony/blob/be10a1b79df723d6d7612b5651c8522704dafb2e/.codex/skills/land/land_watch.py#L547-L606), [L184-L218 `dedupe_check_runs`, `summarize_checks`](https://github.com/openai/symphony/blob/be10a1b79df723d6d7612b5651c8522704dafb2e/.codex/skills/land/land_watch.py#L184-L218), [L488-L511 `raise_on_human_feedback`](https://github.com/openai/symphony/blob/be10a1b79df723d6d7612b5651c8522704dafb2e/.codex/skills/land/land_watch.py#L488-L511)
- **Kojo mapping:** Maker's PR shepherd step. Copy the exit-code contract, **drop the merge step** (Symphony's `land` skill squash-merges; Kojo never does, D-001). Exit 4 should restart all gates on the new SHA.
- **Confidence:** High

### 3. Feedback relay that sends each failure once, with an attempt budget
- **What:** every CI failure, review comment and conflict becomes a "nudge" with a key (for example `ci:<prURL>`) and a signature (check name + commit + status + URL + log tail). A nudge is sent only if the signature changed and attempts are under budget (review comments: 3). State is persisted per PR so a restart does not resend. Send happens before persist on purpose: a crash costs one extra nudge, never a lost one. If the worker is blocked on input, the nudge is "suppressed" and re-fires later.
- **Code:** [lifecycle/reactions.go L20 `reviewMaxNudge = 3`](https://github.com/OrchestratorInc/agent-orchestrator/blob/10ce70b2524c2b9dc651a240a699c5893c814bf4/backend/internal/lifecycle/reactions.go#L20), [L964-L970 `ciFailureSignature`](https://github.com/OrchestratorInc/agent-orchestrator/blob/10ce70b2524c2b9dc651a240a699c5893c814bf4/backend/internal/lifecycle/reactions.go#L964-L970), [L1155-L1226 `sendOnce`](https://github.com/OrchestratorInc/agent-orchestrator/blob/10ce70b2524c2b9dc651a240a699c5893c814bf4/backend/internal/lifecycle/reactions.go#L1155-L1226), [L1230-L1242 `nudgeDue`](https://github.com/OrchestratorInc/agent-orchestrator/blob/10ce70b2524c2b9dc651a240a699c5893c814bf4/backend/internal/lifecycle/reactions.go#L1230-L1242)
- **Plus a hard CI-fix cap:** Memo counts `[ci-fix]` commits on the PR; at 3 it stops and asks a human. [pr-reviewer.yaml L70-L93](https://github.com/gitpod-io/memo/blob/01b521f3b56ea30b4482d232fcb8ec4da25a0b8e/.ona/automations/pr-reviewer.yaml#L70-L93)
- **Kojo mapping:** the relay and Maker's fix loop. Dedup key = card + SHA + failure signature (extends upstash-plan.md's card + station + SHA). Cap CI fixes at 3 per card, then post a plain-language "needs the Owner" note.
- **Confidence:** High (code read). Note Composio sets no cap on CI nudges (`maxAttempts: 0`, [L249](https://github.com/OrchestratorInc/agent-orchestrator/blob/10ce70b2524c2b9dc651a240a699c5893c814bf4/backend/internal/lifecycle/reactions.go#L249)); only the signature stops repeats. Kojo should add Memo's cap.

### 4. Durable retry and respawn circuit breakers, plus stall detection
- **What:**
  - Symphony: in-memory claim set blocks double dispatch; failures retry at 10s x 2^(n-1), capped (default 300,000 ms); a run with no agent activity for `stall_timeout_ms` (default 300,000) is killed and retried; issue state is re-fetched right before dispatch to skip stale work.
  - Gas Town: per-work-item respawn counter in a JSON file under a cross-process `flock`; at the max it escalates to the coordinator instead of re-dispatching ("primary circuit breaker for spawn storms"). A durable `safety_stop:*` label halts the merge queue until a human clears it.
- **Code:** [orchestrator.ex L13-L14 delays](https://github.com/openai/symphony/blob/be10a1b79df723d6d7612b5651c8522704dafb2e/elixir/lib/symphony_elixir/orchestrator.ex#L13-L14), [L816-L829 `should_dispatch_issue?`](https://github.com/openai/symphony/blob/be10a1b79df723d6d7612b5651c8522704dafb2e/elixir/lib/symphony_elixir/orchestrator.ex#L816-L829), [L581-L640 stall restart](https://github.com/openai/symphony/blob/be10a1b79df723d6d7612b5651c8522704dafb2e/elixir/lib/symphony_elixir/orchestrator.ex#L581-L640), [L907-L938 refresh before dispatch](https://github.com/openai/symphony/blob/be10a1b79df723d6d7612b5651c8522704dafb2e/elixir/lib/symphony_elixir/orchestrator.ex#L907-L938), [L1232-L1243 `failure_retry_delay`](https://github.com/openai/symphony/blob/be10a1b79df723d6d7612b5651c8522704dafb2e/elixir/lib/symphony_elixir/orchestrator.ex#L1232-L1243), [config/schema.ex L154, L197 defaults](https://github.com/openai/symphony/blob/be10a1b79df723d6d7612b5651c8522704dafb2e/elixir/lib/symphony_elixir/config/schema.ex#L154); [witness/spawn_count.go L66-L129](https://github.com/gastownhall/gastown/blob/94cc82289d2ead275a62e1db4ef1d4ada4a1f98e/internal/witness/spawn_count.go#L66-L129), [refinery/safety_stop.go](https://github.com/gastownhall/gastown/blob/94cc82289d2ead275a62e1db4ef1d4ada4a1f98e/internal/refinery/safety_stop.go)
- **Kojo mapping:** Conveyor + QStash. Keep a respawn count per card in Upstash; after N (suggest 3) stop and tell Desk. Add a Kojo-wide stop flag the Owner can set. Re-read the Linear card state right before every dispatch.
- **Confidence:** High (code). Thresholds for Kojo are a suggestion, not measured.

### 5. Weekly self-audit that grades quality and proposes rule changes as a PR, gated by evals
- **What:**
  - Memo's Automation Auditor runs weekly, scores each automation (success rate, repeated `[ci-fix]`, duplicate actions), checks label hygiene, re-grades `.agents/quality.md` from real code, and opens a PR to update AGENTS.md only "if there's a clear, repeated problem", one rule per problem.
  - Agate's retro parses `SKILL_UPDATE` blocks from a coach agent and appends them to skill files.
  - Gas Town keeps a promptfoo eval suite (94 cases) of role decisions, used to prove a cheaper model or changed prompt still decides right.
- **Code:** [automation-auditor.yaml](https://github.com/gitpod-io/memo/blob/01b521f3b56ea30b4482d232fcb8ec4da25a0b8e/.ona/automations/automation-auditor.yaml), [.agents/quality.md](https://github.com/gitpod-io/memo/blob/01b521f3b56ea30b4482d232fcb8ec4da25a0b8e/.agents/quality.md), [feature-builder.yaml L204-L238 test counts into quality.md](https://github.com/gitpod-io/memo/blob/01b521f3b56ea30b4482d232fcb8ec4da25a0b8e/.ona/automations/feature-builder.yaml#L204-L238); [agate retro.go L97-L144](https://github.com/strongdm/agate/blob/ea95448fb317933001362f013d4e8eafea817905/internal/workflow/retro.go#L97-L144); [gt-model-eval/README.md](https://github.com/gastownhall/gastown/blob/94cc82289d2ead275a62e1db4ef1d4ada4a1f98e/gt-model-eval/README.md)
- **Kojo mapping:** Foreman and Recorder. Recorder's weekly report adds per-station success rate and repeat failures; Foreman turns a repeat into a `lessons/LSN-*.yaml` proposal, never a direct edit; each station prompt change ships with a few golden decision cases (`golden/`) that must pass. The Owner approves every rule change.
- **Confidence:** Medium. Memo's auditor is prompt-only; there is no public data on how often its rule edits helped. Agate applies skill edits with no review, which Kojo must not copy.

<details>
<summary><b>Next 5 worth stealing (short)</b></summary>

- **One workpad comment per card.** Find `## Codex Workpad` and reuse it; never post extra summary comments. [WORKFLOW.md L82-L87, L143-L147](https://github.com/openai/symphony/blob/be10a1b79df723d6d7612b5651c8522704dafb2e/elixir/WORKFLOW.md#L82-L87). Fits D-015 and the relay.
- **needs-human requeue.** Detect a human comment posted after the `needs-human` label (via timeline API), remove the label, re-triage. [needs-human-requeue.yaml](https://github.com/gitpod-io/memo/blob/01b521f3b56ea30b4482d232fcb8ec4da25a0b8e/.ona/automations/needs-human-requeue.yaml)
- **WIP limit before building.** Feature Builder stops if 3+ open PRs; P1/P2 bugs preempt features. [feature-builder.yaml L48-L60](https://github.com/gitpod-io/memo/blob/01b521f3b56ea30b4482d232fcb8ec4da25a0b8e/.ona/automations/feature-builder.yaml#L48-L60)
- **Display status is derived, never stored.** [domain/status.go](https://github.com/OrchestratorInc/agent-orchestrator/blob/10ce70b2524c2b9dc651a240a699c5893c814bf4/backend/internal/domain/status.go) includes `no_signal` instead of a confident idle.
- **Goal gates.** Pipeline cannot exit while a `goal_gate=true` node lacks SUCCESS; it jumps to `retry_target`. [attractor-spec.md L461-L478](https://github.com/strongdm/attractor/blob/fb57a55ed97372a27ac90102f436947e29f48426/attractor-spec.md#L461-L478)

</details>

---

## Comparison matrix

| | **Memo (Ona)** | **Attractor (StrongDM)** | **Symphony (OpenAI)** | **Agent Orchestrator (Composio)** | **Gas Town (Yegge)** |
|---|---|---|---|---|---|
| **What is public** | 17 automation YAML prompts + app; engine is Ona (closed) | NLSpecs only; Go reference `agate` | Spec + Elixir prototype | Full Go + Electron app | Full Go CLI |
| **State machine** | GitHub labels `status:*` | DOT graph + checkpoint.json | Tracker states + in-memory claims | SQLite facts, derived display status | Beads ledger (git-backed) |
| **Queue / retry** | Cron + webhooks, `maxParallel: 1` | Per-node retry presets, backoff + jitter | Exp backoff, stall kill, slot caps | Per-key signature dedup, persisted | flock counters, batch-then-bisect queue |
| **CI-fix loop** | PR Reviewer fixes, cap 3 | N/A in spec | `land` skill + `land_watch.py` | CI failures pasted to owning worker | `github-sheriff` plugin files beads |
| **Adversarial review** | Same-family reviewer agent, rubric | Spec: judged edges; agate: `_reviewer` subtask | Codex review bot + human | Separate reviewer agent per head SHA | Witness / Deacon patrols |
| **Self-improvement** | Weekly auditor, quality.md | agate retro edits skills | None in code | None found | Promptfoo role evals |
| **Human merge gate** | None (agent merges) | `wait.human` node | `Human Review` then agent lands | Human clicks merge in app | Default direct push; optional `require_review` |
| **Fits Kojo rules?** | Partly (must remove auto-merge) | Yes as design | Partly (remove land merge) | Best fit | Partly |
| **Code confidence** | High (prompts read) | Medium (spec) / High (agate) | High | High | High |

---

## Per-repo findings

<details>
<summary><b>1. Ona Memo (gitpod-io/memo)</b>: the 16-automation factory, as prompt YAML</summary>

**Pinned:** [`01b521f3b56ea30b4482d232fcb8ec4da25a0b8e`](https://github.com/gitpod-io/memo/tree/01b521f3b56ea30b4482d232fcb8ec4da25a0b8e), last commit 2026-07-06 (IST). No license file on GitHub, so learn patterns, do not copy text. Landing page claims 16 automations; the repo has **17** YAML files in `.ona/automations/` (includes `tweet-drafter`, `weekly-recap`).

- **Orchestration:** no engine code. Each automation is a YAML with triggers (cron, PR webhook, manual), `limits.maxParallel: 1`, `maxTotal`, and one agent prompt. State lives in GitHub labels `status:backlog -> in-progress -> in-review -> done` plus `needs-human`. [feature-builder.yaml](https://github.com/gitpod-io/memo/blob/01b521f3b56ea30b4482d232fcb8ec4da25a0b8e/.ona/automations/feature-builder.yaml). **High**
- **Queue / idempotency:** "Only pick `status:backlog`... NEVER pick up `status:in-progress`" is the lock. Shepherd checks for an existing `[shepherd]` comment before acting, and skips PRs updated in the last 15 min. [pr-shepherd.yaml L153-L189](https://github.com/gitpod-io/memo/blob/01b521f3b56ea30b4482d232fcb8ec4da25a0b8e/.ona/automations/pr-shepherd.yaml#L153-L189). Label locks are not atomic; two runs could race. **High**
- **PR Shepherd:** classifies in order: duplicate (issue closed) -> duplicate PRs (keep oldest) -> conflict (rebase, auto-resolve only additive conflicts, run lint/typecheck/test, `--force-with-lease`) -> stalled. Escalation ladder by counting its own comments: 0 = re-trigger, 1 = investigate CI, 2+ = `needs-human`. **High**
- **Review / verification:** PR Reviewer rubric (correctness, security, conventions, design, stories, E2E coverage, test quality, scope); bans source-grep tests for behavior. One action per run. Post-Merge Verifier runs E2E against prod 90s after merge and files `priority:1` bugs; never fixes. [post-merge-verifier.yaml](https://github.com/gitpod-io/memo/blob/01b521f3b56ea30b4482d232fcb8ec4da25a0b8e/.ona/automations/post-merge-verifier.yaml). **High**
- **Self-improvement:** Automation Auditor (weekly) + quality.md grades + Feature Builder updating test counts. **High** (that it exists), **Low** (that it works).
- **Human gate:** ruleset requires 0 approvals; PR Reviewer merges with `gh pr merge --squash`. Humans steer via issues and `needs-human`. [pr-reviewer.yaml L29-L34, L173-L200](https://github.com/gitpod-io/memo/blob/01b521f3b56ea30b4482d232fcb8ec4da25a0b8e/.ona/automations/pr-reviewer.yaml#L29-L34). **Conflicts with Kojo D-001.**
</details>

<details>
<summary><b>2. StrongDM Attractor (strongdm/attractor) and agate (strongdm/agate)</b></summary>

**Pinned:** attractor [`fb57a55ed97372a27ac90102f436947e29f48426`](https://github.com/strongdm/attractor/tree/fb57a55ed97372a27ac90102f436947e29f48426) (2026-03-18 IST), 5 files, **specs only, no code**. Code reference read instead: agate [`ea95448fb317933001362f013d4e8eafea817905`](https://github.com/strongdm/agate/tree/ea95448fb317933001362f013d4e8eafea817905) (2026-02-24 IST), Go, README calls it "An attractor for software". StrongDM's own production Attractor is not public.

- **Orchestration (spec):** DOT digraph; nodes = handlers (codergen, `wait.human`, conditional, parallel, fan-in, tool, manager loop). Deterministic 5-step edge selection: condition, preferred label, suggested IDs, weight, lexical. [L406-L459](https://github.com/strongdm/attractor/blob/fb57a55ed97372a27ac90102f436947e29f48426/attractor-spec.md#L406-L459). Single-threaded traversal; parallelism only inside handlers with cloned context. [L573-L577](https://github.com/strongdm/attractor/blob/fb57a55ed97372a27ac90102f436947e29f48426/attractor-spec.md#L573-L577). **Medium** (spec, not code)
- **Retry / recovery (spec):** `max_retries` per node, presets (standard 5 attempts 200ms x2, patient 3 attempts 2s x3), jitter, retry only on 429/5xx/network. Checkpoint JSON after every node; resume degrades full LLM context to a summary for one hop. [L480-L562](https://github.com/strongdm/attractor/blob/fb57a55ed97372a27ac90102f436947e29f48426/attractor-spec.md#L480-L562), [L1096-L1134](https://github.com/strongdm/attractor/blob/fb57a55ed97372a27ac90102f436947e29f48426/attractor-spec.md#L1096-L1134). **Medium**
- **Supervisor loop (spec):** manager node observes a child pipeline, steers with cooldown, stops at `max_cycles` (default 1000). [L917-L964](https://github.com/strongdm/attractor/blob/fb57a55ed97372a27ac90102f436947e29f48426/attractor-spec.md#L917-L964). **Medium**
- **agate state machine (code):** phase is derived purely from files on disk (GOAL.md, `.ai/interview.md`, design, sprint checkboxes), no DB. [internal/workflow/state.go](https://github.com/strongdm/agate/blob/ea95448fb317933001362f013d4e8eafea817905/internal/workflow/state.go). Exit codes 0 done, 1 more work, 2 error, 255 human needed. [exitcode.go](https://github.com/strongdm/agate/blob/ea95448fb317933001362f013d4e8eafea817905/internal/workflow/exitcode.go). **High**
- **agate review loop (code):** each task = coder subtask + `_reviewer` subtask. Review fail adds a failure mark and unchecks subtasks; at 3 failures it runs a replanner with the last reviewer feedback, then escalates. [next.go L18, L125-L150, L231-L254](https://github.com/strongdm/agate/blob/ea95448fb317933001362f013d4e8eafea817905/internal/workflow/next.go#L125-L150). **High**
- **Weak spot:** approval is `strings.Contains(upper(output), "APPROVED")`, so "NOT APPROVED" passes. [next.go L370-L374](https://github.com/strongdm/agate/blob/ea95448fb317933001362f013d4e8eafea817905/internal/workflow/next.go#L370-L374). Kojo lesson: verdicts must be a parsed schema, never a substring. **High**
- **Human gate (spec):** `wait.human` derives choices from edge labels; timeout uses `human.default_choice` or returns RETRY. [L720-L786](https://github.com/strongdm/attractor/blob/fb57a55ed97372a27ac90102f436947e29f48426/attractor-spec.md#L720-L786). **Medium**
- **Not found in code:** StrongDM's publicized scenario holdouts and digital twin universe. Only on their site, not in these repos.
</details>

<details>
<summary><b>3. OpenAI Symphony (openai/symphony)</b>: public, Apache-2.0</summary>

**Pinned:** [`be10a1b79df723d6d7612b5651c8522704dafb2e`](https://github.com/openai/symphony/tree/be10a1b79df723d6d7612b5651c8522704dafb2e) (2026-09-16 IST). Public: `SPEC.md` (Draft v1) plus an Elixir/OTP prototype ("evaluation only"). OpenAI says it will not maintain it as a product.

- **Orchestration:** one GenServer owns all scheduling state; claim states Unclaimed, Claimed, Running, RetryQueued, Released; run phases include Stalled and CanceledByReconciliation. Tracker (Linear etc.) is the source of truth; restart recovers from tracker and workspaces, not a DB. [SPEC.md section 7](https://github.com/openai/symphony/blob/be10a1b79df723d6d7612b5651c8522704dafb2e/SPEC.md#L635-L700), [orchestrator.ex](https://github.com/openai/symphony/blob/be10a1b79df723d6d7612b5651c8522704dafb2e/elixir/lib/symphony_elixir/orchestrator.ex). **High**
- **Queue / retry:** global and per-state concurrency slots; normal exit schedules a 1s continuation check; failure backoff 10s doubling to a cap; stale-dispatch guard re-fetches issue first. Blocked (needs input) map is memory-only and is lost on restart (stated in elixir/README.md). **High**
- **PR loop:** prompt-driven. `Human Review` waits; human moves card to `Merging`; agent runs `land` skill which watches checks, fixes failures and squash-merges. [WORKFLOW.md L105-L129](https://github.com/openai/symphony/blob/be10a1b79df723d6d7612b5651c8522704dafb2e/elixir/WORKFLOW.md#L105-L129), [land/SKILL.md](https://github.com/openai/symphony/blob/be10a1b79df723d6d7612b5651c8522704dafb2e/.codex/skills/land/SKILL.md). **High**
- **Review:** per-comment mode (accept, clarify, push back) and reply-before-change rules in the land skill. No separate verifier agent in code. **High**
- **Self-improvement:** none in code. Workflow policy is versioned in-repo (`WORKFLOW.md`). **High**
- **Human UX:** Linear states as the control surface; Phoenix LiveView dashboard and JSON observability API. [status_dashboard.ex](https://github.com/openai/symphony/blob/be10a1b79df723d6d7612b5651c8522704dafb2e/elixir/lib/symphony_elixir/status_dashboard.ex). Agent gets tracker tools while the tracker token is stripped from the child env. **High**
</details>

<details>
<summary><b>4. Composio Agent Orchestrator (now OrchestratorInc/agent-orchestrator)</b></summary>

**Pinned:** [`10ce70b2524c2b9dc651a240a699c5893c814bf4`](https://github.com/OrchestratorInc/agent-orchestrator/tree/10ce70b2524c2b9dc651a240a699c5893c814bf4) (2026-12-11 IST, very active). `ComposioHQ/agent-orchestrator` redirects here (HTTP 301). Apache-2.0. Go daemon + SQLite + Electron desktop.

- **Orchestration:** sessions (worker, reviewer, orchestrator) each with their own worktree; durable facts in SQLite; display status derived from facts and PR state, never stored. [domain/status.go](https://github.com/OrchestratorInc/agent-orchestrator/blob/10ce70b2524c2b9dc651a240a699c5893c814bf4/backend/internal/domain/status.go). **High**
- **Idempotency:** per-key send locks, signature dedup, persisted attempts, careful send-then-persist ordering, re-arm of conflict nudges after a conflict clears. [reactions.go](https://github.com/OrchestratorInc/agent-orchestrator/blob/10ce70b2524c2b9dc651a240a699c5893c814bf4/backend/internal/lifecycle/reactions.go). **High**
- **CI-fix loop:** failing checks (with log tail) and unresolved review threads are pasted into the owning worker; PR author replies are filtered out; resolved threads are re-read right before sending. **High**
- **Adversarial review:** separate reviewer harness; auto-review fires only when the worker is idle past a threshold; one review run per head SHA. [autoreview/coordinator.go L274-L291](https://github.com/OrchestratorInc/agent-orchestrator/blob/10ce70b2524c2b9dc651a240a699c5893c814bf4/backend/internal/autoreview/coordinator.go#L274-L291). **High**
- **Self-improvement:** none found in `backend/internal`. **Medium** (searched, large repo)
- **Human gate:** `ready_to_merge` notification and a Kanban "Ready to merge" lane; the human clicks merge. **High**
- **Side note:** repo ships an `integrations/grok-bot` folder (skills `ao-actions`, `ao-answer`). Read 2026-12-11, see the follow-up section below; installing it would need the Owner's yes.
</details>

<details>
<summary><b>5. Steve Yegge's Gas Town (gastownhall/gastown)</b></summary>

**Pinned:** [`94cc82289d2ead275a62e1db4ef1d4ada4a1f98e`](https://github.com/gastownhall/gastown/tree/94cc82289d2ead275a62e1db4ef1d4ada4a1f98e) (2026-11-13 IST). MIT. `steveyegge/gastown` now lives under `gastownhall`. Yegge's site says Gas Town is **retired**; successor is `gastownhall/gascity` (not read).

- **Orchestration:** Mayor (coordinator), Polecats (workers with persistent identity, ephemeral sessions), git-worktree hooks, work items as Beads in a git-backed ledger. Formulas (TOML) become molecules with checkpointed steps. **High** (structure), **Medium** (molecule internals not read)
- **Queue / retry:** respawn counter with `flock`; Witness message dedup ([witness/dedup.go](https://github.com/gastownhall/gastown/blob/94cc82289d2ead275a62e1db4ef1d4ada4a1f98e/internal/witness/dedup.go)); zombie detection (tmux alive, agent dead). **High**
- **Merge queue:** Refinery batch-then-bisect: stack up to 5 MRs, run gates once, retry once for flakes, bisect to find the culprit, merge the good ones. [refinery/batch.go L202-L211](https://github.com/gastownhall/gastown/blob/94cc82289d2ead275a62e1db4ef1d4ada4a1f98e/internal/refinery/batch.go#L202-L211). **High**
- **CI watch:** `github-sheriff` plugin (2h cooldown gate) sorts PRs into easy win vs needs review and files `ci-failure` beads. [plugins/github-sheriff/plugin.md](https://github.com/gastownhall/gastown/blob/94cc82289d2ead275a62e1db4ef1d4ada4a1f98e/plugins/github-sheriff/plugin.md). **High**
- **Self-improvement:** promptfoo role evals in `gt-model-eval/`. **High**
- **Human gate:** `merge_strategy` default `direct` (local merge + push); `pr` mode can set `require_review`, which leaves the MR queued until approved. [refinery/engineer.go L163-L175](https://github.com/gastownhall/gastown/blob/94cc82289d2ead275a62e1db4ef1d4ada4a1f98e/internal/refinery/engineer.go#L163-L175). **High**
</details>

---

## Contradictions and tradeoffs

- **Who merges.** Memo and Symphony let the agent merge; Gas Town defaults to direct push. Only Composio stops at a human click. Kojo (D-001) matches Composio; every copied loop must have its merge step cut.
- **Where state lives.** Symphony: tracker + memory, no DB (blocked state lost on restart). Memo: labels only. agate: files. Composio: SQLite. Gas Town: git-backed ledger. Kojo uses Linear + Upstash; follow Symphony's rule that the tracker wins on conflict, but persist retry and nudge counters (Composio, Gas Town) so restarts do not reset caps.
- **Caps vs signatures.** Memo caps CI fixes at 3. Composio has no CI cap, only signature dedup. A new failure signature each push could loop forever without a cap. Use both.
- **One action per run vs long-lived agent.** Memo forces one action per run (easy to audit); Symphony keeps one agent thread through up to `max_turns: 20`. Kojo stations already favor one responsibility per run.
- **Polling vs events.** Symphony polls (5s in its WORKFLOW.md), land_watch polls 10s, Memo mixes cron and webhooks. Kojo's QStash can deliver events; still keep a slow cron sweep like Memo's Shepherd for missed events.
- **Self-improvement autonomy.** agate edits skills with no review; Memo's auditor opens a PR. Kojo should be stricter: proposals only, the Owner approves.
- **Serial graph vs fan-out.** Attractor traverses one node at a time; Kojo (D-020) fans out about 4 workers per station. Attractor's cloned-context rule for parallel branches is a good guard.

## Unknowns and gaps

- **StrongDM:** Attractor is spec-only. Scenario holdouts and digital twins are not in any public StrongDM repo found. agate is small (42 stars) and may not reflect production.
- **Ona:** the automation engine, its locking and retries are closed. Memo prompts show policy, not mechanics. The 87% autonomous rate is a site claim, not verified.
- **Symphony:** prototype; OpenAI's internal hardened version is not public.
- **Gas City:** successor to Gas Town, not inspected. Worth a follow-up brief if Kojo wants a maintained SDK.
- **Effectiveness:** no repo has public data showing its self-improvement loop reduced failures.
- **Composio:** 10,000+ files; only lifecycle, review, autoreview and domain were read.

## Follow-up: Composio `integrations/grok-bot` (read 2026-12-11)

- **What it is:** an "Orchestrator Bot" for Grok Bot. 18 `ao-*` skills that drive the `ao` CLI on the bot's box: status and daily digest, answer agent questions, stop, resume or merge sessions, PR proof checks, watches, cleanup, usage, learnings and self-update. [README](https://github.com/OrchestratorInc/agent-orchestrator/blob/10ce70b2524c2b9dc651a240a699c5893c814bf4/integrations/grok-bot/README.md)
- **Not usable as is:** it needs the Orchestrator runtime and today a full-account sign-in on the box. It also exposes a merge action. Kojo runs neither, and D-001 forbids agent merges.
- **Worth borrowing (ideas only, Apache-2.0):**
  - **`ao-proof`:** compare the PR's proof (description, screenshots, recordings) to the original ask, and ask the agent once per head SHA for what is missing. Fits Witness and the merge packet (D-024). [SKILL.md](https://github.com/OrchestratorInc/agent-orchestrator/blob/10ce70b2524c2b9dc651a240a699c5893c814bf4/integrations/grok-bot/skills/ao-proof/SKILL.md)
  - **`ao-update` + `manifest.json`:** skills ship with a sha256 manifest; the updater checks every hash and never silently overwrites a user-edited skill. Fits the kojo-skills plugin release flow. [manifest.json](https://github.com/OrchestratorInc/agent-orchestrator/blob/10ce70b2524c2b9dc651a240a699c5893c814bf4/integrations/grok-bot/manifest.json)
  - **`ao-learnings`:** session learnings become agent-instruction rules through a PR, matching D-028.
- **Confidence:** High on contents (README, manifest and ao-proof read); the other skill files were listed, not read.

## Sources

All clones shallow (`--depth 1`) on 2026-12-11 (IST). Dates converted to IST.

| Repo | Commit | Commit date (IST) | License | Read |
|---|---|---|---|---|
| [gitpod-io/memo](https://github.com/gitpod-io/memo) | `01b521f3b56ea30b4482d232fcb8ec4da25a0b8e` | 2026-07-06 | none listed | `.ona/automations/*.yaml`, `.agents/quality.md` |
| [strongdm/attractor](https://github.com/strongdm/attractor) | `fb57a55ed97372a27ac90102f436947e29f48426` | 2026-03-18 | Apache-2.0 | `attractor-spec.md`, `coding-agent-loop-spec.md` |
| [strongdm/agate](https://github.com/strongdm/agate) | `ea95448fb317933001362f013d4e8eafea817905` | 2026-02-24 | Apache-2.0 | `internal/workflow/*.go` |
| [openai/symphony](https://github.com/openai/symphony) | `be10a1b79df723d6d7612b5651c8522704dafb2e` | 2026-09-16 | Apache-2.0 | `SPEC.md`, `elixir/lib/symphony_elixir/orchestrator.ex`, `config/schema.ex`, `elixir/WORKFLOW.md`, `.codex/skills/land/*` |
| [OrchestratorInc/agent-orchestrator](https://github.com/OrchestratorInc/agent-orchestrator) (was ComposioHQ) | `10ce70b2524c2b9dc651a240a699c5893c814bf4` | 2026-12-11 | Apache-2.0 | `backend/internal/lifecycle/reactions.go`, `review/*`, `autoreview/coordinator.go`, `domain/pr.go`, `domain/status.go` |
| [gastownhall/gastown](https://github.com/gastownhall/gastown) | `94cc82289d2ead275a62e1db4ef1d4ada4a1f98e` | 2026-11-13 | MIT | `internal/refinery/*`, `internal/witness/*`, `plugins/github-sheriff/plugin.md`, `gt-model-eval/README.md` |

Web (context only, not used for code claims): [software-factory.dev](https://www.software-factory.dev/), [OpenAI Symphony post, 2026-04-27](https://openai.com/index/open-source-codex-orchestration-symphony/), [factory.strongdm.ai Attractor](https://factory.strongdm.ai/products/attractor), [yegge.ai/gastown](https://yegge.ai/gastown).
