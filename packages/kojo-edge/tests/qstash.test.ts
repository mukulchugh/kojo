import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { join } from "node:path";
import { test } from "node:test";
import { AdapterError, BUILTIN_SECRET_ENV, protectedEnvOf, runCommand } from "../src/adapter.ts";
import { KojoBin } from "../src/kojo-bin.ts";
import { DEFAULT_QSTASH_URL, DeliveredQueue, QStashQueue, RedisDedup, UpstashRedis, verifyQStashSignature } from "../src/qstash.ts";
import { createQueue, EndpointQueue } from "../src/queue.ts";
import { isKnownTopic, RELAY_TOPIC, TOPICS } from "../src/topics.ts";
import { STATIONS } from "../src/types.ts";
import { ManualRuntime, runOnce } from "../src/worker.ts";
import { destinationOf, fakeFetch, FakeRedis, QSTASH_URL, qstashJwt, REDIS_URL, upstash } from "./fakes.ts";
import { repoTop, StubKojo, testSecret } from "./helpers.ts";

const URL_ = "https://edge.test.invalid/api/queue?topic=kojo.jobs";

function keys() {
  return { currentKey: testSecret(), nextKey: testSecret() };
}

test("qstash signature: current key, next key, and every claim is checked", () => {
  const k = keys();
  const body = JSON.stringify({ hello: "world" });
  assert.equal(verifyQStashSignature({ ...k, body, url: URL_, signature: qstashJwt(k.currentKey, body, URL_) }).ok, true, "current key");
  assert.equal(verifyQStashSignature({ ...k, body, url: URL_, signature: qstashJwt(k.nextKey, body, URL_) }).ok, true, "next key (rotation)");
  assert.equal(verifyQStashSignature({ ...k, body, url: URL_ + "/", signature: qstashJwt(k.currentKey, body, URL_) }).ok, true, "trailing slash");
  const bad = (sig: string, why: RegExp, b = body, u = URL_) => {
    const r = verifyQStashSignature({ ...k, body: b, url: u, signature: sig });
    assert.equal(r.ok, false);
    if (!r.ok) {
      assert.equal(r.status, 401);
      assert.match(r.error, why);
    }
  };
  bad(qstashJwt(testSecret(), body, URL_), /either signing key/);
  bad(qstashJwt(k.currentKey, body, URL_), /body hash/, body + " ");
  bad(qstashJwt(k.currentKey, body, "https://other.test.invalid/api/queue?topic=kojo.jobs"), /another URL/);
  bad(qstashJwt(k.currentKey, body, URL_, { iss: "Someone" }), /issuer/);
  bad(qstashJwt(k.currentKey, body, URL_, { exp: Math.floor(Date.now() / 1000) - 10 }), /expired/);
  bad(qstashJwt(k.currentKey, body, URL_, { nbf: Math.floor(Date.now() / 1000) + 60 }), /not valid yet/);
  bad(qstashJwt(k.currentKey, body, URL_, { exp: "never" }), /expired/);
  bad(qstashJwt(k.currentKey, body, URL_, { body: undefined }), /body hash/);
  bad(qstashJwt(k.currentKey, body, URL_, {}, { alg: "none" }), /HS256/);
  bad(qstashJwt(k.currentKey, body, URL_, {}, { alg: "HS512" }), /HS256/);
  bad("", /malformed/);
  bad("a.b", /malformed/);
  bad("a.b.c!", /malformed/);
  const good = qstashJwt(k.currentKey, body, URL_);
  bad(good.slice(0, -2) + (good.endsWith("AA") ? "BB" : "AA"), /either signing key/);
});

test("qstash signature fails closed when either signing key is missing", () => {
  const k = keys();
  const body = "{}";
  const sig = qstashJwt(k.currentKey, body, URL_);
  for (const ks of [{ currentKey: undefined, nextKey: k.nextKey }, { currentKey: k.currentKey, nextKey: undefined }, { currentKey: "", nextKey: "" }, { currentKey: "   ", nextKey: k.nextKey }, { currentKey: k.currentKey, nextKey: "\t " }]) {
    const r = verifyQStashSignature({ ...ks, body, url: URL_, signature: sig });
    assert.equal(r.ok, false);
    if (!r.ok) assert.equal(r.status, 503);
  }
});

