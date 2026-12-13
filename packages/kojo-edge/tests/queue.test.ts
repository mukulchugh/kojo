import assert from "node:assert/strict";
import { readdir, readFile, writeFile, mkdir, rm, stat, symlink, utimes } from "node:fs/promises";
import { spawn } from "node:child_process";
import { existsSync } from "node:fs";
import { createServer } from "node:http";
import type { AddressInfo } from "node:net";
import { fileURLToPath } from "node:url";
import { join } from "node:path";
import { test } from "node:test";
import { AdapterError, webhookAllowed } from "../src/adapter.ts";
import { createQueue, EndpointQueue, leaseFileName, LocalQueue, localQueueDir } from "../src/queue.ts";
import { verifySignature } from "../src/relay.ts";
import { parseBranchLease, type BranchLease } from "../src/types.ts";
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
  // Same vectors as the Rust test lease_file_names_match_the_typescript_queue.
  assert.equal(leaseFileName("kojo/ABC-1-x"), "kojo_ABC-1-x-1f5b8e2c6872.json");
  assert.equal(leaseFileName("a b/c.d"), "a_b_c.d-a4d325b993b3.json");
  assert.notEqual(leaseFileName("a/b"), leaseFileName("a_b"), "branches that sanitize alike get distinct leases");
  await q.publish("kojo.intake", { id: 1 });
  await q.publish("kojo.intake", { id: 2, s: "x" });
  assert.equal(await readFile(join(q.dir, "topics", "kojo.intake.jsonl"), "utf8"), "{\"id\":1}\n{\"id\":2,\"s\":\"x\"}\n");
  await assert.rejects(q.publish("../evil", {}), AdapterError);
  await assert.rejects(q.publish("", {}), AdapterError);
  await q.acquireLease(lease("m1"), 1);
  const onDisk = JSON.parse(await readFile(join(q.dir, "leases", leaseFileName("kojo/ABC-1-x")), "utf8"));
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
  assert.deepEqual((await readdir(join(q.dir, "leases"))).sort(), [leaseFileName("kojo/ABC-1-x")], "no lock or temp files left");
});

test("lock tokens: a stale lock is broken, and an old holder never deletes a new lock", async () => {
  const q = new LocalQueue(await tmp(), { lockStaleMs: 20 });
  await mkdir(join(q.dir, "leases"), { recursive: true });
  const lockPath = q.leasePath("kojo/ABC-1-x") + ".lock";
  assert.ok(lockPath.endsWith("leases/" + leaseFileName("kojo/ABC-1-x") + ".lock"), "same lock path as kojo-core");
  await writeFile(lockPath, "someone-else");
  await new Promise((r) => setTimeout(r, 40));
  assert.equal(await q.acquireLease(lease("m1"), 1), true, "stale lock broken");
  await writeFile(lockPath, "other-token");
  const patient = new LocalQueue(q.dir, { lockStaleMs: 60000, lockWaitMs: 50 });
  await assert.rejects(patient.releaseLease("kojo/ABC-1-x", "m1"), /busy/);
  assert.equal(await readFile(lockPath, "utf8"), "other-token", "a foreign lock is never removed");
});

async function breakersIn(dir: string): Promise<string[]> {
  return (await readdir(dir)).filter((f) => f.includes(".breaker"));
}

