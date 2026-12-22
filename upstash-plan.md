# Upstash (QStash) queue plan

**Status:** the edge ([kojo-edge](packages/kojo-edge/README.md)) ships built-in QStash and Linear clients and deploys to Vercel (owner decision, Dec 23). Kojo Core (`crates/`) stays vendor-free. The `local` queue still works with zero infra. The station routing in this plan (who publishes each job) is still a plan.

**Why Upstash:** Agents run on cloud agent workers and bots, so the queue only hands out cards and retries webhooks. Use a **separate, factory-only** Upstash account so factory automation never shares credentials or rate limits with your product infrastructure.

No tokens, keys, or URLs are stored in this repository.

---

## 1. Prerequisites

- [ ] Create a **separate, factory-only** Upstash account.
- [ ] Store the QStash token and the current and next signing keys in your secret manager or masked CI/host secret fields. Never store them in a file, card, or chat.
- [ ] Deploy the Conveyor HTTP endpoint (for example, a serverless function in your factory-config deployment) to receive inbound webhooks and publish QStash messages.

---

## 2. Topics (QStash URL groups)

Each topic is a QStash URL group with the same name. The edge (`packages/kojo-edge`) publishes and consumes exactly these names; a test keeps this table and the code in step.

| Topic | Published by | Delivers to | Payload (no secrets) |
|---|---|---|---|
| `kojo.tracker.<event>` | Linear webhook relay (`POST /api/linear`), for example `kojo.tracker.issue` | Desk and Conveyor | the signed Linear event |
| `kojo.vcs.<event>` | GitHub webhook relay (`POST /api/webhook/vcs`): pull request, check suite, push to the base branch | Conveyor (refresh open branches, rerun gates) | the signed event |
| `kojo.runtime.<event>` | Cloud agent status webhook (`POST /api/webhook/runtime`) | Conveyor | run id and status |
| `kojo.jobs` | Conveyor, one StationJob per station run (spec, maker, critic, sentinel, witness, recorder) | Edge worker (`POST /api/queue?topic=kojo.jobs`) | `job` (station, workItemId, sha), `branch`, `baseSha` |
| `kojo.verdicts` | Edge worker, one per gate it ran | Desk (merge packet only when `kojo check ready` passes, [G1](guardrails.md)) | GateVerdict bound to one SHA |
| `kojo.dispatched` | Edge worker after the runtime accepted a job | Desk and Recorder | `runId`, `job`, `branch`, `sha` |
| `kojo.manual` | Edge worker when the runtime is `manual` | Owner | `runId`, `job` |
| `kojo.dead` | Edge worker (bad message, lost lease, retries used up) and the QStash failure callback | Desk needs-you digest | `reason`, `message` |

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
- **Retries:** 3 retries, exponential backoff from 10s, doubling, capped at 5 min, then route to `kojo.dead` ([G4](guardrails.md)).
- **Flow control:** One in-flight message per card per station; Maker capped at 5 parallel lanes per card.
- **Back-pressure:** Pause new `kojo.jobs` publishes for the maker station while 3 `tier:1` or `tier:2` merge packets are waiting on the Owner.
- **Queue guards ([G4](guardrails.md)):**
  - **Stall kill:** a run with no agent activity for 5 min (suggested) is stopped and retried.
  - **Re-read before dispatch:** Conveyor re-reads the Linear card state right before each dispatch and skips moved, canceled or held cards.
  - **Respawn cap:** count per card and station, saved durably (not in memory). At 3, stop and tell Desk.
  - **Stop flag:** one factory-wide flag checked before every dispatch. Set, new dispatch halts. Only the Owner sets or clears it.
- **Schedules (require Owner approval):** daily digest and factory tick for timeouts and expiries.
