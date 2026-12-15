/**
 * Typed wrapper around the kojo Rust binary. The binary is the single source of truth:
 * the edge never reimplements a gate, it runs one and reads the exit code and JSON.
 * Binary: KOJO_BIN, else `kojo` on PATH.
 */
import { spawn } from "node:child_process";
import { mkdtemp, rm, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { join } from "node:path";
import { assertPassthrough, minimalEnv, protectedEnvOf } from "./adapter.ts";
import type { Actor, GateVerdict, PrSnapshot } from "./types.ts";

export interface KojoRun {
  /** Process exit code. null when the binary could not run or was killed. */
  code: number | null;
  stdout: string;
  stderr: string;
  ms: number;
  /** Set when the binary did not start or timed out. */
  error?: string;
}

/** kojo check ... --json output (kojo_core::report::Report::to_json). */
export interface GateReport {
  ok: boolean;
  code: number;
  lines: string[];
  fixes: string[];
}

export interface GuardDecision {
  permission: "allow" | "ask" | "deny";
  code: number | null;
  reason: string;
}

export interface TryStep {
  id: string;
  status: "pass" | "warn" | "fail" | "skip";
  exitCode: number;
  ms: number;
  detail: string;
  fixes: string[];
}

export interface TryOutcome {
  ok: boolean;
  code: number;
  dryRun: boolean;
  plan: null | {
    repoRoot: string;
    baseBranch: string;
    baseRef: string;
    issueKey: string;
    branch: string;
    notePath: string;
    sandbox: string;
    steps: string[];
  };
  steps: TryStep[];
  totalMs: number;
  sandboxDir: string | null;
  kept: boolean;
  cleanedUp: boolean;
  pushed: boolean;
  merged: boolean;
}

export interface ReadyArgs {
  sha: string;
  base?: string;
  stopLabel?: string;
  criticSha?: string;
  witnessSha?: string;
  sentinelSha?: string;
  flagged?: boolean;
  /** Structured gate verdicts. kojo needs a PASS on the head SHA from Critic and Witness
   * (and Sentinel when flagged); bare SHAs are only cross-checks. */
  verdicts?: GateVerdict[];
}

/** What the worker and server need from kojo. Lets tests inject a stub. */
export interface KojoLike {
  run(args: string[], stdin?: string): Promise<KojoRun>;
  check(gate: string, args: string[], repoRoot?: string): Promise<GateReport>;
  guardVerify(): Promise<KojoRun>;
  version(): Promise<string>;
}

export function resolveKojoBin(env: NodeJS.ProcessEnv = process.env): string {
  const b = env["KOJO_BIN"];
  return b && b.length > 0 ? b : "kojo";
}

export interface KojoBinOptions {
  bin?: string;
  cwd?: string;
  timeoutMs?: number;
  /** Where KOJO_BIN and passthrough values are read from (default process.env). */
  env?: NodeJS.ProcessEnv;
  /** Extra variable names kojo may see, beyond PATH, HOME and LANG. */
  envPassthrough?: readonly string[];
  /** Names that may never be passed through (for example the relay secret's env name). */
  protectedEnv?: readonly string[];
}

/**
 * A KojoBin that refuses every protected env name: the relay secret's name and every slot's
 * signingSecretEnv (protectedEnvOf), not only --secret-env.
 */
export function kojoBinFor(
  adapters: Parameters<typeof protectedEnvOf>[0],
  secretEnv: string,
  opts: Omit<KojoBinOptions, "protectedEnv"> = {},
): KojoBin {
  return new KojoBin({ ...opts, protectedEnv: protectedEnvOf(adapters, secretEnv) });
}

export class KojoBin implements KojoLike {
  readonly bin: string;
  readonly cwd: string | undefined;
  readonly timeoutMs: number;
  readonly env: NodeJS.ProcessEnv;
  readonly envPassthrough: readonly string[];

  constructor(opts: KojoBinOptions = {}) {
    this.env = opts.env ?? process.env;
    this.envPassthrough = opts.envPassthrough ?? ["KOJO_PLUGIN_DIR"];
    assertPassthrough(this.envPassthrough, opts.protectedEnv ?? []);
    this.bin = opts.bin ?? resolveKojoBin(this.env);
    this.cwd = opts.cwd;
    this.timeoutMs = opts.timeoutMs ?? 120000;
  }

  run(args: string[], stdin?: string): Promise<KojoRun> {
    const t0 = performance.now();
    return new Promise((resolve) => {
      let out = "";
      let err = "";
      let settled = false;
      const done = (r: Omit<KojoRun, "ms">) => {
        if (settled) return;
        settled = true;
        resolve({ ...r, ms: Math.round(performance.now() - t0) });
      };
      let child;
      try {
        child = spawn(this.bin, args, {
          cwd: this.cwd,
          env: minimalEnv(this.env, this.envPassthrough),
          stdio: ["pipe", "pipe", "pipe"],
        });
      } catch (e) {
        done({ code: null, stdout: "", stderr: "", error: (e as Error).message });
        return;
      }
      const timer = setTimeout(() => {
        child.kill("SIGKILL");
        done({ code: null, stdout: out, stderr: err, error: "kojo timed out after " + String(this.timeoutMs) + " ms" });
      }, this.timeoutMs);
      child.stdout.setEncoding("utf8").on("data", (d: string) => (out += d));
      child.stderr.setEncoding("utf8").on("data", (d: string) => (err += d));
      child.on("error", (e) => {
        clearTimeout(timer);
        done({ code: null, stdout: out, stderr: err, error: "kojo not runnable (" + this.bin + "): " + e.message });
      });
      child.on("close", (code) => {
        clearTimeout(timer);
        done({ code, stdout: out, stderr: err });
      });
      child.stdin.on("error", () => undefined);
      child.stdin.end(stdin ?? "");
    });
  }

  async version(): Promise<string> {
    const r = await this.run(["--version"]);
    if (r.code !== 0) throw new Error(r.error ?? "kojo --version exited " + String(r.code));
    return r.stdout.trim();
  }

  /**
   * kojo config <repo>/kojo.json: schema, invariants and adapters. Exit 0 valid.
   * checkPaths adds --repo-root (declared paths and ratchet.baseline must exist too).
   */
  config(repoRoot: string, checkPaths = false): Promise<KojoRun> {
    const a = ["config", join(repoRoot, "kojo.json")];
    if (checkPaths) a.push("--repo-root", repoRoot);
    return this.run(a);
  }

  /** kojo doctor --json, parsed. Throws when the output is not JSON. */
  async doctor(repoRoot: string): Promise<{ ok: boolean; code: number; checks: { id: string; status: string; detail: string; fix: string | null }[] }> {
    const r = await this.run(["doctor", "--repo-root", repoRoot, "--json"]);
    return parseJson(r, "doctor");
  }

  /** kojo check <gate> ... --json. A run that cannot produce JSON is a failing, unknown report. */
  async check(gate: string, args: string[] = [], repoRoot?: string): Promise<GateReport> {
    const a = ["check", "--json"];
    if (repoRoot) a.push("--repo-root", repoRoot);
    a.push(gate, ...args);
    return toReport(await this.run(a));
  }

  /** kojo check ready --snapshot - (snapshot on stdin). 0 ready, 1 not, 3 unknown. */
  async ready(snapshot: PrSnapshot, r: ReadyArgs, repoRoot?: string): Promise<GateReport> {
    const a = ["check", "--json"];
    if (repoRoot) a.push("--repo-root", repoRoot);
    a.push("ready", "--snapshot", "-", "--sha", r.sha);
    if (r.base) a.push("--base", r.base);
    if (r.stopLabel) a.push("--stop-label", r.stopLabel);
    if (r.criticSha) a.push("--critic-sha", r.criticSha);
    if (r.witnessSha) a.push("--witness-sha", r.witnessSha);
    if (r.sentinelSha) a.push("--sentinel-sha", r.sentinelSha);
    if (r.flagged) a.push("--flagged");
    let dir: string | undefined;
    try {
      if (r.verdicts && r.verdicts.length > 0) {
        dir = await mkdtemp(join(tmpdir(), "kojo-verdicts-"));
        const f = join(dir, "verdicts.json");
        await writeFile(f, JSON.stringify(r.verdicts), { mode: 0o600 });
        a.push("--verdicts", f);
      }
      return toReport(await this.run(a, JSON.stringify(snapshot)));
    } finally {
      if (dir) await rm(dir, { recursive: true, force: true });
    }
  }

  /** kojo guard with hook JSON on stdin. */
  async guard(hook: unknown): Promise<GuardDecision> {
    const r = await this.run(["guard"], typeof hook === "string" ? hook : JSON.stringify(hook));
    let permission: GuardDecision["permission"] = "deny";
    try {
      const v = JSON.parse(r.stdout) as { permission?: string };
      if (v.permission === "allow" || v.permission === "ask") permission = v.permission;
    } catch {
      permission = "deny";
    }
    if (r.code !== 0 && r.code !== null && r.code !== 2) permission = "deny";
    if (r.code === null) permission = "deny";
    return { permission, code: r.code, reason: r.stderr.trim() || (r.error ?? "") };
  }

  /** kojo guard --verify. Exit 0 only when the binary matches its pin. */
  guardVerify(): Promise<KojoRun> {
    return this.run(["guard", "--verify"]);
  }

  /** kojo try --json. */
  async try(opts: { repoRoot?: string; keep?: boolean; dryRun?: boolean } = {}): Promise<TryOutcome> {
    const a = ["try", "--json"];
    if (opts.repoRoot) a.push("--repo-root", opts.repoRoot);
    if (opts.keep) a.push("--keep");
    if (opts.dryRun) a.push("--dry-run");
    return parseJson(await this.run(a), "try");
  }
}

function parseJson<T>(r: KojoRun, what: string): T {
  try {
    return JSON.parse(r.stdout) as T;
  } catch {
    throw new Error("kojo " + what + " gave no JSON (exit " + String(r.code) + "): " + (r.error ?? r.stderr.trim()));
  }
}

/** Any run without a parseable report fails closed. */
export function toReport(r: KojoRun): GateReport {
  if (r.code === null) {
    return { ok: false, code: -1, lines: [r.error ?? "kojo did not run"], fixes: ["install kojo or set KOJO_BIN to the kojo binary"] };
  }
  try {
    const v = JSON.parse(r.stdout) as Partial<GateReport>;
    const code = typeof v.code === "number" ? v.code : r.code;
    return {
      ok: code === 0 && r.code === 0,
      code: r.code !== 0 ? r.code : code,
      lines: Array.isArray(v.lines) ? v.lines.map(String) : [],
      fixes: Array.isArray(v.fixes) ? v.fixes.map(String) : [],
    };
  } catch {
    return { ok: false, code: r.code === 0 ? -1 : r.code, lines: [r.stdout.trim(), r.stderr.trim()].filter(Boolean), fixes: [] };
  }
}

/** kojo guard --verify prints plain text: exit 0 is the only pass, a run that never finished is unknown. */
export function guardVerifyReport(r: KojoRun): GateReport {
  if (r.code === null) return toReport(r);
  const fixes = r.stderr
    .split("\n")
    .filter((l) => l.startsWith("FIX: "))
    .map((l) => l.slice(5));
  return { ok: r.code === 0, code: r.code, lines: [r.stdout.trim()].filter(Boolean), fixes };
}

/** A gate report as a SHA-bound verdict. Only exit 0 is a pass; a run that never finished is unknown. */
export function toVerdict(gate: string, sha: string, report: GateReport, actor: Actor): GateVerdict {
  const status = report.code === -1 ? "unknown" : report.ok ? "pass" : "fail";
  return { gate, sha, status, exitCode: report.code, actor, fixes: report.fixes };
}
