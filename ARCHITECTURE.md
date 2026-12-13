# Kojo Architecture

Kojo turns asks into reviewed pull requests. A human merges every one.

**Read this in 2 minutes.** Each section is a few bullets. Detail lives in code: `crates/kojo-core`.

---

## 1. Design principle

**Simple outside. Serious inside.**

| Outside (what people touch) | Inside (what makes it safe) |
|---|---|
| One binary: `kojo` | Rust core: deterministic gates, guard, installer |
| One file: `kojo.json` | Embedded JSON Schema + hard invariants in code |
| One command: `kojo init` | Detection, 5-question interview, `FIX:` on every failure |
| Any tools you already use | 6 adapter slots, vendor knowledge as data only |

- **Core is vendor-free.** No core logic branches on a vendor name. Tools live in one data table: `adapters::CATALOG`.
- **Edge is TypeScript.** Webhook relay, queue workers and tracker sync run as a thin typed control plane that calls `kojo`.
- **Git is the only assumption.** Hosting, tracking, previews, queues and agents are all adapters.
- **Unknown is never a pass.** Every gate fails closed with an exact next step.

---

## 2. Universal core protocol

Six data contracts. Every station and adapter speaks only these (`kojo_core::protocol`).

| Contract | What it is | Key fields |
|---|---|---|
| `WorkItem` | One unit of work, tracker-neutral | `id`, `kind`, `state`, `size`, `flags` |
| `FrozenSpec` | Spec locked by hash | `specHash`, `contractHash`, `criteria`, `allowedPaths` |
| `BranchLease` | Exclusive right to push one branch | `branch`, `holder`, `baseSha`, `expiresAt` |
| `GateVerdict` | One gate or review result on one SHA | `gate`, `sha`, `status`, `actor`, `fixes` |
| `ProofArtifact` | Evidence for one criterion on one SHA | `criterionId`, `sha`, `evidence`, `status` |
| `MergePacket` | The one screen the owner reads | `headSha`, `verdicts`, `proofs`, `tier`, `allowAutoMerge` |

**Hard invariants** (enforced in types and code, not in prompts):

- **`allowAutoMerge: false`** The type `AutoMergeOff` can only serialize `false` and rejects `true`. The `Vcs` adapter has no merge method.
- **Staging target.** PRs target `repo.defaultBaseBranch` (staging). The guard denies pushes to and PRs into main.
- **SHA-bound verdicts.** A verdict on an old SHA does not count. A new SHA reruns every gate.
- **Fresh-context review.** The reviewer session must differ from the maker session (`MergePacket::validate`).
- **Blind proof.** The proving session must differ from the reviewer session.
- **`LIVE != PASS`.** `ProofStatus::Live` never counts as a pass.
- **Tamper-proof guard.** `kojo guard` denies everything when the binary does not match its pinned `<exe>.sha256`.
- **The after-command check.** Text cannot name every writer (an encoded patch name, an archive, a recursive copy, a build script). So `kojo guard` (PreToolUse) also snapshots every protected path, and `kojo guard --post` (PostToolUse, matcher `Bash|Write|Edit|MultiEdit|NotebookEdit`) compares after the command.
  - **Wiring.** `kojo init` and `kojo install` wire both steps into `.claude/settings.local.json` (per machine, kept out of git by Claude Code) and `.cursor/hooks.json` (`beforeShellExecution`, `afterShellExecution`, `afterFileEdit`). Each hook names the kojo binary by absolute path and checks its sha256 before running it; any failure exits 2. `kojo doctor` fails its `hooks` check unless a file runs both steps in exactly that pinned form, for all five tools, and the pinned binary still matches (owned by the user or root, not group or world writable). The plugin hooks files run `kojo guard` from PATH (a plugin cannot know the binary path); use the repo hooks `kojo init` writes.
  - **What it reads.** Protected files are hashed straight from disk (not from `git status`), so `--skip-worktree`, `.git/info/exclude` and ignore rules do not hide one. It also records `.git/hooks`, `.git/info/*`, `objects/info/alternates`, `.git/modules`, all local git config except `remote.*.url`, `remote.*.fetch`, `branch.*.remote` and `branch.*.merge`, every local ref, and `git ls-remote` of up to 4 configured remotes (heads and tags; a timeout of `KOJO_GUARD_REMOTE_TIMEOUT_MS`, default 4000; an unreachable remote is skipped with a warning). `boundaries.protectedPaths` comes from `HEAD:kojo.json`, never the edited file. Path matching runs no git per file.
  - **What it does.** A protected path the command changed is restored and the step fails closed (exit 2). New commits are checked when they are on a local ref or HEAD, or on a configured remote's ref that moved (merges too, with `diff-tree -c`). A local one has its protected paths restored; one on a remote ref is reported for the owner to revert. Commits that were already on a remote before the step (a pull of the owner's change) are reported as incoming, and their paths are kept when the tree and index match HEAD. A command the before step asked about keeps only the protected paths it named; both are recorded in the signed snapshot before the command runs.
  - **Text checks that back it.** The guard denies a push to a URL or a path, a raw-SHA refspec, any command that runs `kojo guard` (except `--verify`), and any command or file path that names the state dir, the variables that move it, or a folder that holds it.
  - **Between steps.** The before step compares the repo, local refs and remote refs with the last checked state. A protected change since then denies until the owner restores it or runs `kojo guard --accept` in a terminal (it refuses to run without one). A process an earlier step left running (in the repo, or in a session or process group that has a process in the repo) makes every step ask until it stops; `kill <pid>` aimed at the listed pids runs without asking.
  - **One snapshot per step.** Each before step writes a nonce file and a signed snapshot for its step id; a second before step for the same id is refused, and the after step requires the matching nonce.
  - **Fails closed.** A missing, forged or unreadable snapshot, empty hook input, or a missing git exits 2. With a valid last checked state it restores against that; with none (the state dir was deleted) it restores tracked protected files from HEAD, reports untracked ones, and records a reset that makes the next step ask.
  - **The snapshot.** It lives outside the repo in a per-user state dir (`$KOJO_STATE_DIR`, else `$XDG_STATE_HOME/kojo/guard`, else `~/.local/state/kojo/guard`), signed with an HMAC key kept in that dir (mode 0600).
