/**
 * Webhook relay: verify an HMAC-SHA256 signature over the canonical string
 *   slot + "\n" + timestamp + "\n" + eventId + "\n" + type + "\n" + body
 * (configurable headers and secret env var), refuse timestamps outside the replay window,
 * drop duplicates by a key derived only from signed content, normalize the event into a
 * canonical Envelope and publish it. Fails closed: no secret, bad signature, stale or missing
 * timestamp, bad JSON or a queue error is never accepted.
 */
import { createHash, createHmac, timingSafeEqual } from "node:crypto";
import { mkdir, open, readdir, rm, stat, utimes } from "node:fs/promises";
import { join } from "node:path";
import type { QueueClient } from "./queue.ts";
import { isSlot, type Envelope, type SlotName } from "./types.ts";

export interface RelayConfig {
  /** Shared secret. Empty or missing means every request is refused. */
  secret: string | undefined;
  /** Header carrying the signature, lowercase. Default x-kojo-signature. */
  signatureHeader?: string;
  /** Prefix before the hex digest. Default "sha256=". */
  signaturePrefix?: string;
  /** Header carrying the event id. Default x-kojo-event-id. */
  idHeader?: string;
  /** Header carrying the event type. Default x-kojo-event. */
  typeHeader?: string;
  /** Header carrying the signed unix-seconds timestamp. Default x-kojo-timestamp. */
  timestampHeader?: string;
  /** Accepted clock skew either way, seconds. Default 300. */
  replayWindowSec?: number;
  /** Topic prefix. Default "kojo". Topics look like kojo.<slot>.<type>. */
  topicPrefix?: string;
  dedup: DedupStore;
  queue: QueueClient;
  now?: () => Date;
}

export type Headers = Record<string, string | string[] | undefined>;

export interface RelayResult {
  status: number;
  body: Record<string, unknown>;
}

export function sign(secret: string, body: string | Buffer, prefix = "sha256="): string {
  return prefix + createHmac("sha256", secret).update(body).digest("hex");
}

/** The exact bytes a relay signature covers. Every field the relay trusts is in here. */
export function canonicalEvent(slot: string, timestamp: string, eventId: string, type: string, body: string): string {
  return slot + "\n" + timestamp + "\n" + eventId + "\n" + type + "\n" + body;
}

/** Sign one event for the relay (senders and tests). */
export function signEvent(
  secret: string,
  e: { slot: string; timestamp: string; eventId?: string | undefined; type?: string | undefined; body: string },
  prefix = "sha256=",
): string {
  return sign(secret, canonicalEvent(e.slot, e.timestamp, e.eventId ?? "", e.type ?? "", e.body), prefix);
}

/** Constant-time check. Missing secret or header is false. */
export function verifySignature(
  secret: string | undefined,
  body: string | Buffer,
  header: string | undefined,
  prefix = "sha256=",
): boolean {
  if (!secret || !header || !header.startsWith(prefix)) return false;
  const got = Buffer.from(header.slice(prefix.length).trim(), "utf8");
  const want = Buffer.from(createHmac("sha256", secret).update(body).digest("hex"), "utf8");
  return got.length === want.length && timingSafeEqual(got, want);
}

export interface DedupStore {
  /** Records the id. True when it was already seen (a duplicate). */
  seen(id: string): Promise<boolean>;
  /** Forget an id, so a delivery that failed downstream can be retried. */
  forget(id: string): Promise<void>;
}

/**
 * An id recorded at time r must outlive its signature: a delivery stamped up to one replay
 * window in the past can arrive up to one window late, so an entry stays for at least two
 * windows (default 2 x 300 s). The size cap may only evict entries older than that.
 */
export const DEFAULT_REPLAY_WINDOW_SEC = 300;

/** How long an id must stay remembered: two replay windows (a stamp can be a window early or late). */
export function protectMsFor(replayWindowSec: number): number {
  return 2 * capReplayWindow(replayWindowSec) * 1000;
}

/** The longest replay window accepted: 12 hours. */
export const MAX_REPLAY_WINDOW_SEC = 43200;

/** Clamp a replay window to MAX_REPLAY_WINDOW_SEC. */
export function capReplayWindow(sec: number): number {
  return Math.min(sec, MAX_REPLAY_WINDOW_SEC);
}

/** Parse --replay-window: digits only, a positive whole number of seconds, at most 43200. */
export function parseReplayWindow(raw: string): number {
  if (!/^[0-9]+$/.test(raw)) throw new Error("--replay-window must be a whole number of seconds, got " + JSON.stringify(raw));
  const n = Number(raw);
  if (!Number.isSafeInteger(n) || n <= 0) throw new Error("--replay-window must be a positive number of seconds");
  if (n > MAX_REPLAY_WINDOW_SEC) throw new Error("--replay-window must be at most " + String(MAX_REPLAY_WINDOW_SEC) + " seconds");
  return n;
}

