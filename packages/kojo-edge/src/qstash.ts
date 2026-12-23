/**
 * Upstash QStash queue client. No SDK: plain fetch against the QStash REST API.
 *
 * - publish: POST {QSTASH_URL}/v2/publish/{destination} with "Authorization: Bearer {QSTASH_TOKEN}".
 *   options.publishMode picks the destination: "grouped" (default) is the QStash URL group named
 *   after the topic (kojo.jobs may use a stationTopic.<station> group); "direct" is this edge's own
 *   /api/queue?topic=<topic> URL, which needs no URL group and goes into the path unencoded.
 * - delivery: QStash pushes each message to an HTTPS endpoint (the Vercel route /api/queue).
 *   The edge checks the Upstash-Signature JWT with verifyQStashSignature before it reads the
 *   message, and the worker gets that one message through DeliveredQueue. next() never polls.
 * - leases, the STOP flag and relay dedup live in Upstash Redis (REST), because a Vercel
 *   function has no shared disk. Without UPSTASH_REDIS_REST_URL and UPSTASH_REDIS_REST_TOKEN
 *   every lease and STOP check fails, so nothing is dispatched (fail closed).
 */
import { createHash, createHmac, timingSafeEqual } from "node:crypto";
import { AdapterError, webhookAllowed, type CallOptions } from "./adapter.ts";
import { assertTopic, leaseFileName, type QueueClient } from "./queue.ts";
import type { DedupStore } from "./relay.ts";
import { TOPICS } from "./topics.ts";
import { isStation, STATIONS, type AdapterSlot, type BranchLease } from "./types.ts";

/** Upstash's global QStash endpoint. Set QSTASH_URL to the regional URL the console shows. */
export const DEFAULT_QSTASH_URL = "https://qstash.upstash.io";

/** Queue kinds served by QStashQueue when no command or webhook is set. upstash is the catalog name. */
export const QSTASH_KINDS = ["qstash", "upstash"] as const;

export function isQStashKind(kind: string): boolean {
  return (QSTASH_KINDS as readonly string[]).includes(kind);
}

type FetchLike = (input: string, init: RequestInit) => Promise<Response>;

function fetchOf(opts: CallOptions): FetchLike {
  return opts.fetch ?? ((input, init) => fetch(input, init));
}

function envOf(opts: CallOptions): NodeJS.ProcessEnv {
  return opts.env ?? process.env;
}

