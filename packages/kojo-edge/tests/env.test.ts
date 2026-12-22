import assert from "node:assert/strict";
import { readFile } from "node:fs/promises";
import { test } from "node:test";
import { assertSlotsSafe, BUILTIN_SECRET_ENV, callAdapter, minimalEnv, protectedEnvOf, runCommand } from "../src/adapter.ts";
import { createQueue } from "../src/queue.ts";
import { createTracker } from "../src/sync.ts";
import { createRuntime } from "../src/worker.ts";
import type { AdapterSlot } from "../src/types.ts";
import { KojoBin, kojoBinFor } from "../src/kojo-bin.ts";
import { testSecret } from "./helpers.ts";

const NAME = "KOJO_TEST_SECRET_VALUE";
const echo = "cat >/dev/null; printf '{\"ok\":true,\"result\":\"%s|%s|%s\"}' \"$" + NAME + "\" \"${PATH:+path}\" \"${HOME:+home}\"";

test("command adapters get PATH, HOME, LANG only, plus named passthrough", async () => {
  const secret = testSecret();
  const env = { ...process.env, [NAME]: secret };
  const req = { slot: "queue" as const, op: "x", payload: {} };
  assert.equal(await runCommand(echo, req, { env }), "|path|home", "parent secret is not leaked");
  assert.equal(await runCommand(echo, req, { env, envPassthrough: [NAME] }), secret + "|path|home");
  const viaConfig = await callAdapter("queue", { kind: "custom", command: echo, options: { envPassthrough: [NAME] } }, "x", {}, { env });
  assert.equal(viaConfig, secret + "|path|home", "adapters.<slot>.options.envPassthrough");
  assert.deepEqual(Object.keys(minimalEnv({ PATH: "/bin", HOME: "/h", LANG: "C", AWS_SECRET: "x", [NAME]: "y" })).sort(), ["HOME", "LANG", "PATH"]);
});

test("the kojo binary gets the same minimal env", async () => {
  const secret = testSecret();
  const k = new KojoBin({ bin: "sh", env: { ...process.env, [NAME]: secret } });
  const r = await k.run(["-c", "printf '%s' \"$" + NAME + "\"; env | cut -d= -f1 | sort | tr '\\n' ' '"]);
  assert.equal(r.code, 0);
  assert.ok(!r.stdout.includes(secret), "secret not leaked");
  for (const name of r.stdout.trim().split(" ").filter(Boolean)) {
    assert.ok(["PATH", "HOME", "LANG", "KOJO_PLUGIN_DIR", "PWD", "SHLVL", "_", "OLDPWD"].includes(name), "unexpected var " + name);
  }
  const passed = new KojoBin({ bin: "sh", env: { ...process.env, [NAME]: secret }, envPassthrough: [NAME] });
  assert.equal((await passed.run(["-c", "printf '%s' \"$" + NAME + "\""])).stdout, secret);
});

test("relay and signing secret names are refused in envPassthrough", async () => {
  const req = { slot: "queue" as const, op: "x", payload: {} };
  const env = { ...process.env };
  for (const name of ["KOJO_RELAY_SECRET", "MY_SIGNING_KEY", "GH_WEBHOOK_SECRET", "HMAC_KEY"]) {
    await assert.rejects(runCommand("true", req, { env, envPassthrough: [name] }), /relay or signing secret/, name);
  }
  await assert.rejects(runCommand("true", req, { env, envPassthrough: ["CUSTOM_ONE"], protectedEnv: ["CUSTOM_ONE"] }), /relay or signing secret/);
  await assert.rejects(
    callAdapter("queue", { kind: "custom", command: "true", options: { envPassthrough: ["KOJO_RELAY_SECRET"] } }, "x", {}, { env }),
    /relay or signing secret/,
    "from adapters.<slot>.options.envPassthrough",
  );
  await assert.rejects(
    callAdapter("queue", { kind: "custom", command: "true", options: { envPassthrough: ["SIGN_WITH"], signingSecretEnv: "SIGN_WITH" } }, "x", {}, { env }),
    /relay or signing secret/,
    "the adapter's own signingSecretEnv",
  );
  assert.throws(() => new KojoBin({ bin: "sh", envPassthrough: ["KOJO_RELAY_SECRET"] }), /relay or signing secret/);
  assert.throws(() => new KojoBin({ bin: "sh", envPassthrough: ["TOKEN_X"], protectedEnv: ["TOKEN_X"] }), /relay or signing secret/);
  assert.equal(await runCommand(echo, req, { env: { ...process.env, [NAME]: "v" }, envPassthrough: [NAME] }), "v|path|home", "ordinary names still pass");
});

