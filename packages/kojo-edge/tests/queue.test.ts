import assert from "node:assert/strict";
import { readFile, writeFile, mkdir } from "node:fs/promises";
import { createServer } from "node:http";
import type { AddressInfo } from "node:net";
import { join } from "node:path";
import { test } from "node:test";
import { AdapterError, webhookAllowed } from "../src/adapter.ts";
import { createQueue, EndpointQueue, leaseFileName, LocalQueue, localQueueDir } from "../src/queue.ts";
import { verifySignature } from "../src/relay.ts";
import type { BranchLease } from "../src/types.ts";
import { testSecret, tmp } from "./helpers.ts";

const lease = (holder: string, expiresAt = 100): BranchLease => ({
  branch: "kojo/ABC-1-x",
  workItemId: "ABC-1",
  holder,
  baseSha: "s",
  acquiredAt: 0,
  expiresAt,
});

test("local layout matches kojo-core LocalQueue", async () => {
  const q = new LocalQueue(await tmp());
  assert.equal(leaseFileName("kojo/ABC-1-x"), "kojo_ABC-1-x.json");
  assert.equal(leaseFileName("a b/c.d"), "a_b_c.d.json");
  await q.publish("kojo.intake", { id: 1 });
  await q.publish("kojo.intake", { id: 2, s: "x" });
  assert.equal(await readFile(join(q.dir, "topics", "kojo.intake.jsonl"), "utf8"), "{\"id\":1}\n{\"id\":2,\"s\":\"x\"}\n");
  await assert.rejects(q.publish("../evil", {}), AdapterError);
  await assert.rejects(q.publish("", {}), AdapterError);
  await q.acquireLease(lease("m1"), 1);
  const onDisk = JSON.parse(await readFile(join(q.dir, "leases", "kojo_ABC-1-x.json"), "utf8"));
  assert.deepEqual(Object.keys(onDisk), ["branch", "workItemId", "holder", "baseSha", "acquiredAt", "expiresAt"]);
});

test("leases are exclusive, re-entrant for the holder, and expire", async () => {
  const q = new LocalQueue(await tmp());
  assert.equal(await q.acquireLease(lease("m1"), 1), true);
  assert.equal(await q.acquireLease(lease("m1"), 2), true, "same holder renews");
  assert.equal(await q.acquireLease(lease("m2"), 50), false, "other holder blocked");
  await assert.rejects(q.releaseLease("kojo/ABC-1-x", "m2"), /held by m1/);
  assert.equal(await q.acquireLease(lease("m2", 200), 100), true, "expired lease taken over");
  await q.releaseLease("kojo/ABC-1-x", "m2");
  await q.releaseLease("kojo/ABC-1-x", "m2");
  assert.equal(await q.acquireLease(lease("m3"), 1), true);
});

test("concurrent acquires: exactly one winner", async () => {
  const q = new LocalQueue(await tmp());
  const results = await Promise.all(Array.from({ length: 12 }, (_, i) => q.acquireLease(lease("w" + String(i)), 1)));
  assert.equal(results.filter(Boolean).length, 1);
});

test("20 workers race one expired lease: exactly one wins, and it holds the lease", async () => {
  const q = new LocalQueue(await tmp());
  assert.equal(await q.acquireLease(lease("dead", 10), 1), true);
  const qs = Array.from({ length: 20 }, () => new LocalQueue(q.dir));
  const results = await Promise.all(qs.map((qq, i) => qq.acquireLease(lease("w" + String(i), 9999), 100)));
  assert.equal(results.filter(Boolean).length, 1);
  const winner = "w" + String(results.indexOf(true));
  assert.equal(await q.holdsLease("kojo/ABC-1-x", winner, 100), true);
  const onDisk = JSON.parse(await readFile(q.leasePath("kojo/ABC-1-x"), "utf8"));
  assert.equal(onDisk.holder, winner);
  const { readdir } = await import("node:fs/promises");
  assert.deepEqual((await readdir(join(q.dir, "leases"))).sort(), ["kojo_ABC-1-x.json"], "no lock or temp files left");
});

test("lock tokens: a stale lock is broken, and an old holder never deletes a new lock", async () => {
  const q = new LocalQueue(await tmp(), { lockStaleMs: 20 });
  await mkdir(join(q.dir, "leases"), { recursive: true });
  const lockPath = q.leasePath("kojo/ABC-1-x") + ".lock";
  assert.ok(lockPath.endsWith("leases/kojo_ABC-1-x.json.lock"), "same lock path as kojo-core");
  await writeFile(lockPath, "someone-else");
  await new Promise((r) => setTimeout(r, 40));
  assert.equal(await q.acquireLease(lease("m1"), 1), true, "stale lock broken");
  await writeFile(lockPath, "other-token");
  const patient = new LocalQueue(q.dir, { lockStaleMs: 60000, lockWaitMs: 50 });
  await assert.rejects(patient.releaseLease("kojo/ABC-1-x", "m1"), /busy/);
  assert.equal(await readFile(lockPath, "utf8"), "other-token", "a foreign lock is never removed");
});

test("unreadable lease file fails closed", async () => {
  const q = new LocalQueue(await tmp());
  await mkdir(join(q.dir, "leases"), { recursive: true });
  await writeFile(q.leasePath("kojo/ABC-1-x"), "garbage");
  await assert.rejects(q.acquireLease(lease("m1"), 1), /unreadable lease/);
});

test("STOP kill switch", async () => {
  const q = new LocalQueue(await tmp());
  assert.equal(await q.stopped(), false);
  await mkdir(q.dir, { recursive: true });
  await writeFile(join(q.dir, "STOP"), "");
  assert.equal(await q.stopped(), true);
});