test("qstash publish: bearer token, URL group per topic, retries and dedup headers, default URL", async () => {
  const token = testSecret();
  const u = upstash();
  const q = new QStashQueue({ kind: "qstash", options: { retries: 3 } }, { env: { QSTASH_URL, QSTASH_TOKEN: token }, fetch: u.fetch });
  await q.publish("kojo.jobs", { id: "evt-1", x: 1 });
  await q.publish("kojo.verdicts", { y: 2 });
  assert.equal(u.calls.length, 2);
  const c = u.calls[0]!;
  assert.equal(c.method, "POST");
  assert.equal(c.url, QSTASH_URL + "/v2/publish/kojo.jobs");
  assert.equal(c.headers["authorization"], "Bearer " + token);
  assert.equal(c.headers["content-type"], "application/json");
  assert.equal(c.headers["upstash-retries"], "3");
  assert.equal(c.headers["upstash-deduplication-id"], "kojo.jobs.evt-1");
  assert.deepEqual(JSON.parse(c.body), { id: "evt-1", x: 1 });
  assert.equal(u.calls[1]!.headers["upstash-deduplication-id"], undefined, "no id, no dedup header");
  assert.deepEqual(u.published.map((p) => p.topic), ["kojo.jobs", "kojo.verdicts"]);
  const d = new QStashQueue({ kind: "qstash" }, { env: { QSTASH_TOKEN: token }, fetch: u.fetch });
  assert.equal(d.baseUrl, DEFAULT_QSTASH_URL);
  assert.equal(DEFAULT_QSTASH_URL, "https://qstash.upstash.io");
});

test("qstash publish fails closed: no token, bad topic, http URL, non-2xx, network error", async () => {
  const u = upstash();
  const noToken = new QStashQueue({ kind: "qstash" }, { env: { QSTASH_URL }, fetch: u.fetch });
  await assert.rejects(noToken.publish("kojo.jobs", {}), /QSTASH_TOKEN is not set/);
  const blankToken = new QStashQueue({ kind: "qstash" }, { env: { QSTASH_URL, QSTASH_TOKEN: "   " }, fetch: u.fetch });
  await assert.rejects(blankToken.publish("kojo.jobs", {}), /QSTASH_TOKEN is not set/, "a blank token counts as unset");
  assert.equal(u.calls.length, 0, "nothing sent without a token");
  const q = new QStashQueue({ kind: "qstash" }, { env: { QSTASH_URL, QSTASH_TOKEN: testSecret() }, fetch: u.fetch });
  await assert.rejects(q.publish("kojo/../x", {}), /bad topic/);
  assert.throws(() => new QStashQueue({ kind: "qstash" }, { env: { QSTASH_URL: "http://qstash.test.invalid" } }), /https/);
  const down = fakeFetch(() => ({ status: 401, body: { error: "unauthorized" } }));
  const q2 = new QStashQueue({ kind: "qstash" }, { env: { QSTASH_URL, QSTASH_TOKEN: testSecret() }, fetch: down.fetch });
  await assert.rejects(q2.publish("kojo.jobs", {}), /returned 401/);
  const boom = new QStashQueue({ kind: "qstash" }, { env: { QSTASH_URL, QSTASH_TOKEN: testSecret() }, fetch: async () => Promise.reject(new Error("ECONNRESET")) });
  await assert.rejects(boom.publish("kojo.jobs", {}), /unreachable/);
  await assert.rejects(q.next(), /push/);
});

function redisEnv() {
  return { QSTASH_URL, QSTASH_TOKEN: testSecret(), UPSTASH_REDIS_REST_URL: REDIS_URL, UPSTASH_REDIS_REST_TOKEN: testSecret() };
}

