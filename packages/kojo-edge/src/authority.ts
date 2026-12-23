/**
 * Guardrail G14: the configured interface station is the sole permission authority for
 * delegation, routing and every approval outside OWNER_ONLY, which stays with the human owner.
 * A pure decision on the job message; the worker applies it before any lease, gate or dispatch.
 * `requestedBy` and `origin` are routing claims carried on the queue, not identity proofs.
 */
import { AdapterError } from "./adapter.ts";
import { isStation, type Station } from "./types.ts";
import type { WorkerJob } from "./worker.ts";

export const OWNER_ONLY = ["merge", "release", "migration", "architecture", "security"] as const;
export type OwnerOnlyAction = (typeof OWNER_ONLY)[number];
export type JobAction = "dispatch" | "escalation" | OwnerOnlyAction;

export const ESCALATION_REASONS = [
  "owner-only-action",
  "escalation-rerouted",
  "downstream-waited-on-human",
  "delegation-sender-missing",
  "delegation-not-from-interface",
] as const;
export type EscalationReason = (typeof ESCALATION_REASONS)[number];

export interface Escalation {
  /** The sender of the refused job, or its target station when it named no sender. */
  from: string;
  reason: EscalationReason;
  needsOwner: boolean;
  workItemId: string;
}

export interface Governance {
  interfaceStation: Station;
}

export type AuthorityDecision = { allow: true } | { allow: false; reason: EscalationReason; needsOwner: boolean };

const GOVERNANCE_KEYS = ["interfaceStation", "downstreamMayWaitOnHuman", "ownerOnly"];

function refuse(path: string, fix: string): never {
  throw new AdapterError("invalid " + path + ". FIX: " + fix);
}

/** The governance block of kojo.json with defaults. Throws on anything the schema refuses. */
export function governanceFrom(raw: Record<string, unknown>): Governance {
  const block = raw["governance"];
  if (block === undefined) return { interfaceStation: "desk" };
  if (typeof block !== "object" || block === null || Array.isArray(block)) refuse("governance", "set governance to an object, or remove it");
  const g = block as Record<string, unknown>;
  for (const k of Object.keys(g)) {
    if (!GOVERNANCE_KEYS.includes(k)) refuse("governance", "remove the unknown key; allowed keys: " + GOVERNANCE_KEYS.join(", "));
  }
  const station = g["interfaceStation"] === undefined ? "desk" : g["interfaceStation"];
  if (typeof station !== "string" || !isStation(station)) refuse("governance.interfaceStation", "name one of the Kojo stations");
  const waits = g["downstreamMayWaitOnHuman"];
  if (waits !== undefined && waits !== false) refuse("governance.downstreamMayWaitOnHuman", "set it to false");
  const owner = g["ownerOnly"];
  if (owner !== undefined && JSON.stringify(owner) !== JSON.stringify(OWNER_ONLY)) {
    refuse("governance.ownerOnly", "set it to " + JSON.stringify(OWNER_ONLY));
  }
  return { interfaceStation: station };
}

const allow: AuthorityDecision = { allow: true };
const escalate = (reason: EscalationReason, needsOwner = false): AuthorityDecision => ({ allow: false, reason, needsOwner });

/** The first matching rule wins. */
export function decideAuthority(job: WorkerJob, g: Governance): AuthorityDecision {
  if ((OWNER_ONLY as readonly string[]).includes(job.action ?? "")) return escalate("owner-only-action", true);
  if (job.job.station === g.interfaceStation) return allow;
  if (job.action === "escalation") return escalate("escalation-rerouted");
  if (job.waitsOnHuman) return escalate("downstream-waited-on-human");
  if (job.requestedBy === g.interfaceStation) return allow;
  if (job.requestedBy !== undefined) return escalate("delegation-not-from-interface");
  return job.origin === "relay" ? allow : escalate("delegation-sender-missing");
}

/** The job that puts a refused one in front of the interface station. origin "edge" marks it as the edge's own. */
export function authorityEscalationJob(job: WorkerJob, g: Governance, reason: EscalationReason, needsOwner: boolean): WorkerJob {
  return {
    job: { ...job.job, station: g.interfaceStation },
    branch: job.branch,
    baseSha: job.baseSha,
    action: "escalation",
    origin: "edge",
    requestedBy: "edge",
    escalation: { from: job.requestedBy ?? job.job.station, reason, needsOwner, workItemId: job.job.workItemId },
  };
}
