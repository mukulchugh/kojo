#!/usr/bin/env node
/**
 * Vercel build step for packages/kojo-edge (vercel.json buildCommand and the vercel-build script
 * both run it; the second run is a no-op).
 *
 * 1. Build the kojo CLI from the repo root as a static x86_64 Linux binary (target
 *    x86_64-unknown-linux-musl), so it runs on the Amazon Linux 2023 function image whatever its
 *    glibc. The Vercel build image has no Rust, so rustup installs a minimal toolchain first.
 * 2. Copy it to bin/kojo (mode 0755). vercel.json includeFiles puts bin/kojo and deploy/ in
 *    every function bundle.
 * 3. Check it: ELF x86_64, static, under the size budget (the function limit is 250 MB
 *    uncompressed for the whole bundle).
 * 4. Write public/ (the static output folder), so no project file is ever served as a static file.
 *
 * Inputs (build time only, none secret): KOJO_EDGE_RUST_TARGET (default
 * x86_64-unknown-linux-musl), KOJO_EDGE_SKIP_RUST=1 to reuse an existing bin/kojo,
 * CARGO_TARGET_DIR.
 */
import { execFileSync } from "node:child_process";
import { createHash } from "node:crypto";
import { existsSync } from "node:fs";
import { chmod, copyFile, mkdir, readFile, stat, writeFile } from "node:fs/promises";
import { homedir } from "node:os";
import { dirname, join, resolve } from "node:path";
import { fileURLToPath } from "node:url";
import { inspectElf } from "../src/elf.ts";

const pkgDir = resolve(dirname(fileURLToPath(import.meta.url)), "..");
const repoTop = resolve(pkgDir, "..", "..");
/** Size budget for bin/kojo. The whole function bundle must stay under 250 MB uncompressed. */
export const KOJO_BIN_BUDGET_BYTES = 50 * 1024 * 1024;

function run(cmd: string, args: string[], cwd: string, env: NodeJS.ProcessEnv = process.env): void {
  console.log("$ " + [cmd, ...args].join(" "));
  execFileSync(cmd, args, { cwd, env, stdio: "inherit" });
}

function onPath(bin: string, env: NodeJS.ProcessEnv): boolean {
  try {
    execFileSync(bin, ["--version"], { env, stdio: "ignore" });
    return true;
  } catch {
    return false;
  }
}

async function stampOf(target: string): Promise<string> {
  const h = createHash("sha256");
  h.update(target);
  for (const f of ["Cargo.lock", "Cargo.toml"]) h.update(await readFile(join(repoTop, f)));
  return h.digest("hex");
}

/** Make cargo (and the target's std) available. Installs rustup only where none exists. */
function toolchain(target: string): NodeJS.ProcessEnv {
  const cargoBin = join(process.env["CARGO_HOME"] ?? join(homedir(), ".cargo"), "bin");
  const env: NodeJS.ProcessEnv = { ...process.env, PATH: cargoBin + ":" + (process.env["PATH"] ?? "") };
  if (!onPath("rustup", env) && !onPath("cargo", env)) {
    run("sh", ["-c", "curl --proto '=https' --tlsv1.2 -sSf https://sh.rustup.rs | sh -s -- -y --profile minimal --default-toolchain stable"], pkgDir, env);
  }
  if (onPath("rustup", env)) run("rustup", ["target", "add", target], repoTop, env);
  return env;
}

export async function buildKojo(): Promise<string> {
  const target = process.env["KOJO_EDGE_RUST_TARGET"] || "x86_64-unknown-linux-musl";
  const out = join(pkgDir, "bin", "kojo");
  const stampFile = join(pkgDir, "bin", "kojo.stamp");
  const stamp = await stampOf(target);
  const fresh = existsSync(out) && existsSync(stampFile) && (await readFile(stampFile, "utf8")).trim() === stamp;
  if (process.env["KOJO_EDGE_SKIP_RUST"] === "1" || fresh) {
    if (!existsSync(out)) throw new Error("KOJO_EDGE_SKIP_RUST=1 but bin/kojo does not exist");
    console.log("bin/kojo is up to date; skipping the Rust build");
  } else {
    const env = toolchain(target);
    run("cargo", ["build", "--release", "--locked", "-p", "kojo-cli", "--target", target], repoTop, env);
    const targetDir = process.env["CARGO_TARGET_DIR"] ? resolve(repoTop, process.env["CARGO_TARGET_DIR"]) : join(repoTop, "target");
    await mkdir(dirname(out), { recursive: true });
    await copyFile(join(targetDir, target, "release", "kojo"), out);
    await writeFile(stampFile, stamp + "\n");
  }
  await chmod(out, 0o755);
  const info = inspectElf(await readFile(out));
  const size = (await stat(out)).size;
  if (!info.elf || !info.x86_64) throw new Error("bin/kojo is not an x86_64 ELF binary; Vercel Functions run x86_64 Linux");
  if (!info.staticLinked && target.includes("musl")) throw new Error("bin/kojo asks for a dynamic loader; expected a static musl binary");
  if (size > KOJO_BIN_BUDGET_BYTES) throw new Error("bin/kojo is " + String(size) + " bytes, over the " + String(KOJO_BIN_BUDGET_BYTES) + " byte budget");
  console.log("bin/kojo ok: x86_64, " + (info.staticLinked ? "static" : "dynamic") + ", " + String(size) + " bytes, target " + target);
  return out;
}

export async function writePublic(): Promise<void> {
  await mkdir(join(pkgDir, "public"), { recursive: true });
  await writeFile(join(pkgDir, "public", "robots.txt"), "User-agent: *\nDisallow: /\n");
}

const entry = process.argv[1] ?? "";
if (entry.endsWith("vercel-build.ts")) {
  buildKojo()
    .then(writePublic)
    .catch((e: unknown) => {
      console.error("vercel-build failed: " + (e as Error).message);
      process.exit(1);
    });
}
