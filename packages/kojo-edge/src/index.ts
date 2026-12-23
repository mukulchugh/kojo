#!/usr/bin/env node
/**
 * kojo-edge CLI: serve | worker [--once] | check-ready. Every decision is made by kojo.
 */
import { readFile } from "node:fs/promises";
import { resolve } from "node:path";
import { parseArgs } from "node:util";
import { loadEdgeConfig } from "./config.ts";
import { KojoBin, kojoBinFor } from "./kojo-bin.ts";
import { assertSlotsSafe, protectedEnvOf } from "./adapter.ts";
import { createQueue, localQueueDir } from "./queue.ts";
import { isQStashKind } from "./qstash.ts";
import { FileDedup, MemoryDedup, parseReplayWindow } from "./relay.ts";
import { createEdgeServer } from "./server.ts";
import { checkReady } from "./sync.ts";
import type { GateVerdict } from "./types.ts";
import { createRuntime, runLoop, runOnce, workerHolder } from "./worker.ts";

export * from "./types.ts";
export * from "./kojo-bin.ts";
export * from "./queue.ts";
export * from "./relay.ts";
export * from "./worker.ts";
export * from "./sync.ts";
export * from "./server.ts";
export * from "./config.ts";
export * from "./adapter.ts";
export * from "./authority.ts";
export * from "./qstash.ts";
export * from "./linear.ts";
export * from "./topics.ts";
export * from "./vercel.ts";
export * from "./evidence.ts";

const USAGE = [
  "kojo-edge serve       [--repo-root DIR] [--port 8787] [--host 127.0.0.1] [--secret-env KOJO_RELAY_SECRET] [--signature-header x-kojo-signature] [--replay-window 300]",
  "kojo-edge worker      [--repo-root DIR] [--once] [--interval 2000] [--topic kojo.jobs] [--allow-unpinned]",
  "kojo-edge check-ready --snapshot FILE|- --sha SHA [--base B] [--flagged] [--verdicts FILE] [--critic-sha S] [--witness-sha S] [--sentinel-sha S]",
].join("\n");

async function readStdin(): Promise<string> {
  const chunks: Buffer[] = [];
  for await (const c of process.stdin) chunks.push(c as Buffer);
  return Buffer.concat(chunks).toString("utf8");
}

