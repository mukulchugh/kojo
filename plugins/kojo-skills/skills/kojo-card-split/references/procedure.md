# Kojo Card Split: procedure

Loaded on demand from `SKILL.md`. The contract, checks and stop rules in `SKILL.md` win over this page.

## Slice rules

- **Sub-hour vertical bundling:** keep multi-part initiatives to 3 to 4 cohesive, file-disjoint vertical PRs max (and 1 PR for small or medium asks). Do not fragment into 15+ micro-PRs that ping-pong through review and CI.
- Cut a narrow but complete path through every layer it touches (schema, API, UI, tests). Not one layer at a time.
- **Gate 1 (1-to-1 Requirement-to-Card Traceability Matrix):** list every approved requirement `R1..Rn` in a table mapping each row to exactly one owner card, target surface and criterion. Verify 0 unmapped rows with `python3 $KOJO_PLUGIN_ROOT/scripts/kojo-check.py trace --plan split-plan.md`.
- Prefactor first: make the change easy, then make the easy change.
- Each card lists its blockers. Cards with no open blockers are ready now.
- Shared files (schema, migration numbering, lockfile, route tables): one card at a time.
- Every criterion `Cn` maps to exactly one slice. Never split one criterion across lanes that write the same file.

## Wide refactors: expand, migrate, contract

1. Expand: add the new form next to the old. Nothing breaks.
2. Migrate call sites in batches sized by blast radius, one card per batch, each blocked by the expand.
3. Contract: delete the old form in a card blocked by every batch.

## Large-route plan

1. **Frame:** done as a falsifiable predicate, scope in rough units, rigor level (higher for one-way doors).
2. **Order:** riskiest unknown first; the verification harness before features; capture the baseline first.
3. **Throughput checkpoint** (four lines): blocking first steps, independent workstreams, shared mutable state, smallest safe decomposition. "n/a" needs a reason.
4. **Verdicts:** VERIFIED, NOT VERIFIED or INCONCLUSIVE. Inconclusive is not a pass.
