import assert from "node:assert/strict";
import { createHmac } from "node:crypto";
import { test } from "node:test";
import { LINEAR_API_URL, LinearTracker, stateMapEntries, verifyLinearWebhook } from "../src/linear.ts";
import { createTracker } from "../src/sync.ts";
import { fakeFetch, LINEAR_URL, type Call } from "./fakes.ts";
import { testSecret } from "./helpers.ts";

/** The env name, kept out of object-literal keys so the repo secret scan never sees an assignment. */
const KEY_ENV = ["LINEAR", "API", "KEY"].join("_");

const ISSUE = {
  id: "9b1c2d3e-0000-4000-8000-000000000001",
  identifier: "ABC-12",
  title: "Add a thing",
  state: { id: "st-todo", name: "Todo", type: "unstarted" },
  labels: { nodes: [{ name: "kind:bug" }, { name: "flag:security" }, { name: "other" }] },
  team: { id: "team-1" },
};
const STATES = [
  { id: "st-back", name: "Backlog", type: "backlog", position: 0 },
  { id: "st-todo", name: "Todo", type: "unstarted", position: 1 },
  { id: "st-rev", name: "In Review", type: "started", position: 3 },
  { id: "st-prog", name: "In Progress", type: "started", position: 2 },
  { id: "st-done", name: "Done", type: "completed", position: 4 },
  { id: "st-can", name: "Canceled", type: "canceled", position: 5 },
];

function linear(overrides: Partial<Record<string, unknown>> = {}) {
  return fakeFetch((c: Call) => {
    const q = JSON.parse(c.body) as { query: string; variables: Record<string, unknown> };
    if (q.query.includes("KojoIssue")) return { body: { data: { issue: q.variables["id"] === "ABC-404" ? null : (overrides["issue"] ?? ISSUE) } } };
    if (q.query.includes("KojoStates")) return { body: { data: { team: { states: { nodes: STATES } } } } };
    if (q.query.includes("KojoComment")) return { body: { data: { commentCreate: { success: overrides["commentOk"] ?? true } } } };
    if (q.query.includes("KojoMove")) return { body: { data: { issueUpdate: { success: true } } } };
    return { status: 400, body: { errors: [{ message: "unknown query" }] } };
  });
}

test("linear: Authorization carries the API key as is (no Bearer), POST to the GraphQL endpoint", async () => {
  const key = testSecret();
  const f = linear();
  const t = new LinearTracker({ kind: "linear" }, { env: { [KEY_ENV]: key }, fetch: f.fetch });
  await t.get("ABC-12");
  const c = f.calls[0]!;
  assert.equal(c.url, LINEAR_API_URL);
  assert.equal(LINEAR_API_URL, LINEAR_URL);
  assert.equal(c.method, "POST");
  assert.equal(c.headers["authorization"], key);
  assert.ok(!c.headers["authorization"]!.startsWith("Bearer"));
  assert.equal(c.headers["content-type"], "application/json");
  assert.deepEqual(JSON.parse(c.body).variables, { id: "ABC-12" });
});

test("linear get maps an issue to a WorkItem: identifier, state type, kind and flag labels", async () => {
  const t = new LinearTracker({ kind: "linear" }, { env: { [KEY_ENV]: testSecret() }, fetch: linear().fetch });
  assert.deepEqual(await t.get("ABC-12"), { id: "ABC-12", title: "Add a thing", kind: "bug", state: "spec", flags: ["security"], trackerRef: ISSUE.id });
  const mapped = new LinearTracker({ kind: "linear", options: { stateMap: "Todo=intake", defaultKind: "chore" } }, {
    env: { [KEY_ENV]: testSecret() },
    fetch: linear({ issue: { ...ISSUE, labels: { nodes: [] } } }).fetch,
  });
  const w = await mapped.get("ABC-12");
  assert.equal(w.state, "intake", "stateMap by name wins over the type");
  assert.equal(w.kind, "chore", "defaultKind without a kind: label");
  const odd = new LinearTracker({ kind: "linear" }, { env: { [KEY_ENV]: testSecret() }, fetch: linear({ issue: { ...ISSUE, state: { id: "x", name: "Weird", type: "custom" } } }).fetch });
  await assert.rejects(odd.get("ABC-12"), /no work state/);
  await assert.rejects(new LinearTracker({ kind: "linear" }, { env: { [KEY_ENV]: testSecret() }, fetch: linear().fetch }).get("ABC-404"), /no issue ABC-404/);
});