- **After-check limits.** These are not closed. Branch protection on the VCS host is the real boundary.
  - **Same-user process.** Anything running as the same OS user can read or replace the state dir, the key and the binary. The text checks stop a confused agent naming them; a determined process that hides the path (built at run time, a script file) is not stopped. The signature and nonce raise the bar; they are not a boundary.
  - **State dir deleted.** The after step restores tracked protected files from HEAD and the next step asks, but untracked protected files and git dir changes made in that step cannot be compared and are only reported.
  - **Pushes it cannot see.** A push from a temp clone, to a remote added and removed in the same step, to a fifth or later remote, or while ls-remote times out is only caught if branch protection refuses it. The text check denies a push to a URL or path it can read.
  - **Processes.** Detection reads `/proc` and exists only on Linux. A job that leaves the repo's session and process group (setsid from a script) and its working dir is not seen until its write or push shows up at the next step, which then denies.
  - **Dev servers.** A dev server or watcher started from the repo is a lingering process: every step asks until it is stopped (`kill <pid>` runs without asking). Start long-running servers from outside the repo.
  - **Pulls.** `git pull --rebase` of the owner's protected change is kept as incoming only when the tree and index match HEAD afterwards. A pull that leaves a conflict or a dirty protected file is restored and blocked; the owner resolves it.
  - **Owner edits.** An owner edit to a protected file between agent steps denies the next step until `kojo guard --accept`.
  - **Latency.** Each before and after step runs `git ls-remote` per configured remote (bounded by the timeout), hashes every protected file, and waits 300 ms when it sees a new process to drop short-lived ones. Expect a few hundred ms per step on a fast network, up to the timeout per remote on a slow one.
  - **Cursor.** `afterFileEdit` has no before event, so it compares against the last checked state. Cursor may not stop the agent on a failed after hook; the restore still happens.
  - **Coverage.** Files outside the protected roots that change what a tool does (a build script, a package manifest) are not protected by this check.
- **The guard is a guardrail, not the lock.** It splits commands shell-style (nested `sh -c`, `eval`, `$(...)`, wrappers, argv[0] basename), parses git argv and canonicalizes paths, but a determined process can still route around a hook. Branch protection on the VCS host (no direct push to the base, required reviews, no auto-merge) is the real lock; set it up on every repo.
- **Gates trust only the base.** Gate rules come from `kojo.json` committed at the merge-base with the base branch (`git show <merge-base>:kojo.json`), never from the working tree. `kojo.json` itself is always protected in `scope` and always blocked in `tier0`. Diffs run with `--no-renames -z`, so a rename is checked at both paths.
- **Ready needs verdicts, not SHAs.** `kojo check ready --verdicts <file>` needs a structured PASS verdict on the head SHA from Critic and Witness, and from Sentinel when `--flagged` or any `flag:*` label is set.
- **Hard caps.** `maxWipPrs <= 5`, `maxSliceLines <= 1000`. Configs can tighten, never loosen.
- **Owner-only config.** `kojo.json` must sit in `protectedPaths` and `tier0BlockedPaths`. Edits need the owner's yes.

