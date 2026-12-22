/**
 * Queue adapter clients. `local` uses the same on-disk layout as kojo_core's LocalQueue:
 *   <dir>/topics/<topic>.jsonl   one compact JSON payload per line (append only)
 *   <dir>/leases/<branch>.json   one BranchLease, written by temp file + rename under
 *   <dir>/leases/<branch>.json.lock  a per-branch lock (same path kojo-core uses), created O_EXCL
 *   <dir>/STOP                   kill switch: when present, nothing is consumed or dispatched
 * The edge adds <dir>/cursors/<topic>.<consumer> (byte offset) and <dir>/locks/ for consuming;
 * kojo-core ignores both. qstash is built in (qstash.ts, plain fetch); any other kind goes
 * through its command or webhook.
 */
import { createHash, randomUUID } from "node:crypto";
import { existsSync } from "node:fs";
import { appendFile, mkdir, readFile, rename, rm, stat, writeFile } from "node:fs/promises";
import { join, resolve } from "node:path";
import { AdapterError, callAdapter, hasEndpoint, type CallOptions } from "./adapter.ts";
import { isQStashKind, QStashQueue } from "./qstash.ts";
import { TOPICS } from "./topics.ts";
import { leaseExpired, parseBranchLease, type AdapterSlot, type BranchLease } from "./types.ts";

export interface QueueClient {
  readonly kind: string;
  publish(topic: string, payload: unknown): Promise<void>;
  /** Next unconsumed payload on a topic, or undefined when empty. */
  next(topic: string, consumer?: string): Promise<unknown>;
  acquireLease(lease: BranchLease, nowSec: number): Promise<boolean>;
  releaseLease(branch: string, holder: string): Promise<void>;
  /** True while `holder` still holds an unexpired lease. Optional; the worker re-acquires when absent. */
  holdsLease?(branch: string, holder: string, nowSec: number): Promise<boolean>;
  stopped(): Promise<boolean>;
}

const TOPIC_RE = /^[A-Za-z0-9._-]+$/;

export function assertTopic(topic: string): void {
  if (!TOPIC_RE.test(topic)) throw new AdapterError("bad topic name " + topic);
}

/**
 * Same name as LocalQueue::lease_path: the sanitized branch (ASCII alphanumerics, '-' and '.',
 * else '_'), then '-' and the first 12 hex of the SHA-256 of the real branch name, so branches
 * that sanitize alike ("a/b", "a_b") never share a lease.
 */
export function leaseFileName(branch: string): string {
  let s = "";
  for (const c of branch) s += /^[A-Za-z0-9.-]$/.test(c) ? c : "_";
  return s + "-" + createHash("sha256").update(branch).digest("hex").slice(0, 12) + ".json";
}

/** Identity of a lock file at one moment: inode and mtime, both exact (bigint). */
interface Stamp {
  ino: bigint;
  mtimeNs: bigint;
}

async function stampOf(p: string): Promise<Stamp | undefined> {
  try {
    const s = await stat(p, { bigint: true });
    return { ino: s.ino, mtimeNs: s.mtimeNs };
  } catch {
    return undefined;
  }
}

function sameStamp(a: Stamp | undefined, b: Stamp | undefined): boolean {
  return a !== undefined && b !== undefined && a.ino === b.ino && a.mtimeNs === b.mtimeNs;
}

/** "<inode>-<mtime ns>": names one instance of a file (same as kojo-core's stamp_id). */
function stampId(s: Stamp): string {
  return String(s.ino) + "-" + String(s.mtimeNs);
}

/** Same name as LocalQueue::legacy_lease_path: the lease name used before the hash suffix. */
export function legacyLeaseFileName(branch: string): string {
  let s = "";
  for (const c of branch) s += /^[A-Za-z0-9.-]$/.test(c) ? c : "_";
  return s + ".json";
}

const BREAKER_CHAIN = 64;

const sleep = (ms: number) => new Promise((r) => setTimeout(r, ms));

function ageMs(s: Stamp): number {
  return Date.now() - Number(s.mtimeNs / 1_000_000n);
}

/** Remove `p` only while it still holds `token`. */
async function removeIfToken(p: string, token: string): Promise<void> {
  try {
    if ((await readFile(p, "utf8")).trim() === token) await rm(p, { force: true });
  } catch {
    /* already gone */
  }
}

function isErrno(e: unknown, code: string): boolean {
  return typeof e === "object" && e !== null && (e as { code?: string }).code === code;
}

