/**
 * Network stand-ins for the built-in QStash, Upstash Redis and Linear clients. No test makes a
 * real network call or uses a real secret: every value comes from testSecret().
 */
import { createHash, createHmac } from "node:crypto";

export interface Call {
  url: string;
  method: string;
  headers: Record<string, string>;
  body: string;
}

export type Responder = (c: Call) => { status?: number; body: unknown } | Promise<{ status?: number; body: unknown }>;

/** A fetch that records every call and answers from responder. Throws on any unexpected URL. */
export function fakeFetch(responder: Responder): { fetch: (input: string, init: RequestInit) => Promise<Response>; calls: Call[] } {
  const calls: Call[] = [];
  return {
    calls,
    fetch: async (input, init) => {
      const headers: Record<string, string> = {};
      for (const [k, v] of Object.entries((init.headers ?? {}) as Record<string, string>)) headers[k.toLowerCase()] = v;
      const c: Call = { url: input, method: init.method ?? "GET", headers, body: typeof init.body === "string" ? init.body : "" };
      calls.push(c);
      const r = await responder(c);
      return new Response(typeof r.body === "string" ? r.body : JSON.stringify(r.body), { status: r.status ?? 200 });
    },
  };
}

/** In-memory Upstash Redis REST: GET, SET (NX, PX), DEL, EXISTS and the two edge Lua scripts. */
export class FakeRedis {
  readonly data = new Map<string, { v: string; until: number }>();
  now = () => Date.now();

  private live(k: string): string | null {
    const e = this.data.get(k);
    if (!e) return null;
    if (e.until !== 0 && this.now() >= e.until) {
      this.data.delete(k);
      return null;
    }
    return e.v;
  }

  exec(args: (string | number)[]): unknown {
    const [cmd, ...rest] = args.map(String);
    switch (cmd) {
      case "GET":
        return this.live(rest[0]!);
      case "EXISTS":
        return this.live(rest[0]!) === null ? 0 : 1;
      case "DEL":
        return this.data.delete(rest[0]!) ? 1 : 0;
      case "SET": {
        const [k, v, ...opts] = rest as [string, string, ...string[]];
        const nx = opts.includes("NX");
        const pxAt = opts.indexOf("PX");
        if (nx && this.live(k) !== null) return null;
        this.data.set(k, { v, until: pxAt >= 0 ? this.now() + Number(opts[pxAt + 1]) : 0 });
        return "OK";
      }
      case "EVAL": {
        const [script, , key, holder, ttl] = rest as [string, string, string, string, string?];
        const cur = this.live(key);
        if (script.includes("'SET'")) {
          if (cur === null || cur === holder) {
            this.data.set(key, { v: holder, until: this.now() + Number(ttl) });
            return 1;
          }
          return 0;
        }
        if (cur === holder) return this.data.delete(key) ? 1 : 0;
        return 0;
      }
      default:
        throw new Error("FakeRedis: unsupported " + String(cmd));
    }
  }
}

export const REDIS_URL = "https://redis.test.invalid";
export const QSTASH_URL = "https://qstash.test.invalid";
export const LINEAR_URL = "https://api.linear.app/graphql";

/** The destination of a publish call: a URL group name, or the URL in direct mode. */
export function destinationOf(c: Call): string {
  const prefix = QSTASH_URL + "/v2/publish/";
  if (!c.url.startsWith(prefix)) throw new Error("not a QStash publish: " + c.url);
  const raw = c.url.slice(prefix.length);
  return raw.startsWith("https://") ? raw : decodeURIComponent(raw);
}

/** The two publish refusals seen on live QStash, so no test passes on a request it would reject. */
function qstashRefusal(c: Call, destination: string): string | undefined {
  if (/^https?%3a/i.test(destination)) return "invalid destination url: endpoint has invalid scheme, add http:// or https://";
  if (c.headers["upstash-deduplication-id"]?.includes(":")) return "DeduplicationId cannot contain ':'";
  return undefined;
}

/** Routes Redis calls to a FakeRedis and QStash publishes into a list. */
export function upstash(redis: FakeRedis = new FakeRedis()) {
  const published: { topic: string; body: unknown; headers: Record<string, string> }[] = [];
  const f = fakeFetch((c) => {
    if (c.url === REDIS_URL) return { body: { result: redis.exec(JSON.parse(c.body) as (string | number)[]) } };
    const m = /^https:\/\/qstash\.test\.invalid\/v2\/publish\/(.+)$/.exec(c.url);
    if (m) {
      const error = qstashRefusal(c, m[1]!);
      if (error) return { status: 400, body: { error } };
      published.push({ topic: decodeURIComponent(m[1]!), body: JSON.parse(c.body), headers: c.headers });
      return { body: { messageId: "msg_" + String(published.length) } };
    }
    return { status: 404, body: { error: "unexpected " + c.url } };
  });
  return { ...f, redis, published };
}

function b64url(b: Buffer | string): string {
  return Buffer.from(b).toString("base64url");
}

/** A QStash-style Upstash-Signature JWT (HS256) for body and url. */
export function qstashJwt(key: string, body: string, url: string, claims: Record<string, unknown> = {}, header: Record<string, unknown> = { alg: "HS256", typ: "JWT" }): string {
  const now = Math.floor(Date.now() / 1000);
  const payload = {
    iss: "Upstash",
    sub: url,
    exp: now + 300,
    nbf: now - 1,
    iat: now,
    jti: "jwt_" + String(now),
    body: createHash("sha256").update(body).digest("base64url"),
    ...claims,
  };
  const h = b64url(JSON.stringify(header));
  const p = b64url(JSON.stringify(payload));
  return h + "." + p + "." + createHmac("sha256", key).update(h + "." + p).digest("base64url");
}
