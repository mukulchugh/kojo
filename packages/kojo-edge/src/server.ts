/**
 * Lightweight HTTP edge: GET /health, GET /status, POST /webhook/:slot. Node built-ins only.
 */
import { createServer, type IncomingMessage, type Server, type ServerResponse } from "node:http";
import type { KojoLike } from "./kojo-bin.ts";
import type { QueueClient } from "./queue.ts";
import { handleWebhook, type RelayConfig } from "./relay.ts";
import { ALLOW_AUTO_MERGE, SLOTS, type AdaptersConfig } from "./types.ts";

export interface ServerDeps {
  relay: RelayConfig;
  queue: QueueClient;
  kojo: KojoLike;
  adapters: AdaptersConfig;
  maxBodyBytes?: number;
}

function send(res: ServerResponse, status: number, body: unknown): void {
  const text = JSON.stringify(body);
  res.writeHead(status, { "content-type": "application/json", "content-length": Buffer.byteLength(text) });
  res.end(text);
}

function readBody(req: IncomingMessage, max: number): Promise<string | null> {
  return new Promise((resolve, reject) => {
    const chunks: Buffer[] = [];
    let size = 0;
    let over = false;
    req.on("data", (c: Buffer) => {
      size += c.length;
      if (size > max) over = true;
      else chunks.push(c);
    });
    req.on("end", () => resolve(over ? null : Buffer.concat(chunks).toString("utf8")));
    req.on("error", reject);
  });
}

export async function status(deps: ServerDeps): Promise<Record<string, unknown>> {
  let stopped = true;
  let stopError: string | undefined;
  try {
    stopped = await deps.queue.stopped();
  } catch (e) {
    stopError = (e as Error).message;
  }
  let kojo: string | null = null;
  try {
    kojo = await deps.kojo.version();
  } catch {
    kojo = null;
  }
  const adapters: Record<string, string> = {};
  for (const s of SLOTS) adapters[s] = deps.adapters[s].kind;
  return {
    ok: kojo !== null && !stopped,
    stopped,
    ...(stopError ? { stopError } : {}),
    kojo,
    queue: deps.queue.kind,
    adapters,
    allowAutoMerge: ALLOW_AUTO_MERGE,
  };
}

export function createEdgeServer(deps: ServerDeps): Server {
  const max = deps.maxBodyBytes ?? 1024 * 1024;
  return createServer((req, res) => {
    const url = new URL(req.url ?? "/", "http://edge.invalid");
    const path = url.pathname;
    void (async () => {
      try {
        if (path === "/health") {
          if (req.method !== "GET") return send(res, 405, { ok: false, error: "GET only" });
          return send(res, 200, { ok: true });
        }
        if (path === "/status") {
          if (req.method !== "GET") return send(res, 405, { ok: false, error: "GET only" });
          return send(res, 200, await status(deps));
        }
        const m = /^\/webhook\/([a-z]+)$/.exec(path);
        if (m) {
          if (req.method !== "POST") return send(res, 405, { ok: false, error: "POST only" });
          const body = await readBody(req, max);
          if (body === null) return send(res, 413, { ok: false, error: "body over " + String(max) + " bytes" });
          const r = await handleWebhook(deps.relay, m[1]!, req.headers, body);
          return send(res, r.status, r.body);
        }
        return send(res, 404, { ok: false, error: "not found" });
      } catch (e) {
        return send(res, 500, { ok: false, error: (e as Error).message });
      }
    })();
  });
}
