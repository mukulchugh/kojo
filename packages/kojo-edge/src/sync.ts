/**
 * Tracker sync and PrSnapshot normalization. Canonical WorkItem transitions and handoff posts
 * (the legacy 5-part format or a typed v1 packet) go out through the tracker adapter (none,
 * local, linear, or command/webhook).
 * Readiness is decided by `kojo check ready --snapshot`, never here.
 */
import { mkdir, readFile, writeFile } from "node:fs/promises";
import { join, resolve } from "node:path";
import { callAdapter, hasEndpoint, type CallOptions } from "./adapter.ts";
import type { GateReport, KojoBin, ReadyArgs } from "./kojo-bin.ts";
import { LinearTracker } from "./linear.ts";
import { isStation, isWorkState, WORK_KINDS, type AdapterSlot, type CheckRun, type PrSnapshot, type Station, type VerdictStatus, type WorkItem, type WorkState } from "./types.ts";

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

/** The five parts of a legacy card post, in plain language. */
export interface Handoff {
  station: string;
  whatHappened: string;
  why: string;
  proof: string;
  next: string;
  neededFromOwner: string;
}

const EM_DASH = String.fromCharCode(0x2014);

/**
 * A legacy handoff renders as five labelled lines plus a footer and throws when a part is empty or
 * holds an em dash. An input with a `schema` key is parsed and rendered as a v1 packet.
 */