async function raceProcesses(
  rounds: number,
  contenders: number,
  opts: { staleBreakers?: boolean; pauseMs?: number } = {},
): Promise<number[]> {
  const child = fileURLToPath(new URL("./contender.ts", import.meta.url));
  const wins: number[] = [];
  for (let round = 0; round < rounds; round++) {
    const dir = await tmp();
    await mkdir(join(dir, "leases"), { recursive: true });
    const lock = join(dir, "leases", leaseFileName("kojo/ABC-1-x") + ".lock");
    await writeFile(lock, "crashed-holder");
    const old = new Date(Date.now() - 120000);
    await utimes(lock, old, old);
    if (opts.staleBreakers) {
      const s = await stat(lock, { bigint: true });
      const first = lock + ".breaker." + String(s.ino) + "-" + String(s.mtimeNs);
      // The legacy name, then a chain of 4 stale links.
      for (const b of [lock + ".breaker", first, ...[1, 2, 3].map((n) => first + ".next." + String(n))]) {
        await writeFile(b, "crashed-breaker");
        await utimes(b, old, old);
      }
    }
    const go = join(dir, "go");
    const runs = Array.from({ length: contenders }, (_, i) => {
      const p = spawn(process.execPath, [child, dir, "p" + String(i), go, String(opts.pauseMs ?? 0)], { stdio: ["ignore", "pipe", "inherit"] });
      let out = "";
      p.stdout.setEncoding("utf8").on("data", (d: string) => (out += d));
      return new Promise<string>((resolve, reject) => {
        p.on("error", reject);
        p.on("close", (code) => (code === 0 ? resolve(out.trim()) : reject(new Error("contender exited " + String(code)))));
      });
    });
    const deadline = Date.now() + 30000;
    while (Array.from({ length: contenders }, (_, i) => existsSync(go + ".p" + String(i) + ".ready")).includes(false)) {
      if (Date.now() > deadline) throw new Error("contenders did not start");
      await new Promise((r) => setTimeout(r, 5));
    }
    await writeFile(go, "");
    const results = await Promise.all(runs);
    wins.push(results.filter((r) => r === "WON").length);
    assert.equal(results.filter((r) => r === "LOST").length, contenders - wins[round]!, "every contender answered");
  }
  return wins;
}

test("8 processes race one stale lock for 25 rounds: exactly one winner every round", async () => {
  const wins = await raceProcesses(25, 8);
  assert.deepEqual(wins, new Array<number>(25).fill(1));
});

test("8 processes race a stale lock plus 4 stale breaker links for 50 rounds: exactly one winner every round", async () => {
  // The pause widens the window between the stale check and the remove, as a slow disk would.
  const wins = await raceProcesses(50, 8, { staleBreakers: true, pauseMs: 5 });
  assert.deepEqual(wins, new Array<number>(50).fill(1));
});

test("a live breaker makes fileLock back off and give up at lockWaitMs", async () => {
  const q = new LocalQueue(await tmp(), { lockStaleMs: 20, lockWaitMs: 300 });
  await mkdir(join(q.dir, "locks"), { recursive: true });
  const p = join(q.dir, "locks", "z.lock");
  await writeFile(p, "dead");
  await new Promise((r) => setTimeout(r, 40));
  const s = await stat(p, { bigint: true });
  await writeFile(p + ".breaker." + String(s.ino) + "-" + String(s.mtimeNs), "live-breaker");
  const live = setInterval(() => {
    const now = new Date();
    void utimes(p + ".breaker." + String(s.ino) + "-" + String(s.mtimeNs), now, now).catch(() => {});
  }, 5);
  const t0 = Date.now();
  let spins = 0;
  const orig = q.breakStale.bind(q);
  q.breakStale = async (lp, seen) => {
    spins++;
    return orig(lp, seen);
  };
  try {
    await assert.rejects(q.fileLock(p, "test lock"), /busy/);
  } finally {
    clearInterval(live);
  }
  const ms = Date.now() - t0;
  assert.ok(ms >= 290 && ms < 2000, "waited " + String(ms) + " ms");
  assert.ok(spins < 60, "backed off instead of spinning: " + String(spins) + " tries");
});

test("a legacy (unhashed) lease still blocks, and release clears both names", async () => {
  const q = new LocalQueue(await tmp());
  const legacy = q.legacyLeasePath("kojo/ABC-1-x");
  assert.equal(legacy.endsWith("kojo_ABC-1-x.json"), true);
  await mkdir(join(q.dir, "leases"), { recursive: true });
  await writeFile(legacy, JSON.stringify(lease("other")));
  assert.equal(await q.acquireLease(lease("me"), 1), false, "an unexpired legacy lease held by another blocks");
  assert.equal(existsSync(legacy), true);
  assert.equal(await q.acquireLease(lease("me"), 4102444801), true, "an expired legacy lease is taken over");
  assert.equal(existsSync(legacy), false, "and deleted");
  await writeFile(legacy, JSON.stringify(lease("me")));
  assert.equal(await q.acquireLease(lease("me"), 1), true, "our own legacy lease");
  assert.equal(existsSync(legacy), false);
  await writeFile(legacy, JSON.stringify(lease("me")));
  await q.releaseLease("kojo/ABC-1-x", "me");
  assert.equal(existsSync(legacy) || existsSync(q.leasePath("kojo/ABC-1-x")), false, "release removes both");
});