test("qstash leases and STOP live in Upstash Redis: exclusive, re-entrant, owner-only release", async () => {
  const env = redisEnv();
  const u = upstash();
  const q = new QStashQueue({ kind: "upstash" }, { env, fetch: u.fetch });
  const lease = (holder: string) => ({ branch: "kojo/ABC-1-x", workItemId: "ABC-1", holder, baseSha: "a".repeat(40), acquiredAt: 100, expiresAt: 160 });
  assert.equal(await q.acquireLease(lease("w1"), 100), true);
  assert.equal(await q.acquireLease(lease("w2"), 100), false, "held by w1");
  assert.equal(await q.acquireLease(lease("w1"), 101), true, "same holder renews");
  assert.equal(await q.holdsLease("kojo/ABC-1-x", "w1"), true);
  assert.equal(await q.holdsLease("kojo/ABC-1-x", "w2"), false);
  await q.releaseLease("kojo/ABC-1-x", "w2");
  assert.equal(await q.holdsLease("kojo/ABC-1-x", "w1"), true, "w2 cannot release w1's lease");
  await q.releaseLease("kojo/ABC-1-x", "w1");
  assert.equal(await q.acquireLease(lease("w2"), 100), true, "free after release");
  const redisCall = u.calls.find((c) => c.url === REDIS_URL)!;
  assert.equal(redisCall.headers["authorization"], "Bearer " + env.UPSTASH_REDIS_REST_TOKEN);
  assert.equal(await q.stopped(), false);
  u.redis.exec(["SET", "kojo:stop", "1"]);
  assert.equal(await q.stopped(), true);
});

test("qstash lease expiry follows the lease TTL", async () => {
  const redis = new FakeRedis();
  let t = 1_000_000;
  redis.now = () => t;
  const u = upstash(redis);
  const q = new QStashQueue({ kind: "qstash" }, { env: redisEnv(), fetch: u.fetch });
  const l = { branch: "b", workItemId: "W", holder: "w1", baseSha: "s", acquiredAt: 0, expiresAt: 5 };
  assert.equal(await q.acquireLease(l, 0), true);
  assert.equal(await q.acquireLease({ ...l, holder: "w2" }, 0), false);
  t += 5001;
  assert.equal(await q.acquireLease({ ...l, holder: "w2" }, 6), true, "expired lease is free");
});

test("without Upstash Redis the worker never dispatches (fail closed)", async () => {
  const u = upstash();
  const q = new QStashQueue({ kind: "qstash" }, { env: { QSTASH_URL, QSTASH_TOKEN: testSecret() }, fetch: u.fetch });
  await assert.rejects(q.stopped(), /UPSTASH_REDIS_REST_URL/);
  await assert.rejects(q.acquireLease({ branch: "b", workItemId: "W", holder: "h", baseSha: "s", acquiredAt: 0, expiresAt: 9 }, 0), /fail closed/);
  const job = { job: { station: "maker", workItemId: "ABC-1", sha: null, freshContext: true }, branch: "kojo/ABC-1-x", baseSha: "b".repeat(40), evidence: [{ kind: "metrics", link: "x" }] };
  const kojo = new StubKojo();
  const r = await runOnce({ queue: new DeliveredQueue(q, "kojo.jobs", job), kojo, runtime: new ManualRuntime(q), repoRoot: ".", holder: "h", requirePinnedGuard: false });
  assert.equal(r.kind, "stopped");
  assert.equal(kojo.calls.length, 0, "no gate ran");
});

