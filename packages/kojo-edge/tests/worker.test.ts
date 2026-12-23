import assert from "node:assert/strict";
import { readFile, writeFile, mkdir } from "node:fs/promises";
import { join } from "node:path";
import { test } from "node:test";
import { LocalQueue } from "../src/queue.ts";
import type { BranchLease } from "../src/types.ts";
import { createRuntime, EndpointRuntime, workerHolder, ManualRuntime, parseWorkerJob, runLoop, runOnce, type RuntimeClient, type WorkerConfig } from "../src/worker.ts";
import { StubKojo, tmp } from "./helpers.ts";

const msg = (over: Record<string, unknown> = {}) => ({
  job: { station: "maker", workItemId: "ABC-1", sha: null, freshContext: false },
  branch: "kojo/ABC-1-thing",
  baseSha: "b".repeat(40),
  requestedBy: "desk",
  evidence: [{ kind: "telemetry", link: "https://example.invalid/trace/1" }],
  ...over,
});

class RecRuntime implements RuntimeClient {
  readonly kind = "rec";
  jobs: unknown[] = [];
  fail = false;
  async dispatch(job: unknown): Promise<string> {
    if (this.fail) throw new Error("runtime down");
    this.jobs.push(job);
    return "run-" + String(this.jobs.length);
  }
}

async function setup(over: Partial<WorkerConfig> = {}) {
  const q = new LocalQueue(await tmp());
  const kojo = new StubKojo();
  const rt = new RecRuntime();
  const cfg: WorkerConfig = { queue: q, kojo, runtime: rt, repoRoot: "/repo", holder: "w1", now: () => 1000, ...over };
  return { q, kojo, rt, cfg };
}

async function lines(q: LocalQueue, topic: string): Promise<unknown[]> {
  try {
    return (await readFile(join(q.dir, "topics", topic + ".jsonl"), "utf8")).trim().split("\n").map((l) => JSON.parse(l));
  } catch {
    return [];
  }
}

test("happy path: STOP checked, lease taken, gates pass, job dispatched, lease released", async () => {
  const { q, kojo, rt, cfg } = await setup();
  await q.publish("kojo.jobs", msg());
  const r = await runOnce(cfg);
  assert.equal(r.kind, "dispatched");
  assert.equal(rt.jobs.length, 1);
  assert.deepEqual(kojo.calls, [["guard", "--verify"], ["check", "branch-name", "kojo/ABC-1-thing"]]);
  const verdicts = (await lines(q, "kojo.verdicts")) as { gate: string; status: string; sha: string }[];
  assert.deepEqual(verdicts.map((v) => [v.gate, v.status]), [["guard-verify", "pass"], ["branch-name", "pass"]]);
  assert.equal(verdicts[0]!.sha, "b".repeat(40));
  assert.equal((await lines(q, "kojo.dispatched")).length, 1);
  assert.equal(await q.acquireLease({ branch: "kojo/ABC-1-thing", workItemId: "x", holder: "other", baseSha: "s", acquiredAt: 0, expiresAt: 9e9 }, 1), true, "lease released");
  assert.equal((await runOnce(cfg)).kind, "idle");
});

test("STOP kill switch: nothing is consumed or dispatched", async () => {
  const { q, kojo, rt, cfg } = await setup();
  await q.publish("kojo.jobs", msg());
  await writeFile(join(q.dir, "STOP"), "");
  const r = await runOnce(cfg);
  assert.equal(r.kind, "stopped");
  assert.equal(rt.jobs.length, 0);
  assert.equal(kojo.calls.length, 0);
  assert.deepEqual(await q.next("kojo.jobs", "worker"), msg(), "job still queued");
});

test("a failing stop check is treated as stopped (fail closed)", async () => {
  const { q, rt, cfg } = await setup();
  await q.publish("kojo.jobs", msg());
  cfg.queue = Object.assign(Object.create(q) as LocalQueue, { stopped: async () => { throw new Error("disk gone"); } });
  const r = await runOnce(cfg);
  assert.equal(r.kind, "stopped");
  assert.equal(rt.jobs.length, 0);
});

test("lease busy: job requeued with attempts, then dead-lettered", async () => {
  const { q, rt, cfg } = await setup({ maxAttempts: 2 });
  const held: BranchLease = { branch: "kojo/ABC-1-thing", workItemId: "ABC-1", holder: "other", baseSha: "s", acquiredAt: 0, expiresAt: 9e9 };
  await q.acquireLease(held, 1);
  await q.publish("kojo.jobs", msg());
  const r1 = await runOnce(cfg);
  assert.deepEqual(r1, { kind: "lease-busy", branch: "kojo/ABC-1-thing", requeued: true });
  const r2 = await runOnce(cfg);
  assert.deepEqual(r2, { kind: "lease-busy", branch: "kojo/ABC-1-thing", requeued: false });
  assert.equal(rt.jobs.length, 0);
  assert.equal((await lines(q, "kojo.dead")).length, 1);
});

