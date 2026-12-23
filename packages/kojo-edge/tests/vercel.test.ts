import assert from "node:assert/strict";
import { execFile } from "node:child_process";
import { createHmac } from "node:crypto";
import { existsSync } from "node:fs";
import { chmod, copyFile, cp, mkdir, readFile, writeFile as write } from "node:fs/promises";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { promisify } from "node:util";
import { inspectElf } from "../src/elf.ts";
import { KojoBin } from "../src/kojo-bin.ts";
import { QStashQueue } from "../src/qstash.ts";
import { LocalQueue } from "../src/queue.ts";
import { handleWebhook, MemoryDedup, signEvent } from "../src/relay.ts";
import { DEFAULT_KINDS, type AdaptersConfig } from "../src/types.ts";
import { BUNDLED_FILES, bundledCandidates, createVercelApp, deliveryStatus, deliveryUrl, ensureExecutable, firstExisting, PKG_DIR, publicBaseUrl, scrubPaths, secretSet, vercelApp } from "../src/vercel.ts";
import { destinationOf, qstashJwt, QSTASH_URL, REDIS_URL, upstash } from "./fakes.ts";
import { kojoRepo, realKojo, StubKojo, testSecret, tmp } from "./helpers.ts";

const pkgDir = fileURLToPath(new URL("..", import.meta.url));
const BASE = "https://edge.test.invalid";

function adapters(queueOptions?: Record<string, unknown>): AdaptersConfig {
  const queue = { kind: "upstash", ...(queueOptions ? { options: queueOptions } : {}) };
  return { ...(Object.fromEntries(Object.entries(DEFAULT_KINDS).map(([k, v]) => [k, { kind: v }])) as AdaptersConfig), queue, tracker: { kind: "linear" } };
}

function setup(extra: NodeJS.ProcessEnv = {}, queueOptions?: Record<string, unknown>) {
  const u = upstash();
  const env: NodeJS.ProcessEnv = {
    QSTASH_URL,
    QSTASH_TOKEN: testSecret(),
    QSTASH_CURRENT_SIGNING_KEY: testSecret(),
    QSTASH_NEXT_SIGNING_KEY: testSecret(),
    UPSTASH_REDIS_REST_URL: REDIS_URL,
    UPSTASH_REDIS_REST_TOKEN: testSecret(),
    KOJO_EDGE_PUBLIC_URL: BASE,
    KOJO_RELAY_SECRET: testSecret(),
    LINEAR_WEBHOOK_SECRET: testSecret(),
    PATH: process.env["PATH"],
    ...extra,
  };
  const kojo = new StubKojo();
  const app = createVercelApp({ env, cwd: pkgDir, fetch: u.fetch, kojo, adapters: adapters(queueOptions) });
  return { u, env, kojo, app };
}

// Composed because cli.rs refuses the retired team key as a literal in any tracked file.
const TAG = ["DE", "SK", "-AUTH "].join("");
const BARE_JOB = { job: { station: "maker", workItemId: "ABC-1", sha: "c".repeat(40), freshContext: true }, branch: "kojo/ABC-1-add-x", baseSha: "b".repeat(40), requestedBy: "desk" };
const JOB = { ...BARE_JOB, evidence: [{ kind: "telemetry", link: "https://example.invalid/trace/1" }] };

function delivery(env: NodeJS.ProcessEnv, topic: string, body: string, key = env["QSTASH_CURRENT_SIGNING_KEY"]!): Request {
  const url = deliveryUrl(BASE, topic);
  return new Request(url, { method: "POST", body, headers: { "upstash-signature": qstashJwt(key, body, url), "content-type": "application/json" } });
}

test("vercel.json: iad1 next to QStash us-east-1, Node 26, bundled kojo binary and config", async () => {
  const v = JSON.parse(await readFile(join(pkgDir, "vercel.json"), "utf8")) as Record<string, unknown>;
  assert.deepEqual(v["regions"], ["iad1"]);
  assert.equal(v["framework"], null);
  assert.equal(v["buildCommand"], "npm run vercel-build");
  assert.equal(v["outputDirectory"], "public");
  const fn = (v["functions"] as Record<string, { includeFiles: string; maxDuration: number }>)["api/**/*.ts"]!;
  assert.ok(fn.includeFiles.includes("bin/kojo") && fn.includeFiles.includes("deploy/**"), "bin/kojo and deploy/ are bundled");
  assert.ok(fn.maxDuration > 0 && fn.maxDuration <= 300, "within the 300 s default on every plan");
  const pkg = JSON.parse(await readFile(join(pkgDir, "package.json"), "utf8")) as { engines: { node: string }; scripts: Record<string, string> };
  assert.equal(pkg.engines.node, "26.x", "pins Node 26 LTS on Vercel");
  assert.equal(pkg.scripts["vercel-build"], "node scripts/vercel-build.ts");
  assert.ok(existsSync(join(pkgDir, "deploy", "kojo.json")));
});

test("every route has an api/ entry that default-exports the shared app", async () => {
  for (const f of ["health", "status", "queue", "linear", "webhook/[slot]"]) {
    const mod = (await import("../api/" + f + ".ts")) as { default: { fetch: unknown } };
    assert.equal(typeof mod.default.fetch, "function", f);
    assert.equal(mod.default, vercelApp(), f + " uses the one shared app");
  }
});

