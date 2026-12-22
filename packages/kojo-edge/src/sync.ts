/**
 * Tracker sync and PrSnapshot normalization. Canonical WorkItem transitions and 5-part
 * handoff posts go out through the tracker adapter (none, local, linear, or command/webhook).
 * Readiness is decided by `kojo check ready --snapshot`, never here.
 */
import { mkdir, readFile, writeFile } from "node:fs/promises";
import { join, resolve } from "node:path";
import { callAdapter, hasEndpoint, type CallOptions } from "./adapter.ts";
import type { GateReport, KojoBin, ReadyArgs } from "./kojo-bin.ts";
import { LinearTracker } from "./linear.ts";
import { isWorkState, WORK_KINDS, type AdapterSlot, type CheckRun, type PrSnapshot, type WorkItem, type WorkState } from "./types.ts";

/** Legal moves. merged is absent as a target on purpose: only the owner merges. */
export const TRANSITIONS: Record<WorkState, readonly WorkState[]> = {
  intake: ["spec", "build", "blocked", "closed"],
  spec: ["build", "blocked", "closed"],
  build: ["review", "blocked", "closed"],
  review: ["build", "proof", "blocked", "closed"],
  proof: ["build", "merge-ready", "blocked", "closed"],
  "merge-ready": ["build", "blocked", "closed"],
  merged: ["closed"],
  closed: [],
  blocked: ["intake", "spec", "build", "review", "proof", "closed"],
};

export function canTransition(from: WorkState, to: WorkState): boolean {
  return TRANSITIONS[from].includes(to);
}

export interface TrackerClient {
  readonly kind: string;
  get(id: string): Promise<WorkItem>;
  post(id: string, body: string): Promise<void>;
  setState(id: string, state: WorkState): Promise<void>;
}

/** none: PR-only. Posts and moves are recorded nowhere; reading a work item is unknown. */
export class NoneTracker implements TrackerClient {
  readonly kind = "none";
  async get(id: string): Promise<WorkItem> {
    throw new Error("tracker none holds no work items (asked for " + id + ")");
  }
  async post(): Promise<void> {}
  async setState(): Promise<void> {}
}

interface LocalRecord {
  item: WorkItem;
  posts: { at: string; body: string }[];
}

/** local: one JSON file per work item under <dir>/<id>.json. */
export class LocalTracker implements TrackerClient {
  readonly kind = "local";
  readonly dir: string;

  constructor(dir: string) {
    this.dir = resolve(dir);
  }

  private path(id: string): string {
    if (!/^[A-Za-z0-9._-]+$/.test(id)) throw new Error("bad work item id " + id);
    return join(this.dir, id + ".json");
  }

  async read(id: string): Promise<LocalRecord> {
    return JSON.parse(await readFile(this.path(id), "utf8")) as LocalRecord;
  }

  async put(item: WorkItem): Promise<void> {
    await mkdir(this.dir, { recursive: true });
    let posts: LocalRecord["posts"] = [];
    try {
      posts = (await this.read(item.id)).posts;
    } catch {
      posts = [];
    }
    await writeFile(this.path(item.id), JSON.stringify({ item, posts }, null, 2) + "\n");
  }

  async get(id: string): Promise<WorkItem> {
    return (await this.read(id)).item;
  }

  async post(id: string, body: string): Promise<void> {
    const r = await this.read(id);
    r.posts.push({ at: new Date().toISOString(), body });
    await writeFile(this.path(id), JSON.stringify(r, null, 2) + "\n");
  }

  async setState(id: string, state: WorkState): Promise<void> {
    const r = await this.read(id);
    r.item.state = state;
    await writeFile(this.path(id), JSON.stringify(r, null, 2) + "\n");
  }
}

