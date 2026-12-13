/**
 * Webhook relay: verify an HMAC-SHA256 signature (configurable header and secret env var),
 * drop duplicate event ids, normalize the event into a canonical Envelope, publish it to the
 * configured queue. Fails closed: no secret, bad signature, bad JSON or a queue error is
 * never accepted.
 */
import { createHash, createHmac, timingSafeEqual } from "node:crypto";
import { mkdir, open, rm } from "node:fs/promises";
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

/** In-memory dedup with a TTL and a size cap. */
export class MemoryDedup implements DedupStore {
  private readonly ids = new Map<string, number>();
  readonly ttlMs: number;
  readonly max: number;

  constructor(ttlMs = 24 * 3600 * 1000, max = 10000) {
    this.ttlMs = ttlMs;
    this.max = max;
  }

  async seen(id: string): Promise<boolean> {
    const now = Date.now();
    for (const [k, t] of this.ids) {
      if (now - t > this.ttlMs || this.ids.size > this.max) this.ids.delete(k);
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

/** Dedup across processes: one file per id hash, created exclusively. */
export class FileDedup implements DedupStore {
  readonly dir: string;

  constructor(dir: string) {
    this.dir = dir;
  }

  private path(id: string): string {
    return join(this.dir, createHash("sha256").update(id).digest("hex"));
  }

  async seen(id: string): Promise<boolean> {
    await mkdir(this.dir, { recursive: true });
    try {
      const fh = await open(this.path(id), "wx");
      await fh.close();
      return false;
    } catch (e) {
      if ((e as { code?: string }).code === "EEXIST") return true;
      throw e;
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

/** Canonical envelope: id from header, body id, or the body hash; type from header or body. */
export function normalize(
  slot: SlotName,
  headers: Headers,
  rawBody: string,
  payload: unknown,
  cfg: Pick<RelayConfig, "idHeader" | "typeHeader" | "topicPrefix" | "now"> = {},
): Envelope {
  const id =
    header(headers, cfg.idHeader ?? "x-kojo-event-id") ??
    pick(payload, ["id", "eventId", "event_id", "deliveryId"]) ??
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

/** Handle one inbound webhook for a slot. */
export async function handleWebhook(cfg: RelayConfig, slot: string, headers: Headers, rawBody: string): Promise<RelayResult> {
  if (!isSlot(slot)) return { status: 404, body: { ok: false, error: "unknown slot " + slot } };
  if (!cfg.secret) {
    return { status: 503, body: { ok: false, error: "relay secret not configured; refusing all events (fail closed)" } };
  }
  const sigHeader = cfg.signatureHeader ?? "x-kojo-signature";
  if (!verifySignature(cfg.secret, rawBody, header(headers, sigHeader), cfg.signaturePrefix ?? "sha256=")) {
    return { status: 401, body: { ok: false, error: "bad or missing signature in " + sigHeader } };
  }
  let payload: unknown;
  try {
    payload = JSON.parse(rawBody);
  } catch {
    return { status: 400, body: { ok: false, error: "body is not JSON" } };
  }
  const env = normalize(slot, headers, rawBody, payload, cfg);
  if (await cfg.dedup.seen(env.id)) {
    return { status: 200, body: { ok: true, duplicate: true, id: env.id } };
  }
  try {
    await cfg.queue.publish(env.topic, env);
  } catch (e) {
    await cfg.dedup.forget(env.id);
    return { status: 502, body: { ok: false, error: "queue publish failed: " + (e as Error).message } };
  }
  return { status: 202, body: { ok: true, id: env.id, topic: env.topic } };
}