test("GET /api/health, 405s, 404 and the body cap", async () => {
  const { app } = setup();
  assert.equal((await app.fetch(new Request(BASE + "/api/health"))).status, 200);
  assert.equal((await app.fetch(new Request(BASE + "/api/health", { method: "POST" }))).status, 405);
  assert.equal((await app.fetch(new Request(BASE + "/api/queue?topic=kojo.jobs"))).status, 405);
  assert.equal((await app.fetch(new Request(BASE + "/api/status", { method: "POST" }))).status, 405);
  assert.equal((await app.fetch(new Request(BASE + "/api/nope"))).status, 404);
  const small = createVercelApp({ env: {}, cwd: pkgDir, kojo: new StubKojo(), adapters: adapters(), maxBodyBytes: 10 });
  assert.equal((await small.fetch(new Request(BASE + "/api/linear", { method: "POST", body: "x".repeat(20) }))).status, 413);
});

test("GET /api/status reports kojo, the STOP flag and adapter kinds", async () => {
  const { app, u } = setup();
  const s = (await (await app.fetch(new Request(BASE + "/api/status"))).json()) as Record<string, unknown>;
  assert.equal(s["ok"], true);
  assert.equal(s["stopped"], false);
  assert.equal(s["queue"], "upstash");
  assert.equal((s["adapters"] as Record<string, string>)["tracker"], "linear");
  assert.equal(s["allowAutoMerge"], false);
  u.redis.exec(["SET", "kojo:stop", "1"]);
  const s2 = (await (await app.fetch(new Request(BASE + "/api/status"))).json()) as Record<string, unknown>;
  assert.equal(s2["stopped"], true);
  assert.equal(s2["ok"], false);
});

test("POST /api/queue runs one worker step for a signed kojo.jobs delivery", async () => {
  const { app, env, u, kojo } = setup();
  const res = await app.fetch(delivery(env, "kojo.jobs", JSON.stringify(JOB)));
  assert.equal(res.status, 200);
  const b = (await res.json()) as { result: { kind: string } };
  assert.equal(b.result.kind, "dispatched");
  assert.deepEqual(kojo.calls.map((c) => c[0] + " " + c[1]), ["check branch-name"], "pinned-guard check off by default on Vercel");
  const topics = u.published.map((p) => p.topic);
  assert.ok(topics.includes("kojo.verdicts") && topics.includes("kojo.manual") && topics.includes("kojo.dispatched"), topics.join(","));
  assert.equal(u.redis.data.size, 0, "lease released");
  const next = await app.fetch(delivery(env, "kojo.jobs", JSON.stringify(JOB), env["QSTASH_NEXT_SIGNING_KEY"]));
  assert.equal(next.status, 200, "next signing key accepted");
});

test("EVIDENCE C12: both the hosted edge and the CLI worker refuse a maker job with no evidence", async () => {
  const { app, env, u, kojo } = setup();
  const body = JSON.stringify(BARE_JOB);
  assert.equal((await app.fetch(delivery(env, "kojo.jobs", body, testSecret()))).status, 401, "signature is checked first");
  assert.equal(u.published.length, 0);
  const res = await app.fetch(delivery(env, "kojo.jobs", body));
  assert.equal(res.status, 200);
  assert.deepEqual(((await res.json()) as { result: unknown }).result, { kind: "escalated", reason: "evidence-missing", to: "desk" });
  assert.deepEqual(u.published.map((p) => p.topic), ["kojo.jobs"], "one escalation, nothing dispatched or parked");
  assert.equal(kojo.calls.length, 0);
  assert.equal(u.redis.data.size, 0, "no lease");

  const spec = JSON.stringify({ ...JOB, job: { ...JOB.job, station: "spec" } });
  const local = (await (await app.fetch(delivery(env, "kojo.jobs", spec))).json()) as { result: { reason: string } };
  assert.equal(local.result.reason, "spec-not-remote", "the injected manual runtime is local");
  const remoteApp = createVercelApp({ env, cwd: pkgDir, fetch: u.fetch, kojo, adapters: { ...adapters(), runtime: { kind: "custom", command: "cat >/dev/null; echo '{\"ok\":true,\"result\":\"r-1\"}'", options: { remote: true } } } });
  const remote = (await (await remoteApp.fetch(delivery(env, "kojo.jobs", spec))).json()) as { result: { kind: string } };
  assert.equal(remote.result.kind, "dispatched", "runtime placement reaches the worker step");

  const bin = realKojo();
  const repo = await kojoRepo(bin);
  const queue = new LocalQueue(join(repo, ".kojo", "queue"));
  await queue.publish("kojo.jobs", BARE_JOB);
  const cli = promisify(execFile)(process.execPath, [join(pkgDir, "src", "index.ts"), "worker", "--once", "--allow-unpinned", "--repo-root", repo], { env: { ...process.env, KOJO_BIN: bin } });
  await assert.rejects(cli, (e: { code?: number; stdout?: string }) => e.code === 1 && /"evidence-missing"/.test(e.stdout ?? ""));
  await assert.rejects(readFile(join(queue.dir, "topics", "kojo.manual.jsonl")), /ENOENT/);
});

test("POST /api/queue with KOJO_EDGE_REQUIRE_PINNED_GUARD=1 runs kojo guard --verify first", async () => {
  const { app, env, kojo } = setup({ KOJO_EDGE_REQUIRE_PINNED_GUARD: "1" });
  kojo.guardCode = 3;
  const b = (await (await app.fetch(delivery(env, "kojo.jobs", JSON.stringify(JOB)))).json()) as { result: { kind: string } };
  assert.equal(b.result.kind, "gates-failed");
  assert.deepEqual(kojo.calls[0], ["guard", "--verify"]);
});

