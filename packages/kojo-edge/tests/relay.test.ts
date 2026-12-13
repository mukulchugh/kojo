import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { join } from "node:path";
import { test } from "node:test";
import { LocalQueue } from "../src/queue.ts";
import { DEFAULT_PROTECT_MS, MAX_REPLAY_WINDOW_SEC, parseReplayWindow, protectMsFor, dedupKey, FileDedup, handleWebhook, MemoryDedup, normalize, sign, signEvent, topicSegment, verifySignature, type Headers, type RelayConfig } from "../src/relay.ts";
import { testSecret, tmp } from "./helpers.ts";

test("HMAC: valid signature verifies, everything else is refused", () => {
  const s = testSecret();
  const body = JSON.stringify({ id: "e1", type: "push" });
  const sig = sign(s, body);
  assert.match(sig, /^sha256=[0-9a-f]{64}$/);
  assert.equal(verifySignature(s, body, sig), true);
  assert.equal(verifySignature(s, body + " ", sig), false, "tampered body");
  assert.equal(verifySignature(testSecret(), body, sig), false, "wrong secret");
  assert.equal(verifySignature(s, body, undefined), false, "missing header");
  assert.equal(verifySignature(undefined, body, sig), false, "missing secret fails closed");
  assert.equal(verifySignature("", body, sig), false, "empty secret fails closed");
  assert.equal(verifySignature(s, body, sig.slice(0, -2)), false, "truncated digest");
  assert.equal(verifySignature(s, body, sig.replace("sha256=", "sha1=")), false, "wrong prefix");
  const custom = sign(s, body, "v1=");
  assert.equal(verifySignature(s, body, custom, "v1="), true, "configurable prefix");
});

test("dedup: memory and file stores record once and can forget", async () => {
  for (const d of [new MemoryDedup(), new FileDedup(join(await tmp(), "dedup"))]) {
    assert.equal(await d.seen("a"), false);
    assert.equal(await d.seen("a"), true);
    assert.equal(await d.seen("b"), false);
    await d.forget("a");
    assert.equal(await d.seen("a"), false);
  }
  const m = new MemoryDedup(0);
  assert.equal(await m.seen("x"), false);
  await new Promise((r) => setTimeout(r, 5));
  assert.equal(await m.seen("y"), false);
  assert.equal(await m.seen("x"), false, "expired ids are dropped");
});

test("normalize: id and type from headers, body, or hash; topic is always valid", () => {
  const now = () => new Date("2026-01-01T00:00:00Z");
  const a = normalize("tracker", { "x-kojo-event-id": "h1", "x-kojo-event": "Issue Updated" }, "{}", {}, { now });
  assert.equal(a.id, "h1");
  assert.equal(a.type, "issue-updated");
  assert.equal(a.topic, "kojo.tracker.issue-updated");
  assert.equal(a.receivedAt, "2026-01-01T00:00:00.000Z");
  assert.equal(normalize("tracker", { "x-kojo-event-id": "h1" }, "{}", { id: "body-id" }).id, "body-id", "signed body id wins");
  const b = normalize("vcs", {}, "{}", { id: 42, action: "opened" });
  assert.equal(b.id, "42");
  assert.equal(b.topic, "kojo.vcs.opened");
  const c = normalize("signals", {}, "{\"x\":1}", { x: 1 });
  assert.match(c.id, /^sha256:[0-9a-f]{64}$/);
  assert.equal(c.type, "unknown");
  assert.equal(topicSegment("../../etc"), "etc");
  assert.equal(topicSegment("!!!"), "unknown");
});

const NOW = new Date("2026-06-01T00:00:00Z");
const nowTs = () => String(Math.floor(NOW.getTime() / 1000));

async function relay(secret: string | undefined): Promise<{ cfg: RelayConfig; q: LocalQueue }> {
  const q = new LocalQueue(await tmp());
  return { q, cfg: { secret, dedup: new MemoryDedup(), queue: q, now: () => NOW } };
}

/** Signed headers for one delivery. */
function signed(secret: string, slot: string, body: string, over: { id?: string; type?: string; ts?: string; sigHeader?: string } = {}): Headers {
  const timestamp = over.ts ?? nowTs();
  const h: Headers = { "x-kojo-timestamp": timestamp };
  if (over.id !== undefined) h["x-kojo-event-id"] = over.id;
  if (over.type !== undefined) h["x-kojo-event"] = over.type;
  h[over.sigHeader ?? "x-kojo-signature"] = signEvent(secret, { slot, timestamp, eventId: over.id, type: over.type, body });
  return h;
}

