import assert from "node:assert/strict";
import { spawnSync } from "node:child_process";
import { readFile, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { test } from "node:test";
import { loadEdgeConfig } from "../src/config.ts";
import { checkEvidence, EVIDENCE_KINDS, planningFrom, type PlanningPolicy } from "../src/evidence.ts";
import { KojoBin } from "../src/kojo-bin.ts";
import { LocalQueue } from "../src/queue.ts";
import { ManualRuntime, runOnce, type RuntimeClient, type WorkerConfig } from "../src/worker.ts";
import { git, kojoRepo, realKojo, repoTop, StubKojo, tmp } from "./helpers.ts";

const REMOTE = { kind: "custom", command: "true", options: { remote: true } };
const EVIDENCE = [{ kind: "telemetry", link: "https://example.invalid/trace/1" }];
const ROUTES = [undefined, "bug", "small", "large", "product", "tiny", "medium"];

const rawWith = (over: Record<string, unknown> = {}) => ({ adapters: { runtime: REMOTE }, ...over });

const msg = (station: string, over: Record<string, unknown> = {}) => ({
  job: { station, workItemId: "ABC-1", sha: null, freshContext: false },
  branch: "kojo/ABC-1-thing",
  baseSha: "b".repeat(40),
  requestedBy: "desk",
  ...over,
});

class RecRuntime implements RuntimeClient {
  readonly kind = "rec";
  jobs: { station: string }[] = [];
  async dispatch(job: { station: string }): Promise<string> {
    this.jobs.push(job);
    return "run-" + String(this.jobs.length);
  }
}

async function setup(raw: Record<string, unknown> = rawWith(), over: Partial<WorkerConfig> = {}) {
  const q = new LocalQueue(await tmp());
  const leases: string[] = [];
  const queue = Object.assign(Object.create(q) as LocalQueue, {
    acquireLease: async (...a: Parameters<LocalQueue["acquireLease"]>) => {
      leases.push(a[0].branch);
      return q.acquireLease(...a);
    },
  });
  const kojo = new StubKojo();
  const rt = new RecRuntime();
  const cfg: WorkerConfig = { queue, kojo, runtime: rt, repoRoot: "/repo", holder: "w1", now: () => 1000, planning: () => planningFrom(raw), ...over };
  return { q, kojo, rt, cfg, leases };
}

async function lines(q: LocalQueue, topic: string): Promise<Record<string, unknown>[]> {
  try {
    return (await readFile(join(q.dir, "topics", topic + ".jsonl"), "utf8")).trim().split("\n").map((l) => JSON.parse(l));
  } catch {
    return [];
  }
}

async function send(message: unknown, raw?: Record<string, unknown>, over?: Partial<WorkerConfig>) {
  const s = await setup(raw, over);
  await s.q.publish("kojo.jobs", message);
  return { ...s, r: await runOnce(s.cfg) };
}

/** Refused means: escalated, no lease, no gate, no dispatch, exactly one escalation queued. */
async function assertRefused(message: ReturnType<typeof msg>, reason: string, raw?: Record<string, unknown>, label = JSON.stringify(message)) {
  const s = await send(message, raw);
  assert.deepEqual(s.r, { kind: "escalated", reason, to: "desk" }, label);
  assert.equal(s.rt.jobs.length, 0, label);
  assert.equal(s.kojo.calls.length, 0, label);
  assert.equal(s.leases.length, 0, label);
  assert.equal((await lines(s.q, "kojo.manual")).length, 0, label);
  const queued = (await lines(s.q, "kojo.jobs")).slice(1);
  assert.deepEqual(queued, [{
    job: { station: "desk", workItemId: "ABC-1", sha: null, freshContext: true },
    branch: "kojo/ABC-1-thing",
    baseSha: "b".repeat(40),
    attempts: 0,
    action: "escalation",
    origin: "edge",
    requestedBy: "edge",
    escalation: { from: message.job.station, reason, workItemId: "ABC-1" },
  }], label);
}

async function assertDispatched(message: unknown, raw?: Record<string, unknown>, label = JSON.stringify(message)) {
  const s = await send(message, raw);
  assert.equal(s.r.kind, "dispatched", label + " " + JSON.stringify(s.r));
  assert.equal(s.rt.jobs.length, 1, label);
}

async function sampleConfig(): Promise<Record<string, unknown>> {
  return JSON.parse(await readFile(join(repoTop, "examples", "sample-app", "kojo.json"), "utf8")) as Record<string, unknown>;
}

async function kojoConfig(planning: unknown): Promise<{ code: number | null; out: string }> {
  const file = join(await tmp(), "kojo.json");
  await writeFile(file, JSON.stringify({ ...(await sampleConfig()), ...(planning === undefined ? {} : { planning }) }));
  const r = spawnSync(realKojo(), ["config", file], { encoding: "utf8" });
  return { code: r.status, out: r.stdout + r.stderr };
}

const FULL = { evidence: { required: true, kinds: [...EVIDENCE_KINDS] }, specPlacement: { remoteOnly: true } };

const WEAKENED: [string, unknown, boolean][] = [
  ["required false", { evidence: { required: false } }, true],
  ["kind added (owner-directive)", { evidence: { kinds: [...EVIDENCE_KINDS, "owner-directive"] } }, true],
  ["kind dropped", { evidence: { kinds: EVIDENCE_KINDS.slice(1) } }, true],
  ["kind renamed", { evidence: { kinds: ["vibes", ...EVIDENCE_KINDS.slice(1)] } }, true],
  ["remoteOnly false", { specPlacement: { remoteOnly: false } }, true],
  ["unknown key", { exceptions: ["tiny"] }, false],
  ["unknown evidence key", { evidence: { optionalFor: ["bug"] } }, false],
  ["unknown placement key", { specPlacement: { allowLocal: true } }, false],
];

test("EVIDENCE C1: kojo config accepts no planning, an empty block, the full default block and both examples", async () => {
  for (const planning of [undefined, {}, FULL]) {
    const r = await kojoConfig(planning);
    assert.equal(r.code, 0, JSON.stringify(planning) + "\n" + r.out);
  }
  for (const example of ["sample-app", "team-kjo"]) {
    const r = spawnSync(realKojo(), ["config", join(repoTop, "examples", example, "kojo.json")], { encoding: "utf8" });
    assert.equal(r.status, 0, example + "\n" + r.stdout + r.stderr);
  }
});

test("EVIDENCE C2: kojo config refuses every weakening with a FIX line", async () => {
  for (const [name, planning, invariant] of WEAKENED) {
    const r = await kojoConfig(planning);
    assert.equal(r.code, 1, name + "\n" + r.out);
    assert.match(r.out, /FIX:/, name);
    if (invariant) assert.match(r.out, /INVARIANT/, name);
  }
});

test("EVIDENCE C5: one valid evidence link lets spec and maker run on a remote runtime", async () => {
  for (const station of ["spec", "maker"]) await assertDispatched(msg(station, { evidence: EVIDENCE }));

  const s = await setup();
  await s.q.publish("kojo.jobs", msg("maker", { evidence: EVIDENCE, route: "small" }));
  await s.q.acquireLease({ branch: "kojo/ABC-1-thing", workItemId: "x", holder: "other", baseSha: "s", acquiredAt: 0, expiresAt: 9e9 }, 1);
  assert.equal((await runOnce(s.cfg)).kind, "lease-busy");
  await s.q.releaseLease("kojo/ABC-1-thing", "other");
  assert.equal((await runOnce(s.cfg)).kind, "dispatched", "a requeued job keeps its evidence");
});

test("EVIDENCE C6: missing evidence is refused for every route, urgent or not", async () => {
  const missing = [undefined, [], [{ kind: "bug-repro" }], [{ kind: "bug-repro", link: "" }], [{ kind: "bug-repro", link: "  " }], [...EVIDENCE, { kind: "metrics", link: "" }]];
  for (const station of ["spec", "maker"]) {
    for (const route of ROUTES) {
      for (const urgent of [false, true]) {
        for (const evidence of missing) {
          await assertRefused(msg(station, { route, urgent, evidence }), "evidence-missing");
        }
      }
    }
  }
});

test("EVIDENCE C7: only the six evidence kinds count", async () => {
  for (const station of ["spec", "maker"]) {
    for (const bad of [{ kind: "owner-directive", link: "x" }, { kind: "vibes", link: "x" }, { link: "x" }, { kind: 1, link: "x" }]) {
      await assertRefused(msg(station, { evidence: [bad] }), "evidence-kind-invalid");
      await assertRefused(msg(station, { evidence: [...EVIDENCE, bad] }), "evidence-kind-invalid");
    }
    for (const kind of EVIDENCE_KINDS) await assertDispatched(msg(station, { evidence: [{ kind, link: "x" }] }));
    await assertDispatched(msg(station, { route: "bug", urgent: true, evidence: [{ kind: "bug-repro", link: "tests/repro.log" }] }));
  }
});

test("EVIDENCE C8: every configured read-only source is first-class for every card type", async () => {
  const kinds = ["analytics", "errors", "logs", "chat", "deploys", "tickets", "docs", "other"];
  const raw = {
    adapters: { runtime: REMOTE, signals: { kind: "custom", command: "true" } },
    signals: { readOnlySources: kinds.map((kind) => ({ name: "src-" + kind, kind })) },
    connectors: { traces: { mode: "read-only" }, writer: { mode: "read-write" } },
  };
  for (const source of [...kinds.map((k) => "src-" + k), "signals", "traces"]) {
    for (const route of ROUTES) {
      await assertDispatched(msg("maker", { route, evidence: [{ kind: "prod-signal", link: "x", source }] }), raw);
    }
    await assertDispatched(msg("spec", { route: "bug", evidence: [{ kind: "prod-signal", link: "x", source }] }), raw);
  }
  for (const source of ["nope", "writer", "", null]) {
    await assertRefused(msg("maker", { evidence: [{ kind: "metrics", link: "x", source }] }), "evidence-source-unknown", raw);
  }
  await assertRefused(msg("spec", { evidence: [{ kind: "metrics", link: "x", source: "signals" }] }), "evidence-source-unknown", rawWith({ adapters: { runtime: REMOTE, signals: { kind: "none" } } }));

  const listed = planningFrom({ connectors: [{ name: "errors-ro", mode: "read-only" }, { mode: "read-only" }] });
  assert.deepEqual([...listed.sources], ["errors-ro"]);
});

test("EVIDENCE C9: spec is dispatched only to a remote custom runtime", async () => {
  const good = msg("spec", { evidence: EVIDENCE });
  await assertDispatched(good);
  const local = [
    undefined,
    { kind: "manual" },
    { kind: "cmux" },
    { kind: "cmux", options: { remote: true } },
    { kind: "manual", options: { remote: true } },
    { kind: "custom", command: "true" },
    { kind: "custom", command: "true", options: { remote: false } },
    { kind: "custom", command: "true", options: { remote: "true" } },
  ];
  for (const runtime of local) await assertRefused(good, "spec-not-remote", { adapters: runtime ? { runtime } : {} });
  await assertRefused(good, "spec-not-remote", rawWith({ stations: { spec: { remoteOnly: false } } }));
  await assertDispatched(good, rawWith({ stations: { spec: { remoteOnly: true } } }));
  await assertDispatched(msg("maker", { evidence: EVIDENCE }), { adapters: { runtime: { kind: "manual" } } });

  const s = await setup({ adapters: { runtime: { kind: "manual" } } });
  await s.q.publish("kojo.jobs", good);
  assert.equal((await runOnce({ ...s.cfg, runtime: new ManualRuntime(s.q) })).kind, "escalated");
  assert.equal((await lines(s.q, "kojo.manual")).length, 0, "not parked for a human to run locally");
});

test("EVIDENCE C10: other stations are unchanged and an edge escalation is delivered once", async () => {
  for (const station of ["desk", "critic", "sentinel", "witness", "inquiry", "watch", "recorder", "foreman", "scribe"]) {
    await assertDispatched(msg(station), { adapters: { runtime: { kind: "manual" } } });
  }

  const s = await setup();
  await s.q.publish("kojo.jobs", msg("maker"));
  assert.equal((await runOnce(s.cfg)).kind, "escalated");
  assert.equal((await runOnce(s.cfg)).kind, "dispatched");
  assert.deepEqual(s.rt.jobs.map((j) => j.station), ["desk"]);
  assert.equal((await runOnce(s.cfg)).kind, "idle", "never re-escalated");
  assert.equal((await lines(s.q, "kojo.dispatched")).length, 1);

  const spoofed = msg("maker", { action: "escalation", origin: "edge" });
  assert.equal((await send(spoofed)).r.kind, "escalated", "origin: edge on a gated station is no bypass");

  const other = await send(msg("maker"), rawWith({ governance: { interfaceStation: "foreman" } }));
  assert.deepEqual(other.r, { kind: "escalated", reason: "evidence-missing", to: "foreman" });
  for (const interfaceStation of ["spec", "maker", "nobody", 7]) {
    assert.throws(() => planningFrom({ governance: { interfaceStation } }), /FIX:/, String(interfaceStation));
  }

  const broken = await setup();
  await broken.q.publish("kojo.jobs", msg("maker"));
  const noPublish = Object.assign(Object.create(broken.q) as LocalQueue, {
    publish: async (topic: string, payload: unknown) => {
      if (topic === "kojo.jobs") throw new Error("queue down");
      return broken.q.publish(topic, payload);
    },
  });
  const r = await runOnce({ ...broken.cfg, queue: noPublish });
  assert.equal(r.kind, "error");
  assert.match(r.kind === "error" ? r.error : "", /escalation publish failed: queue down/);
  assert.equal(broken.rt.jobs.length, 0);
  assert.equal((await lines(broken.q, "kojo.dead")).length, 1, "the refused job is not lost");
});

test("EVIDENCE C11: bad planning config fails closed and bad job fields are invalid", async () => {
  for (const [name, planning] of [...WEAKENED, ["planning not an object", [], false], ["required null", { evidence: { required: null } }, false]] as typeof WEAKENED) {
    for (const station of ["maker", "desk"]) {
      const s = await send(msg(station, { evidence: EVIDENCE }), rawWith({ planning }));
      assert.equal(s.r.kind, "error", name);
      assert.match(s.r.kind === "error" ? s.r.error : "", /FIX:/, name);
      assert.equal(s.rt.jobs.length, 0, name);
      assert.equal((await lines(s.q, "kojo.dead")).length, 1, name);
    }
  }
  assert.equal(checkEvidence({ job: msg("maker").job, evidence: EVIDENCE }, planningFrom({ planning: FULL })), undefined);

  for (const evidence of [null, "x", {}, ["x"], [null], [[]], [...EVIDENCE, 1]]) {
    const s = await send(msg("maker", { evidence }));
    assert.equal(s.r.kind, "invalid", JSON.stringify(evidence));
    assert.equal(s.rt.jobs.length, 0);
    assert.equal((await lines(s.q, "kojo.dead")).length, 1);
  }

  const bin = realKojo();
  const repo = await kojoRepo(bin);
  const file = join(repo, "kojo.json");
  const raw = JSON.parse(await readFile(file, "utf8")) as Record<string, unknown>;
  const ok: PlanningPolicy = (await loadEdgeConfig(repo, new KojoBin({ bin }))).planning;
  assert.equal(ok.specRemote, false, "kojo init writes a manual runtime");
  await writeFile(file, JSON.stringify({ ...raw, planning: { evidence: { required: false } } }));
  git(repo, "commit", "-q", "-a", "-m", "weaken");
  await assert.rejects(loadEdgeConfig(repo, new KojoBin({ bin })), /kojo config failed/);
});