test("redis errors and bad replies are errors, never a silent pass", async () => {
  const errs = fakeFetch(() => ({ status: 400, body: { error: "ERR wrong number of arguments" } }));
  const r = new UpstashRedis(REDIS_URL, testSecret(), { fetch: errs.fetch });
  await assert.rejects(r.command(["GET", "x"]), /redis returned 400/);
  const html = fakeFetch(() => ({ body: "<html>" }));
  await assert.rejects(new UpstashRedis(REDIS_URL, testSecret(), { fetch: html.fetch }).command(["GET", "x"]), /non-JSON/);
  const noResult = fakeFetch(() => ({ body: {} }));
  await assert.rejects(new UpstashRedis(REDIS_URL, testSecret(), { fetch: noResult.fetch }).command(["GET", "x"]), /no result/);
  assert.throws(() => new UpstashRedis("http://redis.test.invalid", "t"), /https/);
  assert.equal(UpstashRedis.fromEnv({ env: { UPSTASH_REDIS_REST_URL: REDIS_URL } }), undefined, "token missing");
});

test("RedisDedup: first delivery is new, a replay is a duplicate, forget allows a retry", async () => {
  const u = upstash();
  const d = new RedisDedup(new UpstashRedis(REDIS_URL, testSecret(), { fetch: u.fetch }), 600000);
  assert.equal(await d.seen("k1"), false);
  assert.equal(await d.seen("k1"), true);
  await d.forget("k1");
  assert.equal(await d.seen("k1"), false);
  const set = u.calls.map((c) => JSON.parse(c.body) as unknown[]).find((a) => a[0] === "SET")!;
  assert.deepEqual(set.slice(2), ["1", "NX", "PX", 600000]);
});

test("DeliveredQueue hands the pushed message out once, on its own topic only", async () => {
  const u = upstash();
  const inner = new QStashQueue({ kind: "qstash" }, { env: redisEnv(), fetch: u.fetch });
  const d = new DeliveredQueue(inner, "kojo.jobs", { a: 1 });
  assert.equal(await d.next("kojo.other"), undefined);
  assert.deepEqual(await d.next("kojo.jobs"), { a: 1 });
  assert.equal(d.taken, true);
  assert.equal(await d.next("kojo.jobs"), undefined);
  await d.publish("kojo.dead", { r: 1 });
  assert.deepEqual(u.published.map((p) => p.topic), ["kojo.dead"]);
  assert.equal(d.kind, "qstash");
});

test("createQueue: qstash and upstash are built in; a command or webhook still wins", () => {
  const env = redisEnv();
  assert.ok(createQueue({ kind: "qstash" }, ".", { env }) instanceof QStashQueue);
  assert.ok(createQueue({ kind: "upstash" }, ".", { env }) instanceof QStashQueue);
  assert.ok(createQueue({ kind: "upstash", command: "true" }, ".", { env }) instanceof EndpointQueue);
});

test("QStash and Linear secrets are always protected and never reach a child process", async () => {
  for (const n of ["QSTASH_TOKEN", "QSTASH_CURRENT_SIGNING_KEY", "QSTASH_NEXT_SIGNING_KEY", "UPSTASH_REDIS_REST_TOKEN", "LINEAR_API_KEY", "LINEAR_WEBHOOK_SECRET"]) {
    assert.ok((BUILTIN_SECRET_ENV as readonly string[]).includes(n), n);
    assert.ok(protectedEnvOf({}, "KOJO_RELAY_SECRET").includes(n), n + " in protectedEnvOf");
    await assert.rejects(runCommand("true", { slot: "queue", op: "x", payload: {} }, { envPassthrough: [n] }), /relay or signing secret/, n);
    assert.throws(() => new KojoBin({ envPassthrough: [n] }), /relay or signing secret/, n);
  }
  const env: NodeJS.ProcessEnv = { ...process.env };
  const values: string[] = [];
  for (const n of BUILTIN_SECRET_ENV) {
    const v = testSecret();
    env[n] = v;
    values.push(v);
  }
  const k = new KojoBin({ bin: "sh", env });
  const r = await k.run(["-c", "env"]);
  assert.equal(r.code, 0);
  for (const v of values) assert.ok(!r.stdout.includes(v), "a built-in secret leaked to the kojo child");
});

