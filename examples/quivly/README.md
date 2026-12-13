# Quivly Kojo Example

This directory holds the Quivly-specific values layered on top of the generic core at the repository root. No secrets, tokens, emails, or customer data are stored here.

---

## Configuration values

| Setting | Value |
|---|---|
| **Owner (`<OWNER>`)** | Mukul Chugh |
| **Target application repo** | `quivly/quivly-app` |
| **Base branch for PRs** | `staging` (never `main`) |
| **Production branch** | `main` (Owner promotes by hand) |
| **Linear workspace** | Work Desk |
| **Linear team (`<LINEAR_TEAM>`)** | `DESK` |
| **Linear label group** | `factory` (see [`../../linear-labels.md`](../../linear-labels.md)) |
| **Preview DB** | Per-PR Supabase preview branch (no staging or prod DB credentials in factory) |
| **Preview hosting** | Vercel PR preview deployments |
| **Queue** | Separate, factory-only Upstash QStash account (Quivly's product Trigger.dev project is untouched) |

---

## Protected areas

- **Monaco:** Never touch Monaco except to propose changes. Owned separately.
- **Staging and prod databases:** Maker and Witness never hold staging or prod credentials. Mukul runs every staging and prod migration by hand.

---

## Read-only connectors

- **Internal data / ops:** Pulse (read-only)
- **Analytics:** PostHog (read-only)
- **Error tracking:** Sentry (read-only)
- **AI traces:** Langfuse (read-only)
- **Hosting:** Vercel (read-only)
- **Product background jobs:** Trigger.dev (read-only; factory queue is separate on Upstash QStash)
- **Comms and docs:** Slack, Gmail, Calendar, Notion, Granola (all strictly read-only)

---

## Current status

- **Wiring:** Complete in this repo.
- **Conveyor and Upstash QStash:** Pending creation of the factory-only Upstash account. Until Conveyor is live, each station moves its own `station:*` label on `DESK` (with Owner approval for Linear writes).
- **Decisions log:** See [`decisions.md`](decisions.md).

- [docs-map.md](docs-map.md): where `quivly/quivly-app` keeps each kind of doc and its ADR format; Scribe logs decisions there (DEC-020)

## Design adapter (v2.1.0)

- [design-map.md](design-map.md): Quivly's filled-in design map for `kojo-design-system` (tokens, indigo usage, primitives, motion, dark mode, allowlist), read from `quivly/quivly-app` on `staging` 2026-12-12.
- [kojo.json](kojo.json): Quivly's one Kojo file (v2.1.0, schema `plugins/kojo-skills/schemas/kojo.schema.json`). Commit it at the quivly-app root; every gate reads it. Banned imports live in `boundaries.forbiddenPatterns`, allowlists in `design.*`, and `ratchet.baseline` stays null until the owner runs `kojo-setup.sh --baseline`.
- The plugin's owner label is `needs-owner`. Quivly's Linear team still uses `needs-mukul` until the owner renames it or reruns `/kojo-init`.