test("next consumes in order with a per-consumer cursor, and quarantines bad lines", async () => {
  const q = new LocalQueue(await tmp());
  assert.equal(await q.next("kojo.jobs"), undefined);
  await q.publish("kojo.jobs", { n: 1 });
  await q.publish("kojo.jobs", { n: 2 });
  await writeFile(join(q.dir, "topics", "kojo.jobs.jsonl"), "{broken\n", { flag: "a" });
  await q.publish("kojo.jobs", { n: 3 });
  assert.deepEqual(await q.next("kojo.jobs"), { n: 1 });
  assert.deepEqual(await q.next("kojo.jobs", "other"), { n: 1 }, "independent consumer");
  assert.deepEqual(await q.next("kojo.jobs"), { n: 2 });
  assert.deepEqual(await q.next("kojo.jobs"), { n: 3 });
  assert.equal(await q.next("kojo.jobs"), undefined);
  assert.match(await readFile(join(q.dir, "topics", "kojo.dead.jsonl"), "utf8"), /unparseable/);
  const many = await Promise.all([q.next("kojo.jobs", "other"), q.next("kojo.jobs", "other")]);
  assert.deepEqual(many.sort((a, b) => (a as { n: number }).n - (b as { n: number }).n), [{ n: 2 }, { n: 3 }], "no double delivery under concurrency");
});

test("custom command queue: strict replies", async () => {
  const yes = new EndpointQueue({ kind: "custom", command: "cat >/dev/null; echo '{\"ok\":true,\"result\":true}'" });
  assert.equal(await yes.stopped(), true);
  assert.equal(await yes.acquireLease(lease("m"), 1), true);
  const odd = new EndpointQueue({ kind: "custom", command: "cat >/dev/null; echo '{\"ok\":true,\"result\":\"yes\"}'" });
  await assert.rejects(odd.stopped(), /boolean/);
  await assert.rejects(odd.acquireLease(lease("m"), 1), /boolean/);
  const notOk = new EndpointQueue({ kind: "custom", command: "cat >/dev/null; echo '{\"ok\":false}'" });
  await assert.rejects(notOk.publish("kojo.x", {}), /not ok/);
  const crash = new EndpointQueue({ kind: "custom", command: "cat >/dev/null; exit 4" });
  await assert.rejects(crash.stopped(), /exited 4/);
  const echo = new EndpointQueue({ kind: "custom", command: "cat >/dev/null; echo '{\"ok\":true,\"result\":null}'" });
  assert.equal(await echo.next("kojo.jobs"), undefined);
});

test("command adapter receives the canonical request", async () => {
  const d = await tmp();
  const f = join(d, "req.json");
  const q = new EndpointQueue({ kind: "custom", command: "cat > '" + f + "'; echo '{\"ok\":true,\"result\":null}'" });
  await q.publish("kojo.intake", { a: 1 });
  assert.deepEqual(JSON.parse(await readFile(f, "utf8")), { slot: "queue", op: "publish", payload: { topic: "kojo.intake", payload: { a: 1 } } });
});

test("webhook queue: https only, signed when configured", async () => {
  assert.equal(webhookAllowed("https://q.example.com/x"), true);
  assert.equal(webhookAllowed("http://q.example.com/x"), false);
  assert.equal(webhookAllowed("http://127.0.0.1:1/x"), false);
  assert.equal(webhookAllowed("http://127.0.0.1:1/x", true), true);
  assert.equal(webhookAllowed("file:///etc/passwd", true), false);
  await assert.rejects(new EndpointQueue({ kind: "custom", webhook: "http://q.example.com/x" }).stopped(), /https/);

  const secret = testSecret();
  const seen: { body: string; sig: string | undefined }[] = [];
  const srv = createServer((req, res) => {
    let b = "";
    req.on("data", (c) => (b += c));
    req.on("end", () => {
      seen.push({ body: b, sig: req.headers["x-kojo-signature"] as string | undefined });
      res.writeHead(200, { "content-type": "application/json" });
      res.end(JSON.stringify({ ok: true, result: false }));
    });
  });
  await new Promise<void>((r) => srv.listen(0, "127.0.0.1", r));
  const port = (srv.address() as AddressInfo).port;
  try {
    const q = new EndpointQueue(
      { kind: "custom", webhook: "http://127.0.0.1:" + String(port) + "/q", options: { signingSecretEnv: "EDGE_TEST_SIGNING" } },
      { allowHttpLoopback: true, env: { EDGE_TEST_SIGNING: secret } },
    );
    assert.equal(await q.stopped(), false);
    assert.equal(seen.length, 1);
    assert.deepEqual(JSON.parse(seen[0]!.body), { slot: "queue", op: "stopped", payload: {} });
    assert.equal(verifySignature(secret, seen[0]!.body, seen[0]!.sig), true);
    const unsigned = new EndpointQueue(
      { kind: "custom", webhook: "http://127.0.0.1:" + String(port) + "/q", options: { signingSecretEnv: "EDGE_TEST_MISSING" } },
      { allowHttpLoopback: true, env: {} },
    );
    await assert.rejects(unsigned.stopped(), /not set/);
  } finally {
    srv.close();
  }
});

test("createQueue: local by default, endpoint for anything else, fail closed without one", async () => {
  const root = await tmp();
  const q = createQueue({ kind: "local" }, root);
  assert.ok(q instanceof LocalQueue);
  assert.equal((q as LocalQueue).dir, join(root, ".kojo", "queue"));
  assert.equal(localQueueDir({ kind: "local", options: { dir: "q" } }, root), join(root, "q"));
  assert.throws(() => createQueue({ kind: "some-hosted-queue" }, root), /needs adapters.queue.command/);
  assert.ok(createQueue({ kind: "some-hosted-queue", command: "true" }, root) instanceof EndpointQueue);
});