test("topics: the edge and upstash-plan.md use the same kojo.* names", async () => {
  const plan = await readFile(join(repoTop, "upstash-plan.md"), "utf8");
  const section = plan.slice(plan.indexOf("## 2. Topics"), plan.indexOf("## 3."));
  const listed = [...section.matchAll(/^\| \x60([^\x60]+)\x60 \|/gm)].map((m) => m[1]!);
  assert.ok(listed.length >= 5, "topic table found");
  for (const t of listed) {
    const concrete = t.replace("<event>", "issue");
    assert.ok(isKnownTopic(concrete), "plan topic " + t + " is not an edge topic");
  }
  for (const t of Object.values(TOPICS)) assert.ok(listed.includes(t), "edge topic " + t + " missing from upstash-plan.md");
  assert.ok(!/factory\.[a-z]/.test(plan), "no old factory.* topic names left");
  assert.ok(RELAY_TOPIC.test("kojo.tracker.issue"));
  assert.ok(!isKnownTopic("factory.card.intake"));
});

const EDGE = "https://edge.test.invalid";
const PUBLISH = QSTASH_URL + "/v2/publish/";

function publisher(options: Record<string, unknown> | undefined, env: NodeJS.ProcessEnv = {}) {
  const u = upstash();
  const ref = { kind: "upstash", ...(options ? { options } : {}) };
  const make = () => new QStashQueue(ref, { env: { QSTASH_URL, QSTASH_TOKEN: testSecret(), ...env }, fetch: u.fetch });
  return { u, make };
}

function isFixError(e: unknown): e is AdapterError {
  return e instanceof AdapterError && e.message.includes("FIX:");
}

test("KJO-48 C1: direct mode publishes to the edge delivery URL with unchanged headers", async () => {
  const token = testSecret();
  const sources: NodeJS.ProcessEnv[] = [
    { KOJO_EDGE_PUBLIC_URL: EDGE },
    { KOJO_EDGE_PUBLIC_URL: EDGE + "/" },
    { VERCEL_PROJECT_PRODUCTION_URL: "edge.test.invalid" },
    { KOJO_EDGE_PUBLIC_URL: EDGE, VERCEL_PROJECT_PRODUCTION_URL: "other.vercel.app" },
  ];
  for (const source of sources) {
    const label = JSON.stringify(source);
    const { u, make } = publisher({ publishMode: "direct", retries: 3 }, { ...source, QSTASH_TOKEN: token });
    const q = make();
    await q.publish("kojo.jobs", { id: "evt-1", job: { station: "maker" } });
    await q.publish("kojo.verdicts", { y: 2 });
    assert.equal(u.calls.length, 2, label);
    const c = u.calls[0]!;
    assert.equal(c.method, "POST", label);
    assert.equal(c.url, PUBLISH + EDGE + "/api/queue?topic=kojo.jobs", label + ": unencoded, QStash refuses an encoded URL");
    assert.equal(destinationOf(c), EDGE + "/api/queue?topic=kojo.jobs", label);
    assert.equal(c.headers["authorization"], "Bearer " + token, label);
    assert.equal(c.headers["content-type"], "application/json", label);
    assert.equal(c.headers["upstash-retries"], "3", label);
    assert.equal(c.headers["upstash-deduplication-id"], "kojo.jobs.evt-1", label);
    assert.deepEqual(JSON.parse(c.body), { id: "evt-1", job: { station: "maker" } }, label);
    assert.equal(destinationOf(u.calls[1]!), EDGE + "/api/queue?topic=kojo.verdicts", label);
    assert.equal(u.calls[1]!.headers["upstash-deduplication-id"], undefined, label);
  }
});

