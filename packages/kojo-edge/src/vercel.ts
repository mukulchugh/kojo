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
import { constants } from "node:fs";
import { access, chmod, copyFile, mkdir, stat } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join, resolve } from "node:path";
import { assertSlotsSafe, protectedEnvOf, type CallOptions } from "./adapter.ts";
import { loadEdgeConfig } from "./config.ts";
import { KojoBin, type KojoLike } from "./kojo-bin.ts";
import { verifyLinearWebhook } from "./linear.ts";
import { DeliveredQueue, RedisDedup, UpstashRedis, verifyQStashSignature } from "./qstash.ts";
import { assertTopic, createQueue, type QueueClient } from "./queue.ts";
import { dedupKey, handleWebhook, MemoryDedup, normalize, protectMsFor, type DedupStore, type Headers, type RelayConfig } from "./relay.ts";
import { status } from "./server.ts";
import { isKnownTopic, TOPICS } from "./topics.ts";
import type { AdaptersConfig } from "./types.ts";
import { createRuntime, runOnce, workerHolder, type RunOnceResult, type RuntimeClient } from "./worker.ts";

export const RELAY_SECRET_ENV = "KOJO_RELAY_SECRET";

export interface VercelAppOptions {
  /** Default process.env. */
  env?: NodeJS.ProcessEnv;
  /** Project root of the deployed function. Default process.cwd(). */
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
  dedup: DedupStore;
}

function json(status: number, body: unknown): Response {
  return new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json", "cache-control": "no-store" } });
}

/**
 * The public base URL QStash delivers to (the JWT sub claim starts with it): KOJO_EDGE_PUBLIC_URL,
 * else https:// plus VERCEL_PROJECT_PRODUCTION_URL (set by Vercel). Undefined means refuse.
 */
export function publicBaseUrl(env: NodeJS.ProcessEnv): string | undefined {
  const set = env["KOJO_EDGE_PUBLIC_URL"];
  if (set && /^https:\/\/[^/\s]+/.test(set)) return set.replace(/\/+$/, "");
  const prod = env["VERCEL_PROJECT_PRODUCTION_URL"];
  if (prod && /^[A-Za-z0-9.-]+$/.test(prod)) return "https://" + prod;
  return undefined;
}