export async function main(argv: string[]): Promise<number> {
  const [cmd, ...rest] = argv;
  const { values } = parseArgs({
    args: rest,
    options: {
      "repo-root": { type: "string", default: "." },
      port: { type: "string", default: "8787" },
      host: { type: "string", default: "127.0.0.1" },
      "secret-env": { type: "string", default: "KOJO_RELAY_SECRET" },
      "signature-header": { type: "string", default: "x-kojo-signature" },
      "replay-window": { type: "string", default: "300" },
      once: { type: "boolean", default: false },
      interval: { type: "string", default: "2000" },
      topic: { type: "string", default: "kojo.jobs" },
      "allow-unpinned": { type: "boolean", default: false },
      snapshot: { type: "string" },
      sha: { type: "string" },
      base: { type: "string" },
      flagged: { type: "boolean", default: false },
      "critic-sha": { type: "string" },
      "witness-sha": { type: "string" },
      "sentinel-sha": { type: "string" },
      verdicts: { type: "string" },
    },
    strict: true,
  });
  const repoRoot = resolve(values["repo-root"]);
  // Bootstrap: enough to read the config. Rebuilt below with every protected name once slots are known.
  let kojo = new KojoBin({ cwd: repoRoot, protectedEnv: [values["secret-env"]] });

  if (cmd === "check-ready") {
    if (!values.snapshot || !values.sha) {
      console.error("FIX: pass --snapshot FILE (or -) and --sha SHA");
      return 2;
    }
    const text = values.snapshot === "-" ? await readStdin() : await readFile(values.snapshot, "utf8");
    let raw: unknown;
    try {
      raw = JSON.parse(text);
    } catch {
      raw = null;
    }
    let verdicts: GateVerdict[] = [];
    if (values.verdicts) {
      try {
        const v = JSON.parse(await readFile(values.verdicts, "utf8")) as unknown;
        const list = Array.isArray(v) ? v : (v as { verdicts?: unknown }).verdicts;
        if (!Array.isArray(list)) throw new Error("expected an array or {\"verdicts\": [...]}");
        verdicts = list as GateVerdict[];
      } catch (e) {
        console.log(JSON.stringify({ ok: false, code: 3, lines: ["UNKNOWN verdicts: " + (e as Error).message], fixes: ["pass --verdicts with GateVerdict JSON"] }, null, 2));
        return 3;
      }
    }
    const r = await checkReady(kojo, raw, {
      sha: values.sha,
      verdicts,
      flagged: values.flagged,
      ...(values.base ? { base: values.base } : {}),
      ...(values["critic-sha"] ? { criticSha: values["critic-sha"] } : {}),
      ...(values["witness-sha"] ? { witnessSha: values["witness-sha"] } : {}),
      ...(values["sentinel-sha"] ? { sentinelSha: values["sentinel-sha"] } : {}),
    }, repoRoot);
    console.log(JSON.stringify(r, null, 2));
    return r.code < 0 ? 3 : r.code;
  }

  if (cmd !== "serve" && cmd !== "worker") {
    console.error(USAGE);
    return 2;
  }
  const replayWindowSec = parseReplayWindow(values["replay-window"]);
  const cfg = await loadEdgeConfig(repoRoot, kojo);
  kojo = kojoBinFor(cfg.adapters, values["secret-env"], { cwd: repoRoot });
  // The relay secret's name and every slot's signingSecretEnv never reach a child process,
  // whichever slot names them. Checked once here, and again on every call through CallOptions.
  const protectedEnv = protectedEnvOf(cfg.adapters, values["secret-env"]);
  assertSlotsSafe(cfg.adapters, protectedEnv);
  const callOpts = { protectedEnv };
  const queue = createQueue(cfg.adapters.queue, repoRoot, callOpts);

  if (cmd === "serve") {
    const dedup = queue.kind === "local" ? new FileDedup(resolve(localQueueDir(cfg.adapters.queue, repoRoot), "dedup"), { replayWindowSec }) : new MemoryDedup(undefined, undefined, { replayWindowSec });
    const server = createEdgeServer({
      queue,
      kojo,
      adapters: cfg.adapters,
      relay: {
        secret: process.env[values["secret-env"]],
        signatureHeader: values["signature-header"].toLowerCase(),
        replayWindowSec,
        dedup,
        queue,
      },
    });
    const port = Number.parseInt(values.port, 10);
    await new Promise<void>((r) => server.listen(port, values.host, r));
    console.log("kojo-edge listening on http://" + values.host + ":" + String(port) + " (queue " + queue.kind + ")");
    if (!process.env[values["secret-env"]]) console.log("WARN  " + values["secret-env"] + " is not set: every webhook is refused (fail closed)");
    return await new Promise<number>(() => undefined);
  }

  if (isQStashKind(queue.kind)) {
    console.error("FIX: queue kind " + queue.kind + " delivers by push; deploy packages/kojo-edge to Vercel and point the kojo.jobs URL group at /api/queue?topic=kojo.jobs");
    return 2;
  }
  const wcfg = {
    queue,
    kojo,
    runtime: createRuntime(cfg.adapters.runtime, queue, callOpts),
    repoRoot,
    holder: workerHolder(),
    topic: values.topic,
    requirePinnedGuard: !values["allow-unpinned"],
    governance: cfg.governance,
    planning: () => cfg.planning,
  };
  if (values.once) {
    const r = await runOnce(wcfg);
    console.log(JSON.stringify(r, null, 2));
    return r.kind === "dispatched" || r.kind === "idle" ? 0 : 1;
  }
  const ac = new AbortController();
  process.on("SIGINT", () => ac.abort());
  process.on("SIGTERM", () => ac.abort());
  await runLoop(wcfg, {
    intervalMs: Number.parseInt(values.interval, 10),
    signal: ac.signal,
    onResult: (r) => {
      if (r.kind !== "idle") console.log(JSON.stringify(r));
    },
  });
  return 0;
}

const entry = process.argv[1] ?? "";
if (entry.endsWith("index.ts") || entry.endsWith("index.js") || entry.endsWith("kojo-edge")) {
  main(process.argv.slice(2)).then(
    (code) => process.exit(code),
    (e: unknown) => {
      console.error("FAIL  " + (e as Error).message);
      process.exit(1);
    },
  );
}