test("KJO-48 C2: direct mode without a clean https base URL throws with a FIX and sends nothing", async () => {
  const secret = testSecret();
  const badPublicUrls = [
    "http://edge.test.invalid",
    "http://user:" + secret + "@edge.test.invalid",
    "edge.test.invalid",
    "ftp://edge.test.invalid",
    "https://",
    EDGE + "/base",
    EDGE + "/base/",
    EDGE + "?x=" + secret,
    EDGE + "/?x=1",
    EDGE + "?",
    EDGE + "#" + secret,
    EDGE + "#",
    "https://user:" + secret + "@edge.test.invalid",
    "https://" + secret + "@edge.test.invalid",
    EDGE + " ",
    " " + EDGE,
    "https://edge .test.invalid",
  ];
  const envs: NodeJS.ProcessEnv[] = [
    {},
    { VERCEL_PROJECT_PRODUCTION_URL: "" },
    { VERCEL_PROJECT_PRODUCTION_URL: "edge.test.invalid/path" },
    { VERCEL_PROJECT_PRODUCTION_URL: "http://edge.test.invalid" },
    ...badPublicUrls.map((url) => ({ KOJO_EDGE_PUBLIC_URL: url, VERCEL_PROJECT_PRODUCTION_URL: "fallback.test.invalid" })),
  ];
  const wrong: string[] = [];
  for (const env of envs) {
    const label = JSON.stringify(env);
    const { u, make } = publisher({ publishMode: "direct" }, env);
    try {
      await make().publish("kojo.jobs", { id: "evt-1" });
      wrong.push(label + ": accepted");
    } catch (e) {
      if (!isFixError(e)) wrong.push(label + ": not an AdapterError with FIX: " + String(e));
      if (String(e).includes(secret)) wrong.push(label + ": credential echoed");
    }
    if (u.calls.length !== 0) wrong.push(label + ": sent " + u.calls[0]!.url);
  }
  assert.deepEqual(wrong, []);
  const slash = publisher({ publishMode: "direct" }, { KOJO_EDGE_PUBLIC_URL: EDGE + "/" });
  await slash.make().publish("kojo.jobs", {});
  assert.equal(destinationOf(slash.u.calls[0]!), EDGE + "/api/queue?topic=kojo.jobs", "a trailing slash is fine");
});

test("KJO-48 C3: grouped or unset publishMode publishes to the topic URL group and needs no base URL", async () => {
  const modes = [undefined, {}, { publishMode: "grouped" }];
  const envs: NodeJS.ProcessEnv[] = [{}, { KOJO_EDGE_PUBLIC_URL: "http://not-used.test.invalid/x" }, { KOJO_EDGE_PUBLIC_URL: EDGE }];
  for (const options of modes) {
    for (const env of envs) {
      const label = JSON.stringify([options, env]);
      const { u, make } = publisher(options, env);
      const q = make();
      await q.publish("kojo.jobs", { id: "evt-1", job: { station: "maker" } });
      await q.publish("kojo.tracker.issue", { id: "evt-2" });
      assert.deepEqual(u.calls.map((c) => c.method + " " + c.url), ["POST " + PUBLISH + "kojo.jobs", "POST " + PUBLISH + "kojo.tracker.issue"], label);
      assert.equal(u.calls[0]!.headers["upstash-deduplication-id"], "kojo.jobs.evt-1", label);
    }
  }
});

test("KJO-48 C4: grouped mode routes by payload.job.station, else payload.station, to the station's URL group", async () => {
  const keys = { "stationTopic.maker": "kojo.jobs.maker", "stationTopic.critic": "kojo.jobs_critic-2" };
  const cases: [unknown, string][] = [
    [{ job: { station: "maker" } }, "kojo.jobs.maker"],
    [{ station: "critic" }, "kojo.jobs_critic-2"],
    [{ job: { station: "maker" }, station: "critic" }, "kojo.jobs.maker"],
    [{ job: {}, station: "critic" }, "kojo.jobs_critic-2"],
    [{ job: { station: "witness" } }, "kojo.jobs"],
    [{ station: "witness" }, "kojo.jobs"],
    [{ station: "constructor" }, "kojo.jobs"],
    [{ id: "evt-1" }, "kojo.jobs"],
    [{}, "kojo.jobs"],
    [null, "kojo.jobs"],
    ["maker", "kojo.jobs"],
  ];
  for (const mode of [{}, { publishMode: "grouped" }]) {
    const { u, make } = publisher({ ...mode, ...keys });
    const q = make();
    for (const [payload, group] of cases) {
      await q.publish("kojo.jobs", payload);
      const c = u.calls.at(-1)!;
      assert.equal(c.url, PUBLISH + group, JSON.stringify([mode, payload]));
      assert.deepEqual(JSON.parse(c.body), payload, "the body is not rewritten");
    }
    assert.equal(u.calls.length, cases.length, "one publish per call");
  }
  const all = publisher(Object.fromEntries(STATIONS.map((s) => ["stationTopic." + s, "group." + s])));
  const q = all.make();
  for (const s of STATIONS) await q.publish("kojo.jobs", { job: { station: s } });
  assert.deepEqual(all.u.calls.map(destinationOf), STATIONS.map((s) => "group." + s), "every station name is a valid key");
});

