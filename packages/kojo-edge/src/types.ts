/**
 * TypeScript mirrors of the canonical Kojo protocol (kojo_core::protocol and kojo_core::adapters).
 * Field names and enum spellings match the Rust serde output exactly, so JSON crosses the
 * Rust and TypeScript boundary unchanged. Vendor-free: nothing here names a tool.
 */

export const WORK_STATES = [
  "intake",
  "spec",
  "build",
  "review",
  "proof",
  "merge-ready",
  "merged",
  "closed",
  "blocked",
] as const;
export type WorkState = (typeof WORK_STATES)[number];

export const WORK_KINDS = ["feature", "bug", "chore", "docs", "research", "signal"] as const;
export type WorkKind = (typeof WORK_KINDS)[number];

export type Size = "xs" | "s" | "m" | "l";

/** One unit of work, independent of which tracker holds it. */
export interface WorkItem {
  id: string;
  title: string;
  kind: WorkKind;
  state: WorkState;
  size?: Size;
  /** Risk flags such as security or migration. Any flag adds the security review station. */
  flags: string[];
  /** Opaque reference the tracker adapter understands. */
  trackerRef?: string;
}

export interface Criterion {
  id: string;
  statement: string;
  proofMethod: string;
}

/** A spec frozen by hash. Any change after freeze is a new version with a new hash. */
export interface FrozenSpec {
  workItemId: string;
  version: number;
  specHash: string;
  contractHash: string;
  criteria: Criterion[];
  allowedPaths: string[];
  outOfScope: string[];
  frozenAt: string;
}

/** Exclusive right to push one branch, held by one station run. Times are unix seconds. */
export interface BranchLease {
  branch: string;
  workItemId: string;
  holder: string;
  baseSha: string;
  acquiredAt: number;
  expiresAt: number;
}

export type VerdictStatus = "pass" | "fail" | "unknown";

export interface Actor {
  station: string;
  session: string;
  modelFamily?: string;
}

/** A verdict bound to one exact commit SHA. */
export interface GateVerdict {
  gate: string;
  sha: string;
  status: VerdictStatus;
  exitCode: number;
  actor: Actor;
  fixes: string[];
}

/** LIVE means reachable on a preview, nothing proven. LIVE is never PASS. */
export type ProofStatus = "pass" | "fail" | "live" | "blocked";

export interface ProofArtifact {
  criterionId: string;
  sha: string;
  method: string;
  evidence: string;
  status: ProofStatus;
  actor: Actor;
}

export type CheckState = "pass" | "fail" | "pending";

export interface CheckRun {
  name: string;
  state: CheckState;
}

/** Normalized PR state a vcs adapter reports. Gates read this, never a vendor API. */
export interface PrSnapshot {
  state: "open" | "closed" | "merged";
  headSha: string;
  baseBranch: string;
  /** Commits behind the base. null means unknown. */
  behindBy: number | null;
  mergeable: "clean" | "conflicting" | "unknown";
  checks: CheckRun[];
  unresolvedThreads: number;
  labels: string[];
}

/** The stations a job may target. Anything else is rejected (fail closed). */
export const STATIONS = [
  "desk",
  "spec",
  "maker",
  "critic",
  "sentinel",
  "witness",
  "inquiry",
  "watch",
  "recorder",
  "foreman",
  "scribe",
] as const;
export type Station = (typeof STATIONS)[number];

/** A job for one station run. */
export interface StationJob {
  station: string;
  workItemId: string;
  sha?: string | null;
  /** Fresh context required (review and proof stations). */
  freshContext: boolean;
}

export const SLOTS = ["runtime", "vcs", "tracker", "preview", "queue", "signals"] as const;
export type SlotName = (typeof SLOTS)[number];

/** Zero-infra default per slot, the same as kojo_core::adapters::Slot::default_kind. */
export const DEFAULT_KINDS: Record<SlotName, string> = {
  runtime: "manual",
  vcs: "git",
  tracker: "none",
  preview: "none",
  queue: "local",
  signals: "none",
};

/** One configured adapter slot (kojo.json adapters.<slot>). */
export interface AdapterSlot {
  kind: string;
  /** Reads {"slot","op","payload"} on stdin, writes {"ok":true,"result":...} on stdout. */
  command?: string;
  /** HTTPS endpoint speaking the same JSON contract. */
  webhook?: string;
  /** Names of env vars only. Secrets never live in kojo.json. */
  envVars?: string[];
  options?: Record<string, unknown>;
}

export type AdaptersConfig = Record<SlotName, AdapterSlot>;

/** A normalized inbound event, the only shape the edge publishes. */
export interface Envelope {
  id: string;
  slot: SlotName;
  type: string;
  topic: string;
  receivedAt: string;
  payload: unknown;
}

/** Auto-merge is a constant, not a setting. */
export const ALLOW_AUTO_MERGE = false as const;

export function isSlot(s: string): s is SlotName {
  return (SLOTS as readonly string[]).includes(s);
}

export function isStation(s: string): s is Station {
  return (STATIONS as readonly string[]).includes(s);
}

export function isWorkState(s: unknown): s is WorkState {
  return typeof s === "string" && (WORK_STATES as readonly string[]).includes(s);
}

/** LIVE is never PASS: only an explicit pass counts. */
export function proofCountsAsPass(s: ProofStatus): boolean {
  return s === "pass";
}

/** A verdict counts only as an explicit pass on the exact SHA. Unknown is never a pass. */
export function verdictPassesOn(v: GateVerdict, sha: string): boolean {
  return v.status === "pass" && v.sha === sha;
}

function isObj(x: unknown): x is Record<string, unknown> {
  return typeof x === "object" && x !== null && !Array.isArray(x);
}

/** Strict StationJob parse. Throws on anything unexpected (fail closed). */
export function parseStationJob(x: unknown): StationJob {
  if (!isObj(x)) throw new Error("StationJob must be an object");
  const { station, workItemId, sha, freshContext } = x;
  if (typeof station !== "string" || !isStation(station)) {
    throw new Error("StationJob.station is not a known station: " + String(station));
  }
  if (typeof workItemId !== "string" || workItemId.length === 0) {
    throw new Error("StationJob.workItemId must be a non-empty string");
  }
  if (sha !== undefined && sha !== null && typeof sha !== "string") {
    throw new Error("StationJob.sha must be a string or null");
  }
  if (typeof freshContext !== "boolean") throw new Error("StationJob.freshContext must be a boolean");
  return { station, workItemId, sha: sha ?? null, freshContext };
}

/** Strict BranchLease parse. */
export function parseBranchLease(x: unknown): BranchLease {
  if (!isObj(x)) throw new Error("BranchLease must be an object");
  const { branch, workItemId, holder, baseSha, acquiredAt, expiresAt } = x;
  if (
    typeof branch !== "string" ||
    typeof workItemId !== "string" ||
    typeof holder !== "string" ||
    typeof baseSha !== "string" ||
    typeof acquiredAt !== "number" ||
    typeof expiresAt !== "number"
  ) {
    throw new Error("BranchLease has missing or mistyped fields");
  }
  if (!Number.isSafeInteger(acquiredAt) || !Number.isSafeInteger(expiresAt)) {
    throw new Error("BranchLease times must be finite safe integers (seconds)");
  }
  return { branch, workItemId, holder, baseSha, acquiredAt, expiresAt };
}

export function leaseExpired(l: BranchLease, nowSec: number): boolean {
  return nowSec >= l.expiresAt;
}
