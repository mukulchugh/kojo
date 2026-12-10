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