test("parseBranchLease rejects non-finite times", () => {
  for (const bad of [Infinity, -Infinity, NaN]) {
    assert.throws(() => parseBranchLease({ ...lease("m"), expiresAt: bad }), /finite/);
    assert.throws(() => parseBranchLease({ ...lease("m"), acquiredAt: bad }), /finite/);
  }
});

test("consumer lock: next() uses the same token and breaker protocol", async () => {
  const q = new LocalQueue(await tmp(), { lockStaleMs: 20 });
  await q.publish("kojo.jobs", { n: 1 });
  await q.publish("kojo.jobs", { n: 2 });
  await mkdir(join(q.dir, "locks"), { recursive: true });
  const lock = join(q.dir, "locks", "kojo.jobs.worker.lock");
  await writeFile(lock, "crashed-consumer");
  await new Promise((r) => setTimeout(r, 40));
  assert.deepEqual(await q.next("kojo.jobs", "worker"), { n: 1 }, "stale consumer lock broken");
  assert.equal(existsSync(lock), false, "released");
  assert.deepEqual(await breakersIn(join(q.dir, "locks")), [], "breaker released");
  const patient = new LocalQueue(q.dir, { lockStaleMs: 60000, lockWaitMs: 50 });
  await writeFile(lock, "another-consumer");
  await assert.rejects(patient.next("kojo.jobs", "worker"), /busy/);
  assert.equal(await readFile(lock, "utf8"), "another-consumer", "a live foreign lock is never removed");
});

test("unlock only removes the lock it took, for lease and consumer locks alike", async () => {
  const q = new LocalQueue(await tmp());
  await mkdir(join(q.dir, "locks"), { recursive: true });
  const p = join(q.dir, "locks", "x.lock");
  const unlock = await q.fileLock(p, "test lock");
  await rm(p);
  await writeFile(p, "new-holder-token");
  await unlock();
  assert.equal(await readFile(p, "utf8"), "new-holder-token", "the old holder cannot delete the new lock");
});

