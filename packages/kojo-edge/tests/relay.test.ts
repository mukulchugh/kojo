import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { join } from "node:path";
import { test } from "node:test";
import { LocalQueue } from "../src/queue.ts";
import { FileDedup, handleWebhook, MemoryDedup, normalize, sign, topicSegment, verifySignature, type RelayConfig } from "../src/relay.ts";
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
  const b = normalize("vcs", {}, "{}", { id: 42, action: "opened" });
  assert.equal(b.id, "42");
  assert.equal(b.topic, "kojo.vcs.opened");
  const c = normalize("signals", {}, "{\"x\":1}", { x: 1 });
  assert.match(c.id, /^sha256:[0-9a-f]{64}$/);
  assert.equal(c.type, "unknown");
  assert.equal(topicSegment("../../etc"), "etc");
  assert.equal(topicSegment("!!!"), "unknown");
});

async function relay(secret: string | undefined): Promise<{ cfg: RelayConfig; q: LocalQueue }> {
  const q = new LocalQueue(await tmp());
  return { q, cfg: { secret, dedup: new MemoryDedup(), queue: q } };
}

test("handleWebhook: accepts, dedups, and fails closed", async () => {
  const s = testSecret();
  const { cfg, q } = await relay(s);
  const body = JSON.stringify({ id: "evt-1", type: "job", payload: 1 });
  const h = { "x-kojo-signature": sign(s, body) };
  const ok = await handleWebhook(cfg, "runtime", h, body);
  assert.equal(ok.status, 202);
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
  assert.equal((await readFile(join(q.dir, "topics", "kojo.runtime.job.jsonl"), "utf8")).trim().split("\n").length, 1);

  assert.equal((await handleWebhook(cfg, "runtime", {}, body)).status, 401);
  assert.equal((await handleWebhook(cfg, "runtime", { "x-kojo-signature": sign(testSecret(), body) }, body)).status, 401);
  assert.equal((await handleWebhook(cfg, "nope", h, body)).status, 404);
  const bad = "not json";
  assert.equal((await handleWebhook(cfg, "runtime", { "x-kojo-signature": sign(s, bad) }, bad)).status, 400);

  const none = await relay(undefined);
  assert.equal((await handleWebhook(none.cfg, "runtime", h, body)).status, 503);
});

test("handleWebhook: custom signature header, and a failed publish can be retried", async () => {
  const s = testSecret();
  const { cfg } = await relay(s);
  cfg.signatureHeader = "x-hub-sig";
  const body = JSON.stringify({ id: "evt-2", type: "t" });
  assert.equal((await handleWebhook(cfg, "vcs", { "x-hub-sig": sign(s, body) }, body)).status, 202);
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
  const h = { "x-hub-sig": sign(s, body) };
  assert.equal((await handleWebhook(flaky, "vcs", h, body)).status, 502);
  fail = false;
  assert.equal((await handleWebhook(flaky, "vcs", h, body)).status, 202, "dedup forgot the failed id");
});