function parseWorkItem(x: unknown): WorkItem {
  if (typeof x !== "object" || x === null) throw new Error("tracker returned no work item");
  const o = x as Record<string, unknown>;
  if (typeof o["id"] !== "string" || typeof o["title"] !== "string") throw new Error("work item needs id and title");
  if (!isWorkState(o["state"])) throw new Error("work item state is unknown: " + String(o["state"]));
  const kind = o["kind"];
  if (typeof kind !== "string" || !(WORK_KINDS as readonly string[]).includes(kind)) throw new Error("work item kind is unknown: " + String(kind));
  return {
    id: o["id"],
    title: o["title"],
    kind: kind as WorkItem["kind"],
    state: o["state"],
    flags: Array.isArray(o["flags"]) ? o["flags"].map(String) : [],
    ...(typeof o["trackerRef"] === "string" ? { trackerRef: o["trackerRef"] } : {}),
  };
}

/** Any tracker behind a command or webhook (ops: get, post, set_state). */
export class EndpointTracker implements TrackerClient {
  readonly kind: string;
  readonly ref: AdapterSlot;
  readonly opts: CallOptions;

  constructor(ref: AdapterSlot, opts: CallOptions = {}) {
    if (!hasEndpoint(ref)) throw new Error("tracker kind " + ref.kind + " needs adapters.tracker.command or adapters.tracker.webhook");
    this.kind = ref.kind;
    this.ref = ref;
    this.opts = opts;
  }

  async get(id: string): Promise<WorkItem> {
    return parseWorkItem(await callAdapter("tracker", this.ref, "get", { id }, this.opts));
  }
  async post(id: string, body: string): Promise<void> {
    await callAdapter("tracker", this.ref, "post", { id, body }, this.opts);
  }
  async setState(id: string, state: WorkState): Promise<void> {
    await callAdapter("tracker", this.ref, "set_state", { id, state }, this.opts);
  }
}

export function createTracker(ref: AdapterSlot, repoRoot: string, opts: CallOptions = {}): TrackerClient {
  if (hasEndpoint(ref)) return new EndpointTracker(ref, opts);
  if (ref.kind === "none") return new NoneTracker();
  if (ref.kind === "linear") return new LinearTracker(ref, opts);
  if (ref.kind === "local") {
    const d = ref.options?.["dir"];
    return new LocalTracker(typeof d === "string" && d ? resolve(repoRoot, d) : join(repoRoot, ".kojo", "tracker"));
  }
  throw new Error("tracker kind " + ref.kind + " has no built-in edge client; set adapters.tracker.command or adapters.tracker.webhook");
}

/** The five parts every card post carries, in plain language. */
export interface Handoff {
  station: string;
  whatHappened: string;
  why: string;
  proof: string;
  next: string;
  neededFromOwner: string;
}

const EM_DASH = String.fromCharCode(0x2014);

/** Five labelled lines plus a footer. Throws when a part is empty or holds an em dash. */
export function formatHandoff(h: Handoff): string {
  const parts: [string, string][] = [
    ["What happened", h.whatHappened],
    ["Why", h.why],
    ["Proof", h.proof],
    ["Next", h.next],
    ["Needed from owner", h.neededFromOwner],
  ];
  for (const [label, v] of parts) {
    if (!v || v.trim().length === 0) throw new Error("handoff part '" + label + "' is empty");
    if (v.includes(EM_DASH)) throw new Error("handoff part '" + label + "' contains an em dash");
  }
  if (!/^[A-Za-z]+$/.test(h.station)) throw new Error("handoff station must be one word");
  const station = h.station[0]!.toUpperCase() + h.station.slice(1).toLowerCase();
  return parts.map(([l, v]) => "**" + l + ":** " + v.trim()).join("\n") + "\n\nWritten by Kojo (" + station + ")\n";
}

/** Move a work item along a legal edge and post the handoff. Never moves to merged. */
export async function transition(t: TrackerClient, id: string, from: WorkState, to: WorkState, h?: Handoff): Promise<void> {
  if (to === "merged") throw new Error("only the owner merges; the edge never moves a work item to merged");
  if (!canTransition(from, to)) throw new Error("illegal transition " + from + " -> " + to);
  const body = h ? formatHandoff(h) : undefined;
  await t.setState(id, to);
  if (body) await t.post(id, body);
}