/** The URL a QStash URL group endpoint for topic must use. */
export function deliveryUrl(base: string, topic: string): string {
  return base + "/api/queue?topic=" + encodeURIComponent(topic);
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
  const cwd = o.cwd ?? process.cwd();
  const max = o.maxBodyBytes ?? 1024 * 1024;
  const callBase: CallOptions = {
    env,
    ...(o.fetch ? { fetch: o.fetch } : {}),
    ...(o.allowHttpLoopback ? { allowHttpLoopback: true } : {}),
  };
  let ctxP: Promise<Ctx> | undefined;

  async function build(): Promise<Ctx> {
    const repoRoot = resolve(cwd, env["KOJO_EDGE_REPO_ROOT"] || "deploy");
    // The kojo child gets PATH, HOME and LANG only; HOME points at the writable temp dir.
    const childEnv: NodeJS.ProcessEnv = { ...env, HOME: env["VERCEL"] === "1" || !env["HOME"] ? tmpdir() : env["HOME"] };
    let bin: string | undefined;
    const binPath = async (): Promise<string> => (bin ??= await ensureExecutable(env["KOJO_BIN"] || join(cwd, "bin", "kojo")));
    const adapters =
      o.adapters ??
      (await loadEdgeConfig(repoRoot, new KojoBin({ bin: await binPath(), cwd: repoRoot, env: childEnv, protectedEnv: protectedEnvOf({}, RELAY_SECRET_ENV) }))).adapters;
    const protectedEnv = protectedEnvOf(adapters, RELAY_SECRET_ENV);
    assertSlotsSafe(adapters, protectedEnv);
    const kojo = o.kojo ?? new KojoBin({ bin: await binPath(), cwd: repoRoot, env: childEnv, protectedEnv });
    if (adapters.queue.kind === "local" && !adapters.queue.command && !adapters.queue.webhook) {
      throw new Error("queue kind local needs a shared disk, which a Vercel function does not have; set adapters.queue.kind to upstash (QStash)");
    }
    const callOpts: CallOptions = { ...callBase, protectedEnv };
    const queue = createQueue(adapters.queue, repoRoot, callOpts);
    const redis = UpstashRedis.fromEnv(callOpts);
    const dedup = redis ? new RedisDedup(redis, protectMsFor(300)) : new MemoryDedup(undefined, undefined, { replayWindowSec: 300 });
    return { repoRoot, adapters, queue, kojo, runtime: createRuntime(adapters.runtime, queue, callOpts), dedup };
  }

  function ctx(): Promise<Ctx> {
    ctxP ??= build().catch((e: unknown) => {
      ctxP = undefined; // a later request retries the cold start
      throw e;
    });
    return ctxP;
  }

  function relayOf(c: Ctx): RelayConfig {
    return {
      secret: env[RELAY_SECRET_ENV],
      replayWindowSec: 300,
      dedup: c.dedup,
      queue: c.queue,
      ...(o.now ? { now: o.now } : {}),
    };
  }

  async function queueRoute(req: Request, url: URL, body: string): Promise<Response> {
    const topic = url.searchParams.get("topic") ?? "";
    try {
      assertTopic(topic);
    } catch {
      return json(400, { ok: false, error: "bad or missing ?topic=" });
    }
    if (!isKnownTopic(topic)) return json(400, { ok: false, error: "unknown topic " + topic });
    const base = publicBaseUrl(env);
    if (!base) return json(503, { ok: false, error: "set KOJO_EDGE_PUBLIC_URL (or deploy to production) so the QStash signature URL can be checked (fail closed)" });
    const nowSec = Math.floor((o.now ? o.now() : new Date()).getTime() / 1000);
    const check = verifyQStashSignature({
      signature: req.headers.get("upstash-signature") ?? undefined,
      body,
      url: deliveryUrl(base, topic),
      currentKey: env["QSTASH_CURRENT_SIGNING_KEY"],
      nextKey: env["QSTASH_NEXT_SIGNING_KEY"],
      nowSec,
    });
    if (!check.ok) return json(check.status, { ok: false, error: check.error });
    if (topic !== TOPICS.jobs) return json(200, { ok: true, topic, acked: true });
    const c = await ctx();
    let message: unknown;
    try {
      message = JSON.parse(body);
    } catch {
      await c.queue.publish(TOPICS.dead, { reason: "QStash delivery body is not JSON", topic }).catch(() => undefined);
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
      ...(o.now ? { now: () => Math.floor(o.now!().getTime() / 1000) } : {}),
    });
    return json(deliveryStatus(r), { ok: r.kind !== "stopped", result: r });
  }

  async function linearRoute(req: Request, body: string): Promise<Response> {
    const nowMs = (o.now ? o.now() : new Date()).getTime();
    const check = verifyLinearWebhook(env["LINEAR_WEBHOOK_SECRET"], body, req.headers.get("linear-signature") ?? undefined, nowMs);
    if (!check.ok) return json(check.status, { ok: false, error: check.error });
    const c = await ctx();
    const headers = headersOf(req);
    const envl = normalize("tracker", headers, body, check.payload, { idHeader: "linear-delivery", typeHeader: "linear-event", ...(o.now ? { now: o.now } : {}) });
    const key = dedupKey("tracker", envl.type, req.headers.get("linear-delivery") ?? "", body);
    if (await c.dedup.seen(key)) return json(200, { ok: true, duplicate: true, id: envl.id });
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
      return json(200, await status({ relay: relayOf(c), queue: c.queue, kojo: c.kojo, adapters: c.adapters }));
    }
    const hook = /^\/api\/webhook\/([a-z]+)$/.exec(path);
    if (path === "/api/queue" || path === "/api/linear" || hook) {
      if (req.method !== "POST") return json(405, { ok: false, error: "POST only" });
      const body = await bodyOf(req, max);
      if (body === null) return json(413, { ok: false, error: "body over " + String(max) + " bytes" });
      if (path === "/api/queue") return queueRoute(req, url, body);
      if (path === "/api/linear") return linearRoute(req, body);
      const c = await ctx();
      const r = await handleWebhook(relayOf(c), hook![1]!, headersOf(req), body);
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

