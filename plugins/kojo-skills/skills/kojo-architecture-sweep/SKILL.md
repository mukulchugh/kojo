---
name: kojo-architecture-sweep
description: "Use when Foreman or a reviewer needs to find where the codebase is hard for agents to change or test, judge a module's shape, or decide where a test seam belongs. Produces proposal cards only, never code changes."
---

# Kojo Architecture Sweep

Station: Foreman (primary), Critic and Spec (use the vocabulary when judging module shape).
Credit: adapted from mattpocock/skills `improve-codebase-architecture` and `codebase-design` (MIT, (c) 2026 Matt Pocock). Output changed from an interactive report to `origin:proactive` proposal cards.

Goal: make the codebase cheaper for agents to change and test, one evidence-backed proposal at a time.

## Vocabulary (use exactly)

- **Module:** anything with an interface and an implementation, at any scale.
- **Interface:** everything a caller must know: types, invariants, ordering, errors, config.
- **Depth:** behavior a caller gets per unit of interface learned. Deep is good, shallow is a smell.
- **Seam:** where behavior can change without editing in place. It is where tests live.
- **Adapter:** a concrete thing that satisfies an interface at a seam. One adapter is a hypothetical seam, two make it real.
- **Leverage:** what callers gain from depth. **Locality:** change and bugs concentrated in one place.
- **Deletion test:** if deleting the module only moves its complexity to callers, it was earning its keep. If complexity vanishes, it was a pass-through.

Avoid "component", "service", "API", "boundary".

## Sweep

1. **Scope first.** Follow the hot spots: `git log` to find files that change most. Honor any area the owner named.
2. **Read** the glossary and recorded decisions in that area. Do not re-litigate decisions already made.
3. **Send a read-only subagent** to walk the code and note friction: concepts spread over many tiny modules, shallow interfaces, helpers extracted only for tests while the real bugs hide in the callers, leaky seams, untested areas.
4. **Apply the deletion test** to each suspect.
5. **Turn the best 3 to 5 into proposal cards** (`origin:proactive`, `route:small` or `route:large`): the module, the friction in plain words, the proposed deeper shape, the seam, the test gain, the blast radius, evidence links. Rank them. Name one recommended first.

## Never

Change code in a sweep. Open more than 5 cards per run. Create cards without Desk. Touch areas owned by someone else except to propose. Propose a rewrite with no evidence. Let subagents write to Linear.
