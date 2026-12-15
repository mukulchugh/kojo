# ctxr software factories: what Kojo should still adopt

**Status:** all 18 items adopted by the Owner ("adopt all", 2026-12-11) as guardrails G7 to G12 (decisions D-030 to D-035). Nothing installed. Kojo is not live yet.
**Coverage:** 100%. 4,378/4,378 files hash-checked, 29/29 videos, 85/85 contact sheets, 56 key frames read at full size. Full table: `ctxr-software-factories-manifest.md`.
**Rule used:** when transcript and screen disagree, the screen wins. Citations are `Video @ MM:SS` plus frame file.
**Needed from the Owner:** nothing. Mapping of items to guardrails is in [`guardrails.md`](../../../guardrails.md) (G7 to G12).

## Top 5 (read this if nothing else)

1. **Objective tier:0 checklist** (Desk, Sentinel). Ona's six criteria, all must hold. Unknown is never tier:0.
2. **Validation contract, hashed at spec freeze** (Spec, Witness). Witness never reads the source; it drives the preview like a user.
3. **Proving command per criterion, pasted output or it did not happen** (Spec, Maker, Witness).
4. **"Must look" file flags in the merge packet** (Desk, Sentinel). Code-run rules: new env var, contract change, new dependency, persisted shape, auth.
5. **Every station run ends in a visible outcome** (all stations). Pass, or a `needs-owner` note with what was tried. No silent stops.

## What the 29 videos agree on

- **A factory is a loop, not a model.** Plan, build, review, deploy, operate, back to plan (Ona Day 7 @ 03:07, `0013_03m07s.jpg`; Day 10 @ 08:20, `0017_08m20s.jpg`, 16 automations in five lanes).
- **Knowledge beats infrastructure.** "The unlock isn't infrastructure. It's institutional knowledge, made executable" (Cooke @ 18:15, `0058_18m15s.jpg`). Isenberg quotes the same idea: workflows + skills + domain knowledge, not the harness (@ 09:45, `0067_09m45s.jpg`).
- **Enforced gates, not prose.** Cooke @ 18:15 (same frame). Uncle Bob: move rules into tools that fail the run (transcript @ 14:56). Coyle: hooks are the guardrail points (@ 11:39, `0043_11m39s.jpg`).
- **The reviewer must not be the author.** Tížková: "Neither validator wrote the code it's judging" (@ 13:37, `0022_13m37s.jpg`). Davis: reviewers get read-only tools (transcript @ 05:19). Mastra: build and review in separate contexts (transcript @ 09:42).
- **Human time is the budget.** Yegge: "Humans are now my bottleneck"; pacing and human gates (@ 08:58, `0014_08m58s.jpg`). Ronacher: humans answer in hours, so waiting must be durable (@ 15:00, `0050_15m00s.jpg`).
- **Small slices win.** Pocock: tracer bullets, vertical slices (@ 43:49, `0254_43m49s.jpg`); stay under about 100K tokens of context (@ 04:07, `0013_04m07s.jpg`).
- **Measure outcomes, not output.** Cooke @ 15:55, `0051_15m55s.jpg`: delivery time, defect rate, leverage, "does it follow your process", over PRs per week and LOC.

## Screen-verified findings