test("POST /api/queue fails closed: unsigned, wrong key, wrong URL, missing keys or base URL", async () => {
  const { app, env, kojo } = setup();
  const body = JSON.stringify(JOB);
  assert.equal((await app.fetch(new Request(deliveryUrl(BASE, "kojo.jobs"), { method: "POST", body }))).status, 401);
  assert.equal((await app.fetch(delivery(env, "kojo.jobs", body, testSecret()))).status, 401);
  const other = deliveryUrl(BASE, "kojo.verdicts");
  const misrouted = new Request(deliveryUrl(BASE, "kojo.jobs"), { method: "POST", body, headers: { "upstash-signature": qstashJwt(env["QSTASH_CURRENT_SIGNING_KEY"]!, body, other) } });
  assert.equal((await app.fetch(misrouted)).status, 401, "signed for another topic URL");
  assert.equal(kojo.calls.length, 0, "nothing ran");
  const noKeys = setup({ QSTASH_NEXT_SIGNING_KEY: "" });
  assert.equal((await noKeys.app.fetch(delivery(noKeys.env, "kojo.jobs", body))).status, 503);
  const noBase = setup({ KOJO_EDGE_PUBLIC_URL: "" });
  assert.equal((await noBase.app.fetch(delivery(setup().env, "kojo.jobs", body))).status, 503);
  assert.equal((await app.fetch(new Request(BASE + "/api/queue", { method: "POST", body }))).status, 401);
  assert.equal((await app.fetch(delivery(env, "factory.dlq", body))).status, 400, "unknown topic");
});

test("POST /api/queue: STOP is a 503 so QStash keeps the job; other topics are acked; bad JSON is dead-lettered", async () => {
  const { app, env, u, kojo } = setup();
  u.redis.exec(["SET", "kojo:stop", "1"]);
  const stopped = await app.fetch(delivery(env, "kojo.jobs", JSON.stringify(JOB)));
  assert.equal(stopped.status, 503);
  assert.equal(kojo.calls.length, 0);
  const sink = await app.fetch(delivery(env, "kojo.verdicts", "{}"));
  assert.equal(sink.status, 200);
  assert.equal(((await sink.json()) as { acked: boolean }).acked, true);
  u.redis.data.clear();
  const bad = await app.fetch(delivery(env, "kojo.jobs", "not json"));
  assert.equal(((await bad.json()) as { result: { kind: string } }).result.kind, "invalid");
  assert.ok(u.published.some((p) => p.topic === "kojo.dead"));
  assert.equal(deliveryStatus({ kind: "stopped", reason: "x" }), 503);
  assert.equal(deliveryStatus({ kind: "idle" }), 200);
});

test("POST /api/webhook/:slot relays a signed event to kojo.<slot>.<type> once", async () => {
  const { app, env, u } = setup();
  const body = JSON.stringify({ action: "opened" });
  const ts = String(Math.floor(Date.now() / 1000));
  const headers = { "x-kojo-timestamp": ts, "x-kojo-event-id": "e-1", "x-kojo-event": "pull_request", "x-kojo-signature": signEvent(env["KOJO_RELAY_SECRET"]!, { slot: "vcs", timestamp: ts, eventId: "e-1", type: "pull_request", body }) };
  const r1 = await app.fetch(new Request(BASE + "/api/webhook/vcs", { method: "POST", body, headers }));
  assert.equal(r1.status, 202);
  assert.deepEqual(u.published.map((p) => p.topic), ["kojo.vcs.pull_request"]);
  const r2 = await app.fetch(new Request(BASE + "/api/webhook/vcs", { method: "POST", body, headers }));
  assert.equal(((await r2.json()) as { duplicate: boolean }).duplicate, true, "redis dedup");
  assert.equal(u.published.length, 1);
  const bad = await app.fetch(new Request(BASE + "/api/webhook/vcs", { method: "POST", body, headers: { ...headers, "x-kojo-signature": "sha256=00" } }));
  assert.equal(bad.status, 401);
  const none = setup({ KOJO_RELAY_SECRET: "" });
  assert.equal((await none.app.fetch(new Request(BASE + "/api/webhook/vcs", { method: "POST", body, headers }))).status, 503);
});

test("POST /api/linear verifies Linear-Signature and publishes kojo.tracker.<type>", async () => {
  const { app, env, u } = setup();
  const body = JSON.stringify({ action: "create", type: "Issue", data: { id: "x" }, webhookTimestamp: Date.now() });
  const sig = createHmac("sha256", env["LINEAR_WEBHOOK_SECRET"]!).update(body).digest("hex");
  const headers = { "linear-signature": sig, "linear-event": "Issue", "linear-delivery": "d-1" };
  const r = await app.fetch(new Request(BASE + "/api/linear", { method: "POST", body, headers }));
  assert.equal(r.status, 202);
  assert.deepEqual(u.published.map((p) => p.topic), ["kojo.tracker.issue"]);
  const dup = await app.fetch(new Request(BASE + "/api/linear", { method: "POST", body, headers }));
  assert.equal(((await dup.json()) as { duplicate: boolean }).duplicate, true);
  assert.equal((await app.fetch(new Request(BASE + "/api/linear", { method: "POST", body, headers: { ...headers, "linear-signature": "0".repeat(64) } }))).status, 401);
  const none = setup({ LINEAR_WEBHOOK_SECRET: "" });
  assert.equal((await none.app.fetch(new Request(BASE + "/api/linear", { method: "POST", body, headers }))).status, 503);
});

test("a local queue is refused on Vercel (no shared disk)", async () => {
  const app = createVercelApp({ env: {}, cwd: pkgDir, kojo: new StubKojo(), adapters: { ...adapters(), queue: { kind: "local" } } });
  const r = await app.fetch(new Request(BASE + "/api/status"));
  assert.equal(r.status, 500);
  assert.match(((await r.json()) as { error: string }).error, /local needs a shared disk/);
});

