# kojo-edge

The TypeScript edge control plane for Kojo. It moves events and jobs; the `kojo` binary makes every decision.

**Needs:** the `kojo` binary (`KOJO_BIN` or PATH) and Node. Vercel runs Node 26.x (`engines` in `package.json`, the current LTS). Locally and in CI any Node 22.18 or newer works, since it runs `.ts` directly (CI uses Node 24).

## Run

```
npm install
export KOJO_RELAY_SECRET=...            # shared webhook secret (unset = every webhook refused)
node src/index.ts serve --repo-root .   # GET /health, GET /status, POST /webhook/:slot
node src/index.ts worker --once         # one job: STOP check, lease, gates, dispatch
node src/index.ts check-ready --snapshot pr.json --sha <sha> --verdicts verdicts.json
```

## How it plugs in

- **Queue:** `local` (files under `.kojo/queue`, same layout as kojo-core), `upstash` / `qstash` (built-in QStash client, push delivery, see Deploy to Vercel) or any queue via `adapters.queue.command` / `webhook`.
- **Runtime:** `manual` (jobs parked on `kojo.manual`), `cmux` (calls `kojo cmux-runtime`) or any runner via `command` / `webhook`.
- **Tracker:** `none`, `local`, `linear` (built-in GraphQL client, `LINEAR_API_KEY`), or `command` / `webhook` (ops `get`, `post`, `set_state`).
- **Built-in clients (owner decision, Dec 23):** the edge ships QStash (queue `upstash` or `qstash`) and Linear (tracker `linear`) clients so it runs on Vercel with no wrapper. Kojo Core (`crates/`) stays vendor-free. Any other vendor name (for example `jira` or `sqs`) still needs your own `command` or `webhook`. A `command` or `webhook` always wins over a built-in client.
- **Contract:** `{"slot","op","payload"}` in, `{"ok":true,"result":...}` out. Webhooks must be HTTPS.

## Safety

- Fails closed on a missing secret, bad signature, failed STOP check, missing `kojo` or malformed reply.
- Webhook signatures are HMAC-SHA256 over `slot\ntimestamp\neventId\ntype\nbody`. The `x-kojo-timestamp` header (unix seconds) must sit inside `replayWindowSec` (default 300). Dedup keys on slot, type, the signed event id and body: a replay of one delivery is a duplicate, and an unsigned id swap is a 401. A dedup entry is kept for at least two replay windows; the size cap never evicts one younger than that.
- `check-ready` needs `--verdicts` (a JSON array of gate verdicts, or `{"verdicts": [...]}`). Bare SHAs never make a PR ready. Snapshots must carry `unresolvedThreads` and `labels`, or the answer is UNKNOWN.
- Adapters and the `kojo` binary run with PATH, HOME and LANG only. Name extra variables in `adapters.<slot>.options.envPassthrough`; names that carry a relay or signing secret are refused.
- Evidence gate (guardrail G13): a `spec` or `maker` job is dispatched only with at least one `evidence: [{ kind, link, source? }]` entry on the job message, next to `job`, `branch` and `baseSha` (`route` and `urgent` may ride along and change nothing). Kinds: `prod-signal`, `telemetry`, `metrics`, `benchmark`, `bug-repro`, `inquiry-brief`. A `source` must name a `signals.readOnlySources` entry, or `signals` when `adapters.signals.kind` is not `none`. Spec is placed remotely only: it needs `adapters.runtime.kind: "custom"` with `options.remote: true`, so the default `manual` runtime (also the one in `deploy/kojo.json`) refuses every `spec` job. A refused job returns `kind: "escalated"` (`evidence-missing`, `evidence-kind-invalid`, `evidence-source-unknown` or `spec-not-remote`), takes no lease, and queues one `action: "escalation"` job for the `desk` station on `kojo.jobs`.
- No merge path. Never moves a work item to `merged`. `allowAutoMerge` is the constant `false`.
- Only the interface station delegates ([guardrails G14](../../guardrails.md), `governance.interfaceStation` in `kojo.json`, default `desk`). A job message may carry `requestedBy` (`owner`, `edge` or a station), `action` (`dispatch`, `escalation`, or an owner-only `merge`, `release`, `migration`, `architecture`, `security`), `waitsOnHuman` and `origin` (`relay` or `edge`). A downstream job needs `requestedBy` set to the interface station, or `origin: "relay"`. A refused job is not dispatched: the worker publishes an escalation for the interface station to `kojo.jobs` and returns `kind: "escalated"`. These fields are routing claims, not identity proofs.

