/**
 * Queue worker. One `runOnce`: STOP check first, take one job, apply the authority rule (a
 * refused job becomes an escalation for the interface station) and then the evidence gate for
 * spec and maker jobs (same escalation), lease its branch exclusively,
 * run kojo gates (the binary decides), record SHA-bound GateVerdicts, dispatch the StationJob to
 * the runtime adapter only when every gate passed, release the lease. Any error fails closed
 * (no dispatch). There is no merge code path anywhere in the edge.
 */
import { randomUUID } from "node:crypto";
import { hostname } from "node:os";
import { callAdapter, hasEndpoint, type CallOptions } from "./adapter.ts";
import { authorityEscalationJob, decideAuthority, ESCALATION_REASONS, governanceFrom, OWNER_ONLY, type Escalation, type Governance, type JobAction } from "./authority.ts";
import { checkEvidence, checkSpecPlacement, escalationJob, isObj, planningFrom, type EvidenceEntry, type PlanningPolicy, type RefusalReason } from "./evidence.ts";
import { guardVerifyReport, toVerdict, type KojoLike } from "./kojo-bin.ts";
import type { QueueClient } from "./queue.ts";
import { TOPICS } from "./topics.ts";
import { isStation, parseStationJob, type Actor, type AdapterSlot, type BranchLease, type GateVerdict, type StationJob } from "./types.ts";

/** A job message on the queue (bare, or as the payload of a relay Envelope). */
/**
 * A lease holder id that is unique per worker process start: host, pid and a random id, so a
 * recycled pid on the same host never looks like the worker that held an old lease.
 */
export function workerHolder(host: string = hostname(), pid: number = process.pid): string {
  return "edge-" + host + "-" + String(pid) + "-" + randomUUID();
}

export interface WorkerJob {
  job: StationJob;
  branch: string;
  baseSha: string;
  attempts?: number;
  route?: string;
  urgent?: boolean;
  evidence?: EvidenceEntry[];
  /** Who asked for this job: "owner", "edge" or a station. */
  requestedBy?: string;
  action?: JobAction;
  waitsOnHuman?: boolean;
  /** "relay": published from a verified tracker webhook. "edge": an escalation the worker published. */
  origin?: "relay" | "edge";
  /** From the authority rule, or from the evidence gate (which carries no needsOwner). */
  escalation?: Escalation | { from: string; reason: RefusalReason; workItemId: string };
}

export interface RuntimeClient {
  readonly kind: string;
  dispatch(job: StationJob): Promise<string>;
}

/** manual: a human runs the station. The job is parked on kojo.manual for them. */
export class ManualRuntime implements RuntimeClient {
  readonly kind = "manual";
  readonly queue: QueueClient;

  constructor(queue: QueueClient) {
    this.queue = queue;
  }

  async dispatch(job: StationJob): Promise<string> {
    const runId = "manual-" + job.workItemId + "-" + String(Date.now());
    await this.queue.publish(TOPICS.manual, { runId, job });
    return runId;
  }
}

/** Any runtime behind a command or webhook. The reply must be a run id string. */
export class EndpointRuntime implements RuntimeClient {
  readonly kind: string;
  readonly ref: AdapterSlot;
  readonly opts: CallOptions;

  constructor(ref: AdapterSlot, opts: CallOptions = {}) {
    if (!hasEndpoint(ref)) throw new Error("runtime kind " + ref.kind + " needs adapters.runtime.command or adapters.runtime.webhook");
    this.kind = ref.kind;
    this.ref = ref;
    this.opts = opts;
  }

  async dispatch(job: StationJob): Promise<string> {
    const r = await callAdapter("runtime", this.ref, "dispatch", job, this.opts);
    if (typeof r !== "string" || r.length === 0) throw new Error("dispatch result must be a run id string");
    return r;
  }
}

