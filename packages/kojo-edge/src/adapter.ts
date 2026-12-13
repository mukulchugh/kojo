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

export interface CallOptions {
  timeoutMs?: number;
  env?: NodeJS.ProcessEnv;
  /** Tests only: allow plain http to 127.0.0.1 or localhost. Default false. */
  allowHttpLoopback?: boolean;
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
    const child = spawn("sh", ["-c", command], {
      stdio: ["pipe", "pipe", "pipe"],
      env: opts.env ?? process.env,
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
export function callAdapter(
  slot: SlotName,
  ref: AdapterSlot,
  op: string,
  payload: unknown,
  opts: CallOptions = {},
): Promise<unknown> {
  const req: AdapterRequest = { slot, op, payload };
  if (ref.command) return runCommand(ref.command, req, opts);
  if (ref.webhook) return callWebhook(ref.webhook, req, ref, opts);
  return Promise.reject(
    new AdapterError(
      slot + " kind " + ref.kind + " has no built-in edge client; set adapters." + slot + ".command or adapters." + slot + ".webhook",
    ),
  );
}