function needHttps(url: string, what: string, opts: CallOptions): string {
  if (!webhookAllowed(url, opts.allowHttpLoopback)) throw new AdapterError(what + " must be an https URL");
  return url.replace(/\/+$/, "");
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

/** Where QStash delivers a topic: the signature is bound to this exact URL. */
export function deliveryUrl(base: string, topic: string): string {
  return base + "/api/queue?topic=" + encodeURIComponent(topic);
}

/** https://host[:port], trailing slashes allowed: no path, query, fragment, credentials or spaces. */
const CLEAN_ORIGIN = /^https:\/\/[A-Za-z0-9.-]+(:\d{1,5})?\/*$/;

/** publicBaseUrl for publishing: a set but unclean KOJO_EDGE_PUBLIC_URL is refused, never skipped. */
function directBase(env: NodeJS.ProcessEnv): string {
  const set = env["KOJO_EDGE_PUBLIC_URL"];
  const base = !set || CLEAN_ORIGIN.test(set) ? publicBaseUrl(env) : undefined;
  if (!base || !URL.canParse(base)) {
    throw new AdapterError("direct publish has no usable edge URL, nothing sent. FIX: set KOJO_EDGE_PUBLIC_URL to https://<edge-host> with no path, query or credentials, or unset it on a Vercel production deployment");
  }
  return base;
}

export type PublishMode = "direct" | "grouped";

const STATION_KEY = "stationTopic.";

/** A URL group name from config. ".." and "." would be rewritten as path segments of the publish URL. */
function isGroupName(v: unknown): v is string {
  if (typeof v !== "string" || v === "." || v.includes("..")) return false;
  try {
    assertTopic(v);
    return true;
  } catch {
    return false;
  }
}

function publishConfig(options: Record<string, unknown>): { mode: PublishMode; stationTopics: ReadonlyMap<string, string> } {
  const mode = options["publishMode"] === undefined ? "grouped" : options["publishMode"];
  if (mode !== "direct" && mode !== "grouped") {
    throw new AdapterError('bad adapters.queue.options.publishMode. FIX: set it to "direct" or "grouped" in kojo.json');
  }
  const stationTopics = new Map<string, string>();
  for (const [key, group] of Object.entries(options)) {
    if (!key.startsWith(STATION_KEY)) continue;
    const at = "adapters.queue.options." + key;
    const station = key.slice(STATION_KEY.length);
    if (mode === "direct") throw new AdapterError(at + ' does nothing in direct mode. FIX: remove it, or set publishMode to "grouped"');
    if (!isStation(station)) throw new AdapterError(at + " names no station. FIX: use one of " + STATIONS.join(", "));
    if (!isGroupName(group)) throw new AdapterError(at + ' is not a URL group name. FIX: use letters, digits, "_", "-" and single "."');
    stationTopics.set(station, group);
  }
  return { mode, stationTopics };
}

/** The station a payload names: a StationJob's job.station, else station. */
function stationOf(payload: unknown): unknown {
  const p = payload as { job?: { station?: unknown } | null; station?: unknown } | null | undefined;
  return p?.job?.station ?? p?.station;
}

/** Minimal Upstash Redis REST client: one command per POST, body is the command as a JSON array. */
export class UpstashRedis {
  readonly url: string;
  readonly #token: string;
  readonly #fetch: FetchLike;
  readonly timeoutMs: number;

  constructor(url: string, token: string, opts: CallOptions = {}) {
    this.url = needHttps(url, "UPSTASH_REDIS_REST_URL", opts);
    this.#token = token;
    this.#fetch = fetchOf(opts);
    this.timeoutMs = opts.timeoutMs ?? 10000;
  }

  /** From UPSTASH_REDIS_REST_URL and UPSTASH_REDIS_REST_TOKEN, or undefined when either is unset. */
  static fromEnv(opts: CallOptions = {}): UpstashRedis | undefined {
    const env = envOf(opts);
    const url = env["UPSTASH_REDIS_REST_URL"];
    const token = env["UPSTASH_REDIS_REST_TOKEN"];
    if (!url || !token || url.trim().length === 0 || token.trim().length === 0) return undefined;
    return new UpstashRedis(url, token, opts);
  }

  async command(args: readonly (string | number)[]): Promise<unknown> {
    let res: Response;
    try {
      res = await this.#fetch(this.url, {
        method: "POST",
        headers: { authorization: "Bearer " + this.#token, "content-type": "application/json" },
        body: JSON.stringify(args),
        signal: AbortSignal.timeout(this.timeoutMs),
        redirect: "error",
      });
    } catch (e) {
      throw new AdapterError("redis unreachable: " + (e as Error).message);
    }
    const text = await res.text();
    let v: unknown;
    try {
      v = JSON.parse(text);
    } catch {
      throw new AdapterError("redis returned " + String(res.status) + " with a non-JSON body");
    }
    const o = (typeof v === "object" && v !== null ? v : {}) as { result?: unknown; error?: unknown };
    if (!res.ok || typeof o.error === "string") {
      throw new AdapterError("redis returned " + String(res.status) + ": " + (typeof o.error === "string" ? o.error : "error").slice(0, 200));
    }
    if (!("result" in o)) throw new AdapterError("redis reply has no result");
    return o.result;
  }
}

const NO_REDIS =
  "UPSTASH_REDIS_REST_URL and UPSTASH_REDIS_REST_TOKEN are not set: leases and the STOP flag need a shared store on Vercel (fail closed)";