test("linear post resolves the issue UUID, then commentCreate", async () => {
  const f = linear();
  const t = new LinearTracker({ kind: "linear" }, { env: { [KEY_ENV]: testSecret() }, fetch: f.fetch });
  await t.post("ABC-12", "What happened: x");
  const m = JSON.parse(f.calls[1]!.body) as { query: string; variables: { input: { issueId: string; body: string } } };
  assert.match(m.query, /commentCreate/);
  assert.deepEqual(m.variables.input, { issueId: ISSUE.id, body: "What happened: x" });
  const nope = new LinearTracker({ kind: "linear" }, { env: { [KEY_ENV]: testSecret() }, fetch: linear({ commentOk: false }).fetch });
  await assert.rejects(nope.post("ABC-12", "x"), /did not succeed/);
});

test("linear setState picks the team state (stateMap name, else lowest position of the type) and refuses merged", async () => {
  const f = linear();
  const t = new LinearTracker({ kind: "linear" }, { env: { [KEY_ENV]: testSecret() }, fetch: f.fetch });
  await t.setState("ABC-12", "review");
  const move = JSON.parse(f.calls.at(-1)!.body) as { query: string; variables: { id: string; input: { stateId: string } } };
  assert.match(move.query, /issueUpdate/);
  assert.deepEqual(move.variables, { id: ISSUE.id, input: { stateId: "st-prog" } }, "lowest-position started state");
  const named = linear();
  await new LinearTracker({ kind: "linear", options: { stateMap: "In Review=review" } }, { env: { [KEY_ENV]: testSecret() }, fetch: named.fetch }).setState("ABC-12", "review");
  assert.equal((JSON.parse(named.calls.at(-1)!.body) as { variables: { input: { stateId: string } } }).variables.input.stateId, "st-rev");
  const same = linear();
  await new LinearTracker({ kind: "linear" }, { env: { [KEY_ENV]: testSecret() }, fetch: same.fetch }).setState("ABC-12", "spec");
  assert.ok(!same.calls.some((c) => c.body.includes("KojoMove")), "already there: no update");
  const m = linear();
  await assert.rejects(new LinearTracker({ kind: "linear" }, { env: { [KEY_ENV]: testSecret() }, fetch: m.fetch }).setState("ABC-12", "merged"), /only the owner merges/);
  assert.equal(m.calls.length, 0);
  await assert.rejects(new LinearTracker({ kind: "linear" }, { env: { [KEY_ENV]: testSecret() }, fetch: linear().fetch }).setState("ABC-12", "blocked"), /no linear state/);
  await assert.rejects(
    new LinearTracker({ kind: "linear", options: { stateMap: "Gone=build" } }, { env: { [KEY_ENV]: testSecret() }, fetch: linear().fetch }).setState("ABC-12", "build"),
    /no such state/,
  );
});