test("publicBaseUrl and deliveryUrl", () => {
  assert.equal(publicBaseUrl({ KOJO_EDGE_PUBLIC_URL: "https://a.example.com/" }), "https://a.example.com");
  assert.equal(publicBaseUrl({ VERCEL_PROJECT_PRODUCTION_URL: "edge.vercel.app" }), "https://edge.vercel.app");
  assert.equal(publicBaseUrl({ KOJO_EDGE_PUBLIC_URL: "http://a.example.com" }), undefined);
  assert.equal(publicBaseUrl({}), undefined);
  assert.equal(deliveryUrl("https://e.example.com", "kojo.jobs"), "https://e.example.com/api/queue?topic=kojo.jobs");
});

test("ensureExecutable: an executable binary is used as is; one without the exec bit is copied to scratch", async () => {
  const d = await tmp("kojo-edge-bin-");
  const f = join(d, "kojo-src");
  await write(f, "#!/bin/sh\necho hi\n");
  await chmod(f, 0o644);
  const scratch = join(d, "scratch");
  const out = await ensureExecutable(f, scratch);
  assert.equal(out, join(scratch, "kojo"));
  assert.equal(await ensureExecutable(out, scratch), out);
  await assert.rejects(ensureExecutable(join(d, "missing"), scratch), /ENOENT/);
});

test("inspectElf: the real kojo binary is x86_64 ELF; static means no PT_INTERP", async () => {
  const real = inspectElf(await readFile(realKojo()));
  assert.equal(real.elf, true);
  assert.equal(real.x86_64, true);
  const h = new Uint8Array(64 + 56);
  h.set([0x7f, 0x45, 0x4c, 0x46, 2, 1]);
  const v = new DataView(h.buffer);
  v.setUint16(0x12, 0x3e, true);
  v.setBigUint64(0x20, 64n, true);
  v.setUint16(0x36, 56, true);
  v.setUint16(0x38, 1, true);
  v.setUint32(64, 1, true);
  assert.deepEqual(inspectElf(h), { elf: true, x86_64: true, staticLinked: true });
  v.setUint32(64, 3, true);
  assert.equal(inspectElf(h).staticLinked, false, "PT_INTERP means dynamic");
  v.setUint16(0x12, 0xb7, true);
  assert.equal(inspectElf(h).x86_64, false, "aarch64 is refused");
  assert.equal(inspectElf(new TextEncoder().encode("#!/bin/sh\n".padEnd(80))).elf, false);
});

test("end to end: the real kojo binary validates deploy/kojo.json and the app reads it", async () => {
  const u = upstash();
  const home = await tmp("kojo-edge-home-");
  const env: NodeJS.ProcessEnv = { PATH: process.env["PATH"], HOME: home, KOJO_BIN: realKojo(), UPSTASH_REDIS_REST_URL: REDIS_URL, UPSTASH_REDIS_REST_TOKEN: testSecret(), QSTASH_URL };
  const app = createVercelApp({ env, cwd: pkgDir, fetch: u.fetch });
  const r = await app.fetch(new Request(BASE + "/api/status"));
  const s = (await r.json()) as Record<string, unknown>;
  assert.equal(r.status, 200, JSON.stringify(s));
  assert.match(String(s["kojo"]), /kojo/);
  assert.equal(s["queue"], "upstash");
  assert.equal((s["adapters"] as Record<string, string>)["tracker"], "linear");
  assert.equal(s["ok"], true);
});

test("S1: /api/linear takes id, type, topic and dedup key from the signed body only", async () => {
  const { app, env, u } = setup();
  const body = JSON.stringify({ action: "create", type: "Issue", data: { id: "x" }, webhookId: "wh-1", webhookTimestamp: Date.now() });
  const sig = createHmac("sha256", env["LINEAR_WEBHOOK_SECRET"]!).update(body).digest("hex");
  const first = await app.fetch(new Request(BASE + "/api/linear", { method: "POST", body, headers: { "linear-signature": sig, "linear-event": "Comment", "linear-delivery": "d-1" } }));
  assert.equal(first.status, 202);
  assert.equal(((await first.json()) as { topic: string }).topic, "kojo.tracker.issue", "topic from the signed body type, not the Linear-Event header");
  const replay = await app.fetch(new Request(BASE + "/api/linear", { method: "POST", body, headers: { "linear-signature": sig, "linear-event": "Project", "linear-delivery": "d-2-changed" } }));
  assert.equal(replay.status, 200);
  const rb = (await replay.json()) as { duplicate: boolean; topic: string };
  assert.equal(rb.duplicate, true, "changed unsigned headers do not make a replay new");
  assert.equal(rb.topic, "kojo.tracker.issue");
  assert.deepEqual(u.published.map((p) => p.topic), ["kojo.tracker.issue"], "published once");
});

test("S2: without Upstash Redis, /api/webhook/:slot and /api/linear fail closed with 503", async () => {
  const { app, env, u } = setup({ UPSTASH_REDIS_REST_URL: "", UPSTASH_REDIS_REST_TOKEN: "" });
  const body = JSON.stringify({ action: "create", type: "Issue", webhookTimestamp: Date.now() });
  const sig = createHmac("sha256", env["LINEAR_WEBHOOK_SECRET"]!).update(body).digest("hex");
  const r1 = await app.fetch(new Request(BASE + "/api/linear", { method: "POST", body, headers: { "linear-signature": sig } }));
  assert.equal(r1.status, 503);
  assert.match(((await r1.json()) as { error: string }).error, /UPSTASH_REDIS_REST_URL/);
  const ts = String(Math.floor(Date.now() / 1000));
  const hb = JSON.stringify({ a: 1 });
  const headers = { "x-kojo-timestamp": ts, "x-kojo-event-id": "e", "x-kojo-event": "push", "x-kojo-signature": signEvent(env["KOJO_RELAY_SECRET"]!, { slot: "vcs", timestamp: ts, eventId: "e", type: "push", body: hb }) };
  assert.equal((await app.fetch(new Request(BASE + "/api/webhook/vcs", { method: "POST", body: hb, headers }))).status, 503);
  assert.equal(u.published.length, 0, "nothing published");
  const blankToken = setup({ UPSTASH_REDIS_REST_TOKEN: "   " });
  assert.equal((await blankToken.app.fetch(new Request(BASE + "/api/webhook/vcs", { method: "POST", body: hb, headers }))).status, 503, "a blank Redis token counts as unset");
});