export function createRuntime(ref: AdapterSlot, queue: QueueClient, opts: CallOptions = {}): RuntimeClient {
  if (hasEndpoint(ref)) return new EndpointRuntime(ref, opts);
  if (ref.kind === "manual") return new ManualRuntime(queue);
  // cmux: one acpmux session per station run, through the kojo binary's own adapter.
  if (ref.kind === "cmux") return new EndpointRuntime({ ...ref, command: "kojo cmux-runtime" }, opts);
  throw new Error("runtime kind " + ref.kind + " has no built-in edge client; set adapters.runtime.command or adapters.runtime.webhook");
}

export interface GateSpec {
  gate: string;
  args: string[];
}

export interface WorkerConfig {
  queue: QueueClient;
  kojo: KojoLike;
  runtime: RuntimeClient;
  repoRoot: string;
  /** Lease holder id, unique per worker process. */
  holder: string;
  topic?: string;
  consumer?: string;
  verdictTopic?: string;
  dispatchTopic?: string;
  deadTopic?: string;
  leaseTtlSec?: number;
  /** Require kojo guard --verify to pass (pinned binary). Default true. */
  requirePinnedGuard?: boolean;
  /** Gates to run per job. Default: branch-name on the leased branch. */
  gates?: (j: WorkerJob) => GateSpec[];
  maxAttempts?: number;
  /** Unix seconds. */
  now?: () => number;
  /** Who may delegate and route. Default: interface station desk. */
  governance?: Governance;
  /** The loaded planning policy. Absent means the defaults, which refuse every spec job. A throw refuses the job. */
  planning?: () => PlanningPolicy;
}

export type RunOnceResult =
  | { kind: "stopped"; reason: string }
  | { kind: "idle" }
  | { kind: "invalid"; error: string }
  | { kind: "lease-busy"; branch: string; requeued: boolean }
  | { kind: "escalated"; reason: string; to: string }
  | { kind: "gates-failed"; verdicts: GateVerdict[] }
  | { kind: "dispatched"; runId: string; verdicts: GateVerdict[] }
  | { kind: "error"; error: string; verdicts: GateVerdict[] };

const oneOf = (v: unknown, list: readonly string[]) => typeof v === "string" && list.includes(v);

// A Record so that a new refusal reason in evidence.ts fails the typecheck until it is listed.
const EVIDENCE_REASONS: Record<RefusalReason, true> = {
  "evidence-missing": true,
  "evidence-kind-invalid": true,
  "evidence-source-unknown": true,
  "spec-not-remote": true,
};

function isEscalation(v: unknown): v is NonNullable<WorkerJob["escalation"]> {
  if (!isObj(v) || typeof v["from"] !== "string" || typeof v["workItemId"] !== "string") return false;
  if (oneOf(v["reason"], ESCALATION_REASONS)) return typeof v["needsOwner"] === "boolean";
  return oneOf(v["reason"], Object.keys(EVIDENCE_REASONS)) && v["needsOwner"] === undefined;
}

type AuthorityFields = Pick<WorkerJob, "requestedBy" | "action" | "waitsOnHuman" | "origin" | "escalation">;

/** The optional authority fields of a job message. An unknown value throws (the job is invalid). */
function parseAuthorityFields(m: Record<string, unknown>): AuthorityFields {
  const checks: Record<keyof AuthorityFields, (v: unknown) => boolean> = {
    requestedBy: (v) => v === "owner" || v === "edge" || (typeof v === "string" && isStation(v)),
    action: (v) => oneOf(v, ["dispatch", "escalation", ...OWNER_ONLY]),
    waitsOnHuman: (v) => typeof v === "boolean",
    origin: (v) => oneOf(v, ["relay", "edge"]),
    escalation: isEscalation,
  };
  const out: Record<string, unknown> = {};
  for (const [key, ok] of Object.entries(checks)) {
    const v = m[key];
    if (v === undefined) continue;
    if (!ok(v)) throw new Error("job message has an unknown " + key);
    out[key] = v;
  }
  return out as AuthorityFields;
}