function str(o: Record<string, unknown>, ...keys: string[]): string | undefined {
  for (const k of keys) {
    const v = o[k];
    if (typeof v === "string" && v.length > 0) return v;
  }
  return undefined;
}

export function normalizeCheckState(s: unknown): CheckRun["state"] {
  const v = String(s ?? "").toLowerCase();
  if (["pass", "passed", "success", "succeeded", "ok", "neutral", "skipped"].includes(v)) return "pass";
  if (["fail", "failed", "failure", "error", "errored", "cancelled", "canceled", "timed_out", "action_required"].includes(v)) return "fail";
  return "pending";
}

/** Loose adapter JSON (camelCase or snake_case) to a strict PrSnapshot. Unknown state throws. */
export function normalizePrSnapshot(raw: unknown): PrSnapshot {
  if (typeof raw !== "object" || raw === null) throw new Error("snapshot must be an object");
  const o = raw as Record<string, unknown>;
  const state = (str(o, "state") ?? "").toLowerCase();
  if (state !== "open" && state !== "closed" && state !== "merged") throw new Error("snapshot state is unknown: " + state);
  const headSha = str(o, "headSha", "head_sha");
  const baseBranch = str(o, "baseBranch", "base_branch", "base");
  if (!headSha || !baseBranch) throw new Error("snapshot needs headSha and baseBranch");
  const behindRaw = o["behindBy"] ?? o["behind_by"];
  const behindBy = typeof behindRaw === "number" && Number.isInteger(behindRaw) && behindRaw >= 0 ? behindRaw : null;
  const m = o["mergeable"];
  const mergeable: PrSnapshot["mergeable"] =
    m === true || m === "clean" ? "clean" : m === false || m === "conflicting" || m === "dirty" ? "conflicting" : "unknown";
  const checksRaw = Array.isArray(o["checks"]) ? (o["checks"] as unknown[]) : [];
  const checks: CheckRun[] = checksRaw.map((c) => {
    const r = (c ?? {}) as Record<string, unknown>;
    return { name: str(r, "name") ?? "check", state: normalizeCheckState(r["state"] ?? r["conclusion"] ?? r["status"]) };
  });
  // Fail closed: a missing or malformed thread count or label list is unknown, never "0" or
  // "no labels" (a stop or flag label could be hiding). checkReady turns the throw into exit 3.
  const threads = o["unresolvedThreads"] ?? o["unresolved_threads"];
  if (typeof threads !== "number" || !Number.isInteger(threads) || threads < 0) {
    throw new Error("snapshot unresolvedThreads must be a non-negative integer");
  }
  if (!Array.isArray(o["labels"])) throw new Error("snapshot labels must be an array");
  const labels = (o["labels"] as unknown[]).map((l) => {
    const name = typeof l === "string" ? l : str((l ?? {}) as Record<string, unknown>, "name");
    if (!name) throw new Error("snapshot label without a name");
    return name;
  });
  return {
    state,
    headSha,
    baseBranch,
    behindBy,
    mergeable,
    checks,
    unresolvedThreads: threads,
    labels,
  };
}

/** Normalize, then let kojo decide. 0 ready, 1 not ready, 3 unknown. */
export async function checkReady(kojo: KojoBin, raw: unknown, args: ReadyArgs, repoRoot?: string): Promise<GateReport> {
  let snap: PrSnapshot;
  try {
    snap = normalizePrSnapshot(raw);
  } catch (e) {
    return { ok: false, code: 3, lines: ["UNKNOWN " + (e as Error).message], fixes: ["make the vcs adapter return a full PrSnapshot"] };
  }
  return kojo.ready(snap, args, repoRoot);
}
