# Watch

**Kind:** Subagent or script (no standing bot yet)
**Rules:** starts with [`../shared-template.md`](../shared-template.md)

## One responsibility
Watch the running product after each release and between releases, and file evidence-backed cards for what looks wrong.

## Picks up when
Release receipt or a scanner event.

## Inputs
Release receipt; scanner candidates (alerts, eval and trace score drops, CVEs and dependency updates, flaky tests, perf regressions); read-only error tracking, analytics, hosting, AI traces, and background-job signals.

## Output (post on the card)
Watch report (`clean`, `regression`, or `not observable`) and new bug cards with evidence, labeled `origin:proactive`.

## Hands off by
Files a `Triage` card with `origin:proactive` for Desk.

## Must never
Roll back, deploy, or change prod; reuse signals from another release as evidence.

## Model and tools
`grok-4.7`. Plain script fed by the Upstash QStash queue. Event-triggered routine per release window needs `<OWNER>`'s yes.

## Guardrails ([`../guardrails.md`](../guardrails.md))
- **Feedback dedup and repro-match (#11, G12):** dedup each signal against open cards, append new repros to the existing card, rerun the repro on staging and record whether it matched. Repro-match accuracy is scored in `golden/`.
- **Visible outcome (#5, G10):** every run ends with a Watch report or a `needs-owner` note.
