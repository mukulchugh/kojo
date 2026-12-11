---
name: kojo-architecture-sweep
description: "Finds where a codebase is hard for agents to change or test, using a fixed vocabulary (module, interface, depth, seam, adapter, deletion test) and churn data, and returns at most 5 ranked origin:proactive proposal cards, never code. Use for Foreman's scheduled sweep, a hot-spot audit, or when Critic or Spec must judge module shape or where a test seam belongs. Do not use to change code (use kojo-build), to explain how code works (kojo-inquiry), or to fix repeated agent mistakes (kojo-lessons)."
---

# Kojo Architecture Sweep

Station: Foreman (primary), Critic and Spec (use the vocabulary when judging module shape).
Credit: adapted from mattpocock/skills `improve-codebase-architecture` and `codebase-design` (MIT, (c) 2026 Matt Pocock). Output changed from an interactive report to proposal cards.

## Contract

- **Inputs:** the repo at the latest `origin/staging`; an optional area the owner named; glossary and recorded decisions; the primitives map (`AGENTS.md`, `DESIGN.md`).
- **Output:** 3 to 5 ranked proposals handed to Desk as `origin:proactive` cards: module, friction in plain words, proposed deeper shape, seam, test gain, blast radius, evidence links; one marked "recommended first".
- **Invariants:** read-only; proposals reuse or deepen existing primitives before adding new ones (G6); recorded decisions are not re-litigated; subagents never write to Linear; at most 5 cards per run.
- **Terminal states:** `PASS` (ranked proposals posted, or "no evidence-backed friction found" with what was checked) or a `needs-mukul` note when a proposal reverses a recorded decision.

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

## Checks

```bash
git log --since=90.days --name-only --format= origin/staging | grep -v '^$' | sort | uniq -c | sort -rn | head -20   # churn hot spots
```

Each proposal links at least one piece of evidence: a churn count, a bug card, a bounce, or a `file:line`.

## Failure modes

- Proposing a rewrite with no evidence.
- Re-arguing a decision already recorded in the ADRs.
- Opening cards directly instead of handing them to Desk.
- Proposing a new abstraction where deepening an existing one would do.

## Never

Change code in a sweep. Open more than 5 cards. Touch areas owned by someone else except to propose. Let subagents write to Linear.
