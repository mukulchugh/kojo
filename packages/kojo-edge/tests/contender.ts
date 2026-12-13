/** Child process for the multi-process lease race: wait for the go file, then try one lease. */
import { existsSync, writeFileSync } from "node:fs";
import { LocalQueue } from "../src/queue.ts";

const [dir, holder, go, pause] = process.argv.slice(2);
if (!dir || !holder || !go) throw new Error("usage: contender DIR HOLDER GOFILE [PAUSE_MS]");
const q = new LocalQueue(dir, { racePauseMs: Number(pause ?? "0") });
writeFileSync(go + "." + holder + ".ready", "");
while (!existsSync(go)) {
  /* spin: all contenders start together */
}
const won = await q.acquireLease(
  { branch: "kojo/ABC-1-x", workItemId: "ABC-1", holder, baseSha: "s", acquiredAt: 0, expiresAt: 4102444800 },
  100,
);
console.log(won ? "WON" : "LOST");