---

## 3. Six pluggable adapter contracts

Each slot is a Rust trait (`kojo_core::adapters`). Pick one per slot in `kojo.json` under `adapters`.

| Slot | Contract (minimal) | Supported now | Zero-infra default |
|---|---|---|---|
| `runtime` | `dispatch(job) -> run id` | claude-code, codex, cursor, grok, pi, opencode, manual | `manual` |
| `vcs` | `open_pr`, `snapshot`, `comment` (**no merge**) | github, gitlab, bitbucket, forgejo, gitea, git | `git` |
| `tracker` | `get`, `post`, `set_state` | linear, github-issues, gitlab-issues, jira, shortcut, plane, none | `none` (PR-only) |
| `preview` | `url_for(pr, sha) -> url?` | vercel, netlify, cloudflare, fly, render, docker, local-playwright, url-template, none | `none` |
| `queue` | `publish`, `acquire_lease`, `release_lease`, `stopped` | local, upstash, redis, postgres, sqs, temporal | `local` (files) |
| `signals` | `poll(since) -> signals` (read-only) | posthog, datadog, sentry, grafana, slack, teams, webhook, none | `none` |

**Escape hatch for any tool:** `"kind": "custom"` plus one of:

- `command`: reads one JSON request on stdin `{"slot","op","payload"}`, writes `{"ok":true,"result":...}` on stdout.
- `webhook`: an HTTPS endpoint with the same JSON contract.

```json
"adapters": {
  "runtime": { "kind": "custom", "command": "my-runner --json" },
  "vcs":     { "kind": "gitlab" },
  "tracker": { "kind": "jira", "envVars": ["TRACKER_TOKEN"] },
  "preview": { "kind": "url-template" },
  "queue":   { "kind": "local" },
  "signals": { "kind": "none" }
}
```

- **Secrets never live in `kojo.json`.** Only env var NAMES (`envVars`). The schema rejects token-shaped values.
- **Adding a tool is one catalog row.** No core change. Guard rules (CI paths, merge commands) come from the same row.
- **Old files keep working.** Schema `1.0.0` and `1.1.0` load as-is; adapters are derived from legacy fields.

---

## 4. Onboarding flow

**Install to first reviewed PR in minutes.**

```
kojo init  ->  kojo init --baseline  ->  kojo doctor  ->  kojo try  ->  kojo install  ->  first tiny card
```

1. **Auto-detect** (no obvious questions): stack (Node with npm, pnpm, yarn or bun; Rust; Go; Python with uv, poetry or pip), monorepo layout, base branch, commands (`test`, `lint`, `typecheck`, `build`, `e2e`), docs (`AGENTS.md`, `CLAUDE.md`, `DESIGN.md`, `docs/decisions/`), token files, migration dirs, VCS host from the remote, preview host from config files, installed runtimes.
2. **Ask 5 questions** (only what detection cannot decide): runtime, tracker, preview, guardrails (base branch, WIP cap), signals.
   - Terminal: a short prompt per question, Enter keeps the detected default.
   - Agents: `kojo init --json` lists the questions with options and defaults. The agent asks in chat, then reruns with flags (`--runtime`, `--tracker`, `--preview`, `--base`, `--signals`, `--team`).
3. **Generate**: writes `kojo.json` (schema 2.0.0) once.
   - **Never overwrites.** A rerun prints a diff. Same answers give `changes: 0`.
   - `--dry-run` writes nothing. `--baseline` updates ONLY `ratchet.baseline` (owner approves).
4. **Verify**: `kojo doctor` checks git, config, invariants, paths, baseline, all 6 adapters, guard pin and skills lock. One `FIX:` per problem.
5. **Rehearse**: `kojo try` walks one synthetic card locally and proves every gate before a real one runs.
   - Temp clone that shares objects with the repo (no refs, files or branches written in the repo), synthetic branch `<branchPrefix><KEY>-<id>-kojo-try` with a key derived from `repo.issueKeyPattern`, a 1-line smoke note.
   - Runs `branch-name`, `fresh`, `slice-size`, `tier0`, `pr-body` (generated 5-part body), `scope`, `tokens`, `ratchet`, `guard` (pin check plus a probe the guard must deny).
   - One table row per step with exit code and ms, `FIX:` lines on failures, `--json` for agents. Always deletes the clone (`--keep` to debug, `--dry-run` for the plan). Never pushes or merges.