export function formatHandoff(h: Handoff | HandoffV1): string {
  if ("schema" in h) return renderHandoffV1(parseHandoffV1(h));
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

const HANDOFF_SCHEMA = "kojo.handoff/v1";
const DECISION_SOURCES = ["owner", "spec", "adr"] as const;
const CRITERION_STATUSES: readonly VerdictStatus[] = ["pass", "fail", "unknown"];

export interface HandoffDecision {
  id: string;
  text: string;
  /** A claim by the sender; receivers check ref. */
  source: (typeof DECISION_SOURCES)[number];
  ref: string;
}

export interface HandoffCriterion {
  id: string;
  status: VerdictStatus;
  /** Empty only when status is unknown. */
  proof: string;
}

export interface ContextDigestEntry {
  path: string;
  /** Git blob SHA at the merge base. */
  sha: string;
}

/**
 * The typed transition record, the mirror of kojo_core::protocol::HandoffV1. It cites git and
 * never holds file contents: when the two disagree, git wins and the packet is stale.
 */
export interface HandoffV1 {
  schema: typeof HANDOFF_SCHEMA;
  card: string;
  fromStation: Station;
  toStation: Station;
  runId: string;
  partition: string;
  baseSha: string;
  headSha: string;
  specHash: string;
  contractHash: string;
  decisions: HandoffDecision[];
  criteria: HandoffCriterion[];
  staleGates: string[];
  lessonsCited: string[];
  contextDigest: ContextDigestEntry[];
  proof: string;
  whatHappened: string;
  why: string;
  next: string;
  neededFromOwner: string;
  whatDidNotRun: string;
  openRisks: string;
}

/** What Critic and Witness see. An allowlist, so a field added to HandoffV1 stays hidden. */
export type BlindHandoffV1 = Pick<HandoffV1, "schema" | "card" | "fromStation" | "toStation" | "partition" | "baseSha" | "headSha" | "specHash" | "contractHash" | "decisions" | "criteria" | "contextDigest"> & { view: "blind" };

const NOT_ONE_LINE = /[\p{Cc}\u2028\u2029]/u;

/** Blank is only space, tab, CR and LF, as on the Rust side. The lookbehind keeps it linear. */
const trimBlank = (s: string): string => s.replace(/^[ \t\r\n]+|(?<![ \t\r\n])[ \t\r\n]+$/g, "");

type Parse<T> = (v: unknown, at: string) => T;

function text(ok: (s: string) => boolean, rule: string): Parse<string> {
  return (v, at) => {
    if (typeof v !== "string" || !ok(v)) throw new Error(at + " " + rule);
    if (/[\u2014\p{Cs}]/u.test(v)) throw new Error(at + " contains an em dash or a lone surrogate");
    return v;
  };
}

const pointer = text((s) => /^[!-~]{1,512}$/.test(s), "must be a pointer: 1 to 512 printable ASCII characters, no space");
const hex40 = text((s) => /^[0-9a-f]{40}$/.test(s), "must be 40 lowercase hex characters");
const hash = text((s) => /^sha256:[0-9a-f]{64}$/.test(s), "must be sha256: and 64 lowercase hex characters");
const id = text((s) => /^[A-Za-z0-9._-]+$/.test(s), "must use only letters, digits, dot, underscore or dash");
const prose = text((s) => trimBlank(s) !== "", "must not be blank");

function oneOf<T extends string>(allowed: readonly T[]): Parse<T> {
  return (v, at) => {
    if (!(allowed as readonly unknown[]).includes(v)) throw new Error(at + ": unknown variant `" + String(v) + "`, expected one of " + allowed.join(", "));
    return v as T;
  };
}

const station = text(isStation, "is not a known station") as Parse<Station>;

/** An object with exactly the shape's keys, copied field by field. */
function object<T>(shape: { [K in keyof T]: Parse<T[K]> }): Parse<T> {
  return (x, at) => {
    const where = at || "packet";
    if (typeof x !== "object" || x === null || Array.isArray(x)) throw new Error(where + " must be an object");
    const o = x as Record<string, unknown>;
    for (const k of Object.keys(o)) if (!Object.hasOwn(shape, k)) throw new Error(where + ": unknown field `" + k + "`");
    const out = Object.entries(shape as Record<string, Parse<unknown>>).map(([k, parse]) => {
      if (!Object.hasOwn(o, k)) throw new Error(where + ": missing field `" + k + "`");
      return [k, parse(o[k], at ? at + "." + k : k)];
    });
    return Object.fromEntries(out) as T;
  };
}

/** A list whose key values, when a key is given, are unique. */
function list<T>(item: Parse<T>, key?: keyof T & string): Parse<T[]> {
  return (v, at) => {
    if (!Array.isArray(v)) throw new Error(at + " must be a list");
    // Array.from visits holes, so a sparse list cannot skip the item check.
    const items = Array.from(v, (x: unknown, i) => item(x, at + "[" + i + "]"));
    if (key && new Set(items.map((x) => x[key])).size !== items.length) throw new Error("duplicate " + key + " in " + at);
    return items;
  };
}

const packetShape = object<HandoffV1>({
  schema: text((s) => s === HANDOFF_SCHEMA, "must be " + HANDOFF_SCHEMA) as Parse<typeof HANDOFF_SCHEMA>,
  card: id,
  fromStation: station,
  toStation: station,
  runId: pointer,
  partition: pointer,
  baseSha: hex40,
  headSha: hex40,
  specHash: hash,
  contractHash: hash,
  decisions: list(
    object<HandoffDecision>({
      id,
      text: text((s) => trimBlank(s) !== "" && !NOT_ONE_LINE.test(s), "must be one non-blank line"),
      source: oneOf(DECISION_SOURCES),
      ref: pointer,
    }),
    "id",
  ),
  criteria: list(
    object<HandoffCriterion>({
      id: text((s) => /^C[1-9][0-9]*$/.test(s), "must be C and a number, such as C1"),
      status: oneOf(CRITERION_STATUSES),
      proof: (v, at) => (v === "" ? "" : pointer(v, at)),
    }),
    "id",
  ),
  staleGates: list(pointer),
  lessonsCited: list(pointer),
  contextDigest: list(
    object<ContextDigestEntry>({
      path: text(
        (s) => !NOT_ONE_LINE.test(s) && !s.includes("\\") && s.split("/").every((part) => part !== "" && part !== "." && part !== ".."),
        "must be a repo-relative path on one line",
      ),
      sha: hex40,
    }),
    "path",
  ),
  proof: pointer,
  whatHappened: prose,
  why: prose,
  next: prose,
  neededFromOwner: prose,
  whatDidNotRun: prose,
  openRisks: prose,
});

/** Strict v1 parse into a fresh copy. Throws on anything unexpected. Checks shape, not truth. */
export function parseHandoffV1(x: unknown): HandoffV1 {
  const packet = packetShape(x, "");
  packet.criteria.forEach((c, i) => {
    if (c.proof === "" && c.status !== "unknown") throw new Error("criteria[" + i + "].proof must be a pointer, empty only when status is unknown");
  });
  return packet;
}

/**
 * The view for the receiving station. Critic and Witness never get the sender's prose.
 * An invalid packet or an unknown station throws; neither ever yields the full packet.
 */
export function handoffViewFor(packet: HandoffV1, receiver: string): HandoffV1 | BlindHandoffV1 {
  const p = parseHandoffV1(packet);
  if (!isStation(receiver)) throw new Error("view station is not a known station: " + receiver);
  if (receiver !== "critic" && receiver !== "witness") return p;
  const { schema, card, fromStation, toStation, partition, baseSha, headSha, specHash, contractHash, decisions, criteria, contextDigest } = p;
  return { schema, view: "blind", card, fromStation, toStation, partition, baseSha, headSha, specHash, contractHash, decisions, criteria, contextDigest };
}

/** Same bytes as kojo_core::protocol::format_handoff. Takes a parsed packet. */
function renderHandoffV1(p: HandoffV1): string {
  const rows = (label: string, items: string[]): string => (items.length ? "- " + label + ":\n  - " + items.join("\n  - ") : "- " + label + ": none");
  const inline = (label: string, items: string[]): string => "- " + label + ": " + (items.join(", ") || "none");
  const footer = p.fromStation[0]!.toUpperCase() + p.fromStation.slice(1);
  return [
    `**${p.card} handoff from ${p.fromStation} to ${p.toStation}**\n`,
    `**What happened:** ${trimBlank(p.whatHappened)}\n`,
    `**Why:** ${trimBlank(p.why)}\n`,
    `**Evidence:** ${p.proof}`,
    `- Run: ${p.runId} (partition ${p.partition})`,
    `- Base SHA: ${p.baseSha}\n- Head SHA: ${p.headSha}`,
    `- Spec hash: ${p.specHash}\n- Contract hash: ${p.contractHash}`,
    rows("Decisions", p.decisions.map((d) => `${d.id} (${d.source}, ${d.ref}): ${trimBlank(d.text)}`)),
    rows("Criteria", p.criteria.map((c) => `${c.id} ${c.status}: ${c.proof || "no proof"}`)),
    inline("Stale gates", p.staleGates),
    inline("Lessons cited", p.lessonsCited),
    rows("Context files", p.contextDigest.map((f) => `${f.path} at ${f.sha}`)) + "\n",
    `**What is next:** ${trimBlank(p.next)}\n`,
    `**Needed from the owner:** ${trimBlank(p.neededFromOwner)}\n`,
    `**What did not run:** ${trimBlank(p.whatDidNotRun)}\n`,
    `**Open risks:** ${trimBlank(p.openRisks)}\n`,
    `Written by Kojo (${footer})\n`,
  ].join("\n");
}

/** Move a work item along a legal edge and post the handoff. Never moves to merged. */
export async function transition(t: TrackerClient, id: string, from: WorkState, to: WorkState, h?: Handoff | HandoffV1): Promise<void> {
  if (to === "merged") throw new Error("only the owner merges; the edge never moves a work item to merged");
  if (!canTransition(from, to)) throw new Error("illegal transition " + from + " -> " + to);
  const body = h ? formatHandoff(h) : undefined;
  if (h && "schema" in h && h.card !== id) throw new Error("handoff card " + h.card + " does not match work item " + id);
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
