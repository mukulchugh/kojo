import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { join } from "node:path";
import { test } from "node:test";
import { canTransition, createTracker, EndpointTracker, formatHandoff, LocalTracker, NoneTracker, normalizePrSnapshot, transition, type Handoff } from "../src/sync.ts";
import { tmp } from "./helpers.ts";

const h: Handoff = {
  station: "maker",
  whatHappened: "Opened the PR for ABC-1.",
  why: "The spec was frozen.",
  proof: "https://example.com/pr/1",
  next: "Critic reviews the head SHA.",
  neededFromOwner: "Nothing yet.",
};

test("handoff has all five parts and the footer, and rejects gaps", () => {
  const t = formatHandoff(h);
  for (const l of ["**What happened:**", "**Why:**", "**Proof:**", "**Next:**", "**Needed from owner:**", "Written by Kojo (Maker)"]) {
    assert.ok(t.includes(l), l);
  }
  assert.throws(() => formatHandoff({ ...h, proof: " " }), /Proof/);
  assert.throws(() => formatHandoff({ ...h, why: "a " + String.fromCharCode(0x2014) + " b" }), /em dash/);
  assert.throws(() => formatHandoff({ ...h, station: "two words" }), /one word/);
});

test("transitions: legal edges only, never to merged", () => {
  assert.equal(canTransition("build", "review"), true);
  assert.equal(canTransition("intake", "merge-ready"), false);
  assert.equal(canTransition("closed", "intake"), false);
  for (const from of ["proof", "merge-ready", "review"] as const) assert.equal(canTransition(from, "merged"), false);
});

test("local tracker: state moves and posts land on disk", async () => {
  const d = await tmp();
  const t = new LocalTracker(d);
  await t.put({ id: "ABC-1", title: "Thing", kind: "feature", state: "build", flags: [] });
  await transition(t, "ABC-1", "build", "review", h);
  const rec = JSON.parse(await readFile(join(d, "ABC-1.json"), "utf8"));
  assert.equal(rec.item.state, "review");
  assert.equal(rec.posts.length, 1);
  assert.match(rec.posts[0].body, /What happened/);
  await assert.rejects(transition(t, "ABC-1", "review", "merged"), /only the owner merges/);
  await assert.rejects(transition(t, "ABC-1", "review", "intake"), /illegal transition/);
  assert.equal((await t.get("ABC-1")).state, "review");
  await assert.rejects(t.get("../x"), /bad work item id/);
});

test("none tracker is PR-only; endpoint tracker speaks get, post, set_state", async () => {
  const n = new NoneTracker();
  await n.post();
  await n.setState();
  await assert.rejects(n.get("ABC-1"), /holds no work items/);
  const d = await tmp();
  const f = join(d, "reqs.jsonl");
  const item = JSON.stringify({ ok: true, result: { id: "ABC-1", title: "T", kind: "bug", state: "spec", flags: ["security"] } });
  const t = new EndpointTracker({ kind: "custom", command: "cat >> '" + f + "'; echo >> '" + f + "'; echo '" + item + "'" });
  const wi = await t.get("ABC-1");
  assert.deepEqual(wi, { id: "ABC-1", title: "T", kind: "bug", state: "spec", flags: ["security"] });
  await transition(t, "ABC-1", "spec", "build", h);
  const reqs = (await readFile(f, "utf8")).trim().split("\n").map((l) => JSON.parse(l));
  assert.deepEqual(reqs.map((r: { op: string }) => r.op), ["get", "set_state", "post"]);
  assert.equal(reqs[1].payload.state, "build");
  const bad = new EndpointTracker({ kind: "custom", command: "cat >/dev/null; echo '{\"ok\":true,\"result\":{\"id\":\"A-1\",\"title\":\"t\",\"kind\":\"bug\",\"state\":\"weird\"}}'" });
  await assert.rejects(bad.get("A-1"), /state is unknown/);
  assert.ok(createTracker({ kind: "none" }, d) instanceof NoneTracker);
  assert.ok(createTracker({ kind: "local" }, d) instanceof LocalTracker);
  assert.throws(() => createTracker({ kind: "some-tracker" }, d), /no built-in edge client/);
});

test("PrSnapshot normalization: camel or snake case in, strict snapshot out", () => {
  const s = normalizePrSnapshot({
    state: "OPEN",
    head_sha: "a".repeat(40),
    base_branch: "staging",
    behind_by: 0,
    mergeable: true,
    checks: [
      { name: "ci", conclusion: "success" },
      { name: "lint", state: "failure" },
      { name: "e2e", status: "in_progress" },
    ],
    unresolved_threads: 2,
    labels: [{ name: "tier:1" }, "kojo:stop"],
  });
  assert.deepEqual(s, {
    state: "open",
    headSha: "a".repeat(40),
    baseBranch: "staging",
    behindBy: 0,
    mergeable: "clean",
    checks: [
      { name: "ci", state: "pass" },
      { name: "lint", state: "fail" },
      { name: "e2e", state: "pending" },
    ],
    unresolvedThreads: 2,
    labels: ["tier:1", "kojo:stop"],
  });
  assert.equal(normalizePrSnapshot({ state: "open", headSha: "x", baseBranch: "b", behindBy: -1 }).behindBy, null);
  assert.equal(normalizePrSnapshot({ state: "open", headSha: "x", baseBranch: "b" }).mergeable, "unknown");
  assert.throws(() => normalizePrSnapshot({ state: "draft", headSha: "x", baseBranch: "b" }), /unknown/);
  assert.throws(() => normalizePrSnapshot({ state: "open" }), /headSha/);
});
