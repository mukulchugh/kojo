# Sample Kojo Example

This directory holds the sample-org values layered on top of the generic core at the repository root. No secrets, tokens, emails, or customer data are stored here.

---

## Configuration values

| Setting | Value |
|---|---|
| **Owner (`<OWNER>`)** | the Owner |
| **Target application repo** | `your-org/sample-app` |
| **Base branch for PRs** | `staging` (never `main`) |
| **Production branch** | `main` (Owner promotes by hand) |
| **Linear workspace** | your tracker workspace |
| **Linear team (`<LINEAR_TEAM>`)** | `KEY` |
| **Linear label group** | `factory` (see [`../../linear-labels.md`](../../linear-labels.md)) |
| **Preview DB** | Per-PR Supabase preview branch (no staging or prod DB credentials in factory) |
| **Preview hosting** | Vercel PR preview deployments |
| **Queue** | `local` files. A hosted queue is [planned, not built](../../upstash-plan.md). |

---

## Protected areas

- **Separately owned modules:** Propose changes to these modules. Never edit them directly.
- **Staging and prod databases:** Maker and Witness never hold staging or prod credentials. The Owner runs every staging and prod migration by hand.

---

## Read-only connectors

- **Internal data / ops:** your internal data tool (read-only)
- **Analytics:** PostHog (read-only)
- **Error tracking:** Sentry (read-only)
- **AI traces:** Langfuse (read-only)
- **Hosting:** Vercel (read-only)
- **Product background jobs:** Trigger.dev (read-only; the factory queue is separate)
- **Comms and docs:** Slack, Gmail, Calendar, Notion, Granola (all strictly read-only)

---

## Current status

- **Example only:** These files show sample values. They do not connect to a live service.
- **Conveyor and Upstash QStash:** Planned, not built. Each station moves its own `station:*` label on `KEY` (with Owner approval for Linear writes).
- **Decisions log:** See [`decisions.md`](decisions.md).

- [docs-map.md](docs-map.md): where `your-org/sample-app` keeps each kind of doc and its ADR format; Scribe logs decisions there (DEC-020)

## Design adapter (v2.1.0)

- [design-map.md](design-map.md): the sample org's filled-in design map for `kojo-design-system` (tokens, accent usage, primitives, motion, dark mode, allowlist).
- [kojo.json](kojo.json): the sample org's one Kojo file (v2.1.0, schema `plugins/kojo-skills/schemas/kojo.schema.json`). Commit it at the sample-app root; every gate reads it. Banned imports live in `boundaries.forbiddenPatterns`, allowlists in `design.*`, and `ratchet.baseline` stays null until the owner runs `kojo-setup.sh --baseline`.
- The plugin's owner label is `needs-owner`. 
