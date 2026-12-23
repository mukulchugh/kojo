/**
 * Full integration against the real compiled kojo binary (target/release/kojo or KOJO_BIN).
 * No stubs: kojo decides every gate, guard and readiness verdict here.
 */
import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { copyFile, readFile, writeFile } from "node:fs/promises";
import type { AddressInfo } from "node:net";
import { join } from "node:path";
import { after, before, test } from "node:test";
import { promisify } from "node:util";
import { loadEdgeConfig } from "../src/config.ts";
import { KojoBin } from "../src/kojo-bin.ts";
import { createQueue, LocalQueue } from "../src/queue.ts";
import { FileDedup, signEvent } from "../src/relay.ts";
import { createEdgeServer } from "../src/server.ts";
import { checkReady } from "../src/sync.ts";
import { EndpointRuntime, runOnce } from "../src/worker.ts";
import { here, kojoRepo, realKojo, testSecret, tmp } from "./helpers.ts";

const run = promisify(execFile);
const SHA = "a".repeat(40);
let bin = "";
let pinned = "";
let repo = "";

before(async () => {
  bin = realKojo();
  repo = await kojoRepo(bin);
  const d = await tmp("kojo-edge-bin-");
  pinned = join(d, "kojo");
  await copyFile(bin, pinned);
});

test("kojo-bin: version, config, doctor", async () => {
  const k = new KojoBin({ bin });
  assert.match(await k.version(), /^kojo \d+\.\d+\.\d+/);
  assert.equal((await k.config(repo)).code, 0);
  const strict = await k.config(repo, true);
  assert.equal(strict.code, 0, "kojo init already captured ratchet.baseline");
  const missing = await k.config(await tmp());
  assert.notEqual(missing.code, 0);
  assert.match(missing.stdout + missing.stderr, /FIX:/);
  const doc = await k.doctor(repo);
  assert.equal(doc.ok, true);
  assert.ok(doc.checks.some((c) => c.id === "config" && c.status === "ok"));
});

test("kojo-bin: gates come from the binary, with exit codes and FIX lines", async () => {
  const k = new KojoBin({ bin });
  const ok = await k.check("branch-name", ["kojo/ABC-12-edge-plane"], repo);
  assert.deepEqual([ok.ok, ok.code], [true, 0]);
  const bad = await k.check("branch-name", ["feature/whatever"], repo);
  assert.deepEqual([bad.ok, bad.code], [false, 1]);
  assert.ok(bad.fixes.length > 0);
  const wrongKey = await k.check("branch-name", ["kojo/XYZ-1-thing"], repo);
  assert.equal(wrongKey.code, 1);
});

test("kojo-bin: guard denies owner-only actions and verifies the pin", async () => {
  const k = new KojoBin({ bin });
  assert.equal((await k.guard({ tool_input: { command: "git push origin HEAD:main" } })).permission, "deny");
  assert.equal((await k.guard({ tool_input: { command: "git push --force origin kojo/ABC-1-x" } })).permission, "deny");
  assert.equal((await k.guard({ tool_input: { command: "ls -la" } })).permission, "allow");
  const bare = await tmp("kojo-edge-bare-");
  assert.equal((await new KojoBin({ bin, cwd: bare }).guardVerify()).code, 3, "no pin in this repo");
  assert.equal((await new KojoBin({ bin: pinned, cwd: repo }).guardVerify()).code, 0, "the sha kojo init pinned");
  const gone = new KojoBin({ bin: join(here, "no-such-kojo") });
  assert.equal((await gone.guard({ tool_input: { command: "ls" } })).permission, "deny", "no binary is a deny");
  const r = await gone.check("branch-name", ["kojo/ABC-1-x"]);
  assert.deepEqual([r.ok, r.code], [false, -1], "no binary is unknown, never a pass");
});

test("kojo-bin: kojo try --json passes and cleans up", async () => {
  const k = new KojoBin({ bin: pinned });
  const t = await k.try({ repoRoot: repo });
  assert.equal(t.ok, true, JSON.stringify(t.steps, null, 1));
  assert.equal(t.cleanedUp, true);
  assert.equal(t.pushed, false);
  assert.equal(t.merged, false);
  for (const g of ["branch-name", "fresh", "slice-size", "tier0", "pr-body", "scope", "tokens", "ratchet", "guard"]) {
    assert.equal(t.steps.find((s) => s.id === g)?.status, "pass", g);
  }
  const dry = await k.try({ repoRoot: repo, dryRun: true });
  assert.equal(dry.dryRun, true);
  assert.equal(dry.sandboxDir, null);
});

const verdict = (gate: string, sha = SHA, status: "pass" | "fail" = "pass") => ({
  gate,
  sha,
  status,
  exitCode: status === "pass" ? 0 : 1,
  actor: { station: gate, session: "s-" + gate, modelFamily: "fam-" + gate },
  fixes: [],
});
// The Maker's verdict carries its model family: vendor separation cannot be checked without it.
const reviewed = [verdict("maker"), verdict("critic"), verdict("witness")];

