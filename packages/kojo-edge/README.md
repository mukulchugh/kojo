# kojo-edge

The TypeScript edge control plane for Kojo. It moves events and jobs; the `kojo` binary makes every decision.

**Needs:** Node 22.18+ (runs `.ts` directly) and the `kojo` binary (`KOJO_BIN` or PATH).

## Run

```
npm install
export KOJO_RELAY_SECRET=...            # shared webhook secret (unset = every webhook refused)
node src/index.ts serve --repo-root .   # GET /health, GET /status, POST /webhook/:slot
node src/index.ts worker --once         # one job: STOP check, lease, gates, dispatch
node src/index.ts check-ready --snapshot pr.json --sha <sha> --critic-sha <sha> --witness-sha <sha>
```

## How it plugs in

- **Queue:** `local` (files under `.kojo/queue`, same layout as kojo-core) or any queue via `adapters.queue.command` / `webhook`.
- **Runtime:** `manual` (jobs parked on `kojo.manual`) or any runner via `command` / `webhook`.
- **Tracker:** `none`, `local`, or `command` / `webhook` (ops `get`, `post`, `set_state`).
- **Contract:** `{"slot","op","payload"}` in, `{"ok":true,"result":...}` out. Webhooks must be HTTPS.

## Safety

- Fails closed on a missing secret, bad signature, failed STOP check, missing `kojo` or malformed reply.
- No merge path. Never moves a work item to `merged`. `allowAutoMerge` is the constant `false`.

## Test

```
cargo build --release   # from the repo root, for the E2E suite
npm run typecheck && npm test
```
