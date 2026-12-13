/**
 * Queue adapter clients. `local` uses the same on-disk layout as kojo_core's LocalQueue:
 *   <dir>/topics/<topic>.jsonl   one compact JSON payload per line (append only)
 *   <dir>/leases/<branch>.json   one BranchLease, created exclusively (O_EXCL)
 *   <dir>/STOP                   kill switch: when present, nothing is consumed or dispatched
 * The edge adds <dir>/cursors/<topic>.<consumer> (byte offset) and <dir>/locks/ for consuming;
 * kojo-core ignores both. Any other kind goes through its command or webhook (no vendor code).
 */
import { randomUUID } from "node:crypto";
import { appendFile, link, mkdir, open, readFile, rm, stat, writeFile } from "node:fs/promises";
import { join, resolve } from "node:path";
import { AdapterError, callAdapter, hasEndpoint, type CallOptions } from "./adapter.ts";
import { leaseExpired, parseBranchLease, type AdapterSlot, type BranchLease } from "./types.ts";

export interface QueueClient {
  readonly kind: string;
  publish(topic: string, payload: unknown): Promise<void>;
  /** Next unconsumed payload on a topic, or undefined when empty. */
  next(topic: string, consumer?: string): Promise<unknown>;
  acquireLease(lease: BranchLease, nowSec: number): Promise<boolean>;
  releaseLease(branch: string, holder: string): Promise<void>;
  stopped(): Promise<boolean>;
}

const TOPIC_RE = /^[A-Za-z0-9._-]+$/;

export function assertTopic(topic: string): void {
  if (!TOPIC_RE.test(topic)) throw new AdapterError("bad topic name " + topic);
}

/** Same mapping as LocalQueue::lease_path: keep ASCII alphanumerics, '-' and '.', else '_'. */
export function leaseFileName(branch: string): string {
  let s = "";
  for (const c of branch) s += /^[A-Za-z0-9.-]$/.test(c) ? c : "_";
  return s + ".json";
}

function isErrno(e: unknown, code: string): boolean {
  return typeof e === "object" && e !== null && (e as { code?: string }).code === code;
}

export class LocalQueue implements QueueClient {
  readonly kind = "local";
  readonly dir: string;
  readonly lockStaleMs: number;

  constructor(dir: string, opts: { lockStaleMs?: number } = {}) {
    this.dir = resolve(dir);
    this.lockStaleMs = opts.lockStaleMs ?? 30000;
  }

  leasePath(branch: string): string {
    return join(this.dir, "leases", leaseFileName(branch));
  }

  async publish(topic: string, payload: unknown): Promise<void> {
    assertTopic(topic);
    const d = join(this.dir, "topics");
    await mkdir(d, { recursive: true });
    await appendFile(join(d, topic + ".jsonl"), JSON.stringify(payload) + "\n");
  }

  async acquireLease(lease: BranchLease, nowSec: number): Promise<boolean> {
    const p = this.leasePath(lease.branch);
    await mkdir(join(this.dir, "leases"), { recursive: true });
    const body = JSON.stringify(lease);
    // Write a private temp file, then hard-link it into place: creation is exclusive and a
    // reader never sees a half-written lease.
    const tmpFile = p + "." + String(process.pid) + "." + randomUUID() + ".tmp";
    await writeFile(tmpFile, body, { flag: "wx" });
    try {
      await link(tmpFile, p);
      return true;
    } catch (e) {
      if (!isErrno(e, "EEXIST")) throw e;
    } finally {
      await rm(tmpFile, { force: true });
    }
    let cur: BranchLease;
    try {
      cur = parseBranchLease(JSON.parse(await readFile(p, "utf8")));
    } catch {
      throw new AdapterError("unreadable lease file " + p);
    }
    if (cur.holder === lease.holder || leaseExpired(cur, nowSec)) {
      await writeFile(p, body);
      return true;
    }
    return false;
  }

  async releaseLease(branch: string, holder: string): Promise<void> {
    const p = this.leasePath(branch);
    let cur: BranchLease | undefined;
    try {
      cur = parseBranchLease(JSON.parse(await readFile(p, "utf8")));
    } catch {
      cur = undefined;
    }
    if (!cur) return;
    if (cur.holder !== holder) throw new AdapterError("lease on " + branch + " is held by " + cur.holder);
    await rm(p, { force: true });
  }

  async stopped(): Promise<boolean> {
    try {
      await stat(join(this.dir, "STOP"));
      return true;
    } catch (e) {
      if (isErrno(e, "ENOENT")) return false;
      throw e;
    }
  }