test("protectedEnv flows through CallOptions into createQueue, createRuntime and createTracker", async () => {
  const env = { ...process.env, HOOK_NAME: "v" };
  const ref: AdapterSlot = { kind: "custom", command: "true", options: { envPassthrough: ["HOOK_NAME"] } };
  const opts = { env, protectedEnv: ["HOOK_NAME"] };
  const q = createQueue(ref, "/nonexistent", opts);
  await assert.rejects(q.stopped(), /relay or signing secret/, "queue");
  const rt = createRuntime(ref, q, opts);
  await assert.rejects(rt.dispatch({ station: "maker", workItemId: "A-1", sha: "a".repeat(40), freshContext: false }), /relay or signing secret/, "runtime");
  const tr = createTracker(ref, "/nonexistent", opts);
  await assert.rejects(tr.post("A-1", "x"), /relay or signing secret/, "tracker");
  // Without the protected name the same call is fine, so the refusal comes from protectedEnv.
  const open = createQueue({ ...ref, command: "echo '{\"ok\":true,\"result\":true}'" }, "/nonexistent", { env });
  assert.equal(await open.stopped(), true);
});

test("protectedEnvOf collects --secret-env and every slot's signingSecretEnv, and startup refuses them", () => {
  const adapters: Record<string, AdapterSlot> = {
    queue: { kind: "custom", command: "true", options: { envPassthrough: ["B_SIGN_VALUE"] } },
    tracker: { kind: "custom", webhook: "https://hooks.example.com/t", options: { signingSecretEnv: "B_SIGN_VALUE" } },
    runtime: { kind: "manual" },
  };
  assert.deepEqual(protectedEnvOf(adapters, "MY_HOOK_TOKEN").sort(), ["B_SIGN_VALUE", "MY_HOOK_TOKEN", ...BUILTIN_SECRET_ENV].sort());
  assert.throws(() => assertSlotsSafe(adapters, protectedEnvOf(adapters, "MY_HOOK_TOKEN")), /adapters\.queue: .*B_SIGN_VALUE/);
  adapters["queue"] = { kind: "custom", command: "true", options: { envPassthrough: ["MY_HOOK_TOKEN"] } };
  assert.throws(() => assertSlotsSafe(adapters, protectedEnvOf(adapters, "MY_HOOK_TOKEN")), /MY_HOOK_TOKEN/);
  adapters["queue"] = { kind: "custom", command: "true", options: { envPassthrough: ["PLAIN_NAME"] } };
  assert.doesNotThrow(() => assertSlotsSafe(adapters, protectedEnvOf(adapters, "MY_HOOK_TOKEN")));
});

test("round 4 (N4): the edge KojoBin refuses every protectedEnvOf name, not only --secret-env", () => {
  const adapters: Record<string, AdapterSlot> = { tracker: { kind: "command", command: "x", options: { signingSecretEnv: "SLOT_HOOK_PASS" } } as AdapterSlot };
  assert.throws(() => kojoBinFor(adapters, "KOJO_RELAY_SECRET", { envPassthrough: ["SLOT_HOOK_PASS"] }), /SLOT_HOOK_PASS/);
  assert.throws(() => kojoBinFor(adapters, "KOJO_RELAY_SECRET", { envPassthrough: ["KOJO_RELAY_SECRET"] }), /KOJO_RELAY_SECRET/);
  assert.doesNotThrow(() => kojoBinFor(adapters, "KOJO_RELAY_SECRET", { envPassthrough: ["KOJO_PLUGIN_DIR"] }));
  // The old bootstrap list alone would have let the slot's signing secret through.
  assert.doesNotThrow(() => new KojoBin({ envPassthrough: ["SLOT_HOOK_PASS"], protectedEnv: ["KOJO_RELAY_SECRET"] }));
});

test("round 5 (N4): main() builds the runtime KojoBin with kojoBinFor, after the config is loaded", async () => {
  const src = await readFile(new URL("../src/index.ts", import.meta.url), "utf8");
  const load = src.indexOf("await loadEdgeConfig(");
  const rebuilt = src.indexOf("kojoBinFor(cfg.adapters");
  assert.ok(load > 0 && rebuilt > load, "kojoBinFor(cfg.adapters, ...) runs after loadEdgeConfig");
  assert.equal(src.match(/new KojoBin\(/g)?.length, 1, "the only plain KojoBin is the bootstrap one");
  assert.match(src, /kojo = kojoBinFor\(/, "the runtime KojoBin replaces the bootstrap one");
  const worker = src.indexOf("createRuntime(");
  assert.ok(worker > rebuilt, "everything that runs uses the rebuilt KojoBin");
});
