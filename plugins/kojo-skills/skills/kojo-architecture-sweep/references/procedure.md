# Kojo Architecture Sweep: procedure

Loaded on demand from `SKILL.md` (v2.0.0 keeps `SKILL.md` under 80 lines, #23). The contract, checks and stop rules in `SKILL.md` win over this page.

## Vocabulary (use exactly)

- **Module:** anything with an interface and an implementation. **Interface:** everything a caller must know (types, invariants, ordering, errors, config).
- **Depth:** behavior per unit of interface. Shallow is a smell. **Seam:** where behavior can change without editing in place; tests live there.
- **Adapter:** a concrete thing that fills a seam. One adapter is a hypothetical seam, two make it real.
- **Deletion test:** if deleting a module only moves its complexity to callers, it earns its keep. If complexity vanishes, it was a pass-through.

## Sweep

1. **Scope by churn** (below), honoring any area the owner named.
2. **Read** the glossary and decisions for that area.
3. **Send a read-only subagent** to note friction: concepts spread over tiny modules, shallow interfaces, test-only helpers while bugs hide in callers, leaky seams, untested areas, duplicated primitives.
4. **Apply the deletion test** to each suspect.
5. **Rank and propose** the best 3 to 5.
