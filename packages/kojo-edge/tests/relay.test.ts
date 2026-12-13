import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { join } from "node:path";
import { test } from "node:test";
import { LocalQueue } from "../src/queue.ts";
import { FileDedup, handleWebhook, MemoryDedup, normalize, sign, signEvent, topicSegment, verifySignature, type Headers, type RelayConfig } from "../src/relay.ts";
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

test("replay: a new event id on the same signed body is a duplicate, never a second publish", async () => {
  const s = testSecret();
  const { cfg, q } = await relay(s);
  const body = JSON.stringify({ type: "job", n: 1 });
  assert.equal((await handleWebhook(cfg, "runtime", signed(s, "runtime", body, { id: "a" }), body)).status, 202);
  const swapped = { ...signed(s, "runtime", body, { id: "a" }), "x-kojo-event-id": "b" };
  assert.equal((await handleWebhook(cfg, "runtime", swapped, body)).status, 401, "an unsigned id swap breaks the signature");
  const resigned = await handleWebhook(cfg, "runtime", signed(s, "runtime", body, { id: "b" }), body);
  assert.equal(resigned.status, 200);
  assert.equal(resigned.body["duplicate"], true);
  assert.equal(await count(q, "kojo.runtime.job"), 1, "0 extra publishes");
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

test("FileDedup: TTL and size cap", async () => {
  const dir = join(await tmp(), "dedup");
  const d = new FileDedup(dir, { ttlMs: 20, max: 5 });
  assert.equal(await d.seen("a"), false);
  assert.equal(await d.seen("a"), true);
  await new Promise((r) => setTimeout(r, 40));
  assert.equal(await d.seen("a"), false, "expired id is fresh again");
  const big = new FileDedup(join(await tmp(), "dedup"), { max: 5 });
  for (let i = 0; i < 12; i++) await big.seen("id" + String(i));
  await big.prune();
  const { readdir } = await import("node:fs/promises");
  assert.ok((await readdir(big.dir)).length <= 5, "capped at max");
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
