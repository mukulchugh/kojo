import assert from "node:assert/strict";
import { createHmac } from "node:crypto";
import { existsSync } from "node:fs";
import { chmod, readFile, writeFile as write } from "node:fs/promises";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { inspectElf } from "../src/elf.ts";
import { signEvent } from "../src/relay.ts";
import { DEFAULT_KINDS, type AdaptersConfig } from "../src/types.ts";
import { createVercelApp, deliveryStatus, deliveryUrl, ensureExecutable, publicBaseUrl, vercelApp } from "../src/vercel.ts";
import { qstashJwt, QSTASH_URL, REDIS_URL, upstash } from "./fakes.ts";
import { realKojo, StubKojo, testSecret, tmp } from "./helpers.ts";

const pkgDir = fileURLToPath(new URL("..", import.meta.url));
const BASE = "https://edge.test.invalid";

function adapters(): AdaptersConfig {
  return { ...(Object.fromEntries(Object.entries(DEFAULT_KINDS).map(([k, v]) => [k, { kind: v }])) as AdaptersConfig), queue: { kind: "upstash" }, tracker: { kind: "linear" } };
}

function setup(extra: NodeJS.ProcessEnv = {}) {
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
  const app = createVercelApp({ env, cwd: pkgDir, fetch: u.fetch, kojo, adapters: adapters() });
  return { u, env, kojo, app };
}

const JOB = { job: { station: "maker", workItemId: "ABC-1", sha: "c".repeat(40), freshContext: true }, branch: "kojo/ABC-1-add-x", baseSha: "b".repeat(40) };

function delivery(env: NodeJS.ProcessEnv, topic: string, body: string, key = env["QSTASH_CURRENT_SIGNING_KEY"]!): Request {
  const url = deliveryUrl(BASE, topic);
  return new Request(url, { method: "POST", body, headers: { "upstash-signature": qstashJwt(key, body, url), "content-type": "application/json" } });
}

test("vercel.json: iad1 next to QStash us-east-1, Node 24, bundled kojo binary and config", async () => {
  const v = JSON.parse(await readFile(join(pkgDir, "vercel.json"), "utf8")) as Record<string, unknown>;
  assert.deepEqual(v["regions"], ["iad1"]);
  assert.equal(v["framework"], null);
  assert.equal(v["buildCommand"], "npm run vercel-build");
  assert.equal(v["outputDirectory"], "public");
  const fn = (v["functions"] as Record<string, { includeFiles: string; maxDuration: number }>)["api/**/*.ts"]!;
  assert.ok(fn.includeFiles.includes("bin/kojo") && fn.includeFiles.includes("deploy/**"), "bin/kojo and deploy/ are bundled");
  assert.ok(fn.maxDuration > 0 && fn.maxDuration <= 300, "within the 300 s default on every plan");
  const pkg = JSON.parse(await readFile(join(pkgDir, "package.json"), "utf8")) as { engines: { node: string }; scripts: Record<string, string> };
  assert.equal(pkg.engines.node, "24.x", "pins Node 24 on Vercel");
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
  assert.equal((await app.fetch(new Request(BASE + "/api/queue", { method: "POST", body }))).status, 400);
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
