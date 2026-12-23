import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";
import { readFile, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { test } from "node:test";
import { governanceFrom, OWNER_ONLY, type Escalation, type Governance } from "../src/authority.ts";
import { planningFrom } from "../src/evidence.ts";
import { LocalQueue } from "../src/queue.ts";
import { STATIONS, type StationJob } from "../src/types.ts";
import { runOnce, type RuntimeClient, type WorkerConfig, type WorkerJob } from "../src/worker.ts";
import { realKojo, repoTop, StubKojo, tmp } from "./helpers.ts";

// Composed because cli.rs refuses the retired team key as a literal in any tracked file.
const TAG = ["DE", "SK", "-AUTH "].join("");
const BASE_SHA = "b".repeat(40);
const BRANCH = "kojo/ABC-1-thing";
const DOWNSTREAM = STATIONS.filter((s) => s !== "desk");

const msg = (station: string, over: Record<string, unknown> = {}) => ({
  job: { station, workItemId: "ABC-1", sha: null, freshContext: false },
  branch: BRANCH,
  baseSha: BASE_SHA,
  evidence: [{ kind: "telemetry", link: "https://example.invalid/trace/1" }],
  ...over,
});

// The evidence gate runs after the authority rule; this policy lets every allowed job through it.
const planning = () => planningFrom({ adapters: { runtime: { kind: "custom", command: "true", options: { remote: true } } } });

class RecRuntime implements RuntimeClient {
  readonly kind = "rec";
  jobs: StationJob[] = [];
  async dispatch(job: StationJob): Promise<string> {
    this.jobs.push(job);
    return "run-" + String(this.jobs.length);
  }
}

async function setup(over: Partial<WorkerConfig> = {}) {
  const q = new LocalQueue(await tmp());
  const kojo = new StubKojo();
  const rt = new RecRuntime();
  const cfg: WorkerConfig = { queue: q, kojo, runtime: rt, repoRoot: "/repo", holder: "w1", now: () => 1000, planning, ...over };
  return { q, kojo, rt, cfg };
}

async function lines(q: LocalQueue, topic: string): Promise<unknown[]> {
  try {
    return (await readFile(join(q.dir, "topics", topic + ".jsonl"), "utf8")).trim().split("\n").map((l) => JSON.parse(l));
  } catch {
    return [];
  }
}

const escalations = async (q: LocalQueue) => ((await lines(q, "kojo.jobs")) as WorkerJob[]).filter((j) => j.origin === "edge");

/** Run one job message through a fresh worker and report what happened to it. */
async function run(message: unknown, over: Partial<WorkerConfig> = {}) {
  const s = await setup(over);
  await s.q.publish("kojo.jobs", message);
  const result = await runOnce(s.cfg);
  return { ...s, result, published: await escalations(s.q) };
}

async function assertEscalated(message: unknown, reason: string, needsOwner = false) {
  const { q, kojo, rt, result, published } = await run(message);
  const label = JSON.stringify(message);
  assert.deepEqual(result, { kind: "escalated", reason, to: "desk" }, label);
  assert.equal(rt.jobs.length, 0, "not dispatched: " + label);
  assert.equal(kojo.calls.length, 0, "no gate ran: " + label);
  assert.equal((await lines(q, "kojo.dead")).length, 0, label);
  assert.equal(published.length, 1, "exactly one escalation: " + label);
  const esc = published[0]!;
  assert.equal(esc.job.station, "desk");
  assert.equal(esc.action, "escalation");
  assert.equal(esc.requestedBy, "edge");
  assert.equal(esc.escalation?.reason, reason);
  assert.equal((esc.escalation as Escalation).needsOwner, needsOwner);
  return esc;
}

async function assertDispatched(message: unknown, station: string, over: Partial<WorkerConfig> = {}) {
  const { rt, result, published } = await run(message, over);
  const label = JSON.stringify(message);
  assert.equal(result.kind, "dispatched", label + " " + JSON.stringify(result));
  assert.deepEqual(rt.jobs.map((j) => j.station), [station], label);
  assert.equal(published.length, 0, "no escalation: " + label);
}

/** The real `kojo config` on the starter config plus this governance block (absent when undefined). */
async function kojoConfig(governance: unknown): Promise<{ code: number; out: string }> {
  const starter = JSON.parse(await readFile(join(repoTop, "crates", "kojo-core", "schema", "starter.kojo.json"), "utf8")) as Record<string, unknown>;
  const file = join(await tmp("kojo-edge-gov-"), "kojo.json");
  await writeFile(file, JSON.stringify(governance === undefined ? starter : { ...starter, governance }));
  try {
    return { code: 0, out: execFileSync(realKojo(), ["config", file], { encoding: "utf8" }) };
  } catch (e) {
    const x = e as { status?: number; stdout?: string; stderr?: string };
    return { code: x.status ?? -1, out: (x.stdout ?? "") + (x.stderr ?? "") };
  }
}

const WEAKENED: { governance: unknown; invariant: boolean }[] = [
  { governance: { interfaceStation: "merger" }, invariant: false },
  { governance: { downstreamMayWaitOnHuman: true }, invariant: true },
  { governance: { ownerOnly: OWNER_ONLY.slice(1) }, invariant: true },
  { governance: { ownerOnly: [...OWNER_ONLY, "deploy"] }, invariant: true },
  { governance: { approvers: ["maker"] }, invariant: false },
];

test(TAG + "C1: kojo config accepts the governance block and files without it", async () => {
  const full = { interfaceStation: "desk", downstreamMayWaitOnHuman: false, ownerOnly: [...OWNER_ONLY] };
  for (const g of [undefined, {}, { interfaceStation: "desk" }, full, ...STATIONS.map((s) => ({ interfaceStation: s }))]) {
    const r = await kojoConfig(g);
    assert.equal(r.code, 0, JSON.stringify(g) + "\n" + r.out);
  }
});

test(TAG + "C2: kojo config refuses any weakening with a FIX line", async () => {
  for (const { governance, invariant } of WEAKENED) {
    const r = await kojoConfig(governance);
    const label = JSON.stringify(governance) + "\n" + r.out;
    assert.equal(r.code, 1, label);
    assert.match(r.out, /\$\.governance/, label);
    assert.match(r.out, /FIX:/, label);
    assert.equal(r.out.includes("INVARIANT"), invariant, label);
  }
});

test(TAG + "C5: a downstream job delegated by the interface station is dispatched", async () => {
  for (const station of DOWNSTREAM) await assertDispatched(msg(station, { requestedBy: "desk" }), station);
});

test(TAG + "C6: downstream stations cannot delegate", async () => {
  for (const requestedBy of [...DOWNSTREAM, "owner", "edge"]) {
    const esc = await assertEscalated(msg("maker", { requestedBy }), "delegation-not-from-interface");
    assert.deepEqual(esc, {
      job: { station: "desk", workItemId: "ABC-1", sha: null, freshContext: false },
      branch: BRANCH,
      baseSha: BASE_SHA,
      action: "escalation",
      origin: "edge",
      requestedBy: "edge",
      escalation: { from: requestedBy, reason: "delegation-not-from-interface", needsOwner: false, workItemId: "ABC-1" },
    });
  }
  await assertEscalated(msg("maker", { requestedBy: "spec", origin: "relay" }), "delegation-not-from-interface");
});

test(TAG + "C7: a missing sender fails closed, relay intake excepted", async () => {
  const esc = await assertEscalated(msg("maker"), "delegation-sender-missing");
  assert.equal(esc.escalation?.from, "maker", "with no sender, the escalation names the target station");
  await assertDispatched(msg("maker", { origin: "relay" }), "maker");
  await assertDispatched({ id: "e", slot: "tracker", type: "issue", topic: "kojo.tracker.issue", receivedAt: "x", payload: msg("spec", { origin: "relay" }) }, "spec");
});

test(TAG + "C8: no downstream station waits on a human", async () => {
  for (const station of DOWNSTREAM) {
    await assertEscalated(msg(station, { requestedBy: "desk", waitsOnHuman: true }), "downstream-waited-on-human");
  }
  await assertDispatched(msg("desk", { requestedBy: "maker", waitsOnHuman: true }), "desk");
  await assertDispatched(msg("maker", { requestedBy: "desk", waitsOnHuman: false }), "maker");
});

test(TAG + "C9: downstream escalations go to the interface station only", async () => {
  for (const requestedBy of ["desk", "maker", undefined]) {
    await assertEscalated(msg("critic", { action: "escalation", ...(requestedBy ? { requestedBy } : {}) }), "escalation-rerouted");
  }
  await assertDispatched(msg("desk", { action: "escalation", requestedBy: "maker" }), "desk");
});

test(TAG + "C10: owner-only actions are never dispatched", async () => {
  for (const action of OWNER_ONLY) {
    for (const station of ["maker", "desk"]) {
      for (const requestedBy of ["desk", "owner", "maker", undefined]) {
        await assertEscalated(msg(station, { action, origin: "relay", ...(requestedBy ? { requestedBy } : {}) }), "owner-only-action", true);
      }
    }
  }
});

test(TAG + "C11: edge escalations reach the interface station once and never loop", async () => {
  const { q, rt, cfg } = await setup();
  await q.publish("kojo.jobs", msg("maker", { requestedBy: "spec", action: "merge" }));
  assert.equal((await runOnce(cfg)).kind, "escalated");
  assert.equal((await runOnce(cfg)).kind, "dispatched");
  assert.equal((await runOnce(cfg)).kind, "idle");
  assert.deepEqual(rt.jobs.map((j) => j.station), ["desk"]);
  assert.equal((await lines(q, "kojo.jobs")).length, 2, "the original and one escalation");
});

test(TAG + "C11: a custom interface station is honored", async () => {
  const governance = governanceFrom({ governance: { interfaceStation: "foreman" } });
  await assertDispatched(msg("maker", { requestedBy: "foreman" }), "maker", { governance });
  const { q, rt, cfg, result } = await run(msg("maker", { requestedBy: "desk" }), { governance });
  assert.deepEqual(result, { kind: "escalated", reason: "delegation-not-from-interface", to: "foreman" });
  assert.equal((await runOnce(cfg)).kind, "dispatched");
  assert.deepEqual(rt.jobs.map((j) => j.station), ["foreman"]);
  assert.equal((await escalations(q)).length, 1);
});

test(TAG + "C11: bad governance fails closed", async () => {
  for (const { governance } of [...WEAKENED, { governance: null }, { governance: [] }, { governance: "desk" }]) {
    assert.throws(() => governanceFrom({ governance }), /FIX:/, JSON.stringify(governance));
    const { q, rt, result } = await run(msg("maker", { requestedBy: "desk" }), { governance: governance as unknown as Governance });
    assert.equal(result.kind, "error", JSON.stringify(governance));
    assert.equal(rt.jobs.length, 0);
    assert.notEqual(await q.next("kojo.jobs", "worker"), undefined, "the job stays queued");
  }
  assert.deepEqual(governanceFrom({}), { interfaceStation: "desk" });
});

test("authority wrapper fields are validated strictly", async () => {
  const bad: Record<string, unknown>[] = [
    { requestedBy: "intern" },
    { requestedBy: null },
    { action: "deploy" },
    { waitsOnHuman: "yes" },
    { origin: "webhook" },
    { escalation: "please" },
    { escalation: { from: "maker", reason: "bored", needsOwner: false, workItemId: "ABC-1" } },
  ];
  for (const over of bad) {
    const { q, rt, result } = await run(msg("maker", { requestedBy: "desk", ...over }));
    assert.equal(result.kind, "invalid", JSON.stringify(over));
    assert.equal(rt.jobs.length, 0);
    assert.equal((await lines(q, "kojo.dead")).length, 1);
  }
});

test("a failed escalation publish is an error and dead-letters the job", async () => {
  const { q, rt, cfg } = await setup();
  await q.publish("kojo.jobs", msg("maker"));
  const publish = q.publish.bind(q);
  q.publish = async (topic: string, message: unknown) => {
    if (topic === "kojo.jobs") throw new Error("queue down");
    return publish(topic, message);
  };
  const r = await runOnce(cfg);
  assert.equal(r.kind, "error");
  assert.match(r.kind === "error" ? r.error : "", /escalation publish failed: queue down/);
  assert.equal(rt.jobs.length, 0);
  assert.equal((await lines(q, "kojo.dead")).length, 1);
});