## Deploy to Vercel

The edge runs as its own Vercel project. Every secret lives only in Vercel env vars. Nothing is stored in this repo or on a build machine.

**Steps**
1. New Vercel project, Root Directory `packages/kojo-edge`, "Include files outside the root directory" on (the build compiles the Rust workspace).
2. Replace `deploy/kojo.json` with your repo's own config (queue `upstash`, tracker `linear`). `kojo config` must pass on it.
3. Set the env vars below, then deploy.
4. Choose how the edge publishes: `adapters.queue.options.publishMode` in `deploy/kojo.json`. Topic names are in [upstash-plan.md](../../upstash-plan.md).
   - `"direct"` (set in the bundled template) publishes straight to `https://<edge>/api/queue?topic=<topic>`. It needs no URL groups, so it works on QStash Free. It needs `KOJO_EDGE_PUBLIC_URL` or `VERCEL_PROJECT_PRODUCTION_URL`.
   - In `direct` mode the edge receives every topic itself. Only `kojo.jobs` runs a worker step. Every other topic (`kojo.verdicts`, `kojo.manual`, `kojo.dispatched`, `kojo.dead`, relay topics) is only acknowledged, so no other consumer sees it. Use `grouped` if someone else must receive those.
   - `"grouped"` (also the meaning of an unset `publishMode`) publishes to a QStash URL group named after the topic. It needs Pay-as-you-go, because Free allows only 1 URL group. Make one group per topic. Point `kojo.jobs` at `https://<edge>/api/queue?topic=kojo.jobs`. Other topics go to their consumer, or to `/api/queue?topic=<topic>`, which acks.
   - Station isolation (`grouped` only): add flat keys to `options`, `"stationTopic.<station>": "<group name>"`, not a nested object. Stations: `desk`, `spec`, `maker`, `critic`, `sentinel`, `witness`, `inquiry`, `watch`, `recorder`, `foreman`, `scribe`. A `kojo.jobs` publish whose payload has `job.station` (else `station`) goes to that group. Every other publish, including `kojo.manual` and `kojo.dispatched`, goes to the topic's own group. `direct` mode refuses these keys.
   - A station group that should run jobs must point at `https://<edge>/api/queue?topic=kojo.jobs`. The signature is bound to that URL, and the group name is not a topic.
   - `/api/queue` checks the `Upstash-Signature` before it looks at the topic. Bad config is refused with a `FIX:` line and nothing is sent.
5. Point the Linear webhook at `/api/linear` and other signed webhooks at `/api/webhook/<slot>`.

**Routes:** `GET /api/health`, `GET /api/status`, `POST /api/queue?topic=...` (QStash delivery), `POST /api/linear`, `POST /api/webhook/:slot`.

**Why `iad1`:** `vercel.json` pins `"regions": ["iad1"]` (US East, Washington DC) so the functions sit next to Upstash QStash and Redis in `us-east-1`. Every job does several QStash and Redis round trips, so the same region keeps each one short.

### The kojo binary on Vercel Functions