test("check-ready: kojo decides ready, not ready and unknown from a normalized snapshot", async () => {
  const k = new KojoBin({ bin });
  const snap = { state: "open", head_sha: SHA, base_branch: "staging", behind_by: 0, mergeable: true, checks: [{ name: "ci", conclusion: "success" }], unresolved_threads: 0, labels: [] };
  const ready = await checkReady(k, snap, { sha: SHA, base: "staging", verdicts: reviewed }, repo);
  assert.equal(ready.code, 0, ready.lines.join("\n"));
  const bareShas = await checkReady(k, snap, { sha: SHA, base: "staging", criticSha: SHA, witnessSha: SHA }, repo);
  assert.equal(bareShas.code, 1, "SHAs without verdicts are not ready");
  const noReview = await checkReady(k, snap, { sha: SHA, base: "staging" }, repo);
  assert.equal(noReview.code, 1);
  assert.ok(noReview.fixes.length >= 2);
  const stale = await checkReady(k, snap, { sha: SHA, base: "staging", verdicts: [verdict("critic", "b".repeat(40)), verdict("witness")] }, repo);
  assert.equal(stale.code, 1, "a verdict on another SHA is not a PASS");
  const conflict = await checkReady(k, { ...snap, mergeable: false }, { sha: SHA, base: "staging", verdicts: reviewed }, repo);
  assert.equal(conflict.code, 1);
  const stopLabel = await checkReady(k, { ...snap, labels: ["kojo:stop"] }, { sha: SHA, base: "staging", verdicts: reviewed }, repo);
  assert.equal(stopLabel.code, 1);
  const unknown = await checkReady(k, { state: "draft" }, { sha: SHA }, repo);
  assert.equal(unknown.code, 3);
  const { labels: _l, ...noLabels } = snap;
  assert.equal((await checkReady(k, noLabels, { sha: SHA, base: "staging", verdicts: reviewed }, repo)).code, 3, "missing labels is unknown");
  const flagged = await checkReady(k, snap, { sha: SHA, base: "staging", verdicts: reviewed, flagged: true }, repo);
  assert.equal(flagged.code, 1, "flagged work needs Sentinel");
  const flagLabel = await checkReady(k, { ...snap, labels: ["flag:security"] }, { sha: SHA, base: "staging", verdicts: reviewed }, repo);
  assert.equal(flagLabel.code, 1, "a flag:* label needs Sentinel");
  const cleared = await checkReady(k, { ...snap, labels: ["flag:security"] }, { sha: SHA, base: "staging", verdicts: [...reviewed, verdict("sentinel")] }, repo);
  assert.equal(cleared.code, 0, cleared.lines.join("\n"));
});