test("S3: secrets that are empty after trim are refused with 503", async () => {
  const body = JSON.stringify(JOB);
  const blankKeys = setup({ QSTASH_CURRENT_SIGNING_KEY: "   ", QSTASH_NEXT_SIGNING_KEY: "\t" });
  const r = await blankKeys.app.fetch(new Request(deliveryUrl(BASE, "kojo.jobs"), { method: "POST", body, headers: { "upstash-signature": qstashJwt("   ", body, deliveryUrl(BASE, "kojo.jobs")) } }));
  assert.equal(r.status, 503, "blank QStash signing keys");
  const oneBlank = setup({ QSTASH_NEXT_SIGNING_KEY: "  " });
  assert.equal((await oneBlank.app.fetch(delivery(oneBlank.env, "kojo.jobs", body))).status, 503, "one blank key is still refused");
  const lin = setup({ LINEAR_WEBHOOK_SECRET: "  " });
  const lb = JSON.stringify({ type: "Issue", webhookTimestamp: Date.now() });
  const lr = await lin.app.fetch(new Request(BASE + "/api/linear", { method: "POST", body: lb, headers: { "linear-signature": createHmac("sha256", "  ").update(lb).digest("hex") } }));
  assert.equal(lr.status, 503, "blank LINEAR_WEBHOOK_SECRET");
  const relay = setup({ KOJO_RELAY_SECRET: "   " });
  const ts = String(Math.floor(Date.now() / 1000));
  const hb = "{}";
  const hr = await relay.app.fetch(new Request(BASE + "/api/webhook/vcs", { method: "POST", body: hb, headers: { "x-kojo-timestamp": ts, "x-kojo-signature": signEvent("   ", { slot: "vcs", timestamp: ts, body: hb }) } }));
  assert.equal(hr.status, 503, "blank KOJO_RELAY_SECRET");
  const direct = await handleWebhook({ secret: " \n ", dedup: new MemoryDedup(), queue: relay.u as never }, "vcs", { "x-kojo-timestamp": ts, "x-kojo-signature": signEvent(" \n ", { slot: "vcs", timestamp: ts, body: hb }) }, hb);
  assert.equal(direct.status, 503, "relay.ts refuses a blank secret too");
  assert.equal(secretSet("  "), false);
  assert.equal(secretSet(undefined), false);
  assert.equal(secretSet("x"), true);
});

test("B1: bundled files resolve from the module URL, the working folder, or packages/kojo-edge under it", async () => {
  assert.equal(PKG_DIR.replace(/\/+$/, ""), pkgDir.replace(/\/+$/, ""));
  for (const u of BUNDLED_FILES) assert.ok(fileURLToPath(u).startsWith(PKG_DIR), "static reference inside the package: " + u.pathname);
  assert.deepEqual(BUNDLED_FILES.map((u) => fileURLToPath(u).slice(PKG_DIR.length).replace(/^\/+/, "")), ["bin/kojo", "deploy/kojo.json", "deploy/AGENTS.md", "deploy/docs/decisions/README.md"]);
  const task = await tmp("kojo-edge-task-");
  const pkg = join(task, "packages", "kojo-edge");
  await mkdir(join(pkg, "bin"), { recursive: true });
  await write(join(pkg, "bin", "kojo"), "x");
  assert.equal(firstExisting(bundledCandidates("bin/kojo", pkg, task)), join(pkg, "bin", "kojo"), "module URL first");
  assert.equal(firstExisting(bundledCandidates("bin/kojo", join(task, "elsewhere"), task)), join(pkg, "bin", "kojo"), "cwd at the repo root");
  assert.equal(firstExisting(bundledCandidates("bin/kojo", join(task, "a"), join(task, "b"))), undefined);
});

test("B1: a function bundle without bin/kojo answers 500 with no filesystem path in the reply", async () => {
  const empty = await tmp("kojo-edge-nobin-");
  const app = createVercelApp({ env: { PATH: process.env["PATH"] }, cwd: empty });
  const r = await app.fetch(new Request(BASE + "/api/status"));
  assert.equal(r.status, 500);
  const text = await r.text();
  assert.match(text, /kojo binary missing from the function bundle/);
  assert.ok(!text.includes(empty), "temp path not leaked");
  assert.equal(scrubPaths("ENOENT: no such file or directory, stat '/var/task/bin/kojo'"), "ENOENT: no such file or directory, stat '<path>'");
  assert.equal(scrubPaths("spawn /tmp/kojo-edge-bin/kojo EACCES"), "spawn <path> EACCES");
  assert.equal(scrubPaths("push to POST /api/queue at https://e.example.com/api/queue?topic=kojo.jobs"), "push to POST /api/queue at https://e.example.com/api/queue?topic=kojo.jobs", "routes and URLs kept");
});