/** Take the lease when it is free or already ours; the key expires with the lease. */
const ACQUIRE_LUA =
  "local v = redis.call('GET', KEYS[1]) " +
  "if v == false or v == ARGV[1] then redis.call('SET', KEYS[1], ARGV[1], 'PX', ARGV[2]) return 1 end " +
  "return 0";

/** Delete the lease only while it is still ours. */
const RELEASE_LUA = "if redis.call('GET', KEYS[1]) == ARGV[1] then return redis.call('DEL', KEYS[1]) end return 0";

export class QStashQueue implements QueueClient {
  readonly kind: string;
  readonly baseUrl: string;
  readonly keyPrefix: string;
  readonly retries: number | undefined;
  readonly redis: UpstashRedis | undefined;
  readonly publishMode: PublishMode;
  readonly stationTopics: ReadonlyMap<string, string>;
  readonly #opts: CallOptions;

  constructor(ref: AdapterSlot, opts: CallOptions = {}) {
    this.kind = ref.kind;
    this.#opts = opts;
    const env = envOf(opts);
    this.baseUrl = needHttps(env["QSTASH_URL"] || DEFAULT_QSTASH_URL, "QSTASH_URL", opts);
    const p = ref.options?.["keyPrefix"];
    this.keyPrefix = typeof p === "string" && /^[A-Za-z0-9:._-]{1,64}$/.test(p) ? p : "kojo";
    const r = ref.options?.["retries"];
    this.retries = typeof r === "number" && Number.isInteger(r) && r >= 0 && r <= 10 ? r : undefined;
    const publish = publishConfig(ref.options ?? {});
    this.publishMode = publish.mode;
    this.stationTopics = publish.stationTopics;
    this.redis = UpstashRedis.fromEnv(opts);
  }

