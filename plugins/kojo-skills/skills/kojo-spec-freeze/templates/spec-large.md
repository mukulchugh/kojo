# Large Initiative Spec v1: <title>

**Card:** <KEY>-<n> | **Route:** route:large | **Tier:** computed by `kojo check tier0` | **Flags:** <flags or none>
**Spec hash:** <`kojo check hash spec <file>` output, sha256:...> | **Contract hash:** <`kojo check hash contract <file>` output, sha256:...> | **Frozen:** YYYY-MM-DD HH:MM <zone> | **Writer:** <model>

## In plain words
What this multi-PR initiative delivers and why, in two or three sentences the owner understands cold. Target sub-hour delivery in 3 to 4 cohesive, file-disjoint vertical PRs max.

## Outcome and metric
- **Outcome:** ...
- **Metric:** ...

## 1-to-1 Requirement-to-Card Traceability Matrix (Gate 1)
Verified by `kojo-check.py trace`. Unmapped rows: 0.

| Req ID | Requirement | Owner Card | Target Surface | Criteria |
|---|---|---|---|---|
| R1 | `<approved requirement>` | `<KEY>-<id>` | `<paths>` | `C1` |

## Parent-Design Diff & Contradiction Check (Gate 2)
Verified by `kojo-check.py parent-diff`. Older code or ADRs never silently override a newer approved design; stop and escalate unresolved contradictions to Desk or the owner.
- Conflicts found: none (or table of Area, Older Repo State, Newer Approved Design, Resolution).

## Deferred Items (Gate 3)
Verified by `kojo-check.py deferrals`. Untracked deferrals: 0. Every deferred item cites a real `<KEY>-<id>` card before freeze; parent cannot close while any deferral card is unmerged.

## Mid-Rollout Staging Finding Intake (Gate 7)
Open staging findings checked before freezing each later wave: none (or list each staging finding and its `<KEY>-<id>` card).

<!-- contract:begin -->
## Criteria (each testable, each with one proving command, G8)
| Criterion | Pass condition | Proving command | Expected output |
|---|---|---|---|
| C1 | `<observable result>` | `<exact command: test, script, curl or Playwright spec>` | `<what passing looks like>` |

## Initiative-Level Live Staging Proof Gate (Gate 6)
Witness verifies all five checks on live staging before closing the initiative:
- **Real destination side-effect counts:** actual writes, deliveries or records match expected counts at the destination.
- **Live telemetry > 0:** real events, metrics or traces arrive in staging telemetry for the new path.
- **Pre-existing saved rows:** rows persisted before the rollout load, render and update without error or badge mismatch.
- **In-flight async parent/child state:** running background jobs, queues or parent/child workflows finish cleanly without orphan state.
- **Zero unowned deferrals:** every deferral cites a merged or tracked `<KEY>-<id>` card; parent stays open until deferral cards merge.

## User scenarios (Witness runs these blind on the preview and staging)
- **S1 (C1):** As <user>, I <action>, and I see <result>.
<!-- contract:end -->

## Existing primitives and Sibling-Path & Legacy-Row Audit (G6, Gate 4)
- `<path or module>`: what to reuse or extend.
- Sibling sender and execution paths, pre-existing persisted rows, and badge consistency audited: `<summary>`.
- Searched: `AGENTS.md`, `DESIGN.md`, shared packages, code search terms, `code-review-graph` queries.

## Decision table (G9, copied to the repo docs by Scribe after merge, D-036)
| Decision | Choice | Rationale |
|---|---|---|
| `<area>` | `<what we chose>` | `<why, or "reason not recorded">` |

## Slice plan (G9, 3 to 4 file-disjoint vertical PRs max)
- Each vertical PR stays under 1,000 changed lines (`kojo check slice-size`) and starts with fresh context.

## Allowed paths
- `path/`

## Risk flags and Sources
- Flags (add-only) and primary sources with date or version.