test("failing gate: verdict recorded, no dispatch", async () => {
  const { q, kojo, rt, cfg } = await setup();
  kojo.gateCode["branch-name"] = 1;
  await q.publish("kojo.jobs", msg());
  const r = await runOnce(cfg);
  assert.equal(r.kind, "gates-failed");
  assert.equal(rt.jobs.length, 0);
  const v = (await lines(q, "kojo.verdicts")) as { gate: string; status: string; fixes: string[] }[];
  assert.equal(v[1]!.status, "fail");
  assert.deepEqual(v[1]!.fixes, ["fix branch-name"]);
});

test("unpinned guard blocks dispatch unless explicitly allowed", async () => {
  const a = await setup();
  a.kojo.guardCode = 3;
  await a.q.publish("kojo.jobs", msg());
  assert.equal((await runOnce(a.cfg)).kind, "gates-failed");
  const b = await setup({ requirePinnedGuard: false });
  b.kojo.guardCode = 3;
  await b.q.publish("kojo.jobs", msg());
  assert.equal((await runOnce(b.cfg)).kind, "dispatched");
});

test("kojo crash or runtime error: fail closed, lease released, dead-lettered", async () => {
  const a = await setup();
  a.kojo.throwOnCheck = true;
  await a.q.publish("kojo.jobs", msg());
  const r = await runOnce(a.cfg);
  assert.equal(r.kind, "error");
  assert.equal(a.rt.jobs.length, 0);
  const b = await setup();
  b.rt.fail = true;
  await b.q.publish("kojo.jobs", msg());
  assert.equal((await runOnce(b.cfg)).kind, "error");
  assert.equal(await b.q.acquireLease({ branch: "kojo/ABC-1-thing", workItemId: "x", holder: "z", baseSha: "s", acquiredAt: 0, expiresAt: 9e9 }, 1), true);
  assert.equal((await lines(b.q, "kojo.dead")).length, 1);
});

test("STOP set while gates run blocks the dispatch", async () => {
  const { q, kojo, rt, cfg } = await setup();
  const orig = kojo.check.bind(kojo);
  kojo.check = async (g, a) => {
    await mkdir(q.dir, { recursive: true });
    await writeFile(join(q.dir, "STOP"), "");
    return orig(g, a);
  };
  await q.publish("kojo.jobs", msg());
  assert.equal((await runOnce(cfg)).kind, "stopped");
  assert.equal(rt.jobs.length, 0);
});

test("invalid and unknown-station jobs are dead-lettered", async () => {
  const { q, rt, cfg } = await setup();
  await q.publish("kojo.jobs", msg({ job: { station: "merger", workItemId: "ABC-1", freshContext: false } }));
  await q.publish("kojo.jobs", { hello: 1 });
  assert.equal((await runOnce(cfg)).kind, "invalid");
  assert.equal((await runOnce(cfg)).kind, "invalid");
  assert.equal(rt.jobs.length, 0);
  assert.equal((await lines(q, "kojo.dead")).length, 2);
});

test("relay envelopes are unwrapped", () => {
  const j = parseWorkerJob({ id: "e", slot: "runtime", topic: "kojo.runtime.job", type: "job", receivedAt: "x", payload: msg() });
  assert.equal(j.branch, "kojo/ABC-1-thing");
  assert.throws(() => parseWorkerJob(msg({ branch: "" })), /branch/);
});

test("runtimes: manual parks the job, endpoint needs a run id, unknown kinds fail closed", async () => {
  const q = new LocalQueue(await tmp());
  const m = createRuntime({ kind: "manual" }, q);
  assert.ok(m instanceof ManualRuntime);
  const id = await m.dispatch({ station: "spec", workItemId: "ABC-2", freshContext: true });
  assert.match(id, /^manual-ABC-2-/);
  assert.equal((await lines(q, "kojo.manual")).length, 1);
  const e = createRuntime({ kind: "custom", command: "cat >/dev/null; echo '{\"ok\":true,\"result\":\"r-9\"}'" }, q);
  assert.ok(e instanceof EndpointRuntime);
  assert.equal(await e.dispatch({ station: "maker", workItemId: "ABC-3", freshContext: false }), "r-9");
  const bad = createRuntime({ kind: "custom", command: "cat >/dev/null; echo '{\"ok\":true,\"result\":7}'" }, q);
  await assert.rejects(bad.dispatch({ station: "maker", workItemId: "ABC-3", freshContext: false }), /run id/);
  assert.throws(() => createRuntime({ kind: "some-agent" }, q), /no built-in edge client/);
  const c = createRuntime({ kind: "cmux" }, q);
  assert.ok(c instanceof EndpointRuntime);
  assert.equal((c as EndpointRuntime).ref.command, "kojo cmux-runtime");
});