export class LocalQueue implements QueueClient {
  readonly kind = "local";
  readonly dir: string;
  readonly lockStaleMs: number;
  readonly lockWaitMs: number;
  /** @internal Tests widen the check-then-remove window to make races visible. 0 in real use. */
  readonly racePauseMs: number;

  constructor(dir: string, opts: { lockStaleMs?: number; lockWaitMs?: number; racePauseMs?: number } = {}) {
    this.dir = resolve(dir);
    this.lockStaleMs = opts.lockStaleMs ?? 30000;
    this.lockWaitMs = opts.lockWaitMs ?? 10000;
    this.racePauseMs = opts.racePauseMs ?? 0;
  }

  leasePath(branch: string): string {
    return join(this.dir, "leases", leaseFileName(branch));
  }

  legacyLeasePath(branch: string): string {
    return join(this.dir, "leases", legacyLeaseFileName(branch));
  }

  async publish(topic: string, payload: unknown): Promise<void> {
    assertTopic(topic);
    const d = join(this.dir, "topics");
    await mkdir(d, { recursive: true });
    await appendFile(join(d, topic + ".jsonl"), JSON.stringify(payload) + "\n");
  }

  /**
   * A lock file created with O_EXCL that holds a random token. Unlock removes it only while the
   * token is still ours, so a lock broken as stale and retaken is never deleted by its old holder.
   * A lock older than lockStaleMs is from a crashed holder; breakStale removes it. Waits back off
   * (2 ms doubling to 50 ms) and give up at lockWaitMs, also while another breaker is at work.
   */
  /** @internal Exposed for tests. */
  async fileLock(lp: string, what: string): Promise<() => Promise<void>> {
    const token = randomUUID();
    const deadline = Date.now() + this.lockWaitMs;
    let pause = 2;
    for (;;) {
      try {
        await writeFile(lp, token, { flag: "wx" });
        return () => removeIfToken(lp, token);
      } catch (e) {
        if (!isErrno(e, "EEXIST")) throw e;
      }
      const seen = await stampOf(lp);
      // undefined: released between the create and the stat, or a path that cannot be read (for
      // example a dangling symlink). Both back off and honour the deadline instead of spinning.
      if (seen !== undefined && ageMs(seen) > this.lockStaleMs && (await this.breakStale(lp, seen))) {
        if (Date.now() >= deadline) throw new AdapterError(what + " " + lp + " is busy");
        continue;
      }
      if (Date.now() >= deadline) throw new AdapterError(what + " " + lp + (seen === undefined ? " cannot be read" : " is busy"));
      await sleep(Math.min(pause, Math.max(1, deadline - Date.now())));
      pause = Math.min(pause * 2, 50);
    }
  }

  /**
   * Break the stale lock `seen` while holding its own breaker, "<lock>.breaker.<ino>-<mtime ns>".
   * That name belongs to this one lock instance. A crashed (stale) breaker is passed by taking
   * "<breaker>.next.<n>", n = 1, 2, ..., up to BREAKER_CHAIN links. A link is never deleted by
   * path to get past it: the chain only grows, and exactly one process can create the newest
   * link. Past the cap the call throws (fails closed). The lock is removed only if its inode and
   * mtime still match what was seen. Same protocol and names as kojo-core.
   * True when the caller should retry, false when it should back off (a live breaker at work, or a
   * lock that could not be removed, for example a directory).
   * @internal Exposed for tests.
   */
  async breakStale(lp: string, seen: Stamp): Promise<boolean> {
    const first = lp + ".breaker." + stampId(seen);
    const chain = [first];
    for (;;) {
      const bp = chain[chain.length - 1]!;
      const btoken = randomUUID();
      try {
        await writeFile(bp, btoken, { flag: "wx" });
      } catch (e) {
        if (!isErrno(e, "EEXIST")) return false;
        if (!sameStamp(await stampOf(lp), seen)) return true; // already broken or replaced
        const b = await stampOf(bp);
        if (b === undefined) return true;
        if (ageMs(b) > this.lockStaleMs) {
          if (chain.length >= BREAKER_CHAIN) {
            throw new AdapterError("lock " + lp + " has " + String(BREAKER_CHAIN) + " stale breaker links and is failing closed. First confirm no kojo process is running, then the owner clears it by deleting the files named " + lp + ".breaker.* next to the lock (and the lock itself if it is a dead holder's).");
          }
          chain.push(first + ".next." + String(chain.length));
          continue;
        }
        return false; // a live breaker is at work
      }
      let gone = true;
      try {
        if (sameStamp(await stampOf(lp), seen)) {
          if (this.racePauseMs > 0) await sleep(this.racePauseMs);
          try {
            await rm(lp, { force: true });
          } catch {
            gone = false; // not a file we can remove (a directory): back off, never spin
          }
        }
        // This lock instance is gone, so no one can need its older links again.
        if (gone) for (const older of chain.slice(0, -1)) await rm(older, { force: true });
      } finally {
        await removeIfToken(bp, btoken);
      }
      return gone;
    }
  }

