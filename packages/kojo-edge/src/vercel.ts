/**
 * Vercel Functions entry for the edge (Node.js runtime, web-standard fetch handler).
 *
 * Routes (each api/*.ts file default-exports vercelApp()):
 *   GET  /api/health                  liveness, no config read
 *   GET  /api/status                  kojo version, STOP flag, adapter kinds
 *   POST /api/webhook/:slot           HMAC relay (KOJO_RELAY_SECRET), publishes kojo.<slot>.<type>
 *   POST /api/linear                  Linear webhook (LINEAR_WEBHOOK_SECRET), publishes kojo.tracker.<type>
 *   POST /api/queue?topic=<topic>     QStash delivery (Upstash-Signature); kojo.jobs runs one worker step
 *
 * A function has a read-only disk (only the OS temp dir is writable) and no state between
 * instances, so: the queue must be qstash/upstash (or a command/webhook queue), leases, STOP and
 * dedup live in Upstash Redis, and the bundled kojo binary is copied to the temp dir when the
 * bundle did not keep its exec bit. Every decision is still made by the kojo binary.
 */
import { constants, existsSync } from "node:fs";
import { access, chmod, copyFile, mkdir, stat } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { assertSlotsSafe, protectedEnvOf, type CallOptions } from "./adapter.ts";
import { governanceFrom, type Governance } from "./authority.ts";
import { loadEdgeConfig } from "./config.ts";
import { planningFrom, type PlanningPolicy } from "./evidence.ts";
import { KojoBin, type KojoLike } from "./kojo-bin.ts";
import { verifyLinearWebhook } from "./linear.ts";
import { DeliveredQueue, deliveryUrl, publicBaseUrl, RedisDedup, UpstashRedis, verifyQStashSignature } from "./qstash.ts";
import { assertTopic, createQueue, type QueueClient } from "./queue.ts";
import { dedupKey, handleWebhook, normalize, protectMsFor, type DedupStore, type Headers, type RelayConfig } from "./relay.ts";
import { status } from "./server.ts";
import { isKnownTopic, TOPICS } from "./topics.ts";
import type { AdaptersConfig } from "./types.ts";
import { createRuntime, runOnce, workerHolder, type RunOnceResult, type RuntimeClient } from "./worker.ts";

export { deliveryUrl, publicBaseUrl };

export const RELAY_SECRET_ENV = "KOJO_RELAY_SECRET";

/**
 * The package folder, from this module's own URL (src/vercel.ts sits one level down). In a
 * deployed function this is where vercel.json includeFiles puts bin/kojo and deploy/, which is
 * not always process.cwd(): a project with a Root Directory can run with cwd at the repo root.
 */
export const PKG_DIR = fileURLToPath(new URL("..", import.meta.url));

/**
 * Static references so Vercel's file tracer bundles these files even if includeFiles misses
 * them. The function reads them through bundledPath, never through these URLs directly.
 */
export const BUNDLED_FILES = [
  new URL("../bin/kojo", import.meta.url),
  new URL("../deploy/kojo.json", import.meta.url),
  new URL("../deploy/AGENTS.md", import.meta.url),
  new URL("../deploy/docs/decisions/README.md", import.meta.url),
];

/** The first candidate that exists, or undefined. */
export function firstExisting(candidates: readonly string[]): string | undefined {
  return candidates.find((c) => existsSync(c));
}

/**
 * Where a bundled file is: next to the package (from the module URL), else under cwd, else
 * under cwd/packages/kojo-edge (a function whose cwd is the repo root).
 */
export function bundledCandidates(rel: string, pkgDir: string, cwd: string = process.cwd()): string[] {
  return [...new Set([join(pkgDir, rel), join(cwd, rel), join(cwd, "packages", "kojo-edge", rel)])];
}

/**
 * Absolute filesystem paths in a message become <path>, so no caller ever sees the function's
 * file layout (for example /var/task/...). Route paths such as /api/queue are left alone.
 */
