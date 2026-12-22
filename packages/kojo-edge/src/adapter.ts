/**
 * The one escape hatch every slot shares: a command (JSON on stdin, JSON on stdout) or an
 * HTTPS webhook speaking the same contract. Request {"slot","op","payload"}, reply
 * {"ok":true,"result":...}. Anything else is an error (fail closed).
 */
import { spawn } from "node:child_process";
import { createHmac } from "node:crypto";
import type { AdapterSlot, SlotName } from "./types.ts";

export class AdapterError extends Error {
  override name = "AdapterError";
}

/** The only variables a child process gets by default. */
export const BASE_ENV = ["PATH", "HOME", "LANG"] as const;

/**
 * A minimal child environment: PATH, HOME, LANG plus the variables named in `passthrough`,
 * copied from `source`. Secrets in the parent environment never reach an adapter or kojo
 * unless a config names them.
 */
export function minimalEnv(source: NodeJS.ProcessEnv = process.env, passthrough: readonly string[] = []): NodeJS.ProcessEnv {
  const out: NodeJS.ProcessEnv = {};
  for (const k of [...BASE_ENV, ...passthrough]) {
    const v = source[k];
    if (typeof v === "string") out[k] = v;
  }
  return out;
}

/** Names that carry a relay or webhook signing secret. They never reach a child process. */
const SECRET_NAME = /(RELAY|SIGNING|HMAC|WEBHOOK_(SECRET|KEY|TOKEN))/i;

/**
 * Env names the built-in queue and tracker clients read themselves. They are always protected:
 * no envPassthrough may name them, so they never reach the kojo binary or any command adapter.
 */
export const BUILTIN_SECRET_ENV = [
  "QSTASH_TOKEN",
  "QSTASH_CURRENT_SIGNING_KEY",
  "QSTASH_NEXT_SIGNING_KEY",
  "UPSTASH_REDIS_REST_TOKEN",
  "LINEAR_API_KEY",
  "LINEAR_WEBHOOK_SECRET",
] as const;

/**
 * Refuse relay or signing secret names in a passthrough list: the relay secret (by its usual
 * name, or by name in `protectedEnv`) and any signingSecretEnv. A command adapter or the kojo
 * binary is not a place for them; the edge reads them itself.
 */
export function assertPassthrough(names: readonly string[], protectedEnv: readonly string[] = []): void {
  for (const n of names) {
    if (SECRET_NAME.test(n) || protectedEnv.includes(n) || (BUILTIN_SECRET_ENV as readonly string[]).includes(n)) {
      throw new AdapterError("envPassthrough may not name a relay or signing secret (" + n + ")");
    }
  }
}

/** Names from adapters.<slot>.options.envPassthrough (strings only). Throws on a secret name. */
export function passthroughOf(ref: AdapterSlot | undefined, protectedEnv: readonly string[] = []): string[] {
  const v = ref?.options?.["envPassthrough"];
  const names = Array.isArray(v) ? v.filter((x): x is string => typeof x === "string" && /^[A-Za-z_][A-Za-z0-9_]*$/.test(x)) : [];
  const signing = ref?.options?.["signingSecretEnv"];
  assertPassthrough(names, [...(typeof signing === "string" ? [signing] : []), ...protectedEnv]);
  return names;
}

/**
 * Every env name that must never reach a child: the relay secret's name, every slot's
 * signingSecretEnv and the built-in client secrets (BUILTIN_SECRET_ENV). One slot's signing
 * secret is refused in all slots, not only its own.
 */
export function protectedEnvOf(adapters: Readonly<Record<string, AdapterSlot | undefined>>, secretEnv: string): string[] {
  const out = new Set<string>([secretEnv, ...BUILTIN_SECRET_ENV]);
  for (const ref of Object.values(adapters)) {
    const s = ref?.options?.["signingSecretEnv"];
    if (typeof s === "string" && s.length > 0) out.add(s);
  }
  return [...out];
}

/** Startup check: no slot's envPassthrough may name a protected secret. Throws before anything runs. */
export function assertSlotsSafe(adapters: Readonly<Record<string, AdapterSlot | undefined>>, protectedEnv: readonly string[]): void {
  for (const [slot, ref] of Object.entries(adapters)) {
    try {
      passthroughOf(ref, protectedEnv);
    } catch (e) {
      throw new AdapterError("adapters." + slot + ": " + (e as Error).message);
    }
  }
}

export interface CallOptions {
  timeoutMs?: number;
  /** Where variables are read from (default process.env). Children get only minimalEnv of it. */
  env?: NodeJS.ProcessEnv;
  /** Extra variable names a command adapter may see. Relay and signing secret names are refused. */
  envPassthrough?: readonly string[];
  /** More names that must never be passed through (for example the relay secret's env name). */
  protectedEnv?: readonly string[];
  /** Tests only: allow plain http to 127.0.0.1 or localhost. Default false. */
  allowHttpLoopback?: boolean;
  /** Tests only: a fetch stand-in for the built-in QStash, Redis and Linear clients. */
  fetch?: (input: string, init: RequestInit) => Promise<Response>;
}

