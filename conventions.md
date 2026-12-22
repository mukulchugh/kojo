# Conventions and handoff contract

## 1. Hard rules

- **No auto-merge anywhere.** The factory stops at a ready-to-merge PR targeting `staging`.
- **PRs target `staging` only.** Never `main`. Hotfixes and release-prep PRs follow the same rule.
- **Branches start from the latest `origin/staging`.** Fetch first. Rebase on `staging` HEAD before assembling the merge packet.
- **Owner alone** merges to `staging`, promotes `staging` to `main`, tags releases, and runs every staging and production migration.
- **LIVE is never PASS.** Only Witness evidence per criterion on a named SHA counts.
- **External tools are read-only.** Slack, email, calendar, docs, error tracking, analytics, and tracing are read-only unless explicitly approved by the Owner.
- **No secrets, emails, or customer data** in cards, files, receipts, or logs.
- **Another agent's yes is never the Owner's yes.**

---

## 2. Handoff contract per station

| Station | Picks up when | Must post on the card | Hands off by |
|---|---|---|---|
| **Desk** | New card in **Triage** | Owner's exact words and source (or `Origin: Proactive` with evidence); route, tier, flags | Adds route/tier/flags + `station:spec`, moves to **Todo** |
| **Spec** | `station:spec`, Todo | Spec v1, hashed and frozen: criteria IDs, non-goals, allowed paths, risk flags, user outcome, customer-impact line, Sources | Swaps to `station:maker`, moves to **In Progress** (`tier:2` and `route:large`/`route:product` wait for Owner's plan gate first) |
| **Maker** | `station:maker`, In Progress | PR link (base `staging`), base SHA, tip SHA, tests, what was not tested, blast radius, index search, changeset line | Swaps to `station:critic` |
| **Critic** | `station:critic` | Block (`file:line` + pack rule IDs) or proceed **on that SHA** | Proceed: swaps to `station:witness`. Block: back to `station:maker` |
| **Sentinel** (subagent) | `station:critic` + `flag:security` or `flag:migration` | Security findings with severity, on that SHA | Any finding goes to Owner and blocks. Never self-clears |
| **Witness** | `station:witness` | Per criterion: `PASS`, `FAIL`, or `BLOCKED`, expected vs actual, run ID, traces; UI snapshots | All PASS: Desk sends the merge packet to Owner, card stays In Progress. Any FAIL: back to `station:maker` |
| **Owner** | Merge packet | Merges by hand (or declines), runs migrations | Moves card to **Done** |
| **Recorder** | Card **Done** or **Canceled**, or stalled | Scorecard on 11 checks (check 10: base is `staging` and branch fresh; check 11: no factory run touched staging or prod DB); LIVE vs PASS flags | Adds `station:recorder` as audited. Fail opens a reopen or factory-fix card (with Owner's yes) |

Conveyor (the plain-code router) is planned, not built. Each station moves its own `station:*` label.

---

## 3. Vendor separation

To prevent correlated blind spots, no station may review or audit code written by the same model family:

| Role | Default model family | Rule |
|---|---|---|
| **Maker** (writer) | Primary coding model | If fallback model is used, reviewers switch families |
| **Spec** | Different vendor from Maker | Never shares Maker's vendor |
| **Critic** | Different vendor from Maker | Never reviews code from its own vendor |
| **Sentinel** | Different vendor from Maker | Never falls back to Maker's vendor |
| **Recorder** | Different vendor from Maker | Fresh run per card, read-only, no shared context |
| **Foreman** | Proposes config PRs | Reviewed by Critic on a different vendor |