export function scrubPaths(text: string): string {
  return text.replace(/(^|[^A-Za-z0-9_./:-])\/(?:var|tmp|home|workspace|usr|opt|root|proc|etc|srv|mnt|vercel|private|Users)\/[^\s'"),\]}]*/g, "$1<path>");
}

/** A secret counts as set only when it has a non-space character. */
export function secretSet(v: string | undefined): v is string {
  return typeof v === "string" && v.trim().length > 0;
}

export interface VercelAppOptions {
  /** Default process.env. */
  env?: NodeJS.ProcessEnv;
  /** Package folder of the deployed function. Default PKG_DIR (from this module's URL). */
  cwd?: string;
  /** Tests: fetch stand-in for QStash, Redis and Linear. */
  fetch?: CallOptions["fetch"];
  /** Tests: allow http to 127.0.0.1 for the built-in clients. */
  allowHttpLoopback?: boolean;
  /** Tests: a kojo stand-in. Default: the bundled binary at bin/kojo (or KOJO_BIN). */
  kojo?: KojoLike;
  /** Tests: adapters to use instead of reading kojo.json through kojo config. */
  adapters?: AdaptersConfig;
  now?: () => Date;
  maxBodyBytes?: number;
}

export interface EdgeApp {
  fetch(request: Request): Promise<Response>;
}

interface Ctx {
  repoRoot: string;
  adapters: AdaptersConfig;
  queue: QueueClient;
  kojo: KojoLike;
  runtime: RuntimeClient;
  planning: PlanningPolicy;
  governance: Governance;
  /** Undefined when Upstash Redis is not configured: webhook routes then refuse (fail closed). */
  dedup: DedupStore | undefined;
}

function json(status: number, body: unknown): Response {
  return new Response(scrubPaths(JSON.stringify(body)), { status, headers: { "content-type": "application/json", "cache-control": "no-store" } });
}

/**
 * The bundled binary, runnable. A bundle may drop the exec bit and is read-only, so a copy goes
 * to <scratch>/kojo with mode 0755 when the original cannot be executed.
 */
export async function ensureExecutable(bin: string, scratch: string = join(tmpdir(), "kojo-edge-bin")): Promise<string> {
  try {
    await access(bin, constants.X_OK);
    return bin;
  } catch {
    // not executable here: copy below
  }
  await stat(bin); // throws a clear ENOENT when the bundle has no binary at all
  await mkdir(scratch, { recursive: true });
  const out = join(scratch, "kojo");
  await copyFile(bin, out);
  await chmod(out, 0o755);
  return out;
}

function headersOf(r: Request): Headers {
  const h: Headers = {};
  r.headers.forEach((v, k) => {
    h[k.toLowerCase()] = v;
  });
  return h;
}

async function bodyOf(r: Request, max: number): Promise<string | null> {
  const len = Number(r.headers.get("content-length") ?? "0");
  if (Number.isFinite(len) && len > max) return null;
  const text = await r.text();
  return Buffer.byteLength(text) > max ? null : text;
}

/** One worker step's HTTP answer. stopped is 503 so QStash keeps the job and retries later. */
export function deliveryStatus(r: RunOnceResult): number {
  return r.kind === "stopped" ? 503 : 200;
}

export function createVercelApp(o: VercelAppOptions = {}): EdgeApp {
  const env = o.env ?? process.env;
  const root = o.cwd ?? PKG_DIR;
  const max = o.maxBodyBytes ?? 1024 * 1024;
  const callBase: CallOptions = {
    env,
    ...(o.fetch ? { fetch: o.fetch } : {}),
    ...(o.allowHttpLoopback ? { allowHttpLoopback: true } : {}),
  };
  let ctxP: Promise<Ctx> | undefined;

  async function build(): Promise<Ctx> {
    const repoRoot = env["KOJO_EDGE_REPO_ROOT"]
      ? resolve(root, env["KOJO_EDGE_REPO_ROOT"])
      : (firstExisting(bundledCandidates(join("deploy", "kojo.json"), root).map((f) => resolve(f, ".."))) ?? join(root, "deploy"));
    // The kojo child gets PATH, HOME and LANG only; HOME points at the writable temp dir.
    const childEnv: NodeJS.ProcessEnv = { ...env, HOME: env["VERCEL"] === "1" || !env["HOME"] ? tmpdir() : env["HOME"] };
    let bin: string | undefined;
    const binPath = async (): Promise<string> => {
      if (bin) return bin;
      const found = env["KOJO_BIN"] || firstExisting(bundledCandidates(join("bin", "kojo"), root));
      if (!found) throw new Error("kojo binary missing from the function bundle (expected bin/kojo in the package; check vercel.json includeFiles and the build log)");
      bin = await ensureExecutable(found);
      return bin;
    };
    const { adapters, planning, governance } = o.adapters
      ? { adapters: o.adapters, planning: planningFrom({ adapters: o.adapters }), governance: governanceFrom({}) }
      : await loadEdgeConfig(repoRoot, new KojoBin({ bin: await binPath(), cwd: repoRoot, env: childEnv, protectedEnv: protectedEnvOf({}, RELAY_SECRET_ENV) }));
    const protectedEnv = protectedEnvOf(adapters, RELAY_SECRET_ENV);
    assertSlotsSafe(adapters, protectedEnv);
    const kojo = o.kojo ?? new KojoBin({ bin: await binPath(), cwd: repoRoot, env: childEnv, protectedEnv });
    if (adapters.queue.kind === "local" && !adapters.queue.command && !adapters.queue.webhook) {
      throw new Error("queue kind local needs a shared disk, which a Vercel function does not have; set adapters.queue.kind to upstash (QStash)");
    }
    const callOpts: CallOptions = { ...callBase, protectedEnv };
    const queue = createQueue(adapters.queue, repoRoot, callOpts);
    const redis = UpstashRedis.fromEnv(callOpts);
    const dedup = redis ? new RedisDedup(redis, protectMsFor(300)) : undefined;
    return { repoRoot, adapters, queue, kojo, runtime: createRuntime(adapters.runtime, queue, callOpts), planning, governance, dedup };
  }

  function ctx(): Promise<Ctx> {
    ctxP ??= build().catch((e: unknown) => {
      ctxP = undefined; // a later request retries the cold start
      throw e;
    });
    return ctxP;
  }

  const NO_DEDUP = json.bind(null, 503, {
    ok: false,
    error: "UPSTASH_REDIS_REST_URL and UPSTASH_REDIS_REST_TOKEN are not set: webhook dedup needs a shared store on Vercel (fail closed)",
  });

  function relayOf(c: Ctx, dedup: DedupStore): RelayConfig {
    return {
      secret: secretSet(env[RELAY_SECRET_ENV]) ? env[RELAY_SECRET_ENV] : undefined,
      replayWindowSec: 300,
      dedup,
      queue: c.queue,
      ...(o.now ? { now: o.now } : {}),
    };
  }

  async function queueRoute(req: Request, url: URL, body: string): Promise<Response> {
    const topics = url.searchParams.getAll("topic");
    const topic = topics[0] ?? "";
    const base = publicBaseUrl(env);
    if (!base) return json(503, { ok: false, error: "set KOJO_EDGE_PUBLIC_URL (or deploy to production) so the QStash signature URL can be checked (fail closed)" });
    const nowSec = Math.floor((o.now ? o.now() : new Date()).getTime() / 1000);
    const check = verifyQStashSignature({
      signature: req.headers.get("upstash-signature") ?? undefined,
      body,
      url: deliveryUrl(base, topic),
      currentKey: secretSet(env["QSTASH_CURRENT_SIGNING_KEY"]) ? env["QSTASH_CURRENT_SIGNING_KEY"] : undefined,
      nextKey: secretSet(env["QSTASH_NEXT_SIGNING_KEY"]) ? env["QSTASH_NEXT_SIGNING_KEY"] : undefined,
      nowSec,
    });
    if (!check.ok) return json(check.status, { ok: false, error: check.error });
    if (topics.length > 1) return json(400, { ok: false, error: "more than one ?topic=" });
    try {
      assertTopic(topic);
    } catch {
      return json(400, { ok: false, error: "bad or missing ?topic=" });
    }
    if (!isKnownTopic(topic)) return json(400, { ok: false, error: "unknown topic " + topic });
    let message: unknown;
    let isJson = true;
    try {
      message = JSON.parse(body);
    } catch {
      isJson = false;
    }
    const claimed = (message as { topic?: unknown } | null | undefined)?.topic;
    if (typeof claimed === "string" && claimed !== topic) return json(400, { ok: false, error: "body topic does not match ?topic=" });
    if (topic !== TOPICS.jobs) return json(200, { ok: true, topic, acked: true });
    const c = await ctx();
    if (!isJson) {
      // Not "topic": this record is itself delivered to ?topic=kojo.dead, where a different body topic is refused.
      await c.queue.publish(TOPICS.dead, { reason: "QStash delivery body is not JSON", sourceTopic: topic }).catch(() => undefined);
      return json(200, { ok: true, result: { kind: "invalid", error: "body is not JSON" } });
    }
    const r = await runOnce({
      queue: new DeliveredQueue(c.queue, topic, message),
      kojo: c.kojo,
      runtime: c.runtime,
      repoRoot: c.repoRoot,
      holder: workerHolder(),
      topic,
      requirePinnedGuard: env["KOJO_EDGE_REQUIRE_PINNED_GUARD"] === "1",
      planning: () => c.planning,
      governance: c.governance,
      ...(o.now ? { now: () => Math.floor(o.now!().getTime() / 1000) } : {}),
    });
    return json(deliveryStatus(r), { ok: r.kind !== "stopped", result: r });
  }

  async function linearRoute(req: Request, body: string): Promise<Response> {
    const nowMs = (o.now ? o.now() : new Date()).getTime();
    const check = verifyLinearWebhook(env["LINEAR_WEBHOOK_SECRET"], body, req.headers.get("linear-signature") ?? undefined, nowMs);
    if (!check.ok) return json(check.status, { ok: false, error: check.error });
    const c = await ctx();
    if (!c.dedup) return NO_DEDUP();
    // Linear signs only the raw body, so id, type, topic and dedup key come from the body alone.
    // The Linear-Delivery and Linear-Event headers are unsigned and never read.
    const envl = normalize("tracker", {}, body, check.payload, o.now ? { now: o.now } : {});
    const key = dedupKey("tracker", envl.type, "", body);
    if (await c.dedup.seen(key)) return json(200, { ok: true, duplicate: true, id: envl.id, topic: envl.topic });
    try {
      await c.queue.publish(envl.topic, envl);
    } catch (e) {
      await c.dedup.forget(key);
      return json(502, { ok: false, error: "queue publish failed: " + (e as Error).message });
    }
    return json(202, { ok: true, id: envl.id, topic: envl.topic });
  }

  async function route(req: Request): Promise<Response> {
    const url = new URL(req.url);
    const path = url.pathname.replace(/\/+$/, "");
    if (path === "/api/health") {
      return req.method === "GET" ? json(200, { ok: true }) : json(405, { ok: false, error: "GET only" });
    }
    if (path === "/api/status") {
      if (req.method !== "GET") return json(405, { ok: false, error: "GET only" });
      const c = await ctx();
      return json(200, await status({ relay: relayOf(c, c.dedup ?? { seen: async () => true, forget: async () => undefined }), queue: c.queue, kojo: c.kojo, adapters: c.adapters }));
    }
    const hook = /^\/api\/webhook\/([a-z]+)$/.exec(path);
    if (path === "/api/queue" || path === "/api/linear" || hook) {
      if (req.method !== "POST") return json(405, { ok: false, error: "POST only" });
      const body = await bodyOf(req, max);
      if (body === null) return json(413, { ok: false, error: "body over " + String(max) + " bytes" });
      if (path === "/api/queue") return queueRoute(req, url, body);
      if (path === "/api/linear") return linearRoute(req, body);
      const c = await ctx();
      if (!c.dedup) return NO_DEDUP();
      const r = await handleWebhook(relayOf(c, c.dedup), hook![1]!, headersOf(req), body);
      return json(r.status, r.body);
    }
    return json(404, { ok: false, error: "not found" });
  }

  return {
    async fetch(req: Request): Promise<Response> {
      try {
        return await route(req);
      } catch (e) {
        return json(500, { ok: false, error: (e as Error).message });
      }
    },
  };
}

let shared: EdgeApp | undefined;

/** The one app per function instance (config, queue and kojo are read once, on first use). */
export function vercelApp(): EdgeApp {
  shared ??= createVercelApp();
  return shared;
}