6. **Install skills**: `kojo install --harness <runtime>` verifies `skills.lock.json` SHA-256 pins, then installs portable skills.
7. **First PR**: walk one tiny card from intake to a reviewed PR. The owner merges.

---

## 5. Commands and exit codes

| Command | Pass | Fail |
|---|---|---|
| `kojo config [PATH] [--repo-root DIR] [--print-effective]` | 0 | 1 invalid, 2 unreadable |
| `kojo doctor [--json]` | 0 | 1 |
| `kojo check branch-name` | 0 | 1 |
| `kojo check fresh` | 0 | 10 stale |
| `kojo check slice-size` | 0 | 12 over cap |
| `kojo check tier0` | 0 | 13 tier:1 |
| `kojo check pr-body` | 0 | 14 |
| `kojo check scope` | 0 | 15 drift |
| `kojo check cap` | 0 | 16 at cap |
| `kojo check tokens` | 0 | 19 |
| `kojo check failsig` | 0 new | 20 seen |
| `kojo check ratchet` | 0 | 21 worse |
| `kojo check protected-paths` | 0 | 22 protected path touched |
| `kojo check hash spec\|contract` | 0 | 1 |
| `kojo check ready --snapshot FILE` | 0 | 1 not ready, 3 unknown |
| `kojo guard` | 0 allow or ask | 2 deny |
| `kojo guard --post` | 0 no protected change | 2 restored and blocked |
| `kojo try [--json] [--keep] [--dry-run]` | 0 (warnings allowed) | 1 gate failed, 2 preflight stop (kojo.json or doctor), 3 unknown |
| `kojo install --harness NAME` | 0 | 4 lock drift, 5 foreign folder |

- `kojo check ready` reads a normalized `PrSnapshot` from the vcs adapter. Gates never call a vendor API.

---

## 6. Layout

| Path | What |
|---|---|
| `crates/kojo-core` | Protocol, adapters, config, detect, baseline, gates, guard, install |
| `crates/kojo-core/schema` | `kojo.schema.json` (2.0.0) and `starter.kojo.json`, embedded in the binary |
| `crates/kojo-cli` | The `kojo` binary |
| `crates/kojo-core/src/try_run.rs` | `kojo try`: the local rehearsal |
| `packages/kojo-edge` | TypeScript edge control plane (relay, queue, worker, tracker sync, HTTP server) |
| `plugins/kojo-skills` | Portable skills, hash-pinned by `skills.lock.json` |

---

## 7. Edge control plane (`packages/kojo-edge`)

**Thin, typed, vendor-free. The `kojo` binary makes every decision.** Node built-ins only at runtime.

| Module | Job |
|---|---|
| `types.ts` | Mirrors of `WorkItem`, `FrozenSpec`, `BranchLease`, `GateVerdict`, `ProofArtifact`, `PrSnapshot`, `StationJob`, `AdapterSlot` (same JSON as Rust) |
| `kojo-bin.ts` | Runs `kojo` (`KOJO_BIN` or PATH) for `config`, `doctor`, `check`, `guard`, `try`. No gate logic in TS |
| `queue.ts` | `local` (same files as `LocalQueue`: `topics/`, `leases/`, `STOP`) or any queue via `command`/`webhook` |
| `relay.ts` | HMAC-SHA256 check (configurable header and secret env var), event id dedup, canonical `Envelope`, publish |
| `worker.ts` | `runOnce` and `runLoop`: STOP first, exclusive lease, gates via `kojo`, SHA-bound verdicts, then dispatch to `runtime` |
| `sync.ts` | Legal `WorkItem` moves, 5-part handoff posts through `tracker` (`none`, `local`, `command`/`webhook`), `PrSnapshot` normalization for `kojo check ready` |
| `server.ts`, `index.ts` | `GET /health`, `GET /status`, `POST /webhook/:slot`; CLI `serve`, `worker [--once]`, `check-ready` |

- **Fails closed.** No relay secret refuses every event. A failing STOP check counts as stopped. A missing `kojo` is a deny or an unknown verdict, never a pass. Unknown stations, kinds without a client and malformed replies are rejected.
- **No merge path.** The edge has no merge call, never moves a work item to `merged`, and `allowAutoMerge` is the constant `false`.
- **Any tool plugs in** through a slot's `command` (JSON stdin and stdout) or HTTPS `webhook`; no TS code names a vendor.
- **Tests:** `npm test` runs unit suites plus an E2E suite against the real `target/release/kojo`.