/** Unwrap a relay Envelope and validate the job strictly. */
export function parseWorkerJob(raw: unknown): WorkerJob {
  let m = raw as Record<string, unknown> | null;
  if (m && typeof m === "object" && "payload" in m && "topic" in m) m = m["payload"] as Record<string, unknown> | null;
  if (!m || typeof m !== "object") throw new Error("job message must be an object");
  const job = parseStationJob(m["job"]);
  const branch = m["branch"];
  const baseSha = m["baseSha"];
  if (typeof branch !== "string" || branch.length === 0) throw new Error("job message needs a branch");
  if (typeof baseSha !== "string" || baseSha.length === 0) throw new Error("job message needs a baseSha");
  const attempts = typeof m["attempts"] === "number" ? m["attempts"] : 0;
  const evidence = m["evidence"];
  if (evidence !== undefined && !(Array.isArray(evidence) && evidence.every(isObj))) throw new Error("job message evidence must be a list of objects");
  const wj: WorkerJob = { job, branch, baseSha, attempts, ...parseAuthorityFields(m) };
  // Copied onto the job so that a requeued message still carries them.
  for (const k of ["route", "urgent", "evidence"] as const) {
    if (m[k] !== undefined) Object.assign(wj, { [k]: m[k] });
  }
  return wj;
}

const nowSec = () => Math.floor(Date.now() / 1000);

async function isStopped(q: QueueClient): Promise<string | undefined> {
  try {
    return (await q.stopped()) ? "STOP kill switch is set" : undefined;
  } catch (e) {
    return "stop check failed, treating as stopped: " + (e as Error).message;
  }
}