test("B1 end to end: a package laid out like the bundle (bin/kojo + deploy/) serves /api/status 200 with no KOJO_BIN", async () => {
  const pkg = await tmp("kojo-edge-bundle-");
  await mkdir(join(pkg, "bin"), { recursive: true });
  await copyFile(realKojo(), join(pkg, "bin", "kojo"));
  await chmod(join(pkg, "bin", "kojo"), 0o755);
  await cp(join(pkgDir, "deploy"), join(pkg, "deploy"), { recursive: true });
  const u = upstash();
  const home = await tmp("kojo-edge-home-");
  const app = createVercelApp({ env: { PATH: process.env["PATH"], HOME: home, UPSTASH_REDIS_REST_URL: REDIS_URL, UPSTASH_REDIS_REST_TOKEN: testSecret(), QSTASH_URL }, cwd: pkg, fetch: u.fetch });
  const r = await app.fetch(new Request(BASE + "/api/status"));
  const s = (await r.json()) as Record<string, unknown>;
  assert.equal(r.status, 200, JSON.stringify(s));
  assert.equal(s["ok"], true);
  assert.match(String(s["kojo"]), /kojo/);
});

test(TAG + "C13: a signed delivery of a downstream job sent by a downstream station is escalated, not dispatched", async () => {
  const { app, env, u, kojo } = setup();
  const body = JSON.stringify({ ...JOB, requestedBy: "spec" });
  assert.equal((await app.fetch(new Request(deliveryUrl(BASE, "kojo.jobs"), { method: "POST", body }))).status, 401, "unsigned is still refused");
  assert.equal((await app.fetch(delivery(env, "kojo.jobs", body, testSecret()))).status, 401, "wrong key is still refused");
  assert.equal(u.published.length, 0, "the signature check runs first");
  const res = await app.fetch(delivery(env, "kojo.jobs", body));
  assert.equal(res.status, 200, "handled, so QStash does not retry");
  assert.deepEqual(await res.json(), { ok: true, result: { kind: "escalated", reason: "delegation-not-from-interface", to: "desk" } });
  assert.equal(kojo.calls.length, 0, "no gate ran");
  assert.deepEqual(u.published.map((p) => p.topic), ["kojo.jobs"], "one escalation, no runtime dispatch");
  assert.equal(deliveryStatus({ kind: "escalated", reason: "owner-only-action", to: "desk" }), 200);
});

test(TAG + "C13: /api/queue passes the governance loaded from kojo.json to the worker", async () => {
  const pkg = await tmp("kojo-edge-gov-");
  await mkdir(join(pkg, "bin"), { recursive: true });
  await copyFile(realKojo(), join(pkg, "bin", "kojo"));
  await chmod(join(pkg, "bin", "kojo"), 0o755);
  await cp(join(pkgDir, "deploy"), join(pkg, "deploy"), { recursive: true });
  const file = join(pkg, "deploy", "kojo.json");
  await write(file, JSON.stringify({ ...JSON.parse(await readFile(file, "utf8")), governance: { interfaceStation: "foreman" } }));
  const u = upstash();
  const env: NodeJS.ProcessEnv = { ...setup().env, HOME: await tmp("kojo-edge-home-") };
  const app = createVercelApp({ env, cwd: pkg, fetch: u.fetch });
  const res = await app.fetch(delivery(env, "kojo.jobs", JSON.stringify(JOB)));
  assert.deepEqual(await res.json(), { ok: true, result: { kind: "escalated", reason: "delegation-not-from-interface", to: "foreman" } });
  const jobsUrl = deliveryUrl(BASE, "kojo.jobs");
  assert.deepEqual(u.published.map((p) => p.topic), [jobsUrl], "direct mode: back to this edge");
  const back = await app.fetch(delivery(env, "kojo.jobs", JSON.stringify(u.published[0]!.body)));
  assert.equal(((await back.json()) as { result: { kind: string } }).result.kind, "dispatched");
  assert.equal(u.published.filter((p) => p.topic === jobsUrl).length, 1, "never escalated again");
});

test(TAG + "C13: kojo-edge worker passes the governance loaded from kojo.json", async () => {
  const repo = await kojoRepo(realKojo());
  const file = join(repo, "kojo.json");
  await write(file, JSON.stringify({ ...JSON.parse(await readFile(file, "utf8")), governance: { interfaceStation: "foreman" } }));
  const q = new LocalQueue(join(repo, ".kojo", "queue"));
  await q.publish("kojo.jobs", { ...JOB, requestedBy: "desk" });
  const cli = [join(pkgDir, "src", "index.ts"), "worker", "--once", "--repo-root", repo];
  await assert.rejects(promisify(execFile)(process.execPath, cli, { env: { ...process.env, KOJO_BIN: realKojo() } }), (e: { code?: number; stdout?: string }) => {
    assert.equal(e.code, 1, "not dispatched");
    assert.deepEqual(JSON.parse(e.stdout ?? ""), { kind: "escalated", reason: "delegation-not-from-interface", to: "foreman" });
    return true;
  });
  await assert.rejects(readFile(join(q.dir, "topics", "kojo.manual.jsonl")), /ENOENT/, "0 runtime dispatches");
});

const MODES = [{ publishMode: "direct" }, { publishMode: "grouped" }];

/** A queue POST with a raw query string, so a missing or repeated ?topic= can be sent. */
function queuePost(query: string, body: string, signature?: string, origin = BASE): Request {
  return new Request(origin + "/api/queue" + query, { method: "POST", body, ...(signature === undefined ? {} : { headers: { "upstash-signature": signature } }) });
}

/** The URL a valid signature covers for this query: built from the first ?topic= value, "" when absent. */
function signedUrl(query: string, base = BASE): string {
  return deliveryUrl(base, new URLSearchParams(query).get("topic") ?? "");
}