  private async lock(name: string): Promise<() => Promise<void>> {
    const d = join(this.dir, "locks");
    await mkdir(d, { recursive: true });
    const p = join(d, name + ".lock");
    for (let i = 0; i < 200; i++) {
      try {
        const fh = await open(p, "wx");
        await fh.close();
        return () => rm(p, { force: true });
      } catch (e) {
        if (!isErrno(e, "EEXIST")) throw e;
        try {
          const s = await stat(p);
          if (Date.now() - s.mtimeMs > this.lockStaleMs) await rm(p, { force: true });
        } catch {
          /* raced with the holder releasing it */
        }
        await new Promise((r) => setTimeout(r, 10));
      }
    }
    throw new AdapterError("could not lock " + name + " (another consumer holds it)");
  }

  async next(topic: string, consumer = "default"): Promise<unknown> {
    assertTopic(topic);
    assertTopic(consumer);
    const unlock = await this.lock(topic + "." + consumer);
    try {
      const file = join(this.dir, "topics", topic + ".jsonl");
      let buf: Buffer;
      try {
        buf = await readFile(file);
      } catch (e) {
        if (isErrno(e, "ENOENT")) return undefined;
        throw e;
      }
      const cdir = join(this.dir, "cursors");
      await mkdir(cdir, { recursive: true });
      const cfile = join(cdir, topic + "." + consumer);
      let off = 0;
      try {
        off = Number.parseInt((await readFile(cfile, "utf8")).trim(), 10) || 0;
      } catch {
        off = 0;
      }
      while (off < buf.length) {
        const nl = buf.indexOf(0x0a, off);
        if (nl === -1) return undefined;
        const line = buf.subarray(off, nl).toString("utf8").trim();
        off = nl + 1;
        await writeFile(cfile, String(off));
        if (line.length === 0) continue;
        try {
          return JSON.parse(line) as unknown;
        } catch {
          await this.publish("kojo.dead", { topic, reason: "unparseable line", line: line.slice(0, 500) });
        }
      }
      return undefined;
    } finally {
      await unlock();
    }
  }
}

/** Any queue behind a command or webhook. Replies are checked strictly. */
export class EndpointQueue implements QueueClient {
  readonly kind: string;
  readonly ref: AdapterSlot;
  readonly opts: CallOptions;

  constructor(ref: AdapterSlot, opts: CallOptions = {}) {
    if (!hasEndpoint(ref)) {
      throw new AdapterError("queue kind " + ref.kind + " needs adapters.queue.command or adapters.queue.webhook");
    }
    this.kind = ref.kind;
    this.ref = ref;
    this.opts = opts;
  }

  private call(op: string, payload: unknown): Promise<unknown> {
    return callAdapter("queue", this.ref, op, payload, this.opts);
  }

  async publish(topic: string, payload: unknown): Promise<void> {
    assertTopic(topic);
    await this.call("publish", { topic, payload });
  }

  async next(topic: string, consumer = "default"): Promise<unknown> {
    assertTopic(topic);
    const r = await this.call("next", { topic, consumer });
    return r === null ? undefined : r;
  }

  async acquireLease(lease: BranchLease, nowSec: number): Promise<boolean> {
    const r = await this.call("acquire_lease", { lease, now: nowSec });
    if (typeof r !== "boolean") throw new AdapterError("acquire_lease must return a boolean");
    return r;
  }

  async releaseLease(branch: string, holder: string): Promise<void> {
    await this.call("release_lease", { branch, holder });
  }

  async stopped(): Promise<boolean> {
    const r = await this.call("stopped", {});
    if (typeof r !== "boolean") throw new AdapterError("stopped must return a boolean");
    return r;
  }
}

/** Default local queue folder: adapters.queue.options.dir, else <repo>/.kojo/queue. */
export function localQueueDir(ref: AdapterSlot, repoRoot: string): string {
  const d = ref.options?.["dir"];
  return typeof d === "string" && d.length > 0 ? resolve(repoRoot, d) : join(repoRoot, ".kojo", "queue");
}

/** local uses files; every other kind needs its command or webhook (fail closed otherwise). */
export function createQueue(ref: AdapterSlot, repoRoot: string, opts: CallOptions = {}): QueueClient {
  if (ref.kind === "local" && !hasEndpoint(ref)) return new LocalQueue(localQueueDir(ref, repoRoot));
  return new EndpointQueue(ref, opts);
}