export const DEFAULT_PROTECT_MS = protectMsFor(DEFAULT_REPLAY_WINDOW_SEC);

/** An explicit protect time in ms, or the replay window in seconds it derives from. */
export type Protect = number | { replayWindowSec: number };

function protectOf(p: Protect | undefined): number {
  if (p === undefined) return DEFAULT_PROTECT_MS;
  return typeof p === "number" ? p : protectMsFor(p.replayWindowSec);
}

/** In-memory dedup with a TTL and a size cap that never evicts an entry still inside the window. */
export class MemoryDedup implements DedupStore {
  private readonly ids = new Map<string, number>();
  readonly ttlMs: number;
  readonly max: number;
  readonly protectMs: number;

  constructor(ttlMs = 24 * 3600 * 1000, max = 10000, protect?: Protect) {
    this.ttlMs = ttlMs;
    this.max = max;
    this.protectMs = protectOf(protect);
  }

  async seen(id: string): Promise<boolean> {
    const now = Date.now();
    for (const [k, t] of this.ids) {
      // Insertion order is age order: expire by age first, then trim the cap, never inside the window.
      if (now - t > this.ttlMs || (this.ids.size > this.max && now - t > this.protectMs)) this.ids.delete(k);
      else break;
    }
    if (this.ids.has(id)) return true;
    this.ids.set(id, now);
    return false;
  }

  async forget(id: string): Promise<void> {
    this.ids.delete(id);
  }
}

/**
 * Dedup across processes: one file per id hash, created exclusively. A file older than the
 * TTL is a fresh id again (its mtime is reset). Pruning goes by age first: expired ids go, then,
 * when more than `max` remain, the oldest ids go, but never one younger than `protectMs` (the
 * replay window), so the cap cannot reopen a replay hole. The folder can briefly exceed `max`
 * while a burst is still inside the window.
 */
export class FileDedup implements DedupStore {
  readonly dir: string;
  readonly ttlMs: number;
  readonly max: number;
  readonly protectMs: number;
  private writes = 0;

  constructor(dir: string, opts: { ttlMs?: number; max?: number; protectMs?: number; replayWindowSec?: number } = {}) {
    this.dir = dir;
    this.ttlMs = opts.ttlMs ?? 24 * 3600 * 1000;
    this.max = opts.max ?? 10000;
    this.protectMs = opts.protectMs ?? protectOf(opts.replayWindowSec === undefined ? undefined : { replayWindowSec: opts.replayWindowSec });
  }

  private path(id: string): string {
    return join(this.dir, createHash("sha256").update(id).digest("hex"));
  }

  async seen(id: string): Promise<boolean> {
    await mkdir(this.dir, { recursive: true });
    const p = this.path(id);
    try {
      const fh = await open(p, "wx");
      await fh.close();
    } catch (e) {
      if ((e as { code?: string }).code !== "EEXIST") throw e;
      let age = 0;
      try {
        age = Date.now() - (await stat(p)).mtimeMs;
      } catch {
        age = 0;
      }
      if (age <= this.ttlMs) return true;
      const t = new Date();
      await utimes(p, t, t);
    }
    if (++this.writes % 64 === 1) await this.prune();
    return false;
  }

  /** Drop expired ids, then the oldest until at most `max` remain (never one inside the window). */
  async prune(): Promise<void> {
    let names: string[];
    try {
      names = await readdir(this.dir);
    } catch {
      return;
    }
    const now = Date.now();
    const files: { p: string; t: number }[] = [];
    for (const n of names) {
      const p = join(this.dir, n);
      try {
        const t = (await stat(p)).mtimeMs;
        if (now - t > this.ttlMs) await rm(p, { force: true });
        else files.push({ p, t });
      } catch {
        /* removed by another process */
      }
    }
    if (files.length <= this.max) return;
    files.sort((a, b) => a.t - b.t);
    let excess = files.length - this.max;
    for (const f of files) {
      if (excess <= 0 || now - f.t <= this.protectMs) break; // sorted by age: the rest are younger
      await rm(f.p, { force: true });
      excess--;
    }
  }

  async forget(id: string): Promise<void> {
    await rm(this.path(id), { force: true });
  }
}

function header(h: Headers, name: string): string | undefined {
  const v = h[name.toLowerCase()];
  return Array.isArray(v) ? v[0] : v;
}

