# Spec v1: <title>

**Card:** <KEY>-<n> | **Route:** route:<bug|small|large|product> | **Tier:** computed by `kojo check tier0` | **Flags:** <flags or none>
**Spec hash:** <`kojo check hash spec <file>` output, sha256:...> | **Contract hash:** <`kojo check hash contract <file>` output, sha256:...> | **Frozen:** YYYY-MM-DD HH:MM <zone> | **Writer:** <model>

## In plain words
What this card does and why, in two or three sentences the owner understands cold.

## Outcome and metric
- **Outcome:** ...
- **Metric:** ...

## Who is affected
Customers or users touched, and how. "None, internal only" is allowed if true.

## Parent-Design Diff & Contradiction Check (Gate 2)
Compare older repo code and ADRs against the newer approved design (`parent-diff`). Older code never silently overrides a newer approved design; stop and escalate unresolved contradictions to Desk or the owner.
- Conflicts found: none (or table of Area, Older Repo State, Newer Approved Design, Resolution).

## Deferred Items (Gate 3)
Untracked deferrals: 0. Every deferred item cites a real `<KEY>-<id>` card before freeze (`deferrals`); never place prose deferrals in Non-goals.

## Mid-Rollout Staging Finding Intake (Gate 7)
Open staging findings checked before freeze (required for later waves): none (or list each staging finding and its owning `<KEY>-<id>` card).

<!-- contract:begin -->
## Criteria (each testable, each with one proving command, G8)
| Criterion | Pass condition | Proving command | Expected output |
|---|---|---|---|
| C1 | `<observable result>` | `<exact command: test, script, curl or Playwright spec>` | `<what passing looks like>` |

## User scenarios (Witness runs these blind on the preview)
- **S1 (C1):** As <user>, I <action>, and I see <result>.
<!-- contract:end -->

- Maker pastes each command's real output in the PR body. No output means not done.
- Any change inside the contract block is an amendment with a new contract hash. Witness checks the hash before testing.

## Test seams
- <the public boundary where behavior is observed>

## Baseline (only when improving something that exists)
Today's behavior and metric. Characterization tests first.

## Non-goals
- ...

## Existing primitives and modules to reuse (G6) and Sibling-Path & Legacy-Row Audit (Gate 4)
- `<path or module>`: what to reuse or extend, and for which criterion.
- Sibling sender and execution paths audited: `<list every sibling path sharing this behavior>`.
- Pre-existing persisted rows and legacy state: `<how stored rows behave after the change>`.
- Badge and UI consistency: `<all badge or status surfaces checked for parity>`.
- Banned: a parallel reimplementation of anything listed here.
- Searched (always list, even when none found): `AGENTS.md`, `DESIGN.md`, shared packages, code search terms, `code-review-graph` queries.

## Decision table (G9, copied to the repo docs by Scribe after merge, D-036)
| Decision | Choice | Rationale |
|---|---|---|
| `<area>` | `<what we chose>` | `<why, or "reason not recorded">` |

## Slice size (G9)
- Each slice stays under about 1,000 changed lines (generated files and lockfiles excluded; `kojo check slice-size`). Bigger: split before freeze.
- Each phase (spec, each slice build, review, proof) starts with fresh context from the card.

## Allowed paths
- `path/`

## Risk flags
Only added, never removed. Reason for each.

## Sources
- Decisions, docs, prior art, Inquiry findings (with date or version).
