/**
 * The evidence gate (guardrail G13). Decides from kojo.json and the job wrapper alone whether a
 * spec or maker job may be dispatched. It checks presence, kind and configured source only:
 * whether a link resolves or proves anything is for Spec and Witness to judge.
 */
import { AdapterError } from "./adapter.ts";
import { isStation, type StationJob } from "./types.ts";
import type { WorkerJob } from "./worker.ts";

export const EVIDENCE_KINDS = ["prod-signal", "telemetry", "metrics", "benchmark", "bug-repro", "inquiry-brief"] as const;

const GATED: readonly string[] = ["spec", "maker"];

export interface EvidenceEntry {
  kind: string;
  link: string;
  source?: string;
}

export type RefusalReason = "evidence-missing" | "evidence-kind-invalid" | "evidence-source-unknown" | "spec-not-remote";

export interface PlanningPolicy {
  /** Configured read-only source names an evidence entry may cite. */
  sources: ReadonlySet<string>;
  /** True only when the configured runtime runs Spec away from the local machine. */
  specRemote: boolean;
  /** Station that receives refused jobs. Never a gated one, so an escalation cannot loop. */
  interfaceStation: string;
}

export function isObj(x: unknown): x is Record<string, unknown> {
  return typeof x === "object" && x !== null && !Array.isArray(x);
}

const obj = (x: unknown): Record<string, unknown> => (isObj(x) ? x : {});

function block(x: unknown, path: string, keys: string[]): Record<string, unknown> {
  if (x === undefined) return {};
  if (!isObj(x) || Object.keys(x).some((k) => !keys.includes(k))) {
    throw new AdapterError(path + " is not valid. FIX: make " + path + " an object with only " + keys.join(", "));
  }
  return x;
}

function fixed(value: unknown, want: unknown, path: string): void {
  if (value !== undefined && JSON.stringify(value) !== JSON.stringify(want)) {
    throw new AdapterError("INVARIANT violated: " + path + " cannot change. FIX: set " + path + " to " + JSON.stringify(want) + " or remove it");
  }
}

function configuredSources(raw: Record<string, unknown>): Set<string> {
  const out = new Set<string>();
  const add = (name: unknown): void => {
    if (typeof name === "string" && name.length > 0) out.add(name);
  };
  const listed = obj(raw["signals"])["readOnlySources"];
  if (Array.isArray(listed)) for (const s of listed) add(obj(s)["name"]);
  const signals = obj(obj(raw["adapters"])["signals"])["kind"];
  if (typeof signals === "string" && signals !== "none") out.add("signals");
  const connectors = raw["connectors"];
  const entries: [string | undefined, unknown][] = Array.isArray(connectors) ? connectors.map((c) => [undefined, c]) : Object.entries(obj(connectors));
  for (const [key, c] of entries) {
    if (obj(c)["mode"] === "read-only") add(obj(c)["name"] ?? key);
  }
  return out;
}

/** The planning policy of a kojo.json value. Absent means the defaults; a weakened block throws. */
export function planningFrom(raw: Record<string, unknown>): PlanningPolicy {
  const planning = block(raw["planning"], "planning", ["evidence", "specPlacement"]);
  const evidence = block(planning["evidence"], "planning.evidence", ["required", "kinds"]);
  const placement = block(planning["specPlacement"], "planning.specPlacement", ["remoteOnly"]);
  fixed(evidence["required"], true, "planning.evidence.required");
  fixed(evidence["kinds"], EVIDENCE_KINDS, "planning.evidence.kinds");
  fixed(placement["remoteOnly"], true, "planning.specPlacement.remoteOnly");

  const interfaceStation = obj(raw["governance"])["interfaceStation"] ?? "desk";
  if (typeof interfaceStation !== "string" || !isStation(interfaceStation) || GATED.includes(interfaceStation)) {
    throw new AdapterError("governance.interfaceStation is not valid. FIX: name a known station other than " + GATED.join(" or "));
  }

  const runtime = obj(obj(raw["adapters"])["runtime"]);
  const stationRemoteOnly = obj(obj(raw["stations"])["spec"])["remoteOnly"];
  return {
    sources: configuredSources(raw),
    specRemote: runtime["kind"] === "custom" && obj(runtime["options"])["remote"] === true && (stationRemoteOnly === undefined || stationRemoteOnly === true),
    interfaceStation,
  };
}

/** Why this job may not be dispatched for lack of evidence, or undefined to allow it. */
export function checkEvidence(wj: Pick<WorkerJob, "job" | "evidence">, policy: PlanningPolicy): RefusalReason | undefined {
  if (!GATED.includes(wj.job.station)) return undefined;
  const list = wj.evidence ?? [];
  if (list.length === 0) return "evidence-missing";
  if (list.some((e) => !(EVIDENCE_KINDS as readonly string[]).includes(e.kind))) return "evidence-kind-invalid";
  if (list.some((e) => typeof e.link !== "string" || e.link.trim().length === 0)) return "evidence-missing";
  if (list.some((e) => e.source !== undefined && !policy.sources.has(e.source))) return "evidence-source-unknown";
  return undefined;
}

export function checkSpecPlacement(job: StationJob, policy: PlanningPolicy): RefusalReason | undefined {
  return job.station === "spec" && !policy.specRemote ? "spec-not-remote" : undefined;
}

/** The job that tells the interface station why the edge refused another one. */
export function escalationJob(wj: WorkerJob, reason: RefusalReason, policy: PlanningPolicy): WorkerJob {
  const { workItemId, sha, station } = wj.job;
  return {
    job: { station: policy.interfaceStation, workItemId, sha: sha ?? null, freshContext: true },
    branch: wj.branch,
    baseSha: wj.baseSha,
    attempts: 0,
    action: "escalation",
    origin: "edge",
    requestedBy: "edge",
    escalation: { from: station, reason, workItemId },
  };
}