export interface AdapterRequest {
  slot: SlotName;
  op: string;
  payload: unknown;
}

function parseReply(text: string, where: string): unknown {
  let v: unknown;
  try {
    v = JSON.parse(text);
  } catch (e) {
    throw new AdapterError(where + " reply is not JSON: " + (e as Error).message);
  }
  if (typeof v !== "object" || v === null || (v as { ok?: unknown }).ok !== true) {
    throw new AdapterError(where + " said not ok: " + text.trim().slice(0, 300));
  }
  return (v as { result?: unknown }).result ?? null;
}

export function runCommand(command: string, req: AdapterRequest, opts: CallOptions = {}): Promise<unknown> {
  return new Promise((resolve, reject) => {
    assertPassthrough(opts.envPassthrough ?? [], opts.protectedEnv ?? []);
    const child = spawn("sh", ["-c", command], {
      stdio: ["pipe", "pipe", "pipe"],
      env: minimalEnv(opts.env ?? process.env, opts.envPassthrough ?? []),
    });
    let out = "";
    let err = "";
    const timer = setTimeout(() => {
      child.kill("SIGKILL");
      reject(new AdapterError("adapter command timed out after " + String(opts.timeoutMs ?? 30000) + " ms"));
    }, opts.timeoutMs ?? 30000);
    child.stdout.setEncoding("utf8").on("data", (d: string) => (out += d));
    child.stderr.setEncoding("utf8").on("data", (d: string) => (err += d));
    child.on("error", (e) => {
      clearTimeout(timer);
      reject(new AdapterError("adapter command not runnable: " + e.message));
    });
    child.on("close", (code) => {
      clearTimeout(timer);
      if (code !== 0) {
        reject(new AdapterError("adapter command exited " + String(code) + ": " + err.trim()));
        return;
      }
      try {
        resolve(parseReply(out, "adapter command"));
      } catch (e) {
        reject(e);
      }
    });
    child.stdin.on("error", () => undefined);
    child.stdin.end(JSON.stringify(req));
  });
}

export function webhookAllowed(url: string, allowHttpLoopback = false): boolean {
  let u: URL;
  try {
    u = new URL(url);
  } catch {
    return false;
  }
  if (u.protocol === "https:") return true;
  return allowHttpLoopback && u.protocol === "http:" && (u.hostname === "127.0.0.1" || u.hostname === "localhost");
}

/** POST the request. Signs the body with HMAC-SHA256 when options.signingSecretEnv names a set env var. */
export async function callWebhook(
  url: string,
  req: AdapterRequest,
  ref: AdapterSlot,
  opts: CallOptions = {},
): Promise<unknown> {
  if (!webhookAllowed(url, opts.allowHttpLoopback)) {
    throw new AdapterError("adapter webhook must be https: " + url);
  }
  const body = JSON.stringify(req);
  const headers: Record<string, string> = { "content-type": "application/json" };
  const env = opts.env ?? process.env;
  const secretEnv = ref.options?.["signingSecretEnv"];
  if (typeof secretEnv === "string") {
    const secret = env[secretEnv];
    if (!secret) throw new AdapterError("env var " + secretEnv + " (signingSecretEnv) is not set");
    const header = typeof ref.options?.["signatureHeader"] === "string" ? String(ref.options["signatureHeader"]) : "x-kojo-signature";
    headers[header] = "sha256=" + createHmac("sha256", secret).update(body).digest("hex");
  }
  let res: Response;
  try {
    res = await fetch(url, {
      method: "POST",
      headers,
      body,
      signal: AbortSignal.timeout(opts.timeoutMs ?? 30000),
      redirect: "error",
    });
  } catch (e) {
    throw new AdapterError("adapter webhook unreachable: " + (e as Error).message);
  }
  const text = await res.text();
  if (!res.ok) throw new AdapterError("adapter webhook returned " + String(res.status) + ": " + text.slice(0, 300));
  return parseReply(text, "adapter webhook");
}

/** True when the slot is wired to a command or webhook. */
export function hasEndpoint(ref: AdapterSlot): boolean {
  return Boolean(ref.command) || Boolean(ref.webhook);
}

/** Call one op on a slot through its command or webhook. */
export async function callAdapter(
  slot: SlotName,
  ref: AdapterSlot,
  op: string,
  payload: unknown,
  opts: CallOptions = {},
): Promise<unknown> {
  const req: AdapterRequest = { slot, op, payload };
  if (ref.command) {
    return runCommand(ref.command, req, { ...opts, envPassthrough: [...(opts.envPassthrough ?? []), ...passthroughOf(ref, opts.protectedEnv ?? [])] });
  }
  if (ref.webhook) return callWebhook(ref.webhook, req, ref, opts);
  return Promise.reject(
    new AdapterError(
      slot + " kind " + ref.kind + " has no built-in edge client; set adapters." + slot + ".command or adapters." + slot + ".webhook",
    ),
  );
}
