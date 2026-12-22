/**
 * Linear tracker client: plain fetch against Linear's GraphQL API (https://api.linear.app/graphql).
 * A personal API key goes in the Authorization header as is (no "Bearer"). The key is read
 * from LINEAR_API_KEY and never passed to a child process (BUILTIN_SECRET_ENV).
 *
 * WorkItem mapping:
 * - id is the issue identifier (for example ABC-12); trackerRef is Linear's issue UUID.
 * - state comes from options.stateMap ("Linear state=work state", comma separated) when it names the state,
 *   else from the Linear state type (triage and backlog: intake, unstarted: spec, started: build,
 *   completed: merged, canceled: closed).
 * - kind comes from a "kind:<kind>" label, else options.defaultKind, else feature.
 * - flags are the "flag:<name>" labels.
 */
import { createHmac, timingSafeEqual } from "node:crypto";
import { AdapterError, webhookAllowed, type CallOptions } from "./adapter.ts";
import type { TrackerClient } from "./sync.ts";
import { isWorkState, WORK_KINDS, type AdapterSlot, type WorkItem, type WorkKind, type WorkState } from "./types.ts";

export const LINEAR_API_URL = "https://api.linear.app/graphql";

/** Linear workflow state types and the WorkState each one reads as. */
const TYPE_TO_STATE: Record<string, WorkState> = {
  triage: "intake",
  backlog: "intake",
  unstarted: "spec",
  started: "build",
  completed: "merged",
  canceled: "closed",
};

/** The Linear state type a WorkState moves to when options.stateMap names none. blocked has none. */
const STATE_TO_TYPE: Partial<Record<WorkState, string>> = {
  intake: "backlog",
  spec: "unstarted",
  build: "started",
  review: "started",
  proof: "started",
  "merge-ready": "started",
  closed: "canceled",
};

const ISSUE_QUERY =
  "query KojoIssue($id: String!) { issue(id: $id) { id identifier title state { id name type } labels { nodes { name } } team { id } } }";
const STATES_QUERY = "query KojoStates($id: String!) { team(id: $id) { states { nodes { id name type position } } } }";
const COMMENT_MUTATION = "mutation KojoComment($input: CommentCreateInput!) { commentCreate(input: $input) { success } }";
const UPDATE_MUTATION =
  "mutation KojoMove($id: String!, $input: IssueUpdateInput!) { issueUpdate(id: $id, input: $input) { success } }";

interface LinearIssue {
  id: string;
  identifier: string;
  title: string;
  state: { id: string; name: string; type: string };
  labels: { nodes: { name: string }[] };
  team: { id: string };
}

interface LinearState {
  id: string;
  name: string;
  type: string;
  position: number;
}

function str(x: unknown): x is string {
  return typeof x === "string" && x.length > 0;
}

function parseIssue(x: unknown): LinearIssue {
  const o = (typeof x === "object" && x !== null ? x : {}) as Record<string, unknown>;
  const st = (o["state"] ?? {}) as Record<string, unknown>;
  const team = (o["team"] ?? {}) as Record<string, unknown>;
  const labels = ((o["labels"] ?? {}) as { nodes?: unknown }).nodes;
  if (!str(o["id"]) || !str(o["identifier"]) || typeof o["title"] !== "string" || !str(st["name"]) || !str(st["type"]) || !str(team["id"])) {
    throw new AdapterError("linear issue reply is missing fields");
  }
  return {
    id: o["id"],
    identifier: o["identifier"],
    title: o["title"],
    state: { id: String(st["id"] ?? ""), name: st["name"], type: st["type"] },
    labels: { nodes: Array.isArray(labels) ? labels.filter((l): l is { name: string } => str((l as { name?: unknown })?.name)) : [] },
    team: { id: team["id"] },
  };
}

/**
 * options.stateMap as entries. kojo.json options hold scalars only, so the usual form is a string
 * "Linear state=work state" joined by commas, for example "Todo=spec,In Review=review". An
 * object (from code) is accepted too.
 */
