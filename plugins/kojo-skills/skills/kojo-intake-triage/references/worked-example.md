# Worked example: triage a production monitoring alert

> **A/B:** loaded on demand, never inline (#35 supersedes #13). Recorder compares runs with and without this file on the skill's eval before keeping it.
> **Status:** illustrative. A typical monitoring alert (PostHog, Datadog or similar) that fired twice in one morning with "OPENAI_WEBHOOK_SECRET is not configured" (20 hits).


**Read run (no write tools):** the signal says OpenAI webhooks to `/api/market-signals/open-ai/process-response` are rejected because `OPENAI_WEBHOOK_SECRET` is missing in prod.

**Record:**
| Field | Value |
|---|---|
| Type | prod config gap |
| Route | not a code card |
| Severity | high (every webhook rejected) |
| Confidence | reproduced from the alert payload; root cause is a missing env var, not code |
| Effort | minutes, owner only |
| Impact | market signals from OpenAI responses are lost while it stays unset |
| Next step | `needs-owner` |
| Skills | none |

**Dedup (G12):** an earlier alert on the same message exists; append this repro (time, hit count) instead of a new card.

**Act run:** posts on the existing card: "Prod still rejects OpenAI webhooks (20 hits on the second alert). Needed from you: copy the whsec signing secret from the OpenAI webhook endpoint and set it as OPENAI_WEBHOOK_SECRET in prod." No Maker card: Kojo holds no prod credentials.

**Gates:** this was a Watch signal, so `cap --station watch` ran (1 of 3 today). Dry-run gate: 0 of 5, relay stays off.
**What did not run:** no check of how many signals were lost (needs an event query in the monitoring tool, next run).
