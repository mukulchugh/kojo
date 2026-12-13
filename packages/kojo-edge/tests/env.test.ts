import assert from "node:assert/strict";
import { test } from "node:test";
import { callAdapter, minimalEnv, runCommand } from "../src/adapter.ts";
import { KojoBin } from "../src/kojo-bin.ts";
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