async function count(q: LocalQueue, topic: string): Promise<number> {
  try {
    return (await readFile(join(q.dir, "topics", topic + ".jsonl"), "utf8")).trim().split("\n").filter(Boolean).length;
  } catch {
    return 0;
  }
}

test("handleWebhook: accepts, dedups, and fails closed", async () => {
  const s = testSecret();
  const { cfg, q } = await relay(s);
  const body = JSON.stringify({ id: "evt-1", type: "job", payload: 1 });
  const h = signed(s, "runtime", body);
  const ok = await handleWebhook(cfg, "runtime", h, body);
  assert.equal(ok.status, 202, JSON.stringify(ok.body));
  assert.equal(ok.body["topic"], "kojo.runtime.job");
  const lines = (await readFile(join(q.dir, "topics", "kojo.runtime.job.jsonl"), "utf8")).trim().split("\n");
  assert.equal(lines.length, 1);
  const env = JSON.parse(lines[0]!);
  assert.equal(env.id, "evt-1");
  assert.equal(env.slot, "runtime");
  assert.deepEqual(env.payload, { id: "evt-1", type: "job", payload: 1 });

  const dup = await handleWebhook(cfg, "runtime", h, body);
  assert.equal(dup.status, 200);
  assert.equal(dup.body["duplicate"], true);
  assert.equal(await count(q, "kojo.runtime.job"), 1);

  assert.equal((await handleWebhook(cfg, "runtime", {}, body)).status, 401);
  assert.equal((await handleWebhook(cfg, "runtime", signed(testSecret(), "runtime", body), body)).status, 401);
  assert.equal((await handleWebhook(cfg, "nope", h, body)).status, 404);
  const bad = "not json";
  assert.equal((await handleWebhook(cfg, "runtime", signed(s, "runtime", bad), bad)).status, 400);
  assert.equal((await handleWebhook(cfg, "runtime", { "x-kojo-signature": sign(s, body) }, body)).status, 401, "a body-only signature is not enough");

  const none = await relay(undefined);
  assert.equal((await handleWebhook(none.cfg, "runtime", h, body)).status, 503);
});

test("replay: the same signed event id is a duplicate, never a second publish", async () => {
  const s = testSecret();
  const { cfg, q } = await relay(s);
  const body = JSON.stringify({ type: "job", n: 1 });
  assert.equal((await handleWebhook(cfg, "runtime", signed(s, "runtime", body, { id: "a" }), body)).status, 202);
  const swapped = { ...signed(s, "runtime", body, { id: "a" }), "x-kojo-event-id": "b" };
  assert.equal((await handleWebhook(cfg, "runtime", swapped, body)).status, 401, "an unsigned id swap breaks the signature");
  const replay = await handleWebhook(cfg, "runtime", signed(s, "runtime", body, { id: "a" }), body);
  assert.equal(replay.status, 200);
  assert.equal(replay.body["duplicate"], true);
  const later = await handleWebhook(cfg, "runtime", signed(s, "runtime", body, { id: "a", ts: String(Number(nowTs()) + 60) }), body);
  assert.equal(later.body["duplicate"], true, "a fresh timestamp on the same signed id is still the same event");
  assert.equal(await count(q, "kojo.runtime.job"), 1, "0 extra publishes");
});

test("dedup key: a different signed event id with the same body is a different event", async () => {
  const s = testSecret();
  const { cfg, q } = await relay(s);
  const body = JSON.stringify({ type: "ping" });
  assert.equal((await handleWebhook(cfg, "runtime", signed(s, "runtime", body, { id: "e1" }), body)).status, 202);
  assert.equal((await handleWebhook(cfg, "runtime", signed(s, "runtime", body, { id: "e2" }), body)).status, 202, "signed by the secret holder, so delivered");
  assert.equal((await handleWebhook(cfg, "runtime", signed(s, "runtime", body, { id: "e2" }), body)).body["duplicate"], true);
  assert.equal(await count(q, "kojo.runtime.ping"), 2);
  assert.notEqual(dedupKey("runtime", "job", "e1", body), dedupKey("runtime", "job", "e2", body));
  assert.notEqual(dedupKey("runtime", "job", "e1", body), dedupKey("tracker", "job", "e1", body));
  assert.equal(dedupKey("runtime", "job", "e1", body), dedupKey("runtime", "job", "e1", body));
});