### Ona, Days 1 to 10 (one 11-day public build of the Memo app; vendor demo)
- **Low-risk policy** (Day 4 @ 29:29, `0121_29m29s.jpg`): low risk only if ALL hold: under 1,000 lines changed, no protobuf, no DB migration, no infra or CI config, no auth logic, no audit or monitoring change. "Engineers cannot self-classify." Any miss goes to human review.
- **Spec decisions table** (Day 3 @ 06:47, `0024_06m47s.jpg`): Decision, Choice, Rationale per area (editor, storage, auth, realtime deferred, RLS on all tables).
- **Automation roster** (Day 3 @ 12:03, `0041_12m03s.jpg`): Feature Builder, Bug Fixer, PR Reviewer, Incident Responder, PR Shepherd, Post-Merge Verifier, UI Verifier.
- **Quality grades per domain** (Day 5 @ 11:46, `0045_11m46s.jpg`): A to D per area, updated as a side effect of PRs; drift opens a staleness issue.
- **Agent-filed bug format** (Day 5 @ 29:16, `0127_29m16s.jpg`): description, repro steps, expected vs actual, checkbox acceptance criteria, priority and status labels.
- **Design token rule** (Day 6 @ 03:08, `0021_03m08s.jpg`): "No color outside this token set without updating this file first."
- **Feedback closes the loop** (Day 7 @ 12:47, `0042_12m47s.jpg`): feedback table plus `trackEvent()`, digest, Slack summary, a human decides, issues enter the build queue.
- **Spec updates docs too** (Day 8 @ 04:21, `0017_04m21s.jpg`): issues carry "Depends on #N"; the same run updates product-spec, architecture, design and types.
- **Factory Dashboard** (Day 9 @ 28:18, `0093_28m18s.jpg`): "4 requirement(s) failed planning" warning, task counts by status, an Emergency Stop button.
- **End state** (Day 10 @ 12:40, `0025_12m40s.jpg`): 398 commits, 375 PRs merged, 16 automations, 4.9 min median merge time, 98.2% CI pass rate. Vendor numbers.

### Talks and workshops
- **Pocock** (@ 1:01:18, `0369_1h01m18s.jpg`): idea, research, prototype, PRD, kanban with blocking links, agent loop over tickets, human QA plan. Multi-phase plans clear context per phase (@ 29:44, `0141_29m44s.jpg`). Reviewer pushes, implementer pulls (@ 1:34:03, `0552_1h34m03s.jpg`).
- **Boundary 1:** four layers: control plane, harness, dev environment, sandboxes (@ 00:48, `0012_00m48s.jpg`). Feedback triage dedups issues, appends new repros, runs the repro on the latest release (@ 16:55, `0088_16m55s.jpg`). Repro-match eval: 12 issues, 29% match, mean recall 0.44, with a "what's missed" column (@ 20:18, `0107_20m18s.jpg`).
- **Isenberg:** Isolate (fresh worktree, never main), Build, Prove (capture before state while reproducing, then after), Ship (review loop until 5/5, zero unresolved) (@ 11:09, `0072_11m09s.jpg`). PR body with Before/After and runtime evidence: 503 before, 200 after (@ 17:40, `0122_17m40s.jpg`).
- **Mastra:** board Intake, Triage, Planning, Building; "Auto-start runs" and "Auto-approve plans" toggles; "Needs attention" and Audit log views (@ 13:20, `0035_13m20s.jpg`). Triage table: Type, Route, Severity, Confidence (reproduced, root cause to a line), Effort, Impact, Next step (@ 23:16, `0066_23m16s.jpg`).
- **Cooke:** memory in three scopes: user, team, org (@ 15:15, `0049_15m15s.jpg`). Context engine: standard tool shapes, paved paths, convention over exploration (@ 12:15, `0040_12m15s.jpg`).
- **Tížková:** orchestrator writes the validation contract (2.3% of time), workers build tests first (60.5%), validators review adversarially and never fix (37.2%) (@ 12:02, `0020_12m02s.jpg`). Agent readiness in 8 categories (@ 18:17, `0032_18m17s.jpg`). "Stop repeating to agents": skills, always-fresh docs, deferred context (@ 19:17, `0033_19m17s.jpg`).
- **Knox:** inner loop (edit, run, check), outer loop (test, lint, review), meta loop that reads logs and PR feedback and improves both (@ 06:51, `0024_06m51s.jpg`). Metrics: automation, autonomy, quality (@ 03:06, `0012_03m06s.jpg`). Improvement loops: mine PRs and session logs for recurring work; review comments become automatic improvements (@ 17:37, `0058_17m37s.jpg`).
- **Boundary 2, CodeTurtle** (@ 41:33, `0128_41m33s.jpg`): CODEOWNERS-style rules that run code to decide when a human must review, for example `checks.adds_env_read`, `checks.needs_contract_review`, undocumented public API change. Invalid policy fails CI.
- **Davis** (@ 06:25, `0062_06m25s.jpg`; @ 06:52, `0068_06m52s.jpg`): a policy file drives an audit; protected stable-critical modules are tagged `@stability`, `@last-verified`, `@invariants`; each run writes a FRESHNESS_REPORT with per-file line deltas.
- **Ronacher:** "Being able to say not like this"; moderate speed by understanding (@ 08:07, `0028_08m07s.jpg`). Runs outlive the human's attention; durable waiting (@ 15:00, `0050_15m00s.jpg`).
- **Yegge:** work management needs a lifecycle (design, implementation, docs, audit trail, postmortem), model tiering, permissions, policy (@ 07:57, `0013_07m57s.jpg`). Work tracking: stalls, pacing, ordering, observability, human gates (@ 08:58, `0014_08m58s.jpg`). Evidence of predecessors in the role builds trust (@ 17:25, `0030_17m25s.jpg`).
- **Coyle:** key hook points: prompt submit, pre-tool-use, permission request, post-tool-use, stop, subagent stop (@ 11:39, `0043_11m39s.jpg`). Gates: is the call well-formed, does data fit the shape, is the claim true, what does policy allow (@ 24:15, `0086_24m15s.jpg`).
- **Ayush:** "a claim counts only if a command was run" (@ 09:20, `0029_09m20s.jpg`).
- **Finch:** risk band on every PR; high risk or missing evidence blocks the merge (@ 09:00, `0010_09m00s.jpg`). His stage 4 is auto-merge; Kojo stays below it by rule.
- **Horthy:** "When an agent wrote something we're sending, we make that clear" (@ 17:54, `frames-extra/x_17m54s.jpg`).
- **Tan:** verification layers from tests to formal methods to runtime checks, cheapest first (@ 36:00, `0019_36m00s.jpg`).
- **Friedman:** three risk axes, "do not allow unknown, that's high risk" (transcript @ 08:13; frame `0017_08m00s.jpg` is blank, so not screen-verified).
- **Dey:** judgement is the last job (transcript). His key frame `x_12m50s.jpg` shows impact numbers only.
- **Uncle Bob:** talking heads only; findings are from the transcript.