/** Lowercase, dots and dashes only, so it is always a valid topic segment. */
export function topicSegment(s: string): string {
  const t = s.toLowerCase().replace(/[^a-z0-9._-]+/g, "-").replace(/^[-.]+|[-.]+$/g, "");
  return t.length > 0 ? t.slice(0, 64) : "unknown";
}

function pick(o: unknown, keys: string[]): string | undefined {
  if (typeof o !== "object" || o === null) return undefined;
  for (const k of keys) {
    const v = (o as Record<string, unknown>)[k];
    if (typeof v === "string" && v.length > 0) return v;
    if (typeof v === "number") return String(v);
  }
  return undefined;
}

/**
 * Canonical envelope. Only signed inputs are read: the slot, the signed event id and type
 * headers, and the signed body. The id is the body id, else the signed header id, else the body
 * hash; the type is the signed header type, else the body type.
 */
export function normalize(
  slot: SlotName,
  headers: Headers,
  rawBody: string,
  payload: unknown,
  cfg: Pick<RelayConfig, "idHeader" | "typeHeader" | "topicPrefix" | "now"> = {},
): Envelope {
  const id =
    pick(payload, ["id", "eventId", "event_id", "deliveryId"]) ??
    header(headers, cfg.idHeader ?? "x-kojo-event-id") ??
    "sha256:" + createHash("sha256").update(rawBody).digest("hex");
  const type = topicSegment(
    header(headers, cfg.typeHeader ?? "x-kojo-event") ?? pick(payload, ["type", "event", "action", "kind"]) ?? "unknown",
  );
  return {
    id,
    slot,
    type,
    topic: (cfg.topicPrefix ?? "kojo") + "." + slot + "." + type,
    receivedAt: (cfg.now ? cfg.now() : new Date()).toISOString(),
    payload,
  };
}

/**
 * Dedup key from signed content only: slot, type, event id and body. The event id is part of the
 * signature, so a replay of one delivery is a duplicate, an unsigned id swap breaks the signature
 * (401), and two different signed events that happen to share a body are both delivered.
 */
export function dedupKey(slot: string, type: string, eventId: string, rawBody: string): string {
  return "sha256:" + createHash("sha256").update(slot + "\n" + type + "\n" + eventId + "\n" + rawBody).digest("hex");
}

/** Handle one inbound webhook for a slot. */
export async function handleWebhook(cfg: RelayConfig, slot: string, headers: Headers, rawBody: string): Promise<RelayResult> {
  if (!isSlot(slot)) return { status: 404, body: { ok: false, error: "unknown slot " + slot } };
  if (!cfg.secret || cfg.secret.trim().length === 0) {
    return { status: 503, body: { ok: false, error: "relay secret not configured; refusing all events (fail closed)" } };
  }
  const sigHeader = cfg.signatureHeader ?? "x-kojo-signature";
  const tsHeader = cfg.timestampHeader ?? "x-kojo-timestamp";
  const ts = header(headers, tsHeader) ?? "";
  const eventId = header(headers, cfg.idHeader ?? "x-kojo-event-id") ?? "";
  const rawType = header(headers, cfg.typeHeader ?? "x-kojo-event") ?? "";
  const signed = canonicalEvent(slot, ts, eventId, rawType, rawBody);
  if (!verifySignature(cfg.secret, signed, header(headers, sigHeader), cfg.signaturePrefix ?? "sha256=")) {
    return { status: 401, body: { ok: false, error: "bad or missing signature in " + sigHeader } };
  }
  const nowSec = Math.floor((cfg.now ? cfg.now() : new Date()).getTime() / 1000);
  const tsNum = /^[0-9]{1,12}$/.test(ts) ? Number(ts) : NaN;
  if (!Number.isFinite(tsNum) || Math.abs(nowSec - tsNum) > capReplayWindow(cfg.replayWindowSec ?? 300)) {
    return { status: 401, body: { ok: false, error: "missing or stale " + tsHeader + " (replay window " + String(capReplayWindow(cfg.replayWindowSec ?? 300)) + "s)" } };
  }
  let payload: unknown;
  try {
    payload = JSON.parse(rawBody);
  } catch {
    return { status: 400, body: { ok: false, error: "body is not JSON" } };
  }
  const env = normalize(slot, headers, rawBody, payload, cfg);
  const key = dedupKey(slot, env.type, eventId, rawBody);
  if (await cfg.dedup.seen(key)) {
    return { status: 200, body: { ok: true, duplicate: true, id: env.id } };
  }
  try {
    await cfg.queue.publish(env.topic, env);
  } catch (e) {
    await cfg.dedup.forget(key);
    return { status: 502, body: { ok: false, error: "queue publish failed: " + (e as Error).message } };
  }
  return { status: 202, body: { ok: true, id: env.id, topic: env.topic } };
}
