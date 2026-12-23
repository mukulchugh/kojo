/**
 * Edge view of kojo.json. Validation is kojo's job (`kojo config` must exit 0); the edge only
 * reads the adapters block, filling zero-infra defaults for missing slots, and the planning
 * and governance policies.
 */
import { readFile } from "node:fs/promises";
import { join } from "node:path";
import { governanceFrom, type Governance } from "./authority.ts";
import { planningFrom, type PlanningPolicy } from "./evidence.ts";
import type { KojoBin } from "./kojo-bin.ts";
import { DEFAULT_KINDS, SLOTS, type AdapterSlot, type AdaptersConfig } from "./types.ts";

export interface EdgeConfig {
  repoRoot: string;
  raw: Record<string, unknown>;
  adapters: AdaptersConfig;
  baseBranch: string;
  planning: PlanningPolicy;
  governance: Governance;
}

export function adaptersFrom(raw: Record<string, unknown>): AdaptersConfig {
  const block = (raw["adapters"] ?? {}) as Record<string, unknown>;
  const out = {} as AdaptersConfig;
  for (const s of SLOTS) {
    const v = block[s];
    if (v && typeof v === "object" && typeof (v as AdapterSlot).kind === "string") {
      out[s] = v as AdapterSlot;
    } else {
      out[s] = { kind: DEFAULT_KINDS[s] };
    }
  }
  return out;
}

/** Fails closed when kojo says the config is invalid or the file is unreadable. */
export async function loadEdgeConfig(repoRoot: string, kojo: KojoBin): Promise<EdgeConfig> {
  const v = await kojo.config(repoRoot);
  if (v.code !== 0) {
    throw new Error("kojo config failed (exit " + String(v.code) + "):\n" + (v.stdout + v.stderr).trim() + (v.error ? "\n" + v.error : ""));
  }
  const raw = JSON.parse(await readFile(join(repoRoot, "kojo.json"), "utf8")) as Record<string, unknown>;
  const repo = (raw["repo"] ?? {}) as Record<string, unknown>;
  return {
    repoRoot,
    raw,
    adapters: adaptersFrom(raw),
    baseBranch: typeof repo["defaultBaseBranch"] === "string" ? repo["defaultBaseBranch"] : "staging",
    planning: planningFrom(raw),
    governance: governanceFrom(raw),
  };
}
