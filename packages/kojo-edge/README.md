# kojo-edge

The TypeScript edge control plane for Kojo. It moves events and jobs; the `kojo` binary makes every decision.

**Needs:** Node 22.18+ (runs `.ts` directly) and the `kojo` binary (`KOJO_BIN` or PATH).

## Run

```
npm install
export KOJO_RELAY_SECRET=...            # shared webhook secret (unset = every webhook refused)
node src/index.ts serve --repo-root .   # GET /health, GET /status, POST /webhook/:slot
node src/index.ts worker --once         # one job: STOP check, lease, gates, dispatch
node src/index.ts check-ready --snapshot pr.json --sha <sha> --verdicts verdicts.json
```

## How it plugs in

- **Queue:** `local` (files under `.kojo/queue`, same layout as kojo-core) or any queue via `adapters.queue.command` / `webhook`.
- **Runtime:** `manual` (jobs parked on `kojo.manual`), `cmux` (calls `kojo cmux-runtime`) or any runner via `command` / `webhook`.
- **Tracker:** `none`, `local`, or `command` / `webhook` (ops `get`, `post`, `set_state`).
- **No vendor clients:** names such as `linear`, `upstash` and `vercel` need your own `command` or `webhook`.
- **Contract:** `{"slot","op","payload"}` in, `{"ok":true,"result":...}` out. Webhooks must be HTTPS.

## Safety

- Fails closed on a missing secret, bad signature, failed STOP check, missing `kojo` or malformed reply.
- Webhook signatures are HMAC-SHA256 over `slot\ntimestamp\neventId\ntype\nbody`. The `x-kojo-timestamp` header (unix seconds) must sit inside `replayWindowSec` (default 300). Dedup keys on slot, type, the signed event id and body: a replay of one delivery is a duplicate, and an unsigned id swap is a 401. A dedup entry is kept for at least two replay windows; the size cap never evicts one younger than that.
- `check-ready` needs `--verdicts` (a JSON array of gate verdicts, or `{"verdicts": [...]}`). Bare SHAs never make a PR ready. Snapshots must carry `unresolvedThreads` and `labels`, or the answer is UNKNOWN.
- Adapters and the `kojo` binary run with PATH, HOME and LANG only. Name extra variables in `adapters.<slot>.options.envPassthrough`; names that carry a relay or signing secret are refused.
- No merge path. Never moves a work item to `merged`. `allowAutoMerge` is the constant `false`.

## Test

```
cargo build --release   # from the repo root, for the E2E suite
npm run typecheck && npm test
```
