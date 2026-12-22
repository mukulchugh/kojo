# Upstash (QStash) queue plan

**Status: plan only.** Kojo ships no Conveyor service, QStash client or Linear client. The queue that works today is `local`. To use a hosted queue now, connect your own `command` or `webhook` ([kojo-edge](packages/kojo-edge/README.md)).

**Why Upstash:** Agents run on cloud agent workers and bots, so the queue only hands out cards and retries webhooks. Use a **separate, factory-only** Upstash account so factory automation never shares credentials or rate limits with your product infrastructure.

No tokens, keys, or URLs are stored in this repository.

---

## 1. Prerequisites

- [ ] Create a **separate, factory-only** Upstash account.
- [ ] Store the QStash token and the current and next signing keys in your secret manager or masked CI/host secret fields. Never store them in a file, card, or chat.
- [ ] Deploy the Conveyor HTTP endpoint (for example, a serverless function in your factory-config deployment) to receive inbound webhooks and publish QStash messages.

---

## 2. Topics (QStash URL groups)

| Topic | Published by | Delivers to | Payload (no secrets) |
|---|---|---|---|
| `factory.card.intake` | Linear webhook relay (card in Triage) | Desk | `card_id` |
| `factory.station.spec` | Conveyor on `station:spec` | Spec | `card_id` |
| `factory.station.maker` | Conveyor on `station:maker` | Maker (cloud agent launch) | `card_id`, `base_sha` |
| `factory.station.critic` | Conveyor on `station:critic` | Critic | `card_id`, `tip_sha` |
| `factory.station.sentinel` | Conveyor on `station:critic` + `flag:security` or `flag:migration` | Sentinel | `card_id`, `tip_sha` |
| `factory.station.witness` | Conveyor on `station:witness` | Witness | `card_id`, `tip_sha`, `preview_url` |
| `factory.packet.ready` | Conveyor when `readyForOwner(card, sha)` is true ([G1](guardrails.md)) | Desk (merge packet to Owner) | `card_id`, `sha` |
| `factory.station.recorder` | Conveyor on `Done`, `Canceled`, or stall | Recorder (fresh run) | `card_id` only |
| `factory.staging.moved` | GitHub push to `staging` | Conveyor (refresh open branches, rerun gates) | `new_staging_sha` |
| `factory.dlq` | QStash dead letters | Desk needs-you digest | `message_id`, `topic` |

---

## 3. Webhooks needed

**Inbound to Conveyor:**
- **Linear webhook** on your factory team: issue created, state changed, label changed.
- **GitHub webhook** on your target app repo(s): `pull_request` (`opened`, `synchronize`), `check_suite` (`completed`), `push` to `staging`.
- **Cloud agent status webhook** (signed): notifies Conveyor when Maker or Witness completes a run.

**Outbound from QStash:**
- One delivery endpoint per station (bot webhook routine or Conveyor launch). Each routine requires Owner approval before activation.

---

## 4. Delivery rules

- **Dedup key:** `<card_id>+<station>+<sha>`. A retry never starts a second run. CI and review nudges add the failure signature (check, commit, status, log tail) and fire only when it changes ([G3](guardrails.md)).
- **Signature verification:** Verify every QStash call with both current and next signing keys.
- **Retries:** 3 retries, exponential backoff from 10s, doubling, capped at 5 min, then route to `factory.dlq` ([G4](guardrails.md)).
- **Flow control:** One in-flight message per card per station; Maker capped at 5 parallel lanes per card.
- **Back-pressure:** Pause new `factory.station.maker` publishes while 3 `tier:1` or `tier:2` merge packets are waiting on the Owner.
- **Queue guards ([G4](guardrails.md)):**
  - **Stall kill:** a run with no agent activity for 5 min (suggested) is stopped and retried.
  - **Re-read before dispatch:** Conveyor re-reads the Linear card state right before each dispatch and skips moved, canceled or held cards.
  - **Respawn cap:** count per card and station, saved durably (not in memory). At 3, stop and tell Desk.
  - **Stop flag:** one factory-wide flag checked before every dispatch. Set, new dispatch halts. Only the Owner sets or clears it.
- **Schedules (require Owner approval):** daily digest and factory tick for timeouts and expiries.
