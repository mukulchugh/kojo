/**
 * Every queue topic the edge publishes or consumes. On QStash each one is a URL group of the
 * same name. upstash-plan.md lists the same names (a test keeps them in step).
 */
export const TOPICS = {
  /** StationJob messages; the worker consumes these (POST /api/queue?topic=kojo.jobs on Vercel). */
  jobs: "kojo.jobs",
  /** One GateVerdict per gate the worker ran, bound to the job's SHA. */
  verdicts: "kojo.verdicts",
  /** A job handed to the runtime adapter, with its run id. */
  dispatched: "kojo.dispatched",
  /** Jobs parked for a human when the runtime is manual. */
  manual: "kojo.manual",
  /** Anything that could not be handled: bad message, lease lost, gate crash, retries used up. */
  dead: "kojo.dead",
} as const;

export type TopicName = (typeof TOPICS)[keyof typeof TOPICS];

/** Inbound webhooks publish to kojo.<slot>.<event>, for example kojo.tracker.issue. */
export const RELAY_TOPIC = /^kojo\.(runtime|vcs|tracker|preview|queue|signals)\.[a-z0-9._-]+$/;

export function isKnownTopic(t: string): boolean {
  return (Object.values(TOPICS) as string[]).includes(t) || RELAY_TOPIC.test(t);
}
