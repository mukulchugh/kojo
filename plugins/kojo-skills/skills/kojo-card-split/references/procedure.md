# Kojo Card Split: procedure

Loaded on demand from `SKILL.md` (v2.0.0 keeps `SKILL.md` under 80 lines, #23). The contract, checks and stop rules in `SKILL.md` win over this page.

## Slice rules

- Cut a narrow but complete path through every layer it touches (schema, API, UI, tests). Not one layer at a time.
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