export function stateMapEntries(raw: unknown): [string, unknown][] {
  if (typeof raw === "string") {
    return raw
      .split(",")
      .map((p) => p.trim())
      .filter((p) => p.length > 0)
      .map((p) => {
        const i = p.lastIndexOf("=");
        if (i <= 0) throw new AdapterError("adapters.tracker.options.stateMap entry " + JSON.stringify(p) + " needs the form Name=state");
        return [p.slice(0, i).trim(), p.slice(i + 1).trim()] as [string, unknown];
      });
  }
  if (typeof raw === "object" && raw !== null && !Array.isArray(raw)) return Object.entries(raw as Record<string, unknown>);
  if (raw === undefined || raw === null) return [];
  throw new AdapterError("adapters.tracker.options.stateMap must be a string like Todo=spec,Done=closed");
}

export class LinearTracker implements TrackerClient {
  readonly kind = "linear";
  readonly apiUrl: string;
  readonly stateMap: Readonly<Record<string, WorkState>>;
  readonly defaultKind: WorkKind;
  readonly #opts: CallOptions;

  constructor(ref: AdapterSlot, opts: CallOptions = {}) {
    this.#opts = opts;
    const url = ref.options?.["apiUrl"];
    this.apiUrl = typeof url === "string" && url.length > 0 ? url : LINEAR_API_URL;
    if (!webhookAllowed(this.apiUrl, opts.allowHttpLoopback)) throw new AdapterError("adapters.tracker.options.apiUrl must be https");
    const map: Record<string, WorkState> = {};
    for (const [name, ws] of stateMapEntries(ref.options?.["stateMap"])) {
      if (!isWorkState(ws)) throw new AdapterError("adapters.tracker.options.stateMap: " + name + " maps to " + String(ws) + ", not a work state");
      map[name] = ws;
    }
    this.stateMap = map;
    const dk = ref.options?.["defaultKind"];
    this.defaultKind = typeof dk === "string" && (WORK_KINDS as readonly string[]).includes(dk) ? (dk as WorkKind) : "feature";
  }

