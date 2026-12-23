import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { join } from "node:path";
import { test } from "node:test";
import { formatHandoff, handoffViewFor, LocalTracker, parseHandoffV1, transition, type Handoff, type HandoffV1 } from "../src/sync.ts";
import { STATIONS } from "../src/types.ts";
import { repoTop, tmp } from "./helpers.ts";

type Json = Record<string, unknown>;
interface Table {
  valid: HandoffV1;
  empty: HandoffV1;
  render: { valid: string; empty: string };
  blind: Json;
  invalid: { at: string; value?: unknown; token: string }[];
}

// The same table drives crates/kojo-core/tests/handoff_v1.rs, so both languages stay identical.
const table = JSON.parse(await readFile(join(repoTop, "crates", "kojo-core", "tests", "fixtures", "handoff-v1.json"), "utf8")) as Table;

/** Sets the value at a JSON pointer, or removes it when the row has no value. */
function mutate(packet: unknown, row: Table["invalid"][number]): void {
  const path = row.at.slice(1).split("/");
  const key = path.pop()!;
  const parent = path.reduce((o, k) => (o as Json)[k], packet) as Json;
  if ("value" in row) parent[key] = row.value;
  else assert.ok(Object.hasOwn(parent, key) && delete parent[key], row.at + " is not there");
}

test("c2 round trip", () => {
  for (const p of [table.valid, table.empty]) assert.deepEqual(parseHandoffV1(structuredClone(p)), p);
});

test("c4 rejects invalid", () => {
  assert.ok(table.invalid.length > 0);
  for (const row of table.invalid) {
    const bad = structuredClone(table.valid);
    mutate(bad, row);
    assert.throws(() => parseHandoffV1(bad), (e: Error) => e.message.includes(row.token), JSON.stringify(row));
  }
  for (const bad of [null, "kojo.handoff/v1", [table.valid], { ...table.valid, contextDigest: [["docs/plan.md", "c".repeat(40)]] }, { ...table.valid, decisions: new Array(1) }, { ...table.valid, why: "lone \ud800 surrogate" }]) {
    assert.throws(() => parseHandoffV1(bad), Error, JSON.stringify(bad));
  }
});

test("c6 render golden and skill headings", async () => {
  assert.equal(formatHandoff(table.valid), table.render.valid);
  assert.equal(formatHandoff(table.empty), table.render.empty);

  const skill = await readFile(join(repoTop, "plugins", "kojo-skills", "skills", "kojo-handoff", "SKILL.md"), "utf8");
  const check = /^for h in (.+); do grep -q "\$h" handoff\.md/m.exec(skill);
  assert.ok(check, "the skill has no heading check line");
  const headings = [...check[1]!.matchAll(/"([^"]+)"/g)].map((m) => m[1]!);
  assert.equal(headings.length, 6);
  for (const render of [table.render.valid, table.render.empty]) {
    const at = headings.map((h) => {
      const label = "**" + h + ":**";
      assert.equal(render.split(label).length - 1, 1, label);
      return render.indexOf(label);
    });
    assert.deepEqual(at, [...at].sort((a, b) => a - b));
  }
});

test("c8 blind view", () => {
  const input = structuredClone(table.valid);
  for (const station of ["critic", "witness"]) {
    const view = handoffViewFor(input, station);
    assert.deepEqual(view, table.blind, station);
    view.decisions[0]!.text = "changed by the reader";
    view.contextDigest.pop();
  }
  assert.deepEqual(input, table.valid, "the input packet is not mutated");

  const blindKeys = Object.keys(table.blind);
  const hiddenKeys = Object.keys(table.valid).filter((k) => !blindKeys.includes(k));
  assert.deepEqual([blindKeys.length, hiddenKeys.length], [13, 10]);
  const marked = structuredClone(table.valid) as unknown as Json;
  for (const k of hiddenKeys) marked[k] = Array.isArray(marked[k]) ? ["MARK-" + k] : "MARK-" + k;
  for (const station of ["critic", "witness"]) {
    const view = handoffViewFor(marked as unknown as HandoffV1, station);
    assert.deepEqual(Object.keys(view), blindKeys, station);
    assert.ok(!JSON.stringify(view).includes("MARK-"), station);
  }

  for (const station of STATIONS) {
    if (station !== "critic" && station !== "witness") assert.deepEqual(handoffViewFor(input, station), table.valid, station);
  }
  for (const station of ["Critic", " witness", "reviewer", ""]) {
    assert.throws(() => handoffViewFor(input, station), /not a known station/, station);
  }
  for (const station of STATIONS) {
    assert.throws(() => handoffViewFor({ ...input, headSha: "abc" }, station), /headSha/, station);
  }
});

test("c10 legacy bytes and transition", async () => {
  const legacy: Handoff = {
    station: "maker",
    whatHappened: "Opened the PR for ABC-1.",
    why: "The spec was frozen.",
    proof: "https://example.com/pr/1",
    next: "Critic reviews the head SHA.",
    neededFromOwner: "Nothing yet.",
  };
  // Captured from the renderer before v1 existed.
  const bytes = "**What happened:** Opened the PR for ABC-1.\n**Why:** The spec was frozen.\n**Proof:** https://example.com/pr/1\n**Next:** Critic reviews the head SHA.\n**Needed from owner:** Nothing yet.\n\nWritten by Kojo (Maker)\n";
  assert.equal(formatHandoff(legacy), bytes);

  const t = new LocalTracker(await tmp());
  await t.put({ id: "ABC-1", title: "Thing", kind: "feature", state: "build", flags: [] });
  const posts = async () => (await t.read("ABC-1")).posts.map((p) => p.body);

  await assert.rejects(transition(t, "ABC-1", "build", "review", { ...table.valid, whatDidNotRun: "" }), /whatDidNotRun/);
  await assert.rejects(transition(t, "ABC-1", "build", "review", table.empty), /ABC-2.*ABC-1/);
  assert.equal((await t.get("ABC-1")).state, "build");
  assert.deepEqual(await posts(), []);

  await transition(t, "ABC-1", "build", "review", legacy);
  await transition(t, "ABC-1", "review", "proof");
  await transition(t, "ABC-1", "proof", "merge-ready", table.valid);
  assert.equal((await t.get("ABC-1")).state, "merge-ready");
  assert.deepEqual(await posts(), [bytes, table.render.valid]);
});
