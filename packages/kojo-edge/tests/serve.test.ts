/**
 * serve: a queue command that lists the relay secret's env name in envPassthrough is refused at
 * startup, and the secret never reaches the child. kojo.json's schema currently allows only
 * scalar adapter options, so the real binary rejects an envPassthrough array before the edge
 * sees it. These tests use a stand-in binary that accepts any config, to prove the edge's own
 * check holds even if the schema later allows arrays.
 */
import assert from "node:assert/strict";
import { spawn } from "node:child_process";
import { existsSync } from "node:fs";
import { readFile, writeFile } from "node:fs/promises";
import { join } from "node:path";
import { test } from "node:test";
import { fileURLToPath } from "node:url";
import { chmod } from "node:fs/promises";
import { kojoRepo, realKojo, testSecret, tmp } from "./helpers.ts";

/** A kojo stand-in whose `config` always succeeds, so the edge reads kojo.json as written. */
async function acceptAllKojo(): Promise<string> {
  const p = join(await tmp(), "kojo");
  await writeFile(p, "#!/bin/sh\nexit 0\n");
  await chmod(p, 0o755);
  return p;
}

const entry = fileURLToPath(new URL("../src/index.ts", import.meta.url));

async function withQueue(repo: string, queue: Record<string, unknown>): Promise<void> {
  const p = join(repo, "kojo.json");
  const cfg = JSON.parse(await readFile(p, "utf8")) as { adapters?: Record<string, unknown> };
  cfg.adapters = { ...(cfg.adapters ?? {}), queue };
  await writeFile(p, JSON.stringify(cfg, null, 2));
}

function serve(kojoBin: string, repo: string, args: string[], env: Record<string, string>): Promise<{ code: number | null; out: string }> {
  return new Promise((resolve, reject) => {
    const p = spawn(process.execPath, [entry, "serve", "--repo-root", repo, "--port", "0", ...args], {
      env: { PATH: process.env["PATH"] ?? "", HOME: process.env["HOME"] ?? "", KOJO_BIN: kojoBin, ...env },
      stdio: ["ignore", "pipe", "pipe"],
    });
    let out = "";
    p.stdout.setEncoding("utf8").on("data", (d: string) => (out += d));
    p.stderr.setEncoding("utf8").on("data", (d: string) => (out += d));
    p.on("error", reject);
    // A server that started is a failure for these tests: stop it and report.
    const t = setTimeout(() => {
      out += "\n(still running: killed)";
      p.kill("SIGKILL");
    }, 15000);
    p.on("close", (code) => {
      clearTimeout(t);
      resolve({ code, out });
    });
  });
}

test("serve --secret-env MY_HOOK_TOKEN refuses a queue command that passes MY_HOOK_TOKEN through", async () => {
  const repo = await kojoRepo(realKojo());
  const dump = join(await tmp(), "child-env.txt");
  const secret = testSecret();
  await withQueue(repo, {
    kind: "custom",
    command: "env > " + dump,
    options: { envPassthrough: ["MY_HOOK_TOKEN"] },
  });
  const r = await serve(await acceptAllKojo(), repo, ["--secret-env", "MY_HOOK_TOKEN"], { MY_HOOK_TOKEN: secret });
  assert.equal(r.code, 1, r.out);
  assert.match(r.out, /adapters\.queue: envPassthrough may not name a relay or signing secret \(MY_HOOK_TOKEN\)/);
  assert.equal(r.out.includes(secret), false, "the secret is never printed");
  assert.equal(existsSync(dump), false, "the queue command never ran, so the secret never reached a child");
});

test("a signingSecretEnv named by one slot is refused in every other slot's passthrough", async () => {
  const repo = await kojoRepo(realKojo());
  const dump = join(await tmp(), "child-env.txt");
  const secret = testSecret();
  await withQueue(repo, { kind: "custom", command: "env > " + dump, options: { envPassthrough: ["TRACKER_SIGN_VALUE"] } });
  const p = join(repo, "kojo.json");
  const cfg = JSON.parse(await readFile(p, "utf8")) as { adapters: Record<string, unknown> };
  cfg.adapters["tracker"] = { kind: "custom", webhook: "https://hooks.example.com/t", options: { signingSecretEnv: "TRACKER_SIGN_VALUE" } };
  await writeFile(p, JSON.stringify(cfg, null, 2));
  const r = await serve(await acceptAllKojo(), repo, [], { TRACKER_SIGN_VALUE: secret });
  assert.equal(r.code, 1, r.out);
  assert.match(r.out, /adapters\.queue: .*TRACKER_SIGN_VALUE/);
  assert.equal(existsSync(dump), false);
  assert.equal(r.out.includes(secret), false);
});