  /** One GraphQL call. Any HTTP error, GraphQL error or missing data is an AdapterError. */
  async gql(query: string, variables: Record<string, unknown>): Promise<Record<string, unknown>> {
    const key = (this.#opts.env ?? process.env)["LINEAR_API_KEY"];
    if (!key || key.trim().length === 0) throw new AdapterError("LINEAR_API_KEY is not set (fail closed)");
    const f = this.#opts.fetch ?? ((i: string, init: RequestInit) => fetch(i, init));
    let res: Response;
    try {
      res = await f(this.apiUrl, {
        method: "POST",
        headers: { authorization: key, "content-type": "application/json" },
        body: JSON.stringify({ query, variables }),
        signal: AbortSignal.timeout(this.#opts.timeoutMs ?? 15000),
        redirect: "error",
      });
    } catch (e) {
      throw new AdapterError("linear unreachable: " + (e as Error).message);
    }
    const text = await res.text();
    let v: { data?: unknown; errors?: unknown };
    try {
      v = JSON.parse(text) as { data?: unknown; errors?: unknown };
    } catch {
      throw new AdapterError("linear returned " + String(res.status) + " with a non-JSON body");
    }
    if (Array.isArray(v.errors) && v.errors.length > 0) {
      const msg = v.errors.map((e) => String((e as { message?: unknown })?.message ?? "error")).join("; ");
      throw new AdapterError("linear returned errors: " + msg.slice(0, 300));
    }
    if (!res.ok) throw new AdapterError("linear returned " + String(res.status));
    if (typeof v.data !== "object" || v.data === null) throw new AdapterError("linear reply has no data");
    return v.data as Record<string, unknown>;
  }

  async issue(id: string): Promise<LinearIssue> {
    const d = await this.gql(ISSUE_QUERY, { id });
    if (d["issue"] === null || d["issue"] === undefined) throw new AdapterError("linear has no issue " + id);
    return parseIssue(d["issue"]);
  }

  toWorkItem(i: LinearIssue): WorkItem {
    const names = i.labels.nodes.map((l) => l.name);
    const state = this.stateMap[i.state.name] ?? TYPE_TO_STATE[i.state.type];
    if (!state) throw new AdapterError("linear state " + i.state.name + " (" + i.state.type + ") has no work state; add it to options.stateMap");
    const kindLabel = names.find((n) => n.startsWith("kind:"))?.slice(5);
    const kind = kindLabel && (WORK_KINDS as readonly string[]).includes(kindLabel) ? (kindLabel as WorkKind) : this.defaultKind;
    return {
      id: i.identifier,
      title: i.title,
      kind,
      state,
      flags: names.filter((n) => n.startsWith("flag:")).map((n) => n.slice(5)),
      trackerRef: i.id,
    };
  }

  async get(id: string): Promise<WorkItem> {
    return this.toWorkItem(await this.issue(id));
  }

  async post(id: string, body: string): Promise<void> {
    const i = await this.issue(id);
    const d = await this.gql(COMMENT_MUTATION, { input: { issueId: i.id, body } });
    if ((d["commentCreate"] as { success?: unknown } | null)?.success !== true) throw new AdapterError("linear commentCreate did not succeed");
  }

  /** The team state a WorkState moves to: options.stateMap first, else the lowest-position state of the mapped type. */
  pickState(states: LinearState[], to: WorkState): LinearState {
    const byName = Object.entries(this.stateMap).find(([, ws]) => ws === to)?.[0];
    if (byName) {
      const s = states.find((x) => x.name === byName);
      if (!s) throw new AdapterError("options.stateMap names state " + byName + " but the team has no such state");
      return s;
    }
    const type = STATE_TO_TYPE[to];
    const s = type ? states.filter((x) => x.type === type).sort((a, b) => a.position - b.position)[0] : undefined;
    if (!s) throw new AdapterError("no linear state for work state " + to + "; add it to options.stateMap");
    return s;
  }

  async setState(id: string, state: WorkState): Promise<void> {
    if (state === "merged") throw new AdapterError("the edge never moves a work item to merged; only the owner merges");
    const i = await this.issue(id);
    const d = await this.gql(STATES_QUERY, { id: i.team.id });
    const nodes = ((d["team"] as { states?: { nodes?: unknown } } | null)?.states?.nodes ?? []) as unknown[];
    const states = nodes
      .map((n) => n as Record<string, unknown>)
      .filter((n) => str(n["id"]) && str(n["name"]) && str(n["type"]))
      .map((n) => ({ id: String(n["id"]), name: String(n["name"]), type: String(n["type"]), position: typeof n["position"] === "number" ? n["position"] : 0 }));
    const target = this.pickState(states, state);
    if (target.id === i.state.id) return;
    const u = await this.gql(UPDATE_MUTATION, { id: i.id, input: { stateId: target.id } });
    if ((u["issueUpdate"] as { success?: unknown } | null)?.success !== true) throw new AdapterError("linear issueUpdate did not succeed");
  }
}

export type LinearWebhookCheck = { ok: true; payload: Record<string, unknown> } | { ok: false; status: 400 | 401 | 503; error: string };

/**
 * Check a Linear webhook: Linear-Signature is the hex HMAC-SHA256 of the raw body with the
 * webhook's signing secret (constant-time compare), and the body's webhookTimestamp (ms) must be
 * within toleranceMs of now (default 60 s). Fails closed without a secret.
 */
export function verifyLinearWebhook(
  secret: string | undefined,
  rawBody: string,
  signature: string | undefined,
  nowMs: number = Date.now(),
  toleranceMs = 60000,
): LinearWebhookCheck {
  if (!secret || secret.trim().length === 0) return { ok: false, status: 503, error: "LINEAR_WEBHOOK_SECRET is not set; refusing all Linear webhooks (fail closed)" };
  const sig = signature?.trim() ?? "";
  if (!/^[0-9a-fA-F]{64}$/.test(sig)) return { ok: false, status: 401, error: "missing or malformed Linear-Signature" };
  const want = createHmac("sha256", secret).update(rawBody).digest();
  if (!timingSafeEqual(want, Buffer.from(sig, "hex"))) return { ok: false, status: 401, error: "bad Linear-Signature" };
  let payload: unknown;
  try {
    payload = JSON.parse(rawBody);
  } catch {
    return { ok: false, status: 400, error: "body is not JSON" };
  }
  if (typeof payload !== "object" || payload === null || Array.isArray(payload)) return { ok: false, status: 400, error: "body is not an object" };
  const ts = (payload as Record<string, unknown>)["webhookTimestamp"];
  if (typeof ts !== "number" || !Number.isFinite(ts) || Math.abs(nowMs - ts) > toleranceMs) {
    return { ok: false, status: 401, error: "missing or stale webhookTimestamp" };
  }
  return { ok: true, payload: payload as Record<string, unknown> };
}