test("runLoop drains then stops on abort", async () => {
  const { q, rt, cfg } = await setup();
  for (let i = 0; i < 3; i++) await q.publish("kojo.jobs", msg({ branch: "kojo/ABC-" + String(i + 1) + "-x" }));
  const ac = new AbortController();
  const kinds: string[] = [];
  const n = await runLoop(cfg, {
    intervalMs: 5,
    signal: ac.signal,
    onResult: (r) => {
      kinds.push(r.kind);
      if (r.kind === "idle") ac.abort();
    },
  });
  assert.equal(n, 4);
  assert.deepEqual(kinds, ["dispatched", "dispatched", "dispatched", "idle"]);
  assert.equal(rt.jobs.length, 3);
});

test("lease errors count attempts and dead-letter at maxAttempts", async () => {
  const { q, rt, cfg } = await setup({ maxAttempts: 3 });
  await mkdir(join(q.dir, "leases"), { recursive: true });
  await writeFile(q.leasePath("kojo/ABC-1-thing"), "corrupt");
  await q.publish("kojo.jobs", msg());
  for (let i = 0; i < 3; i++) {
    const r = await runOnce(cfg);
    assert.equal(r.kind, "error");
    assert.match(r.kind === "error" ? r.error : "", /unreadable lease/);
  }
  assert.equal((await runOnce(cfg)).kind, "idle", "no endless requeue");
  const dead = (await lines(q, "kojo.dead")) as { reason: string; attempts: number }[];
  assert.equal(dead.length, 1);
  assert.equal(dead[0]!.attempts, 3);
  assert.equal(rt.jobs.length, 0);
});

test("lease lost while gates run: no dispatch", async () => {
  const { q, rt, cfg } = await setup();
  const kojo = new StubKojo();
  kojo.check = async () => {
    await writeFile(q.leasePath("kojo/ABC-1-thing"), JSON.stringify({ branch: "kojo/ABC-1-thing", workItemId: "x", holder: "thief", baseSha: "s", acquiredAt: 0, expiresAt: 9e9 }));
    return { ok: true, code: 0, lines: [], fixes: [] };
  };
  await q.publish("kojo.jobs", msg());
  const r = await runOnce({ ...cfg, kojo });
  assert.equal(r.kind, "error");
  assert.match(r.kind === "error" ? r.error : "", /lost before dispatch/);
  assert.equal(rt.jobs.length, 0);
  assert.equal(await q.holdsLease("kojo/ABC-1-thing", "thief", 1000), true, "the other holder's lease is untouched");
});

test("fallback re-acquire before dispatch renews expiresAt to now + ttl", async () => {
  const { q, rt, cfg } = await setup();
  let late = false;
  const kojo = new StubKojo();
  kojo.check = async () => {
    late = true;
    return { ok: true, code: 0, lines: [], fixes: [] };
  };
  const seen: BranchLease[] = [];
  const noHolds = Object.assign(Object.create(q) as LocalQueue, {
    holdsLease: undefined,
    acquireLease: async (l: BranchLease, t: number) => {
      seen.push(l);
      return q.acquireLease(l, t);
    },
  });
  await q.publish("kojo.jobs", msg());
  const r = await runOnce({ ...cfg, queue: noHolds, kojo, leaseTtlSec: 600, now: () => (late ? 1400 : 1000) });
  assert.equal(r.kind, "dispatched");
  assert.equal(rt.jobs.length, 1);
  assert.deepEqual(seen.map((l) => [l.acquiredAt, l.expiresAt]), [[1000, 1600], [1400, 2000]], "the renewed lease lasts a full ttl from the renewal");
});

test("workerHolder is unique per call and carries host, pid and a random id", () => {
  const a = workerHolder("h", 42);
  const b = workerHolder("h", 42);
  assert.match(a, /^edge-h-42-[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}$/);
  assert.notEqual(a, b);
});