export async function runOnce(cfg: WorkerConfig): Promise<RunOnceResult> {
  const q = cfg.queue;
  const topic = cfg.topic ?? TOPICS.jobs;
  const dead = cfg.deadTopic ?? TOPICS.dead;
  const stop = await isStopped(q);
  if (stop) return { kind: "stopped", reason: stop };
  // Checked before a job is taken, so bad governance leaves it queued.
  let governance: Governance;
  try {
    governance = governanceFrom({ governance: cfg.governance });
  } catch (e) {
    return { kind: "error", error: (e as Error).message, verdicts: [] };
  }

  let raw: unknown;
  try {
    raw = await q.next(topic, cfg.consumer ?? "worker");
  } catch (e) {
    return { kind: "error", error: "queue read failed: " + (e as Error).message, verdicts: [] };
  }
  if (raw === undefined) return { kind: "idle" };

  let wj: WorkerJob;
  try {
    wj = parseWorkerJob(raw);
  } catch (e) {
    const error = (e as Error).message;
    await q.publish(dead, { reason: error, message: raw }).catch(() => undefined);
    return { kind: "invalid", error };
  }

  const failJob = async (error: string): Promise<RunOnceResult> => {
    await q.publish(dead, { reason: error, message: wj }).catch(() => undefined);
    return { kind: "error", error, verdicts: [] };
  };
  const escalate = async (escalation: WorkerJob, reason: string, to: string): Promise<RunOnceResult> => {
    try {
      await q.publish(TOPICS.jobs, escalation);
    } catch (e) {
      return failJob("escalation publish failed: " + (e as Error).message);
    }
    return { kind: "escalated", reason, to };
  };
  const decision = decideAuthority(wj, governance);
  if (!decision.allow) {
    return escalate(authorityEscalationJob(wj, governance, decision.reason, decision.needsOwner), decision.reason, governance.interfaceStation);
  }
  let policy: PlanningPolicy;
  try {
    policy = cfg.planning?.() ?? planningFrom({});
  } catch (e) {
    return failJob((e as Error).message);
  }
  const reason = checkEvidence(wj, policy) ?? checkSpecPlacement(wj.job, policy);
  if (reason) return escalate(escalationJob(wj, reason, policy), reason, policy.interfaceStation);

  const now = (cfg.now ?? nowSec)();
  const lease: BranchLease = {
    branch: wj.branch,
    workItemId: wj.job.workItemId,
    holder: cfg.holder,
    baseSha: wj.baseSha,
    acquiredAt: now,
    expiresAt: now + (cfg.leaseTtlSec ?? 1800),
  };
  const maxAttempts = cfg.maxAttempts ?? 5;
  let got: boolean;
  try {
    got = await q.acquireLease(lease, now);
  } catch (e) {
    const error = "lease failed: " + (e as Error).message;
    const attempts = (wj.attempts ?? 0) + 1;
    if (attempts >= maxAttempts) {
      await q.publish(dead, { reason: error, attempts, message: wj }).catch(() => undefined);
    } else {
      await q.publish(topic, { ...wj, attempts }).catch(() => undefined);
    }
    return { kind: "error", error, verdicts: [] };
  }
  if (!got) {
    const attempts = (wj.attempts ?? 0) + 1;
    const requeued = attempts < maxAttempts;
    await q.publish(requeued ? topic : dead, requeued ? { ...wj, attempts } : { reason: "lease busy", message: wj }).catch(() => undefined);
    return { kind: "lease-busy", branch: wj.branch, requeued };
  }

  const verdicts: GateVerdict[] = [];
  const sha = wj.job.sha ?? wj.baseSha;
  const actor: Actor = { station: "edge", session: cfg.holder };
  try {
    if (cfg.requirePinnedGuard ?? true) {
      verdicts.push(toVerdict("guard-verify", sha, guardVerifyReport(await cfg.kojo.guardVerify()), actor));
    }
    const specs = cfg.gates ? cfg.gates(wj) : [{ gate: "branch-name", args: [wj.branch] }];
    for (const g of specs) {
      verdicts.push(toVerdict(g.gate, sha, await cfg.kojo.check(g.gate, g.args, cfg.repoRoot), actor));
    }
    for (const v of verdicts) await q.publish(cfg.verdictTopic ?? TOPICS.verdicts, v);
    if (verdicts.some((v) => v.status !== "pass")) return { kind: "gates-failed", verdicts };
    const late = await isStopped(q);
    if (late) return { kind: "stopped", reason: late };
    // Gates can take minutes: confirm the lease is still ours right before dispatch.
    const t = (cfg.now ?? nowSec)();
    const still = q.holdsLease ? await q.holdsLease(wj.branch, cfg.holder, t) : await q.acquireLease({ ...lease, acquiredAt: t, expiresAt: t + (cfg.leaseTtlSec ?? 1800) }, t);
    if (!still) {
      const error = "lease on " + wj.branch + " was lost before dispatch";
      await q.publish(dead, { reason: error, message: wj }).catch(() => undefined);
      return { kind: "error", error, verdicts };
    }
    const runId = await cfg.runtime.dispatch(wj.job);
    await q.publish(cfg.dispatchTopic ?? TOPICS.dispatched, { runId, job: wj.job, branch: wj.branch, sha, runtime: cfg.runtime.kind });
    return { kind: "dispatched", runId, verdicts };
  } catch (e) {
    const error = (e as Error).message;
    await q.publish(dead, { reason: error, message: wj }).catch(() => undefined);
    return { kind: "error", error, verdicts };
  } finally {
    await q.releaseLease(wj.branch, cfg.holder).catch(() => undefined);
  }
}

export interface LoopOptions {
  intervalMs?: number;
  signal?: AbortSignal;
  maxIterations?: number;
  onResult?: (r: RunOnceResult) => void;
}

/** Poll until aborted. Busy queues are drained without waiting; idle or stopped waits intervalMs. */
export async function runLoop(cfg: WorkerConfig, opts: LoopOptions = {}): Promise<number> {
  let n = 0;
  while (!opts.signal?.aborted && (opts.maxIterations === undefined || n < opts.maxIterations)) {
    const r = await runOnce(cfg);
    n++;
    opts.onResult?.(r);
    if (r.kind === "idle" || r.kind === "stopped" || r.kind === "error") {
      await new Promise<void>((res) => {
        const t = setTimeout(res, opts.intervalMs ?? 2000);
        opts.signal?.addEventListener("abort", () => {
          clearTimeout(t);
          res();
        }, { once: true });
      });
    }
  }
  return n;
}