  /** The part of the publish URL after /v2/publish/. */
  private destination(topic: string, payload: unknown): string {
    // QStash answers 400 "invalid scheme" to a percent-encoded URL destination.
    if (this.publishMode === "direct") return deliveryUrl(directBase(envOf(this.#opts)), topic);
    // Only jobs are routed: kojo.manual and kojo.dispatched records carry job.station too.
    const station = topic === TOPICS.jobs ? stationOf(payload) : undefined;
    const group = typeof station === "string" ? this.stationTopics.get(station) : undefined;
    return encodeURIComponent(group ?? topic);
  }

  private store(): UpstashRedis {
    if (!this.redis) throw new AdapterError(NO_REDIS);
    return this.redis;
  }

  leaseKey(branch: string): string {
    return this.keyPrefix + ":lease:" + leaseFileName(branch);
  }

  stopKey(): string {
    return this.keyPrefix + ":stop";
  }

  async publish(topic: string, payload: unknown): Promise<void> {
    assertTopic(topic);
    const token = envOf(this.#opts)["QSTASH_TOKEN"];
    if (!token || token.trim().length === 0) throw new AdapterError("QSTASH_TOKEN is not set (fail closed)");
    const headers: Record<string, string> = { authorization: "Bearer " + token, "content-type": "application/json" };
    if (this.retries !== undefined) headers["upstash-retries"] = String(this.retries);
    const id = typeof payload === "object" && payload !== null ? (payload as { id?: unknown }).id : undefined;
    if (typeof id === "string" && /^[A-Za-z0-9:._-]{1,200}$/.test(id)) {
      // QStash refuses ":" (relay ids are "sha256:<hex>"). "~" cannot occur in an id, so ids stay distinct.
      headers["upstash-deduplication-id"] = (topic + "." + id).replaceAll(":", "~");
    }
    const url = this.baseUrl + "/v2/publish/" + this.destination(topic, payload);
    let res: Response;
    try {
      res = await fetchOf(this.#opts)(url, {
        method: "POST",
        headers,
        body: JSON.stringify(payload),
        signal: AbortSignal.timeout(this.#opts.timeoutMs ?? 10000),
        redirect: "error",
      });
    } catch (e) {
      throw new AdapterError("qstash unreachable: " + (e as Error).message);
    }
    if (!res.ok) {
      const text = await res.text().catch(() => "");
      throw new AdapterError("qstash publish to " + topic + " returned " + String(res.status) + ": " + text.slice(0, 200));
    }
  }

  /** QStash pushes: messages arrive at the delivery route, never by polling. */
  async next(): Promise<unknown> {
    throw new AdapterError("queue kind " + this.kind + " delivers by push to POST /api/queue; it cannot be polled");
  }

  async acquireLease(lease: BranchLease, nowSec: number): Promise<boolean> {
    const ttlMs = Math.max(1000, (lease.expiresAt - nowSec) * 1000);
    const r = await this.store().command(["EVAL", ACQUIRE_LUA, 1, this.leaseKey(lease.branch), lease.holder, ttlMs]);
    if (r !== 1 && r !== 0) throw new AdapterError("lease script returned " + JSON.stringify(r));
    return r === 1;
  }

  async releaseLease(branch: string, holder: string): Promise<void> {
    await this.store().command(["EVAL", RELEASE_LUA, 1, this.leaseKey(branch), holder]);
  }

  async holdsLease(branch: string, holder: string): Promise<boolean> {
    return (await this.store().command(["GET", this.leaseKey(branch)])) === holder;
  }

  /** True while the STOP key exists. Missing Redis throws, which the worker treats as stopped. */
  async stopped(): Promise<boolean> {
    const r = await this.store().command(["EXISTS", this.stopKey()]);
    if (typeof r !== "number") throw new AdapterError("EXISTS returned " + JSON.stringify(r));
    return r > 0;
  }
}

/** Relay dedup shared by every function instance: SET key NX PX. */
export class RedisDedup implements DedupStore {
  readonly redis: UpstashRedis;
  readonly ttlMs: number;
  readonly prefix: string;

  constructor(redis: UpstashRedis, ttlMs: number, prefix = "kojo") {
    this.redis = redis;
    this.ttlMs = Math.max(1000, Math.floor(ttlMs));
    this.prefix = prefix;
  }

  private key(id: string): string {
    return this.prefix + ":dedup:" + createHash("sha256").update(id).digest("hex");
  }

  async seen(id: string): Promise<boolean> {
    const r = await this.redis.command(["SET", this.key(id), "1", "NX", "PX", this.ttlMs]);
    return r !== "OK";
  }

  async forget(id: string): Promise<void> {
    await this.redis.command(["DEL", this.key(id)]);
  }
}

/** One pushed message, handed to the worker as the only item on its topic. Everything else delegates. */
export class DeliveredQueue implements QueueClient {
  readonly kind: string;
  readonly inner: QueueClient;
  readonly topic: string;
  #message: unknown;
  #taken = false;

  constructor(inner: QueueClient, topic: string, message: unknown) {
    this.inner = inner;
    this.kind = inner.kind;
    this.topic = topic;
    this.#message = message;
  }

  get taken(): boolean {
    return this.#taken;
  }

  async next(topic: string): Promise<unknown> {
    if (topic !== this.topic || this.#taken) return undefined;
    this.#taken = true;
    const m = this.#message;
    this.#message = undefined;
    return m;
  }

  publish(topic: string, payload: unknown): Promise<void> {
    return this.inner.publish(topic, payload);
  }
  acquireLease(lease: BranchLease, nowSec: number): Promise<boolean> {
    return this.inner.acquireLease(lease, nowSec);
  }
  releaseLease(branch: string, holder: string): Promise<void> {
    return this.inner.releaseLease(branch, holder);
  }
  async holdsLease(branch: string, holder: string, nowSec: number): Promise<boolean> {
    if (this.inner.holdsLease) return this.inner.holdsLease(branch, holder, nowSec);
    return false;
  }
  stopped(): Promise<boolean> {
    return this.inner.stopped();
  }
}

export type SignatureCheck = { ok: true; claims: Record<string, unknown> } | { ok: false; status: 401 | 503; error: string };

export interface VerifyInput {
  /** The Upstash-Signature header (a compact HS256 JWT). */
  signature: string | undefined;
  /** The raw request body, exactly as received. */
  body: string;
  /** The public URL QStash delivered to (the JWT sub claim). */
  url: string;
  currentKey: string | undefined;
  nextKey: string | undefined;
  /** Unix seconds. Default now. */
  nowSec?: number;
}

const B64URL = /^[A-Za-z0-9_-]+={0,2}$/;

function b64urlDecode(s: string): Buffer {
  return Buffer.from(s.replace(/=+$/, ""), "base64url");
}

function equalBytes(a: Buffer, b: Buffer): boolean {
  return a.length === b.length && timingSafeEqual(a, b);
}

function trimSlash(u: string): string {
  return u.replace(/\/+$/, "");
}

/**
 * Check a QStash delivery (Upstash "Verify Signatures", manual verification):
 * the JWT header says HS256; the signature over "header.payload" is HMAC-SHA256 with the current
 * signing key, else the next one, compared in constant time; then iss is "Upstash", sub is the
 * delivery URL, exp has not passed, nbf has, and body is the base64url SHA-256 of the raw body.
 * Fails closed: a missing key, header or claim is a refusal.
 */
export function verifyQStashSignature(input: VerifyInput): SignatureCheck {
  const { currentKey, nextKey } = input;
  if (!currentKey || !nextKey || currentKey.trim().length === 0 || nextKey.trim().length === 0) {
    return { ok: false, status: 503, error: "QSTASH_CURRENT_SIGNING_KEY and QSTASH_NEXT_SIGNING_KEY must both be set (fail closed)" };
  }
  const jwt = input.signature?.trim() ?? "";
  const parts = jwt.split(".");
  if (parts.length !== 3 || !parts.every((p) => p.length > 0 && B64URL.test(p))) {
    return { ok: false, status: 401, error: "missing or malformed Upstash-Signature" };
  }
  const [h, p, s] = parts as [string, string, string];
  let header: unknown;
  let claims: unknown;
  try {
    header = JSON.parse(b64urlDecode(h).toString("utf8"));
    claims = JSON.parse(b64urlDecode(p).toString("utf8"));
  } catch {
    return { ok: false, status: 401, error: "Upstash-Signature is not a JWT" };
  }
  if (typeof header !== "object" || header === null || (header as { alg?: unknown }).alg !== "HS256") {
    return { ok: false, status: 401, error: "Upstash-Signature must use HS256" };
  }
  const given = b64urlDecode(s);
  const signedOk = [currentKey, nextKey].some((k) => equalBytes(createHmac("sha256", k).update(h + "." + p).digest(), given));
  if (!signedOk) return { ok: false, status: 401, error: "Upstash-Signature does not match either signing key" };
  if (typeof claims !== "object" || claims === null || Array.isArray(claims)) {
    return { ok: false, status: 401, error: "Upstash-Signature claims are not an object" };
  }
  const c = claims as Record<string, unknown>;
  const now = input.nowSec ?? Math.floor(Date.now() / 1000);
  if (c["iss"] !== "Upstash") return { ok: false, status: 401, error: "wrong issuer" };
  if (typeof c["sub"] !== "string" || trimSlash(c["sub"]) !== trimSlash(input.url)) {
    return { ok: false, status: 401, error: "signature was issued for another URL" };
  }
  if (typeof c["exp"] !== "number" || now > c["exp"]) return { ok: false, status: 401, error: "signature expired" };
  if (typeof c["nbf"] !== "number" || now < c["nbf"]) return { ok: false, status: 401, error: "signature not valid yet" };
  if (typeof c["body"] !== "string" || !B64URL.test(c["body"])) return { ok: false, status: 401, error: "signature has no body hash" };
  const want = createHash("sha256").update(input.body).digest();
  if (!equalBytes(want, b64urlDecode(c["body"]))) return { ok: false, status: 401, error: "body hash does not match" };
  return { ok: true, claims: c };
}