## Gap analysis against Kojo G1 to G6

| Guardrail | What the corpus confirms | Gap the corpus shows |
|---|---|---|
| G1 Ready on one head SHA | Finch blocks on missing evidence; Isenberg needs zero unresolved comments. | Ready does not yet require an objective risk tier or a hashed validation contract. |
| G2 Shepherd exit codes | Ona PR Shepherd rebases stale PRs. | No exit for "needs a named human file review" (CodeTurtle style). |
| G3 Send once, caps | Ona Day 10: fail loudly, label `needs-human`, comment what was tried. | Caps exist, but not every station is forced to end in a visible outcome. |
| G4 Durable queue | Ona Emergency Stop; Ronacher durable waiting; Yegge stalls. | No pacing rule: cap open Kojo PRs waiting on the Owner. |
| G5 Weekly eval-gated audit | Knox meta loop; Ona auditor; Boundary 1 repro-match eval. | Report counts output, not outcomes or human-touch. No "delete duplicate gate" proposals. |
| G6 Primitives first | Cooke paved paths; Davis policy file; Ona design tokens. | No per-domain quality grade file; no agent-readiness score per repo. |

## Ranked Kojo additions (say "adopt" by number)

| # | Station | Rule or artifact | Evidence |
|---|---|---|---|
| 1 | Desk, Sentinel | **tier:0 only if all hold:** under 1,000 lines, no migration, no infra or CI, no auth, no audit or monitoring change, no new dependency. Unknown is never tier:0. Bot computes it, never the author. | Ona Day 4 @ 29:29, `0121_29m29s.jpg`; Friedman transcript @ 08:13 |
| 2 | Spec, Witness | **Validation contract** written at spec freeze, SHA-256 in the card. Witness judges against it without reading the diff, by driving the preview. | Tížková @ 12:02, `0020_12m02s.jpg`; @ 13:37, `0022_13m37s.jpg` |
| 3 | Spec, Maker, Witness | **One proving command per acceptance criterion.** PR body pastes the output. No output means not done. | Ayush @ 09:20, `0029_09m20s.jpg` |
| 4 | Desk, Sentinel | **"Files you must look at"** in the merge packet, from code-run flags: new env read, API or contract change, new dependency, persisted shape, auth. | Boundary 2 @ 41:33, `0128_41m33s.jpg` |
| 5 | All stations | **Visible outcome rule:** every run ends PASS, or a `needs-owner` note with what was tried and the proof link. | Ona Day 10 LEARNINGS (Bug Fixer prompt); Day 9 @ 28:18, `0093_28m18s.jpg` |
| 6 | Maker | **Before/After evidence table** in every PR body: state before, state after, proof link. | Isenberg @ 17:40, `0122_17m40s.jpg`; @ 11:09, `0072_11m09s.jpg` |
| 7 | Spec | **Slice cap of 1,000 lines** and tracer-bullet vertical slices; each phase starts with a fresh context. | Ona Day 4 @ 29:29; Pocock @ 43:49, `0254_43m49s.jpg`; @ 29:44, `0141_29m44s.jpg` |
| 8 | Desk | **Triage table** on each new card: Type, Route, Severity, Confidence, Effort, Impact, Next step. | Mastra @ 23:16, `0066_23m16s.jpg` |
| 9 | Recorder | **Outcome and human-touch metrics** weekly: the Owner corrections per card, human PR comments per PR, cards started with no human input, delivery time, defect rate. | Knox @ 03:06, `0012_03m06s.jpg`; Cooke @ 15:55, `0051_15m55s.jpg` |
| 10 | Foreman | **Meta loop:** mine PR review comments and run logs for repeats; propose rules and also propose deleting duplicate gates. | Knox @ 17:37, `0058_17m37s.jpg`; Ona Day 4 auditor (transcript @ 12:31) |
| 11 | Watch, Desk | **Feedback triage:** dedup against open issues, append new repros, rerun the repro on staging, and score repro-match in `golden/`. | Boundary 1 @ 16:55, `0088_16m55s.jpg`; @ 20:18, `0107_20m18s.jpg` |
| 12 | Recorder, Foreman | **`quality.md` graded per domain** (A to D), regraded weekly from code, drift opens a card. | Ona Day 5 @ 11:46, `0045_11m46s.jpg` |
| 13 | Desk | **Pacing cap:** at most N Kojo PRs waiting on the Owner (start at 5). New dispatch waits when full. | Yegge @ 08:58, `0014_08m58s.jpg`; Ronacher @ 15:00, `0050_15m00s.jpg` |
| 14 | Critic | **Hook-point checks:** gate tool calls before use, check results after, guard the stop. Map to Kojo hooks. | Coyle @ 11:39, `0043_11m39s.jpg` |
| 15 | Spec, Scribe | **Decision table in every frozen spec** (Decision, Choice, Rationale), and the spec run updates the docs it touches. | Ona Day 3 @ 06:47, `0024_06m47s.jpg`; Day 8 @ 04:21, `0017_04m21s.jpg` |
| 16 | Scribe, Critic | **Design token rule:** no new color or style outside the token file without editing the file first. | Ona Day 6 @ 03:08, `0021_03m08s.jpg` |
| 17 | Foreman | **Agent-readiness scorecard** per repo, 8 categories (style, build, tests, docs, dev env, observability, security, task discovery). | Tížková @ 18:17, `0032_18m17s.jpg` |
| 18 | Maker, Scribe | **Agent-written label:** anything Kojo writes that leaves the box says so. | Horthy @ 17:54, `x_17m54s.jpg` |

**Not adopted on purpose:** Finch stage 4 auto-merge and Mastra auto-approve toggles. Kojo rule: no auto-merge, the Owner alone merges, releases and runs migrations, LIVE is never PASS.

## ctxr note

ctxr contact sheets made 100% visual coverage possible, but sheet labels break past one hour (filenames are right) and sheets are too small to read slide text, so key frames still need full-size reads.
Fix to ask for later (needs the Owner's yes): correct the hour label and add a per-video OCR text file.

Sources: ctxr corpus on the agent machine (29 videos: README, LEARNINGS, transcripts, 85 contact sheets, 56 full-res frames); the factory guardrails doc, G1 to G6 (kept outside this repo); `ctxr-software-factories-manifest.md`. the Owner's Mac not touched. Pulse, Slack, PostHog, Langfuse and trigger.dev not used: this pass covered a local video corpus only.