test("replay window: stale, future, missing and tampered timestamps are refused", async () => {
  const s = testSecret();
  const { cfg, q } = await relay(s);
  const body = JSON.stringify({ id: "w1", type: "job" });
  const t = Number(nowTs());
  for (const ts of [String(t - 301), String(t + 301), "", "abc"]) {
    assert.equal((await handleWebhook(cfg, "runtime", signed(s, "runtime", body, { ts }), body)).status, 401, "ts " + ts);
  }
  const old = signed(s, "runtime", body, { ts: String(t - 1000) });
  old["x-kojo-timestamp"] = nowTs();
  assert.equal((await handleWebhook(cfg, "runtime", old, body)).status, 401, "a refreshed timestamp breaks the signature");
  assert.equal((await handleWebhook(cfg, "runtime", signed(s, "runtime", body, { ts: String(t - 299) }), body)).status, 202);
  assert.equal(await count(q, "kojo.runtime.job"), 1);
});

test("cross-slot replay is refused, and the type header is signed", async () => {
  const s = testSecret();
  const { cfg, q } = await relay(s);
  const body = JSON.stringify({ id: "x1" });
  const h = signed(s, "runtime", body, { type: "job" });
  assert.equal((await handleWebhook(cfg, "tracker", h, body)).status, 401, "a runtime signature does not open the tracker slot");
  assert.equal((await handleWebhook(cfg, "runtime", { ...h, "x-kojo-event": "admin" }, body)).status, 401, "type swap");
  assert.equal((await handleWebhook(cfg, "runtime", h, body)).status, 202);
  assert.equal(await count(q, "kojo.runtime.job"), 1);
  assert.equal(await count(q, "kojo.tracker.job"), 0);
});

test("FileDedup: TTL expires ids, and the cap trims only entries older than the replay window", async () => {
  const { readdir, utimes } = await import("node:fs/promises");
  const dir = join(await tmp(), "dedup");
  const d = new FileDedup(dir, { ttlMs: 20, max: 5, protectMs: 0 });
  assert.equal(await d.seen("a"), false);
  assert.equal(await d.seen("a"), true);
  await new Promise((r) => setTimeout(r, 40));
  assert.equal(await d.seen("a"), false, "expired id is fresh again");

  // protectMs 0: the cap behaves as a plain size limit.
  const plain = new FileDedup(join(await tmp(), "dedup"), { max: 5, protectMs: 0 });
  for (let i = 0; i < 12; i++) await plain.seen("id" + String(i));
  await new Promise((r) => setTimeout(r, 5));
  await plain.prune();
  assert.ok((await readdir(plain.dir)).length <= 5, "capped at max");

  // Default window: 12 fresh ids over a cap of 5 are all kept, so none can be replayed.
  const burst = new FileDedup(join(await tmp(), "dedup"), { max: 5 });
  for (let i = 0; i < 12; i++) await burst.seen("id" + String(i));
  await burst.prune();
  assert.equal((await readdir(burst.dir)).length, 12, "nothing inside the window is evicted");
  for (let i = 0; i < 12; i++) assert.equal(await burst.seen("id" + String(i)), true, "id" + String(i) + " is still a duplicate");

  // Age first: ids past the window go (oldest first) down to the cap; younger ones stay.
  const aged = new FileDedup(join(await tmp(), "dedup"), { max: 3, protectMs: 600000 });
  for (let i = 0; i < 8; i++) await aged.seen("a" + String(i));
  const names = (await readdir(aged.dir)).sort();
  const old = new Date(Date.now() - 700000);
  for (const n of names.slice(0, 4)) await utimes(join(aged.dir, n), old, old);
  await aged.prune();
  assert.equal((await readdir(aged.dir)).length, 4, "old ones trimmed only as far as the cap needs; 4 young ones kept above the cap");
  const gone = new FileDedup(join(await tmp(), "dedup"), { ttlMs: 1000, max: 100, protectMs: 0 });
  await gone.seen("z");
  const stale = new Date(Date.now() - 5000);
  await utimes(join(gone.dir, (await readdir(gone.dir))[0]!), stale, stale);
  await gone.prune();
  assert.equal((await readdir(gone.dir)).length, 0, "expired ids are pruned by age before the cap applies");
});