test("full edge flow: signed webhook -> local queue -> worker -> real kojo gates -> runtime command", async () => {
  const k = new KojoBin({ bin: pinned, cwd: repo });
  const cfg = await loadEdgeConfig(repo, k);
  assert.equal(cfg.adapters.queue.kind, "local");
  const queue = createQueue(cfg.adapters.queue, repo) as LocalQueue;
  const secret = testSecret();
  const server = createEdgeServer({
    queue,
    kojo: k,
    adapters: cfg.adapters,
    relay: { secret, dedup: new FileDedup(join(queue.dir, "dedup")), queue },
  });
  await new Promise<void>((r) => server.listen(0, "127.0.0.1", r));
  const base = "http://127.0.0.1:" + String((server.address() as AddressInfo).port);
  after(() => server.close());

  assert.deepEqual(await (await fetch(base + "/health")).json(), { ok: true });
  const st = (await (await fetch(base + "/status")).json()) as Record<string, unknown>;
  assert.equal(st["stopped"], false);
  assert.equal(st["allowAutoMerge"], false);
  assert.match(String(st["kojo"]), /^kojo /);

  const ts = () => String(Math.floor(Date.now() / 1000));
  const sign = (key: string, body: string) => {
    const timestamp = ts();
    return { timestamp, sig: signEvent(key, { slot: "runtime", timestamp, type: "job", body }) };
  };
  const post = (body: string, s?: { timestamp: string; sig: string }) =>
    fetch(base + "/webhook/runtime", {
      method: "POST",
      headers: {
        "content-type": "application/json",
        "x-kojo-event": "job",
        ...(s ? { "x-kojo-signature": s.sig, "x-kojo-timestamp": s.timestamp } : {}),
      },
      body,
    });
  const job = (id: string, branch: string) =>
    JSON.stringify({ id, job: { station: "maker", workItemId: "ABC-7", sha: SHA, freshContext: false }, branch, baseSha: SHA, evidence: [{ kind: "bug-repro", link: "x" }], requestedBy: "desk" });

  const good = job("evt-good", "kojo/ABC-7-edge-e2e");
  assert.equal((await post(good)).status, 401, "unsigned is refused");
  assert.equal((await post(good, sign(testSecret(), good))).status, 401, "wrong secret is refused");
  assert.equal((await post(good, sign(secret, good))).status, 202);
  assert.equal((await post(good, sign(secret, good))).status, 200, "duplicate delivery is dropped");
  const bad = job("evt-bad", "feature/not-kojo");
  assert.equal((await post(bad, sign(secret, bad))).status, 202);

  const out = join(await tmp(), "dispatched.jsonl");
  const runtime = new EndpointRuntime({ kind: "custom", command: "cat >> '" + out + "'; echo >> '" + out + "'; echo '{\"ok\":true,\"result\":\"run-e2e\"}'" });
  const wcfg = { queue, kojo: k, runtime, repoRoot: repo, holder: "e2e", topic: "kojo.runtime.job" };

  const r1 = await runOnce(wcfg);
  assert.equal(r1.kind, "dispatched", JSON.stringify(r1));
  const sent = (await readFile(out, "utf8")).trim().split("\n").map((l) => JSON.parse(l));
  assert.deepEqual(sent[0], { slot: "runtime", op: "dispatch", payload: { station: "maker", workItemId: "ABC-7", sha: SHA, freshContext: false } });

  const r2 = await runOnce(wcfg);
  assert.equal(r2.kind, "gates-failed", "kojo rejects the branch name");
  if (r2.kind === "gates-failed") {
    const v = r2.verdicts.find((x) => x.gate === "branch-name")!;
    assert.equal(v.status, "fail");
    assert.equal(v.exitCode, 1);
    assert.equal(v.sha, SHA);
    assert.ok(v.fixes.length > 0);
  }
  assert.equal((await readFile(out, "utf8")).trim().split("\n").length, 1, "no second dispatch");

  const verdicts = (await readFile(join(queue.dir, "topics", "kojo.verdicts.jsonl"), "utf8")).trim().split("\n").map((l) => JSON.parse(l));
  assert.deepEqual(verdicts.map((v: { gate: string; status: string }) => v.gate + ":" + v.status), ["guard-verify:pass", "branch-name:pass", "guard-verify:pass", "branch-name:fail"]);

  await writeFile(join(queue.dir, "STOP"), "");
  const again = job("evt-3", "kojo/ABC-8-after-stop");
  assert.equal((await post(again, sign(secret, again))).status, 202);
  assert.equal((await runOnce(wcfg)).kind, "stopped");
  assert.equal(((await (await fetch(base + "/status")).json()) as Record<string, unknown>)["stopped"], true);
});

test("CLI: worker --once with the default manual runtime, and check-ready", async () => {
  const r = await kojoRepo(bin);
  const q = new LocalQueue(join(r, ".kojo", "queue"));
  await q.publish("kojo.jobs", { job: { station: "maker", workItemId: "ABC-9", freshContext: true }, branch: "kojo/ABC-9-cli", baseSha: SHA, evidence: [{ kind: "bug-repro", link: "x" }], requestedBy: "desk" });
  const env = { ...process.env, KOJO_BIN: pinned };
  const idx = join(here, "..", "src", "index.ts");
  const w = await run(process.execPath, [idx, "worker", "--once", "--repo-root", r], { env });
  const res = JSON.parse(w.stdout) as { kind: string; runId: string };
  assert.equal(res.kind, "dispatched");
  assert.match(res.runId, /^manual-ABC-9-/);
  assert.match(await readFile(join(r, ".kojo", "queue", "topics", "kojo.manual.jsonl"), "utf8"), /ABC-9/);

  const snapFile = join(await tmp(), "snap.json");
  await writeFile(snapFile, JSON.stringify({ state: "open", headSha: SHA, baseBranch: "staging", behindBy: 0, mergeable: "clean", checks: [{ name: "ci", state: "pass" }], unresolvedThreads: 0, labels: [] }));
  const vFile = join(await tmp(), "verdicts.json");
  await writeFile(vFile, JSON.stringify({ verdicts: reviewed }));
  const ok = await run(process.execPath, [idx, "check-ready", "--repo-root", r, "--snapshot", snapFile, "--sha", SHA, "--verdicts", vFile], { env });
  assert.equal((JSON.parse(ok.stdout) as { code: number }).code, 0);
  await assert.rejects(
    run(process.execPath, [idx, "check-ready", "--repo-root", r, "--snapshot", snapFile, "--sha", SHA, "--critic-sha", SHA, "--witness-sha", SHA], { env }),
    (e: { code?: number }) => e.code === 1,
  );
  await assert.rejects(
    run(process.execPath, [idx, "check-ready", "--repo-root", r, "--snapshot", snapFile, "--sha", SHA], { env }),
    (e: { code?: number }) => e.code === 1,
  );
  await assert.rejects(run(process.execPath, [idx, "serve", "--repo-root", await tmp()], { env }), (e: { code?: number; stderr?: string }) => e.code === 1 && /kojo config failed/.test(e.stderr ?? ""));
});
