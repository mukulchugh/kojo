# Quivly Kojo Decisions Log

Append-only record of architectural and operational decisions for the Quivly Kojo instance.

| Date | ID | Decision | Rationale |
|---|---|---|---|
| 2026-12-10 | DEC-001 | Target `staging` for all factory PRs; never open PRs to `main` | Keeps `main` promotion, release tagging, and production migrations strictly under Mukul's manual control. |
| 2026-12-10 | DEC-002 | Scope factory Linear writes to team `DESK` (workspace "Work Desk") using label group `factory` | Keeps factory state isolated on one board without altering existing `DESK` workflow states. |
| 2026-12-10 | DEC-003 | Enforce strict model vendor separation across Maker, Critic, Sentinel, and Recorder | Prevents correlated blind spots when the same model family writes and reviews a change. |
| 2026-12-10 | DEC-004 | Use a separate, factory-only Upstash QStash account instead of Quivly's product Trigger.dev project | Isolates factory queue traffic, credentials, and rate limits from Quivly's production background jobs. |
| 2026-12-10 | DEC-005 | Keep all comms and observability connectors strictly read-only | Eliminates risk of unintended outbound messages or production mutations by autonomous stations. |
| 2026-12-10 | DEC-006 | Host factory config in a private GitHub repo (`mukulchugh/kojo`) with a generic core and `examples/quivly/` | Makes the blueprint distributable for the team now and ready to open-source later without leaking org-specific details. |
| 2026-12-10 | DEC-007 | Enforce CI checks blocking em dashes and API-key-like strings on every push and PR | Prevents accidental secret leaks and enforces house style automatically. |
| 2026-12-11 | DEC-008 | Ready is proven on one head SHA: one `readyForOwner(card, sha)` rule gates the merge packet; pending or unknown counts as not ready; Critic, Witness and Sentinel verdicts key on (PR, head SHA) and a new push voids them (Quivly log D-024, [guardrails G1](../../guardrails.md)) | Copied from Composio Agent Orchestrator; stops false "ready" claims and double reviews. |
| 2026-12-11 | DEC-009 | Maker's PR shepherd is a head-SHA watcher with exit codes 0, 2, 3, 4, 5 and no merge step (Quivly log D-025, G2) | Copied from OpenAI Symphony with its squash-merge removed; the Owner stays the only merge gate. |
| 2026-12-11 | DEC-010 | Failures are sent once per signature (check, commit, status, log tail); caps of 3 review-fix rounds and 3 `[ci-fix]` commits per PR, then escalate (Quivly log D-026, G3) | Composio dedup plus Ona Memo cap; stops fix loops. |
| 2026-12-11 | DEC-011 | Durable queue guards: backoff from 10s capped at 5 min, 5 min stall kill, Linear re-read before dispatch, durable respawn cap of 3, factory-wide stop flag only the Owner clears (Quivly log D-027, G4) | Symphony and Gas Town; prevents spawn storms and stale dispatch. Thresholds unmeasured. |
| 2026-12-11 | DEC-012 | Weekly self-audit gated by evals: Recorder re-grades `quality.md`, Foreman proposes rule changes only for repeats, each prompt change ships with passing decision cases (Quivly log D-028, G5) | Ona Memo auditor and Gas Town evals; proposals only, the Owner approves. |
| 2026-12-11 | DEC-013 | Primitives first, reuse first: live codebase inventory before every spec, a required reuse list in each frozen spec, Maker reuses or extends and justifies any new primitive, Critic blocks duplicates, Scribe keeps `AGENTS.md`, `DESIGN.md` and primitives indexes current (Quivly log D-029, [guardrails G6](../../guardrails.md)) | Requested by the Owner: the factory must know what exists and reuse it, building primitives first. |
