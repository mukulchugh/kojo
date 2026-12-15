import { execFileSync } from "node:child_process";
import { randomBytes } from "node:crypto";
import { existsSync, rmSync } from "node:fs";
import { mkdtemp, mkdir, writeFile } from "node:fs/promises";
import { tmpdir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import type { GateReport, KojoLike, KojoRun } from "../src/kojo-bin.ts";

export const here = dirname(fileURLToPath(import.meta.url));
export const repoTop = resolve(here, "..", "..", "..");

/** Built at runtime so no secret-shaped literal ever lives in the source. */
export function testSecret(): string {
  return ["t", randomBytes(16).toString("hex")].join("-");
}

/** Every folder tmp() made in this test process; removed when the process exits. */
const made: string[] = [];
process.on("exit", () => {
  for (const d of made) {
    try {
      rmSync(d, { recursive: true, force: true });
    } catch {
      // already gone
    }
  }
});

export async function tmp(prefix = "kojo-edge-"): Promise<string> {
  const d = await mkdtemp(join(tmpdir(), prefix));
  made.push(d);
  return d;
}

/** The real compiled kojo binary: KOJO_BIN, else target/release/kojo at the repo top. */
export function realKojo(): string {
  const b = process.env["KOJO_BIN"] ?? join(repoTop, "target", "release", "kojo");
  if (!existsSync(b)) throw new Error("kojo binary missing at " + b + ": run cargo build --release first");
  return b;
}

export function git(dir: string, ...args: string[]): string {
  return execFileSync("git", ["-c", "user.name=t", "-c", "user.email=t@example.com", "-c", "commit.gpgsign=false", ...args], {
    cwd: dir,
    encoding: "utf8",
  });
}

/** A git repo on staging with kojo.json written by the real kojo init and committed. */
export async function kojoRepo(bin: string, opts: { team?: string } = {}): Promise<string> {
  const d = await tmp("kojo-edge-repo-");
  git(d, "init", "-q", "-b", "staging");
  await writeFile(join(d, "AGENTS.md"), "# Agents\n");
  await mkdir(join(d, "docs", "decisions"), { recursive: true });
  await writeFile(join(d, "docs", "decisions", "README.md"), "# Decisions\n");
  await writeFile(join(d, ".gitignore"), ".kojo/\n");
  git(d, "add", "-A");
  git(d, "commit", "-q", "-m", "init");
  execFileSync(bin, ["init", "--non-interactive", "--base", "staging", "--team", opts.team ?? "ABC", "--runtime", "manual"], { cwd: d, encoding: "utf8" });
  git(d, "add", "-A");
  git(d, "commit", "-q", "-m", "kojo.json");
  return d;
}

/** Scripted kojo stand-in for unit tests. Real-binary coverage lives in e2e.test.ts. */
export class StubKojo implements KojoLike {
  calls: string[][] = [];
  gateCode: Record<string, number> = {};
  guardCode = 0;
  throwOnCheck = false;

  async run(args: string[]): Promise<KojoRun> {
    this.calls.push(args);
    return { code: 0, stdout: "", stderr: "", ms: 0 };
  }
  async check(gate: string, args: string[]): Promise<GateReport> {
    this.calls.push(["check", gate, ...args]);
    if (this.throwOnCheck) throw new Error("kojo crashed");
    const code = this.gateCode[gate] ?? 0;
    return { ok: code === 0, code, lines: [], fixes: code === 0 ? [] : ["fix " + gate] };
  }
  async guardVerify(): Promise<KojoRun> {
    this.calls.push(["guard", "--verify"]);
    return { code: this.guardCode, stdout: "kojo-guard: x", stderr: "", ms: 0 };
  }
  async version(): Promise<string> {
    return "kojo 0.0.0-stub";
  }
}