test("MemoryDedup: the cap never evicts an id inside the window", async () => {
  const m = new MemoryDedup(24 * 3600 * 1000, 3);
  for (let i = 0; i < 10; i++) assert.equal(await m.seen("m" + String(i)), false);
  for (let i = 0; i < 10; i++) assert.equal(await m.seen("m" + String(i)), true, "m" + String(i) + " still dedups");
  const tight = new MemoryDedup(24 * 3600 * 1000, 3, 0);
  for (let i = 0; i < 10; i++) await tight.seen("t" + String(i));
  await new Promise((r) => setTimeout(r, 3));
  await tight.seen("t-last");
  assert.equal(await tight.seen("t0"), false, "with no protection window the cap evicts the oldest");
});

test("handleWebhook: custom signature header, and a failed publish can be retried", async () => {
  const s = testSecret();
  const { cfg } = await relay(s);
  cfg.signatureHeader = "x-hub-sig";
  const body = JSON.stringify({ id: "evt-2", type: "t" });
  assert.equal((await handleWebhook(cfg, "vcs", signed(s, "vcs", body, { sigHeader: "x-hub-sig" }), body)).status, 202);
  let fail = true;
  const flaky = {
    ...cfg,
    dedup: new MemoryDedup(),
    queue: {
      kind: "flaky",
      publish: async () => {
        if (fail) throw new Error("down");
      },
      next: async () => undefined,
      acquireLease: async () => true,
      releaseLease: async () => undefined,
      stopped: async () => false,
    },
  };
  const h = signed(s, "vcs", body, { sigHeader: "x-hub-sig" });
  assert.equal((await handleWebhook(flaky, "vcs", h, body)).status, 502);
  fail = false;
  assert.equal((await handleWebhook(flaky, "vcs", h, body)).status, 202, "dedup forgot the failed id");
});

test("protectMs is two replay windows, derived from replayWindowSec", async () => {
  assert.equal(protectMsFor(300), 600000);
  assert.equal(DEFAULT_PROTECT_MS, 600000);
  assert.equal(protectMsFor(900), 1800000);
  assert.equal(new MemoryDedup(undefined, undefined, { replayWindowSec: 900 }).protectMs, 1800000);
  assert.equal(new MemoryDedup(undefined, undefined, { replayWindowSec: 30 }).protectMs, 60000);
  assert.equal(new MemoryDedup().protectMs, 600000, "default window 300 s");
  assert.equal(new FileDedup(join(await tmp(), "d"), { replayWindowSec: 900 }).protectMs, 1800000);
  assert.equal(new FileDedup(join(await tmp(), "d")).protectMs, 600000);
  assert.equal(new FileDedup(join(await tmp(), "d"), { replayWindowSec: 900, protectMs: 5 }).protectMs, 5, "an explicit protectMs wins");
  // A wide window protects ids longer than the default would: the cap keeps a burst inside it.
  const wide = new FileDedup(join(await tmp(), "d"), { max: 2, replayWindowSec: 900 });
  for (const id of ["a", "b", "c", "d"]) await wide.seen(id);
  for (const id of ["a", "b", "c", "d"]) assert.equal(await wide.seen(id), true, id + " still remembered");
});

test("round 4 (N3): --replay-window is digits only, positive, capped at 43200", () => {
  assert.equal(parseReplayWindow("300"), 300);
  assert.equal(parseReplayWindow("43200"), MAX_REPLAY_WINDOW_SEC);
  for (const bad of ["300abc", "3e2", " 300", "300 ", "-5", "0", "", "0x10", "1.5", "43201", "99999999999999999999"]) {
    assert.throws(() => parseReplayWindow(bad), /replay-window/, bad);
  }
});

test("round 4: replayWindowSec is capped at 43200 when it sets the protect time", () => {
  assert.equal(protectMsFor(10 ** 9), 2 * MAX_REPLAY_WINDOW_SEC * 1000);
  assert.equal(protectMsFor(300), 600_000);
});

test("round 5: the 401 for a stale timestamp prints the capped replay window", async () => {
  const s = testSecret();
  const { cfg } = await relay(s);
  const body = JSON.stringify({ id: "cap1", type: "job" });
  const t = Number(nowTs());
  const huge = { ...cfg, replayWindowSec: 10 ** 9 };
  const r = await handleWebhook(huge, "runtime", signed(s, "runtime", body, { ts: String(t - 50000) }), body);
  assert.equal(r.status, 401);
  assert.match(JSON.stringify(r.body), /replay window 43200s/);
  const d = await handleWebhook(cfg, "runtime", signed(s, "runtime", body, { ts: String(t - 1000) }), body);
  assert.match(JSON.stringify(d.body), /replay window 300s/);
});