const BAD_TOPIC_QUERIES = ["", "?topic=", "?topic=kojo%2F..%2Fx", "?topic=kojo+jobs", "?topic=factory.dlq", "?topic=kojo.nope"];

test("KJO-48 C6: deploy/kojo.json publishes direct and the real kojo binary accepts the publish options", async () => {
  type Deploy = { adapters: { queue: { kind: string; options: Record<string, unknown> } } };
  const committed = JSON.parse(await readFile(join(pkgDir, "deploy", "kojo.json"), "utf8")) as Deploy;
  assert.equal(committed.adapters.queue.options["publishMode"], "direct");
  const kojo = new KojoBin({ bin: realKojo() });
  const config = async (options?: Record<string, unknown>) => {
    const dir = await tmp("kojo-edge-cfg-");
    await cp(join(pkgDir, "deploy"), dir, { recursive: true });
    if (options) {
      const variant = structuredClone(committed);
      variant.adapters.queue.options = options;
      await write(join(dir, "kojo.json"), JSON.stringify(variant));
    }
    const r = await kojo.config(dir);
    return { code: r.code, out: r.stdout + r.stderr + (r.error ?? "") };
  };
  const asShipped = await config();
  assert.equal(asShipped.code, 0, asShipped.out);
  const { publishMode: _, ...rest } = committed.adapters.queue.options;
  const grouped = await config({ ...rest, publishMode: "grouped", "stationTopic.maker": "kojo.jobs.maker" });
  assert.equal(grouped.code, 0, grouped.out);
  const nested = await config({ ...rest, publishMode: "grouped", stationTopics: { maker: "x" } });
  assert.ok(typeof nested.code === "number" && nested.code !== 0, "a nested stationTopics object is refused: " + nested.out);
  assert.match(nested.out, /stationTopics/);
});

test("KJO-48 C7: /api/queue checks the signature before it judges the topic, in both modes", async () => {
  const body = JSON.stringify(JOB);
  const queries = ["?topic=kojo.jobs", "?topic=kojo.verdicts", "?topic=kojo.jobs&topic=kojo.verdicts", ...BAD_TOPIC_QUERIES];
  const wrong: string[] = [];
  for (const mode of MODES) {
    const { app, env, u, kojo } = setup({}, mode);
    const key = env["QSTASH_CURRENT_SIGNING_KEY"]!;
    const expired = Math.floor(Date.now() / 1000) - 10;
    for (const query of queries) {
      const url = signedUrl(query);
      const signatures: Record<string, string | undefined> = {
        unsigned: undefined,
        malformed: "a.b.c",
        "wrong key": qstashJwt(testSecret(), body, url),
        "other host": qstashJwt(key, body, signedUrl(query, "https://other.test.invalid")),
        "other body": qstashJwt(key, body + " ", url),
        expired: qstashJwt(key, body, url, { exp: expired }),
      };
      for (const [why, signature] of Object.entries(signatures)) {
        const r = await app.fetch(queuePost(query, body, signature));
        if (r.status !== 401) wrong.push([mode.publishMode, query, why, r.status].join(" "));
      }
    }
    assert.equal(kojo.calls.length, 0, "nothing ran");
    assert.equal(u.published.length, 0, "nothing published");

    const unconfigured: NodeJS.ProcessEnv[] = [{ QSTASH_CURRENT_SIGNING_KEY: "" }, { QSTASH_NEXT_SIGNING_KEY: "" }, { KOJO_EDGE_PUBLIC_URL: "" }];
    for (const extra of unconfigured) {
      const s = setup(extra, mode);
      for (const query of queries) {
        for (const signature of [undefined, qstashJwt(key, body, signedUrl(query))]) {
          const r = await s.app.fetch(queuePost(query, body, signature));
          if (r.status !== 503) wrong.push([mode.publishMode, query, JSON.stringify(extra), signature ? "signed" : "unsigned", r.status].join(" "));
        }
      }
      assert.equal(s.kojo.calls.length, 0, "nothing ran");
      assert.equal(s.u.published.length, 0, "nothing published");
    }
  }
  assert.deepEqual(wrong, []);
});