  /** Per-branch lock at <lease>.lock, the same path kojo-core's LocalQueue uses. */
  private leaseLock(leaseFile: string): Promise<() => Promise<void>> {
    return this.fileLock(leaseFile + ".lock", "lease lock");
  }

  private async readLease(p: string): Promise<BranchLease | undefined> {
    let text: string;
    try {
      text = await readFile(p, "utf8");
    } catch (e) {
      if (isErrno(e, "ENOENT")) return undefined;
      throw e;
    }
    try {
      return parseBranchLease(JSON.parse(text));
    } catch {
      throw new AdapterError("unreadable lease file " + p);
    }
  }

  /** Atomic compare-and-set: under the lock, take a free, own or expired lease, then confirm. */
  async acquireLease(lease: BranchLease, nowSec: number): Promise<boolean> {
    const p = this.leasePath(lease.branch);
    await mkdir(join(this.dir, "leases"), { recursive: true });
    const unlock = await this.leaseLock(p);
    try {
      const cur = await this.readLease(p);
      if (cur && cur.holder !== lease.holder && !leaseExpired(cur, nowSec)) return false;
      // A lease written under the old (unhashed) name still counts until it expires.
      const legacy = this.legacyLeasePath(lease.branch);
      const old = await this.readLease(legacy);
      if (old && old.branch === lease.branch) {
        if (old.holder !== lease.holder && !leaseExpired(old, nowSec)) return false;
        await rm(legacy, { force: true });
      }
      const tmpFile = p + "." + String(process.pid) + "." + randomUUID() + ".tmp";
      await writeFile(tmpFile, JSON.stringify(lease), { flag: "wx" });
      await rename(tmpFile, p);
      const after = await this.readLease(p);
      return after?.holder === lease.holder;
    } finally {
      await unlock();
    }
  }

  /** Delete only our own lease, under the same lock. */
  async releaseLease(branch: string, holder: string): Promise<void> {
    const p = this.leasePath(branch);
    const legacy = this.legacyLeasePath(branch);
    if (!existsSync(p) && !existsSync(legacy)) return;
    await mkdir(join(this.dir, "leases"), { recursive: true });
    const unlock = await this.leaseLock(p);
    try {
      let old: BranchLease | undefined;
      try {
        old = await this.readLease(legacy);
      } catch {
        old = undefined;
      }
      if (old && old.branch === branch) {
        if (old.holder !== holder) throw new AdapterError("lease on " + branch + " is held by " + old.holder);
        await rm(legacy, { force: true });
      }
      let cur: BranchLease | undefined;
      try {
        cur = await this.readLease(p);
      } catch {
        cur = undefined;
      }
      if (!cur) return;
      if (cur.holder !== holder) throw new AdapterError("lease on " + branch + " is held by " + cur.holder);
      await rm(p, { force: true });
    } finally {
      await unlock();
    }
  }

  async holdsLease(branch: string, holder: string, nowSec: number): Promise<boolean> {
    try {
      const cur = await this.readLease(this.leasePath(branch));
      return cur !== undefined && cur.holder === holder && !leaseExpired(cur, nowSec);
    } catch {
      return false;
    }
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

  /** Consumer lock for one topic and consumer: the same token and breaker protocol. */
  private async lock(name: string): Promise<() => Promise<void>> {
    const d = join(this.dir, "locks");
    await mkdir(d, { recursive: true });
    return this.fileLock(join(d, name + ".lock"), "consumer lock");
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
          await this.publish(TOPICS.dead, { topic, reason: "unparseable line", line: line.slice(0, 500) });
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

/**
 * local uses files; qstash (or its catalog name upstash) uses the built-in QStash client; every
 * other kind needs its command or webhook (fail closed otherwise). A command or webhook always wins.
 */
export function createQueue(ref: AdapterSlot, repoRoot: string, opts: CallOptions = {}): QueueClient {
  if (ref.kind === "local" && !hasEndpoint(ref)) return new LocalQueue(localQueueDir(ref, repoRoot));
  if (isQStashKind(ref.kind) && !hasEndpoint(ref)) return new QStashQueue(ref, opts);
  return new EndpointQueue(ref, opts);
}