test("a stale lock is broken only if it is still the file that was seen, and only under the breaker", async () => {
  const q = new LocalQueue(await tmp(), { lockStaleMs: 20, lockWaitMs: 200 });
  await mkdir(join(q.dir, "locks"), { recursive: true });
  const p = join(q.dir, "locks", "y.lock");
  await writeFile(p, "dead");
  const s0 = await stat(p, { bigint: true });
  const seen = { ino: s0.ino, mtimeNs: s0.mtimeNs };
  await new Promise((r) => setTimeout(r, 40));
  // The stale lock was replaced by a fresh one before the breaker looked again.
  await rm(p);
  await writeFile(p, "fresh-holder");
  await q.breakStale(p, seen);
  assert.equal(await readFile(p, "utf8"), "fresh-holder", "a fresh lock that replaced the stale one is never removed");
  assert.deepEqual(await breakersIn(join(q.dir, "locks")), [], "breaker always released");
  // A live breaker holds everyone else off, even from a stale lock.
  await new Promise((r) => setTimeout(r, 40));
  const s1 = await stat(p, { bigint: true });
  const named = p + ".breaker." + String(s1.ino) + "-" + String(s1.mtimeNs);
  await writeFile(named, "someone-breaking");
  assert.equal(await q.breakStale(p, { ino: s1.ino, mtimeNs: s1.mtimeNs }), false, "back off");
  assert.equal(existsSync(p), true, "no break while another breaker is active");
  // A crashed breaker (stale) does not wedge the lock forever.
  await new Promise((r) => setTimeout(r, 40));
  const unlock = await q.fileLock(p, "test lock");
  assert.equal(existsSync(p), true);
  await unlock();
  assert.equal(existsSync(p), false);
  assert.deepEqual(await breakersIn(join(q.dir, "locks")), [], "the stale breaker chain is cleaned up");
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

test("round 5: four stale breaker links are walked and the lock is taken (no link is deleted by path)", async () => {
  const q = new LocalQueue(await tmp(), { lockStaleMs: 1000, lockWaitMs: 2000 });
  await mkdir(join(q.dir, "locks"), { recursive: true });
  const p = join(q.dir, "locks", "b.lock");
  const old = new Date(Date.now() - 120_000);
  await writeFile(p, "dead");
  await utimes(p, old, old);
  const s = await stat(p, { bigint: true });
  const first = p + ".breaker." + String(s.ino) + "-" + String(s.mtimeNs);
  for (let n = 0; n < 4; n++) {
    const link = n === 0 ? first : first + ".next." + String(n);
    await writeFile(link, "dead-link-" + String(n));
    await utimes(link, old, old);
  }
  const unlock = await q.fileLock(p, "lease lock");
  await unlock();
  assert.equal(existsSync(p), false);
  assert.deepEqual(await breakersIn(join(q.dir, "locks")), [], "every stale link is cleaned up");
});

test("round 4: an unreadable lock path (dangling symlink) errors at lockWaitMs instead of spinning", async () => {
  const q = new LocalQueue(await tmp(), { lockStaleMs: 1000, lockWaitMs: 200 });
  await mkdir(join(q.dir, "locks"), { recursive: true });
  const p = join(q.dir, "locks", "c.lock");
  await symlink(join(q.dir, "missing-target"), p);
  const t0 = Date.now();
  await assert.rejects(q.fileLock(p, "lease lock"), /cannot be read/);
  assert.ok(Date.now() - t0 < 2000, "gave up near the deadline");
});

test("round 4: parseBranchLease wants safe integer seconds", () => {
  for (const bad of [1.5, 2 ** 53, -(2 ** 53), Number.MAX_VALUE]) {
    assert.throws(() => parseBranchLease({ ...lease("m"), expiresAt: bad }), /safe integers/);
    assert.throws(() => parseBranchLease({ ...lease("m"), acquiredAt: bad }), /safe integers/);
  }
  assert.equal(parseBranchLease({ ...lease("m"), expiresAt: 4102444800 }).expiresAt, 4102444800);
});

test("round 5: a lock with 64 stale breaker links fails closed with a clear error", async () => {
  const q = new LocalQueue(await tmp(), { lockStaleMs: 1000, lockWaitMs: 2000 });
  await mkdir(join(q.dir, "locks"), { recursive: true });
  const p = join(q.dir, "locks", "cap.lock");
  const old = new Date(Date.now() - 120_000);
  await writeFile(p, "dead");
  await utimes(p, old, old);
  const s = await stat(p, { bigint: true });
  const first = p + ".breaker." + String(s.ino) + "-" + String(s.mtimeNs);
  for (let n = 0; n < 64; n++) {
    const link = n === 0 ? first : first + ".next." + String(n);
    await writeFile(link, "dead-link-" + String(n));
    await utimes(link, old, old);
  }
  const t0 = Date.now();
  await assert.rejects(q.fileLock(p, "lease lock"), (e: Error) => {
    assert.match(e.message, /failing closed/);
    assert.ok(e.message.includes(p + ".breaker.*"), "names the files to delete: " + e.message);
    assert.ok(e.message.includes("First confirm no kojo process is running"), "says to stop kojo first: " + e.message);
    return true;
  });
  assert.ok(Date.now() - t0 < 1000, "no waiting out the deadline");
  assert.equal(existsSync(p), true, "the stale lock is left alone");
});

test("round 5: a lock path that is a directory errors within lockWaitMs instead of spinning", async () => {
  const q = new LocalQueue(await tmp(), { lockStaleMs: 1000, lockWaitMs: 300 });
  await mkdir(join(q.dir, "locks"), { recursive: true });
  const p = join(q.dir, "locks", "dir.lock");
  await mkdir(p);
  const old = new Date(Date.now() - 120_000);
  await utimes(p, old, old);
  const t0 = Date.now();
  await assert.rejects(q.fileLock(p, "lease lock"), /busy/);
  const ms = Date.now() - t0;
  assert.ok(ms >= 250 && ms < 2000, "gave up near the deadline, waited " + String(ms));
  assert.equal(existsSync(p), true, "the directory is left alone");
});