test("KJO-48 C4: only kojo.jobs is routed by station; every other topic keeps its own group", async () => {
  const { u, make } = publisher({ "stationTopic.maker": "kojo.jobs.maker" });
  const q = make();
  const others = Object.values(TOPICS).filter((t) => t !== TOPICS.jobs);
  for (const topic of [...others, "kojo.tracker.issue"]) {
    await q.publish(topic, { job: { station: "maker" }, station: "maker" });
    assert.equal(destinationOf(u.calls.at(-1)!), topic);
  }
});

test("KJO-48 C1: a relay envelope id with a colon gets a dedup header QStash accepts, distinct per id", async () => {
  const { u, make } = publisher({ publishMode: "direct" }, { KOJO_EDGE_PUBLIC_URL: EDGE });
  const q = make();
  await q.publish("kojo.tracker.issue", { id: "sha256:ab12" });
  await q.publish("kojo.tracker.issue", { id: "sha256-ab12" });
  assert.deepEqual(u.calls.map((c) => c.headers["upstash-deduplication-id"]), ["kojo.tracker.issue.sha256~ab12", "kojo.tracker.issue.sha256-ab12"]);
  assert.equal(u.published.length, 2, "both accepted");
});

test("KJO-48 C5: a bad publishMode or stationTopic option throws with a FIX at construction", () => {
  const badModes: unknown[] = ["drect", "", "Direct", "GROUPED", "grouped ", 1, true, null];
  const badKeys = ["stationTopic.makr", "stationTopic.Maker", "stationTopic.", "stationTopic.constructor"];
  const badValues: unknown[] = [1, true, null, {}, ["kojo.jobs.maker"], "", ".", "..", "a..b", "a/b", "/", "a b", " ", "a?b", "a%2Fb", "%"];
  const bad: Record<string, unknown>[] = [
    ...badModes.map((publishMode) => ({ publishMode })),
    ...badKeys.map((k) => ({ [k]: "kojo.jobs.maker" })),
    ...badValues.flatMap((v) => [{ "stationTopic.maker": v }, { publishMode: "grouped", "stationTopic.maker": v }]),
    { publishMode: "direct", "stationTopic.maker": "kojo.jobs.maker" },
    { publishMode: "direct", "stationTopic.critic": "" },
    { publishMode: "direct", "stationTopic.nobody": "kojo.jobs.maker" },
  ];
  const wrong: string[] = [];
  let sent = 0;
  for (const options of bad) {
    const { u, make } = publisher(options, { KOJO_EDGE_PUBLIC_URL: EDGE });
    try {
      make();
      wrong.push(JSON.stringify(options) + ": accepted");
    } catch (e) {
      if (!isFixError(e)) wrong.push(JSON.stringify(options) + ": not an AdapterError with FIX: " + String(e));
    }
    sent += u.calls.length;
  }
  assert.deepEqual(wrong, []);
  assert.equal(sent, 0, "nothing published");
  for (const options of [{ publishMode: "direct" }, { publishMode: "grouped", "stationTopic.maker": "kojo.jobs.maker" }]) {
    assert.doesNotThrow(publisher(options, { KOJO_EDGE_PUBLIC_URL: EDGE }).make, JSON.stringify(options));
  }
});
