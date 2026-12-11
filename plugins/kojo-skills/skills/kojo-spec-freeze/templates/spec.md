# Spec v1: <title>

**Card:** KOJO-<n> | **Route:** route:<bug|small|large|product> | **Tier:** tier:<0|1|2> | **Flags:** <flags or none>
**Spec hash:** sha256:<hash of everything below this line> | **Frozen:** YYYY-MM-DD HH:MM <zone> | **Writer:** <model>

## In plain words
What this card does and why, in two or three sentences the owner understands cold.

## Outcome and metric
- **Outcome:** ...
- **Metric:** ...

## Who is affected
Customers or users touched, and how. "None, internal only" is allowed if true.

## Criteria (each testable)
- **C1:** ...
- **C2:** ...

## Test seams
- <the public boundary where behavior is observed>

## Baseline (only when improving something that exists)
Today's behavior and metric. Characterization tests first.

## Non-goals
- ...

## Proving commands (one per criterion, G8)
| Criterion | Proving command | Expected output |
|---|---|---|
| C1 | `<exact command>` | `<what passing looks like>` |

- Maker pastes each command's real output in the PR body. No output means not done.

## Validation contract (G8)
- Contract = criteria, pass conditions, proving commands and user scenarios above.
- Contract SHA-256: `<set at freeze>`. Any change is an amendment with a new hash.
- Witness tests the running preview against this contract only, without reading the diff.

## Decision table (G9)
| Decision | Choice | Rationale |
|---|---|---|
| `<area>` | `<what we chose>` | `<why>` |

## Slice size (G9)
- Each slice stays under about 1,000 changed lines (generated files and lockfiles excluded). Bigger: split before freeze.
- Each phase (spec, each slice build, review, proof) starts with fresh context from the card.

## Existing primitives and modules to reuse (G6)
- `<path or module>`: what to reuse or extend, and for which criterion.
- Banned: a parallel reimplementation of anything listed here.
- Searched (always list, even when none found): `AGENTS.md`, `DESIGN.md`, shared packages, code search terms, `code-review-graph` queries.

## Allowed paths
- `path/`

## Risk flags
Only added, never removed. Reason for each.

## Sources
- Decisions, docs, prior art, Inquiry findings (with date or version).