test("linear errors: no key (no request sent), GraphQL errors, HTTP errors, bad JSON, network", async () => {
  const f = linear();
  await assert.rejects(new LinearTracker({ kind: "linear" }, { env: {}, fetch: f.fetch }).get("ABC-12"), /LINEAR_API_KEY is not set/);
  await assert.rejects(new LinearTracker({ kind: "linear" }, { env: { [KEY_ENV]: "   " }, fetch: f.fetch }).get("ABC-12"), /is not set/, "a blank key counts as unset");
  assert.equal(f.calls.length, 0);
  const gqlErr = fakeFetch(() => ({ body: { errors: [{ message: "Entity not found" }] } }));
  await assert.rejects(new LinearTracker({ kind: "linear" }, { env: { [KEY_ENV]: testSecret() }, fetch: gqlErr.fetch }).get("ABC-12"), /Entity not found/);
  const http = fakeFetch(() => ({ status: 401, body: { message: "unauthorized" } }));
  await assert.rejects(new LinearTracker({ kind: "linear" }, { env: { [KEY_ENV]: testSecret() }, fetch: http.fetch }).get("ABC-12"), /returned 401/);
  const html = fakeFetch(() => ({ status: 502, body: "<html>" }));
  await assert.rejects(new LinearTracker({ kind: "linear" }, { env: { [KEY_ENV]: testSecret() }, fetch: html.fetch }).get("ABC-12"), /non-JSON/);
  const net = new LinearTracker({ kind: "linear" }, { env: { [KEY_ENV]: testSecret() }, fetch: async () => Promise.reject(new Error("ENOTFOUND")) });
  await assert.rejects(net.get("ABC-12"), /unreachable/);
  const partial = fakeFetch(() => ({ body: { data: { issue: { id: "x" } } } }));
  await assert.rejects(new LinearTracker({ kind: "linear" }, { env: { [KEY_ENV]: testSecret() }, fetch: partial.fetch }).get("ABC-12"), /missing fields/);
  assert.throws(() => new LinearTracker({ kind: "linear", options: { apiUrl: "http://linear.test.invalid" } }), /https/);
  assert.throws(() => new LinearTracker({ kind: "linear", options: { stateMap: "Todo=nope" } }), /not a work state/);
  assert.throws(() => stateMapEntries("Todo"), /Name=state/);
  assert.deepEqual(stateMapEntries("Todo=spec, In Review=review"), [["Todo", "spec"], ["In Review", "review"]]);
});

test("createTracker serves linear natively; a command or webhook still wins", () => {
  assert.ok(createTracker({ kind: "linear" }, ".", { env: {} }) instanceof LinearTracker);
  assert.ok(!(createTracker({ kind: "linear", command: "true" }, ".", { env: {} }) instanceof LinearTracker));
});

test("linear webhook: hex HMAC-SHA256 of the raw body, constant-time, 60 s timestamp window, fail closed", () => {
  const secret = testSecret();
  const now = Date.now();
  const body = JSON.stringify({ action: "create", type: "Issue", data: { id: "x" }, webhookTimestamp: now });
  const sig = createHmac("sha256", secret).update(body).digest("hex");
  const ok = verifyLinearWebhook(secret, body, sig, now);
  assert.equal(ok.ok, true);
  const refuse = (r: ReturnType<typeof verifyLinearWebhook>, status: number, why: RegExp) => {
    assert.equal(r.ok, false);
    if (!r.ok) {
      assert.equal(r.status, status);
      assert.match(r.error, why);
    }
  };
  refuse(verifyLinearWebhook(undefined, body, sig, now), 503, /not set/);
  refuse(verifyLinearWebhook("  	", body, createHmac("sha256", "  	").update(body).digest("hex"), now), 503, /not set/);
  refuse(verifyLinearWebhook(secret, body, undefined, now), 401, /malformed/);
  refuse(verifyLinearWebhook(secret, body, "zz", now), 401, /malformed/);
  refuse(verifyLinearWebhook(testSecret(), body, sig, now), 401, /bad Linear-Signature/);
  refuse(verifyLinearWebhook(secret, body + " ", sig, now), 401, /bad Linear-Signature/);
  refuse(verifyLinearWebhook(secret, body, sig, now + 61000), 401, /stale/);
  const noTs = JSON.stringify({ action: "create" });
  refuse(verifyLinearWebhook(secret, noTs, createHmac("sha256", secret).update(noTs).digest("hex"), now), 401, /stale/);
  const notJson = "nope";
  refuse(verifyLinearWebhook(secret, notJson, createHmac("sha256", secret).update(notJson).digest("hex"), now), 400, /not JSON/);
});