| Constraint | Limit | What the edge does |
|---|---|---|
| Bundle size | 250 MB uncompressed per function | `kojo` is about 5 MB; the build refuses anything over 50 MB |
| CPU and OS | x86_64 Linux, Amazon Linux 2023 image | Built for `x86_64-unknown-linux-musl` |
| glibc | The image glibc is older than most dev machines | Static musl binary, no glibc needed; the build refuses a binary that asks for a dynamic loader |
| Disk | Read-only, except a 500 MB temp dir | Binary is copied to the temp dir and made executable if the bundle dropped the exec bit; `HOME` for kojo is the temp dir |
| Duration | 300 s default on every plan | `maxDuration` 300; one job per delivery |
| State | Nothing is shared between instances | Leases, the STOP flag and dedup live in Upstash Redis; no local queue |
| Exec | Bundled files may be run as child processes | `kojo` runs with PATH, HOME and LANG only |

**Build:** `npm run vercel-build` (`scripts/vercel-build.ts`) installs a minimal Rust toolchain with rustup when none exists, runs `cargo build --release --locked -p kojo-cli --target x86_64-unknown-linux-musl`, copies the result to `bin/kojo`, checks it is a static x86_64 ELF under budget, and writes `public/`. A second run is a no-op. `vercel.json` `includeFiles` bundles `bin/kojo` and `deploy/**` into every function.

**Finding the bundled files:** `bin/kojo` is built during the deploy and is gitignored, so it is never committed. `includeFiles` and static `new URL("../bin/kojo", import.meta.url)` references in `src/vercel.ts` both put it in the bundle. At run time the function looks next to its own module first, then under the working folder, then under `packages/kojo-edge/`, because a project with a Root Directory can run with the working folder at the repo root. Error replies never show filesystem paths.

**Webhook safety on Vercel:** `/api/webhook/:slot` and `/api/linear` answer 503 until Upstash Redis is set, because per-instance memory cannot stop a replay. `/api/linear` reads the event id, type, topic and dedup key from the signed body only, never from the unsigned `Linear-Delivery` or `Linear-Event` headers. A secret that is empty or only spaces counts as unset (503).

**Push, not poll:** QStash pushes each job to `/api/queue`. A STOP flag answers 503 so QStash keeps the job and retries. `kojo-edge worker` refuses a QStash queue.

**Pinned guard:** `kojo guard --verify` checks agent hooks on a dev machine, which a function does not have, so it is off on Vercel. Set `KOJO_EDGE_REQUIRE_PINNED_GUARD=1` to turn it on.

### Vercel env vars

| Name | Required | Purpose |
|---|---|---|
| `QSTASH_TOKEN` | Yes | Publish to QStash |
| `QSTASH_CURRENT_SIGNING_KEY` | Yes | Verify QStash deliveries |
| `QSTASH_NEXT_SIGNING_KEY` | Yes | Verify deliveries during key rotation |
| `QSTASH_URL` | Recommended | Your QStash region URL from the Upstash console (default `https://qstash.upstash.io`) |
| `UPSTASH_REDIS_REST_URL` | Yes | Leases, STOP flag, dedup |
| `UPSTASH_REDIS_REST_TOKEN` | Yes | Leases, STOP flag, dedup |
| `LINEAR_API_KEY` | Yes, for tracker `linear` | Linear GraphQL API |
| `LINEAR_WEBHOOK_SECRET` | Yes, for `/api/linear` | Verify Linear webhooks |
| `KOJO_RELAY_SECRET` | Yes, for `/api/webhook/:slot` | Verify relayed webhooks |
| `KOJO_EDGE_PUBLIC_URL` | Optional | A clean `https://host`, no path. QStash signs for it, and `publishMode` `direct` publishes to it. Default `https://` plus `VERCEL_PROJECT_PRODUCTION_URL`; `direct` needs one of the two. A bad value refuses the publish, with no fallback |
| `KOJO_EDGE_REQUIRE_PINNED_GUARD` | Optional | `1` runs `kojo guard --verify` before each job |
| `KOJO_EDGE_REPO_ROOT` | Optional | Config folder (default `deploy`) |
| `KOJO_BIN` | Optional | Binary path (default `bin/kojo`) |

QStash, Redis and Linear secrets are protected: no `envPassthrough` may name them, so they never reach `kojo` or an adapter command.

## Test

```
cargo build --release   # from the repo root, for the E2E suite
npm run typecheck && npm test
```