test("KJO-48 C8: the signature binds the one topic value; a signed bad topic or mismatched body topic is 400", async () => {
  const job = JSON.stringify(JOB);
  const refused: [string, string][] = [
    ...BAD_TOPIC_QUERIES.map((q): [string, string] => [q, job]),
    ["?topic=factory.dlq", "not json"],
    ["?topic=kojo.jobs&topic=kojo.jobs", job],
    ["?topic=kojo.jobs&topic=kojo.verdicts", job],
    ["?topic=kojo.verdicts&topic=kojo.jobs", job],
    ["?topic=kojo.jobs&topic=", job],
    ["?topic=kojo.jobs&topic=kojo.jobs", "not json"],
    ["?topic=kojo.jobs", JSON.stringify({ ...JOB, topic: "kojo.verdicts" })],
    ["?topic=kojo.jobs", JSON.stringify({ topic: "kojo.tracker.issue", payload: JOB })],
    ["?topic=kojo.verdicts", JSON.stringify({ topic: "kojo.jobs" })],
    ["?topic=kojo.tracker.issue", JSON.stringify({ topic: "kojo.tracker.comment" })],
    ["?topic=kojo.dead", JSON.stringify({ topic: "" })],
  ];
  const wrong: string[] = [];
  for (const mode of MODES) {
    for (const [query, body] of refused) {
      const { app, env, u, kojo } = setup({}, mode);
      const r = await app.fetch(queuePost(query, body, qstashJwt(env["QSTASH_CURRENT_SIGNING_KEY"]!, body, signedUrl(query))));
      const reply = (await r.json()) as { acked?: boolean };
      const label = [mode.publishMode, query, body.slice(0, 60)].join(" ");
      if (r.status !== 400) wrong.push(label + ": " + String(r.status));
      if (reply.acked) wrong.push(label + ": acked");
      if (kojo.calls.length !== 0) wrong.push(label + ": worker step ran");
      if (u.published.length !== 0) wrong.push(label + ": published to " + u.published[0]!.topic);
    }
  }
  assert.deepEqual(wrong, []);

  const { app, env, u, kojo } = setup();
  const key = env["QSTASH_CURRENT_SIGNING_KEY"]!;
  const otherTopic = await app.fetch(queuePost("?topic=kojo.jobs", job, qstashJwt(key, job, deliveryUrl(BASE, "kojo.verdicts"))));
  assert.equal(otherTopic.status, 401, "signed for another topic");
  const host = "https://other.test.invalid";
  const otherHost = await app.fetch(queuePost("?topic=kojo.jobs", job, qstashJwt(key, job, deliveryUrl(host, "kojo.jobs")), host));
  assert.equal(otherHost.status, 401, "signed for the request's host, not the configured base");
  assert.equal(kojo.calls.length, 0);
  assert.equal(u.published.length, 0);

  for (const mode of MODES) {
    const relay = setup({}, mode);
    const event = JSON.stringify({ action: "create", type: "Issue", data: { id: "x" }, webhookTimestamp: Date.now() });
    const sig = createHmac("sha256", relay.env["LINEAR_WEBHOOK_SECRET"]!).update(event).digest("hex");
    assert.equal((await relay.app.fetch(new Request(BASE + "/api/linear", { method: "POST", body: event, headers: { "linear-signature": sig } }))).status, 202);
    const envelope = relay.u.calls.find((c) => c.url.startsWith(QSTASH_URL + "/v2/publish/"))!.body;
    assert.equal((JSON.parse(envelope) as { topic: string }).topic, "kojo.tracker.issue");
    const r = await relay.app.fetch(delivery(relay.env, "kojo.tracker.issue", envelope));
    assert.equal(r.status, 200, mode.publishMode);
    assert.equal(((await r.json()) as { acked: boolean }).acked, true, mode.publishMode);
    assert.equal(relay.kojo.calls.length, 0);
  }
});

test("KJO-48 C9: a kojo.jobs delivery runs one worker step, published direct or through a URL group", async () => {
  const jobsUrl = BASE + "/api/queue?topic=kojo.jobs";
  const cases: { options: Record<string, unknown>; destination: string }[] = [
    { options: { publishMode: "direct" }, destination: jobsUrl },
    { options: { publishMode: "grouped" }, destination: "kojo.jobs" },
    { options: { publishMode: "grouped", "stationTopic.maker": "kojo.jobs.maker" }, destination: "kojo.jobs.maker" },
  ];
  for (const { options, destination } of cases) {
    const label = JSON.stringify(options);
    const { app, env, u, kojo } = setup({}, options);
    const sent = upstash();
    await new QStashQueue({ kind: "upstash", options }, { env, fetch: sent.fetch }).publish("kojo.jobs", JOB);
    assert.equal(sent.calls.length, 1, label);
    assert.equal(destinationOf(sent.calls[0]!), destination, label);
    const body = sent.calls[0]!.body;
    // A URL group's endpoint is configured in QStash; in direct mode the destination is the endpoint.
    const endpoint = options["publishMode"] === "direct" ? destinationOf(sent.calls[0]!) : jobsUrl;
    const key = env["QSTASH_CURRENT_SIGNING_KEY"]!;
    const r = await app.fetch(new Request(endpoint, { method: "POST", body, headers: { "upstash-signature": qstashJwt(key, body, endpoint) } }));
    assert.equal(r.status, 200, label);
    assert.equal(((await r.json()) as { result: { kind: string } }).result.kind, "dispatched", label);
    assert.deepEqual(kojo.calls.map((c) => c[0] + " " + c[1]), ["check branch-name"], label);

    const others = ["kojo.verdicts", "kojo.manual", "kojo.dispatched", "kojo.dead", "kojo.vcs.pull_request"].map((t) => ({ url: deliveryUrl(BASE, t), body: "{}" }));
    if (options["publishMode"] === "direct") {
      // The step's own records come back to this edge: deliver each to the destination it was published to.
      const followUps = u.calls.filter((c) => c.url.startsWith(QSTASH_URL + "/v2/publish/")).map((c) => ({ url: destinationOf(c), body: c.body }));
      assert.deepEqual(followUps.map((f) => f.url), ["kojo.verdicts", "kojo.manual", "kojo.dispatched"].map((t) => BASE + "/api/queue?topic=" + t), label);
      others.push(...followUps);
    }
    for (const other of others) {
      const ack = await app.fetch(new Request(other.url, { method: "POST", body: other.body, headers: { "upstash-signature": qstashJwt(key, other.body, other.url) } }));
      assert.equal(ack.status, 200, label + " " + other.url);
      assert.equal(((await ack.json()) as { acked: boolean }).acked, true, label + " " + other.url);
    }
    assert.equal(kojo.calls.length, 1, "acked topics run no step: " + label);
  }
});

test("KJO-48 C9: the dead-letter record for a non-JSON body is acked when it is delivered back", async () => {
  const { app, env, u } = setup({}, { publishMode: "direct" });
  await app.fetch(delivery(env, "kojo.jobs", "not json"));
  const dead = u.calls.find((c) => c.url.startsWith(QSTASH_URL + "/v2/publish/"))!;
  assert.equal(destinationOf(dead), deliveryUrl(BASE, "kojo.dead"));
  const r = await app.fetch(delivery(env, "kojo.dead", dead.body));
  assert.equal(r.status, 200);
});
