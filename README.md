# ![Kojo • Software factory](assets/kojo-header.svg)

**Kojo turns a bug report or feature idea into a reviewed pull request.** Separate AI agents write the code, review the diff and test the preview. You see the evidence for each requirement, what went untested and where the risks are. You decide whether to merge.

[Try Kojo](#try-kojo) · [Example](#follow-a-fix) · [Team setup](#set-up-a-team) · [Skills](plugins/kojo-skills/README.md)

## Follow a fix

> “The breadcrumb trail flashes a spinner every time I go back to a page I’ve already opened.”

Hiding the spinner everywhere would leave a blank space on first visit. In Kojo’s [example spec](plugins/kojo-skills/skills/kojo-spec-freeze/references/worked-example.md), the fix has to pass three checks.

| What to try | Expected result |
| --- | --- |
| Go back to a page you’ve visited | The saved label appears immediately. |
| Open a page for the first time | The loading indicator stays until the label arrives. |
| Switch between two pages | Each page keeps its own label. |

**Spec** records those checks before **Maker** writes code. **Critic** reviews the diff. **Witness** [tests each case](plugins/kojo-skills/skills/kojo-witness-proof/references/worked-example.md) on the preview without reading the diff.

The owner gets a [one-page merge packet](plugins/kojo-skills/skills/kojo-merge-packet/references/worked-example.md) with the change, evidence, risks, rollback plan and gaps in coverage. In this example, the packet calls out a mobile browser that nobody tested.

## Try Kojo

### Rehearse a card locally

Build the [CLI](crates/) with `cargo build --release` from the root of this repository. Follow the [onboarding guide](ARCHITECTURE.md#4-onboarding-flow) to configure your project. Run `kojo try` there to test a sample change in a temporary clone. It reports which checks passed without pushing or merging.

**In each fresh clone of the app repo, run `kojo init` before `kojo try`.** Hook and MCP files are per machine and gitignored, so `kojo init` (or `kojo init --non-interactive`) writes kojo.json, stubs for `AGENTS.md` and `docs/decisions/`, the ratchet baseline, the pinned guard hooks, the MCP entry and the routine files in one run. Then `kojo doctor` (READY) and `kojo try`. What is left by hand: fill in the `AGENTS.md` commands, commit `kojo.json` and the stubs, and schedule the routines (the owner's yes; `kojo routines install` only writes files). For Claude Code, `claude mcp add kojo -- kojo mcp` also works instead of the repo `.mcp.json`.

### Install the plugin

The [Kojo plugin](plugins/kojo-skills/README.md) bundles the skills, commands and automated checks. The [factory blueprint](SETUP.md) shows how to add shared work cards, specialist roles and handoffs.

The plugin's guard hooks call the `kojo` CLI, so [install the CLI](#install-the-cli-and-guard) too. Without it, the hooks let tool calls through in repos kojo does not manage and refuse them in repos that have a `kojo.json`.

If your client supports the `/plugin marketplace` command, run each line separately.

```text
/plugin marketplace add <owner>/kojo
/plugin install kojo-skills@kojo
```

For other clients, see the [installation options](plugins/kojo-skills/README.md#install).

In a configured project, run [`/kojo-intake`](plugins/kojo-skills/commands/kojo-intake.md) with a bug report and a link to its source. You’ll get a draft work card with a risk level, flags and a suggested next step. You decide whether to file it.

<details>
<summary><strong>Verify a local clone without installing the plugin</strong></summary>

From the root of a clone, verify the skill hashes and validate the sample configuration.

```sh
kojo install --verify
uv run --no-project plugins/kojo-skills/scripts/kojo-check.py config plugins/kojo-skills/schemas/starter.kojo.json
```

Expect a [lockfile](plugins/kojo-skills/skills.lock.json) match and an `OK` result for the [starter file](plugins/kojo-skills/schemas/starter.kojo.json). Neither command sets up your repository.

</details>

## Set up a team

1. **Configure the target repository.** Review [what setup changes](plugins/kojo-skills/schemas/ONBOARDING-STANDARD.md) before running `/kojo-init`. It previews and then applies changes, which can include branches and labels. The root `kojo.json` records test commands, protected paths and preview settings.
2. **Assign the stations.** Each station is an agent role. Follow the [setup checklist](SETUP.md) to configure branch protections, connect your tracker and pair the [shared prompt](shared-template.md) with each [station card](stations/). Keep the writer and its reviewers on different model vendors.
3. **Start with manual handoffs.** Desk records the request and assigns the first station. Every station reads the same card and updates its label at handoff. Plan on 20 manual cards. Before enabling [automated routing](upstash-plan.md), check that [five in a row passed without human code fixes](KOJO-RULES.md).

### Run stations on cmux

Set `"runtime": {"kind": "cmux"}` in `kojo.json` (the edge worker then calls `kojo cmux-runtime`), or pipe one request to it yourself: `echo '{"slot":"runtime","op":"dispatch","payload":{"station":"critic","workItemId":"KEY-12","sha":"<sha>","freshContext":true}}' | kojo cmux-runtime`. Add `--dry-run` to print the plan and start nothing.

- Each run is a fresh acpmux session named `<card>-<station>-<sha7>` (`-2`, `-3` on a rerun). The name is the run id.
- Maker, Scribe and Foreman run on Claude Code with `approve-edits`, in their own worktree on `kojo/<KEY>-<id>-<slug>` from `origin/<base>`. Kojo wires the guard there first, and refuses when the base has no `kojo.json`. Critic, Sentinel, Recorder, Inquiry and Watch run on Codex with `--policy review`. Witness and Spec run on Claude Code with `approve-reads`.
- The prompt holds the station's instructions, the card and frozen spec from `.kojo/cards/<ID>.md` (`adapters.runtime.options.cardsDir` or `KOJO_CMUX_CARDS_DIR`), and the head SHA.
- `options.workspace` (or `KOJO_CMUX_WORKSPACE`) opens each chat as a tab in that cmux workspace.
- **Identity.** Each station acts as its own GitHub App (Desk, Spec, Maker, Critic, Witness, Recorder). Its token and git author come from a cmux harness profile keyed by station, never from the prompt or `kojo.json`. Kojo uses `KOJO_CMUX_PROFILE_<STATION>`, then `options.profiles.<station>`, then `<harness>-kojo-<bot>` when that profile exists: `claude-kojo-maker`, `claude-kojo-spec`, `claude-kojo-witness`, `codex-kojo-critic` or `codex-kojo-recorder`. With none of these, it uses the plain harness and your own `gh` sign-in. Subagents act as their owner's bot: Sentinel as Critic, Inquiry as Spec, Watch as Recorder, Scribe and Foreman as Maker. To set up a profile, run `cmux harness add claude-kojo-maker --example claude --env GIT_AUTHOR_NAME=... --env GIT_AUTHOR_EMAIL=... --env GIT_COMMITTER_NAME=... --env GIT_COMMITTER_EMAIL=...`, then `cmux harness secret set claude-kojo-maker GH_TOKEN`, which stores the token in the Keychain. With `options.makerFork` (`owner/name`), Maker pushes to a `kojo-fork` remote and opens the PR from the fork.
- `KOJO_CMUX_REHEARSAL=1` tells writers to commit locally and never push. `KOJO_CMUX_START_REF` starts the worktree from another ref.

## When is a change ready?

**Every verdict belongs to one commit.** Critic and Witness can work in parallel on the latest commit, identified by its head SHA. The CLI requires a Sentinel verdict for any `flag:*` label on the PR, including `flag:security` and `flag:migration`. A fix or rebase changes the SHA and starts the checks again.

- Witness must record `PASS` for every criterion. A live preview alone can’t satisfy a criterion.
- Critic must approve and Sentinel must clear flagged changes. The branch must include the latest `staging`. Required checks must be green, with no conflicts, unresolved threads or stop flags.
- Once the [readiness checks](guardrails.md#g1-ready-means-proven-on-one-head-sha) pass, Desk sends the packet. Only the human owner merges to `staging`, promotes to `main`, tags releases or runs shared migrations. Recorder audits the outcome.

## Reference

| I want to… | Start here |
| --- | --- |
| Connect my tools | [Architecture and adapters](ARCHITECTURE.md) · [Webhook relay and queue workers](packages/kojo-edge/README.md) |
| Understand a handoff | [Station responsibilities](conventions.md) · [Card labels](linear-labels.md) |
| Limit what an agent can do | [Station permissions](station-security-matrix.md) · [Standing rules](KOJO-RULES.md) |
| Inspect a check | [Gate commands and exit codes](plugins/kojo-skills/README.md#deterministic-gates) · [Guardrails](guardrails.md) |
| Adapt Kojo to a project | [Configuration schema](plugins/kojo-skills/schemas/kojo.schema.json) · [Example setup](examples/) |
| Use the CLI | [`crates/`](crates/): Rust `kojo` CLI: `init`, `doctor`, `config`, `check`, `guard`, `try`, `install`, `station` (print a station's instructions), `routines` (portable routine specs and their cron, Claude Code, Grok Bot or GitHub Actions forms), `mcp` (read-only stdio server for agents), `lint` and `validate` (this repo's content checks). `cargo build --release`. `kojo try` rehearses one card in a temp clone and prints a pass/fail table (no push, no merge) |
| Contribute | [Contribution guide](CONTRIBUTING.md) · [Design language](DESIGN.md) · [Logo](assets/kojo.svg) |

## Install the CLI and guard

Needs Rust 1.89 or newer (the guard locks its record with std File::lock). Shellcheck is needed only for `kojo lint skills`.

```
cargo build --release && sudo install -m 0755 target/release/kojo /usr/local/bin/kojo
```

Root-owned 0755 keeps the guard binary out of the agent's reach (`kojo doctor` warns otherwise).

**The guard's process checks are Linux only.** They read `/proc`. On every other OS, macOS included, each process helper is a stub that finds nothing, so these protections are off there: recording the agent process of each step, seeing a step in flight (so `kojo guard reset` run from inside an agent step is not refused), flagging a background job a step left running (leftover and detached jobs), and tying a process to the repo (every process counts as tied). File snapshots and restores, hook and binary pins, home-file checks and the gates work on every OS. `kojo doctor` warns about this off Linux (`guard-procs`). Run the Maker station on a Linux machine or VM when you need these (SETUP.md step 4 already says "Cloud agent VM"). Bullets below marked *(Linux only)* depend on them.

Skills, from an app repo (`--source` is needed because the plugin lives in this repo):

```
kojo install --harness claude --source <kojo clone>/plugins/kojo-skills
```

Or in Claude Code, from the marketplace: `/plugin marketplace add <owner>/kojo`, then `/plugin install kojo-skills@kojo`. `kojo doctor` counts skills in `~/.claude/skills` or the marketplace plugin as installed.

`tracker none` in kojo.json is the default PR-only mode: no tracker, cards are PRs, and the guard and doctor work the same.

**If an owner action locks the agent.** A merge of a CI change, a push of a branch that edits CI, `git config --global` or a hand edit of kojo.json denies the agent's next step; so does a change to a watched home file (agent settings, MCP config, shell startup files, `~/.ssh`) that was not put back. After reviewing the change, run `kojo guard reset --repo .` from your own terminal (it refuses without one). `kojo guard reset --all` clears every repo that still has a record. Each repo also keeps a marker in its git folder (`.git/kojo-guard-seen`; each worktree has its own, in `.git/worktrees/<name>/`), so wiping the state folder (`rm -rf ~/.local/state/kojo/guard`, `$KOJO_STATE_DIR` or `$XDG_STATE_HOME/kojo/guard`) no longer clears a lock: the next step is refused. Removing the marker too does not help either: a repo whose hook files carry a kojo guard entry and that has no record is refused. The only way to start a repo fresh, or to start the guard in a newly wired repo, is `kojo guard reset --repo .` from your terminal. **Worktrees:** a new worktree starts by itself when everything the guard watches in it matches the main worktree's last checked state (nothing new is accepted); otherwise run `kojo guard reset --repo .` inside the worktree once. A reset record works once, and only while the marker is there: a copy of it put back later, or a reset record with the marker deleted, is refused, unless a script also edits the marker (best effort). Agent commands that name `kojo-guard-seen` are refused, and a marker edited or deleted during a step is put back from the step's snapshot and reported. Two known locks: updating an installed Claude Code plugin (or its auto-update) changes watched plugin files, so it locks once until you reset; and a Codex "always allow" rule is written into `~/.codex/rules` during a step, so the step fails and the rule is reverted, which means "don't ask again" never sticks. A watched folder over the watch limit (20000 code and config files) is not cleared by reset: shrink it. A watched folder that a step swaps for a link is put back as it was (only the link is removed; your own links keep working), and `kojo doctor` warns when one is reached through a link. If the guard's record for a repo is deleted (not reset), the next step is refused and lists the home files that changed; review them, then run `kojo guard reset --repo .` from your terminal (the key is readable by scripts you run, so this is best effort). A link you own to a folder that does not exist yet (a dangling skills link) and whose target you create later locks the agent once; reset clears it. Files you edit inside a linked folder while a step runs are put back like any change, but a copy goes to `~/.local/state/kojo/guard/quarantine/` first (files 0600, folders 0700, kept across a reset) and the message says `copied to quarantine before the restore` with a `cp` line (absolute paths) that puts your edit back. `kojo doctor` shows its size; clear it with `rm -rf ~/.local/state/kojo/guard/quarantine` once reviewed.

**Guard checks on every step (round 23).** Every step is refused when `disableAllHooks` is set or a kojo hook is missing from the hook files. Both apply in any repo kojo manages: its own `.claude/settings*.json` or `.cursor/hooks.json` carries a kojo guard entry, or `kojo.json` is in the worktree or in HEAD. Since round 25 a record or marker the guard already left there counts too, so removing the wiring does not make a repo look unmanaged. The global kojo-skills plugin hook alone does not make a repo managed, so plain repos are left alone and get no record or marker. **Starting the guard:** after `kojo init`, run `kojo guard reset --repo .` once from your terminal; until then every agent step in the wired repo is refused, and the message lists the home files that carry hooks, MCP servers or command keys so you can review them first. Nothing is recorded in a repo kojo does not manage. If a step moves `~/.claude` (or another watched folder) away, it is recreated; check the moved folder before you move it back, since moving it back also brings back any hook a step put in it. **Upgrading:** run `kojo init` from your terminal, then `kojo guard reset --repo .` once. Re-running `kojo init` from your terminal is re-signed for you, unless something else changed first, an agent job is still running, or the hook files no longer wire the guard exactly as init writes them.

---

**Round 25 changes.**
- **Hook form:** `kojo init` now writes `kojo guard --wired` (and `kojo guard --post --wired`). Old hook lines still work. **Upgrade:** run `kojo init` from your terminal, then `kojo guard reset --repo .` once.
- **Unwiring is refused:** a `--wired` hook that finds its repo no longer looks managed (kojo.json and hook files deleted, `git rm` plus commit, `checkout --orphan`, a reset to an older commit) or no longer inside a git repo (`.git` moved) refuses the step and puts `kojo.json` and the hook files back from the record's saved copies. A wiring file deleted in a managed repo is put back the same way. Only missing files are restored, so your own edits stay.
- **Uninstall:** remove the hook lines, `kojo.json`, the state folder and `.git/kojo-guard-seen` together, from your terminal.
- **Signed marker:** the marker in the git folder is signed with the guard key. An unsigned or edited marker refuses every step; markers from before round 25 are unsigned, so run `kojo guard reset --repo .` once after upgrading. Wiping the state folder also wipes the key, so it now refuses too until that reset.
- **New worktree:** `.claude/settings.local.json` is gitignored, so a new worktree has no hooks: run `kojo init` in it. It starts by itself only when everything watched matches the main worktree, including `.mcp.json`; any difference needs `kojo guard reset --repo .` there.
- **Leftover jobs:** *(Linux only)* a process that left the repo is tied to the step only by the agent session's own id (`CLAUDE_CODE_SESSION_ID`, `CLAUDE_CODE_BRIDGE_SESSION_ID`), all of them matching, and only when it left the hook's session or its parent is gone. Constant variables (`CLAUDECODE=1`, `CURSOR_*`) no longer count, so other sessions and build children (rustc, cargo) are not flagged. The guard never suggests killing a process: the next step asks you while it runs.
- **One step that unwires and commits:** the after-check runs whenever the step has its before snapshot, so a step that `git rm`s kojo.json, deletes the hook files, edits CI and commits still exits 2 and gets CI back.
- **Worktree start:** `kojo guard reset --repo .` now saves the files it sees, so a new worktree can start from the main checkout's owner start. Tracked files are compared with HEAD when HEAD is on `origin/staging` (or the default branch when there is no staging), so a worktree made from the latest staging after your merge starts by itself. Otherwise the message says: run one step in the main checkout, or `kojo guard reset --repo .` here.
- **Safe writes:** every file the guard writes (records, markers, restores) goes through one temp-file-and-rename writer that never follows a link. A link or folder planted at the state folder's `seen-*` marker is replaced, never written through.
- **Reset checks first:** a link or folder at `.git/kojo-guard-seen` stops `kojo guard reset` before anything changes and prints `FIX: rm '<path>'`.
- **Marker binding:** each record holds the hash of the marker's lasting lines (`seen`, `used`). Since round 27 the marker names the record file it was written beside (its inode and change time), not its own. An older record or marker put back (a copy, a rename back, a saved hard link) is refused. Someone who forges both with the readable key is the documented limit.
- **Whole-state rollback (limit):** a job that saves the state folder, `.git/kojo-guard-seen` and `.git/kojo-step-pushed.json` before a step and puts all three back after it cannot be detected by the guard. So `--accept-staging` marks every protected commit on origin staging past the reviewed base "cannot prove an agent did not push this", and the owner names each one after reviewing it with `--accept-commit <sha>` (repeat it per commit). A rollback-proof store is future work.
- **Hooks from a host process (limit):** the guard takes the nearest non-shell process above the hook as the agent. When hooks run straight from a long-lived host process (a box exec daemon) instead of an agent CLI, that process counts as the agent, and `kojo guard reset` is refused while it lives. Run hooks through the agent CLI or a short-lived wrapper. The guard does not tell a shared host from an agent that runs reset under itself, so it fails closed.
- **Folder links:** a file under your own folder link is resolved once, and refused when the link now leads somewhere else.
- **Doctor:** `kojo doctor` warns `guard not started` in a wired repo with no record (FIX: `kojo guard reset --repo .`).

**Round 26 changes.**
- **Worktree base:** a new worktree trusts only the origin/staging commit the guard read itself with ls-remote (or the one in the main checkout's signed record), never the local `refs/remotes/origin/staging`, which a step can move with update-ref. It also does not start while the main checkout has changes since its last checked step.
- **Pushes:** a commit counts as already on the remote only when ls-remote showed it before the step. A step that only moves a local tracking ref is not reported as "reached a remote".
- **Folder links in the repo:** a `.claude` or `.cursor` swapped for a link is a change. The guard removes the link (never its target), puts the real folder back with the saved files, and never writes through it. Every restore is refused when its folder resolves outside the repo (repo files) or home (home files) at write time; your own recorded home links keep working.
- **kill:** only `kill` or `pkill` aimed at the listed pids runs without an ask. A negative pid, `-1`, an unlisted pid after `--`, `-0` or `-STOP`, and `pkill -v` or `--inverse` all ask. `/bin/kill` and `builtin kill` follow the same rules.
- **Worktree base, between steps:** a worktree also does not start when the local `refs/remotes/origin/staging` differs from the trusted base (the ls-remote result or the main checkout's record).
- **Nested repos and plain folders:** a `--wired` step from a nested repo, a submodule or a folder outside git is tampering only when no managed repo is found above it. Outside git with none, it runs. `mv .git` in a managed repo is still refused and put back.
- **Unwired between steps:** deleting `kojo.json` and the hook files between steps is refused and the files are put back.
- **Worktree config:** a worktree that sets `core.hooksPath` (or other code-running keys) in its own `config.worktree` does not start by itself.
- **Session ids:** `CLAUDE_CODE_REMOTE_SESSION_ID` now counts as a per-session id too.
- **Failed tool calls:** `kojo init` also wires `PostToolUseFailure` to the after-check. Older wirings without it still pass.
- **Kill re-check:** *(Linux only)* right before a listed pid is let through, the guard checks the pid still belongs to the step's session (or repo). A pid reused by another process asks.
- **Safe writes (Linux):** the writer opens the target folder one part at a time without following links and writes through that open folder, so a link swapped in after the check cannot move the write.
- **Temp files:** every test cleans up its temp folders, and the gate checks that a run leaves nothing in `TMPDIR`.

**Round 27 changes.**
- **Worktrees inside the main checkout:** a worktree at `.wt/x` or `.claude/worktrees/x` is checked as its own repo, so its own `.claude/`, `kojo.json` and `.mcp.json` are guarded. Only a plain nested repo, a submodule or a plain folder is checked as the managed repo above it. A linked worktree of a managed repo counts as managed even before it has its own `kojo.json` or record.
- **Not main's content:** files of a registered worktree inside the main checkout are never main's protected files, so a main step never counts them as a change or deletes them.
- **kill:** `kill -19`, `-20` and other pause or ignore signals by number (17 to 23, 28), `CONT`, and the glued `-sSTOP` or `-n19` forms all ask.
- **Normal maintenance:** chmod, touch or a rename and back of `.git/kojo-guard-seen`, and `git gc` (which rewrites `.git/info/refs`), no longer lock steps. `info/refs` is no longer watched: it only lists refs for dumb HTTP and runs nothing.
- **What still refuses a step:** any change to the state record file itself (chmod, touch, a rename, a hard link, or the state folder restored from a backup) until `kojo guard reset --repo .`. Since round 28, owner resets written by `kojo guard reset --all` are bound to the git-folder marker the same way when the old record names the repo; only a folder with no readable record gets a reset that relies on its one-time number alone.
- **Owner merges and new worktrees:** commits reachable from origin staging (as the guard reads it with ls-remote) are your merges, not drift. After the main checkout has stepped, a merge that touches CI, `kojo.json` or agent settings no longer stops new worktrees. A forged local ref still does. When the main checkout has real drift, the message says: review it and run `kojo guard reset --repo .` in the main checkout (its path).
- **Your committed folder links:** a `.claude` or `.cursor` that HEAD holds as a link, with the same target, pointing inside the repo, is read through. An edit through it is reported (exit 2) and put back through the link, and the link stays. A link a step adds or re-points is still a change.
- **Added working folders:** a step from a folder outside every git repo is checked as the project's repo. Claude Code names the project in its hook variable (read through the runtime adapter). Cursor's hook command now carries `--root '<repo>'`, written by `kojo init` (re-run it once). With neither, the step runs unchecked.
- **Declined asks:** a step whose ask you decline (or Esc) leaves a marker that used to turn off the leftover-process check for 30 minutes. Now it counts only until the next finished step.

**Round 28 changes.**
- **Fake worktree entries:** a hand-written `.git/worktrees/<name>` entry no longer takes folders out of the protected list. Only a real worktree (its `.git` file points back at the entry, it has a HEAD, git sees it as its own top level) under `.claude/worktrees/` or outside every protected root is left out. `.claude`, `.github` and other protected roots never are. A fake entry is a change: written in a step it is removed and reported, and between steps the lock message says it could change the protected list.
- **Outside repos with a managed project:** a step from an unmanaged git repo outside, while the runtime names a managed project (or the hook has `--root`), is checked as the project's step. Its command text is checked against the repo it runs in (round 29).
- **git aimed at another guarded repo:** `git -C`, `--git-dir`, `--work-tree`, `GIT_DIR` or `GIT_WORK_TREE` pointing at a repo kojo guards, from a different repo or folder, is refused (best effort). Since round 29 a `cd`, `pushd`, `env -C` or exported `GIT_DIR` earlier in the same command is followed. Read-only git from a worktree into its main checkout runs. Run anything else from inside that repo.
- **Parallel steps:** a step marker*(Linux only)*  counts as a running step only while the agent process that wrote it is alive, and only until the next finished step. A leftover process check skipped for a parallel step is kept in the signed record and run later, by the next after-check with no step in flight or the next before step, so a job it left still makes the next step ask.
- **Overlapping steps:** one step's record line in the git-folder marker is not reported as a marker change by an overlapping step. A marker that lost a used line, or is no longer signed, is still put back.
- **Owner folder links outside the repo:** a committed link (for example `.claude` to a shared folder outside the repo) is read through. An edit through it is put back inside that folder only. Re-pointed, it is a change and nothing is written at the new end.
- **Worktree refusal text:** when the main checkout itself has changes, the message no longer suggests running a step there.
- **Refused worktree start:** the refusal alone blocks it. Since round 29 the guard never touches an existing worktree's files, branch or index.
- **Restore messages:** a failed index restore says so in plain words, without git's error text.

**Round 29 changes.**
- **Outside owner links need the owner's reset:** a committed link that ends outside the repo is read through only after `kojo guard reset --repo .` records it with that end. A link a step committed, or one whose end moved (a shared link further out re-pointed), is a change: the link is replaced by a real folder with the saved files, in a step or between steps. The folder it led to is never touched.
- **Owner links on empty protected roots:** an owner link on `.cursor`, `.claude` or another protected root is recorded even with nothing protected inside, so a hook or MCP file written through it is removed.
- **Two managed repos:** when the step runs in one managed repo and the runtime's project (or `--root`) is another, both are snapshotted and after-checked.
- **Sibling repos:** a step in an unmanaged repo outside the project gets the text checks of that repo (its tracked scripts run without an ask). The project's text check still counts when it denies. The after-check stays the project's.
- **Worktrees added in a step:** a worktree created during a step whose protected files differ from origin staging is a change. Copies go to quarantine, its files (never its index) go back to the base, and the step is refused.
- **Parallel and put-off checks:** a step marker counts only with an agent process that is an ancestor of the checking hook. Put-off leftover checks live in the signed record, not in a file. A process under the agent of a step still in flight is that step's, not a leftover.
- **Main-branch merges:** the "branches come from origin/staging" rule also holds inside `sh -c`, `bash -c`, `( )`, `{ }` and `eval`.

**Round 30 changes.**
- **Every worktree is guarded:** each step records every other worktree's protected files and checked-out commit. A protected file changed there is copied to quarantine and put back in that worktree's files only (never its branch or index). A move to a commit that changes protected paths (checkout, reset --hard) is held: every step is refused until the owner's reset.
- **New worktrees get the guard:** a worktree added in a step is wired like `kojo init` would. If that fails, every step is refused and the message names the worktree.
- **Only origin staging is the owner's:** a commit counts as incoming only when origin staging holds it. Any other new commit that changes protected paths (a merge of a fetched commit, a pull from another branch) is not accepted: the record keeps the old branch and HEAD, so the next step (a `git stash` too) is refused.
- **Pushes:** a `git push` whose commits since origin staging change protected paths is refused.
- **Restores are read back:** a put-back file that does not read as the saved copy is reported as a failure.
- **Kill and xargs:** `kill` with a pid of 0 or below (after a signal or `--` too) is denied, and so is xargs feeding `git merge`, `pull` or `rebase`.
- **Owner links at any depth** inside a protected root are recorded.
- **Step markers need a signed snapshot:** a step counts as in flight only when its signed before snapshot carries its marker, it did not ask the owner, and it is newer than the last after-check. A declined ask or a hand-written marker never turns the leftover check off.
- **No reset inside a step:** *(Linux only)* `kojo guard reset` run under the agent of a step in flight (a script with a pty) is refused with a FIX line naming the step. The owner's own terminal is never under the agent, and the refusal ends after 30 minutes. A reset keeps each in-flight step's snapshot, so its after-check still puts things back.
- **Moved owner links:** the message says how to keep the new link.
- **git log and git diff with `--output`** count as writes when aimed at another managed repo.

**Round 31 changes.**
- **Worktree files between steps:** a protected file changed in any recorded worktree between steps refuses the next step, naming the worktree. Files that match a worktree HEAD inside origin staging (the owner's work, taken by a pull) are fine.
- **Accepted commits:** origin staging (by the guard's own ls-remote) plus the checked local branch heads. Remote-tracking refs never count, so merging a fetched feature commit that changes protected paths is held. A worktree that moves back to an older commit, or onto origin staging, is not a change.
- **Pushes:** a push in a step that also makes commits or runs a script file is denied. Commits a step actually pushed that change protected paths are reported as pushed and held. A refused push names the commits and their authors.
- **Signed steps:** each before snapshot signs its agent process. A step counts as in flight from its signed snapshot, never from the nonce file, so deleting the nonce does not open a reset. A step whose nonce file was deleted or changed is checked against its snapshot and refused. A reset always keeps step snapshots.
- **Concurrent subagents:** a subagent step that outlives another's after-check keeps its own child processes.
- **cd you cannot see:** a cd into a computed folder (a variable or substitution) or with CDPATH set makes a later git write in the same command refused.
- **Kill:** computed pids (`$((-1))`, `-$$`, `$(pgrep ...)`), `pkill` or `killall` with `-u` or a match-everything pattern, and `systemd-run --user` are denied. `kill -1` with no pid runs.

**Round 32 changes.**
- **Worktrees added between steps:** a worktree the last checked step never saw is compared with origin staging (or its own HEAD, when HEAD adds no protected change, or this checkout's own local wiring), and every step is refused until it matches. An agent CLI (`claude`, `codex`) started in a worktree the guard has not checked is refused.
- **Replace refs and grafts:** the guard's own git ignores both. A replace ref added, moved or removed, in a step or between steps, is held until the owner resets. `git replace` and any `refs/replace` ref in a command are denied. A graft file is a protected git-folder file, so a step that writes one has it put back.
- **More kill forms:** `kill(-1)` or `kill(0)` (and `killpg`) in python, perl, node and ruby code, `pkill -U`, `--uid` and `--euid`, an empty or match-everything `-f` pattern, and xargs kill are denied.
- **More folders the guard cannot work out:** `cd -`, `cd ~user`, `env -C $(...)`, `git -C`, `--git-dir` or `--work-tree` with `$`, and `GIT_DIR=$...` make a later git write in the same command refused.
- **Critic R21 (step snapshots):** a snapshot's age comes from a signed `started_at`, never the file time. A reset is also refused when an orphan nonce's agent, or the signed last-step agent, is an ancestor. After a reset, a push counts only commits outside the reviewed base, and the next ask names the local commits that change protected paths.
- **Critic R21 (cd and git targets):** `$PWD`, `$HOME`, `$OLDPWD`, the project variable, earlier variables in the same command and `$(git rev-parse --show-toplevel)` are worked out first, so in-repo idioms run. CDPATH counts only for a target not starting with `/`, `.` or `~`. `env -C` or `--chdir` with `$`, a backtick or `~`, `popd`, and a `cd` or `pushd` with no target or `-` stay unresolved, so a later git write is denied.
- **Critic R21 (owner pulls):** commits new to HEAD that the reviewed base already holds are incoming, and a protected file equal to the base's is never restored or re-staged. A worktree file its own signed record already holds is not drift, and a refusal lists every checkout that needs `kojo guard reset --repo .`.
- **Critic R21 (kill and git lows):** a kill pid word with `$` (except `$!`) or a backtick, any short flag with `u` or `U`, `--user`, `-s 0`, `-g 0`, a pattern that matches the empty string, and an unknown git subcommand beside a push are denied.
- **For reviewers to confirm (design choice): `owner_base`.** An owner reset records origin staging as `owner_base`, and every checked record after it carries it. Another checkout of the same repo takes a move of origin staging to that commit as the owner's, not as drift. Without it, a main-only reset left every worktree refused. This was not in the Critic's list; please confirm or replace it.
- **Test-only switch:** `LAST_AGENT_CHECK` (a thread-local, compiled only for tests) turns on the last-step agent check. Unit tests run under cargo, which the guard takes for the agent, so the check is off by default in tests and on in the one test that covers it. Release builds always check.

**Round 33 changes.**
- **Pushes and remote refs:** another remote ref is never proof. A push, in a step or between steps, counts only commits in the reviewed base or on a branch a checked step left. So pushing `origin/feature-evil` to a new branch is refused before it runs, held after a script, a background job or a computed refspec ran it, and drift between steps.
- **Hidden objects:** the guard's git drops `GIT_ALTERNATE_OBJECT_DIRECTORIES` and `GIT_OBJECT_DIRECTORY`. A branch, HEAD or push source at a commit the guard cannot read counts as a protected change and is never accepted. Commands that set either variable are denied.
- **Owner resets:** the branch heads and HEAD at an owner reset (or a rebuilt record) are recorded as unchecked. They count for a push only once a checked step moves the branch off them, and the owner's own commits beyond the reviewed base on them are never pushed by an agent: the refusal names `<sha> by <author>` and says the owner pushes it himself (Desk's ruling over N131).
- **Lows:** `pkill` and `pgrep` with a pattern that matches every common process name (`[a-z]`) are denied. Agent CLIs are also found behind `npx`, `bunx`, `pnpx`, `pnpm dlx`, `yarn dlx`, `env` and `bash -c`, and `cursor-agent` counts. An evil worktree already present at the owner's reset stays in the held F3 bundle.
- **Held commits:** a protected commit on a local branch that no checked step made (found when a record is rebuilt after its step files were deleted) is held. Every later record carries the held list until the owner's reset, and a push that carries one is denied.
- **Resets by an agent:** `kojo guard reset` refuses to run when its environment has an agent's variables (`CLAUDECODE`, `CLAUDE_CODE_*`, `CODEX_*` but `CODEX_HOME`, `CURSOR_AGENT`). `setsid`, `nohup` and `script` keep them, so a detached reset started by an agent is refused too.
- **Accepting a new staging:** a plain reset no longer accepts a moved origin staging for other checkouts. The owner runs `kojo guard reset --repo . --accept-staging <sha>` from his own terminal. It checks that `<sha>` is origin staging now and is fetched, prints the protected commits it holds beyond the last recorded base (with authors), then resets. Other checkouts trust that base only while the marker shows that reset was used.
- **Folders:** a command that assigns or exports `PWD`, `HOME`, `OLDPWD` or `CLAUDE_PROJECT_DIR` makes that name unknown to the guard. `cd -` goes back to the folder before the last `cd` in the same command (unknown with none). CDPATH entries are tried in order; when none holds the folder yet, the folder is unknown.
- **Kill:** a literal 0, -1, a leading `-`, or arithmetic or command substitution as a pid is denied. A single plain variable is asked ("a pid the guard cannot read"), unless the same command set it from `$!`. Signal names (`-HUP`, `-USR1`, `-SIGQUIT`) are no longer taken for a user flag in `pkill` and `killall`.
- **Parallel steps:** the shell that runs another step's `kojo` hook, and its `sha256sum` or `shasum` pin check, are hook wrappers and never a leftover process.


## Guard change log

### Round 34 changes

- **Reset take-in check (NEW-3a).** The first step after any `kojo guard reset` compares the new record with the previous signed one and asks the owner, listing every ref move, each protected commit by sha and author, and each changed file. A remote-tracking ref moved to the accepted staging is not listed.
- **Detached jobs (NEW-3b).** *(Linux only)* The leftover scan finds same-user processes started during the step window by start time, whatever their folder, session or variables, including orphans taken by a subreaper. A per-step cgroup is used where it is writable; otherwise the start-time scan is the fallback.
- **Reset refusals (N180a).** A reset is refused while a signed step start under 30 minutes old has no after-check, while a step's agent is alive (by start time), or while the last checked step's agent is alive.
- **Staging (N162, N180b/c, N182, N190).** Only `--accept-staging <sha>` moves the reviewed base past protected commits. A plain reset keeps the old base and marks the move pending, and every step is refused with the exact `--accept-staging` command. A staging push made during a step is held, remembered as a step's, and cannot be accepted. `owner_base` is the sha that was verified.
- **Text check (L1, L2, N163, N184, N195).** Agent CLIs are refused in a worktree whose HEAD is not a checked tip. `GIT_DIR=`, `--git-dir`, `CDPATH=.. cd` and `pushd` into another checkout are unknown folders. `~` with HOME shadowed (read, for, printf -v, mapfile, readarray) is unresolved. `P=-1; kill $P` is denied; `kill -HUP $(cat app.pid)` asks.
- **Wrappers and messages (N181, N193, N194).** A hook wrapper counts only when its kojo child runs this binary and its shell holds the hook's check head. A blocked push says when origin is unreachable. The record and marker are read once more on a mismatch.

### Round 35 changes

- **Confirmed record (NEW-4).** Every record a checked step writes is also kept as a signed `confirmed.json`. A reset never replaces it, and every reset lists what it takes in against it, so two resets in a row still leave the next step asking with the remote refs, workflows and hooks the first one took in.
- **Blind reset fails closed (NEW-5).** A reset in a repo that was already started (the git-folder marker holds used numbers) with no confirmed record makes the next step take the missing-record deny once; the step after asks with the list. The list names origin refs with protected commits beyond the reviewed base and compares every protected file with HEAD by blob, ignored files included.
- **Unchecked worktrees (L1b).** The agent-CLI rule treats `cd "$PWD"` after `PWD=`, `cd -`, `~`, CDPATH and computed folders as unknown while an unchecked worktree exists. node, bun or deno running a script in an unchecked worktree asks.
- **Leftover scan (N200).** A process named kojo is exempt only when it runs this binary under the pinned hook shell, and the whole subtree of a flagged process is listed.
- **Staging (N200, N201).** The first step after an accept asks once with the protected commits in the accepted range. Commits an agent step pushed to origin staging are kept in a signed file in the common git folder and refused from every checkout, and the first step after an accept compares origin staging with the accepted base.
- **Lows.** The record and marker are re-read up to four times on a mismatch. `kill $(echo -1)` and `kill $(echo 0)` are denied.

### Round 36 changes

- **Blind resets (NEW-6, N211).** A reset compares against the confirmed record, or else the last step record (the first reset after upgrading kojo). With neither, it is blind: every protected file is compared by blob, ignored files included, origin refs beyond the base are listed, and in a started repo or after an earlier reset the next step is refused once. A true first start asks once. With the record gone, a reset is refused while the agent named in the confirmed record or any signed snapshot still runs.
- **Step pushes (N201-D, N210).** Accept reads the step-pushed lists of every checkout's signed records. Once the shared list in the common git folder exists, a missing or altered copy refuses every step and every accept until a plain owner reset rebuilds it. Commands that name `kojo-step-pushed.json` are refused.
- **Hook wrappers (N213).** A shell counts as a hook wrapper only in the agent's session or under the agent. Any wrapper child other than kojo, sha256sum, shasum or cut is flagged with its subtree. An accept writes a signed note in the common git folder, and every checkout that has not seen it asks once with its list.
- **Record lock (N194).** The record and marker are written under an exclusive lock on `.lock` in the record folder and read under a shared one.
- **Watched trees (N202).** A tree that only left its parent during a step, outside the repo and not tied to the step, is watched instead of failing the step. Resets and accepts are refused while one lives, and a step asks when one works in a checkout or the git folder.
- **Runners (L1b).** `env -C` and `--chdir` are followed. The script ask also covers python, python3, npx, npm, pnpm, yarn and make.
- **Lows.** The kill echo check reads only the kill command's own text, folds spaces and covers printf.

### Round 37 changes

- **Wiped state and staging (N201-E).** `--accept-staging` refuses when this checkout has no readable confirmed.json, and either no last.json or only an owner reset since: the owner runs a plain reset and lets one checked step run first. A shared step-pushed list that exists but is not signed by this guard counts as altered. A blind reset never takes live origin staging as the reviewed base, so the first step names every protected commit on it (at most 40, then a count).
- **Runners (L1b).** In an unchecked worktree, make -C, npm --prefix, pnpm --dir or -C, --cwd and --directory are followed. sh or bash running a file, cargo run and uv run ask too.
- **Text check.** Commands that name `kojo-accepted.json` are refused.
- **Pushed list that cannot roll back (N221).** Each commit an agent step pushed is also a signed `pushed <sha>` line in the main checkout's git-folder marker, and no reset drops it. The before-check, accept and every owner reset use the union of those lines, the shared file and every checkout's signed records. Each record carries the full list with its count and hash; a list shorter than, or at the same count different from, what a record saw is refused. An accept is refused when any checkout has a git-folder marker but no readable record.
- **Watched trees in every checkout (N223).** Reset and accept read the watch lists of every checkout's records, and are refused while a watched process lives or runs them. The accepting checkout's next step asks once and names the accepted commits.
- **Record lock (N194).** The put-back decision is made while the shared lock is held, and every marker write takes the exclusive lock.
- **Pin-check children (N222).** sha256sum, shasum and cut under a hook wrapper count only when they are the system's own tools under /usr/bin or /bin.
- **Lows.** The kill check also reads /bin/kill, \kill and a quoted kill. Two resets with no step between get their own wording.

### Round 38 changes

- **Name each protected commit (N227).** `kojo guard reset --repo . --accept-staging <sha>` refuses until every protected commit on origin staging past the reviewed base is named with `--accept-commit <sha>` (at least 7 characters). A name that is not one of those commits is refused too. Nothing is written on a refusal.
- **Unreviewed base (L-a).** A blind reset (no record to compare with) marks its base unreviewed until an accept. Accept then lists every protected commit past the last accepted base, or the whole history when there is none, never an empty list.
- **Runners (L-b).** `run` anywhere in cargo or uv args counts as running a script, and `--project` joins the folder options next to `-C`.
- **Inline scripts (L-c).** `python -c`, `node -e` and the like whose text names both `kojo-` and `accepted` ask.
- **Put-back copies (N231).** The signed main marker also names the shared list's file id (`shared` line, written under the main lock with the list). Accept and every step refuse a list that is not the copy the guard last wrote, and accept refuses when any checkout's signed marker and record do not match each other. A rollback that keeps every file id needs the held signing-key work.
- **Pushed lines (N232).** `pushed` lines count only from a signed marker. A reset keeps an unsigned line only when a signed list also has it, and prints the dropped ones.
- **Leftover jobs (N223F).** *(Linux only)* Reset and accept are refused while a process an earlier step left running is alive, or when the reset runs under one.
- **Unrelated processes.** *(Linux only)* A watched process refuses a reset only when its folder, an open file or a variable ties it to this repo or its git folder. The next step is allowed for the rest, not asked (a follow-up card may add an ask).
- **Lock test (N194).** The parallel test now rewrites the marker and the shared list too, with two readers at once, and fails on any deny.

### Round 39 changes

- **Merges (N238).** A merge's protected paths are read against every parent (`diff-tree -m`), so a merge whose other parent is an old commit that brings back a deleted workflow is listed and must be named.
- **Tree check (N238).** Accept also compares the reviewed base with origin staging over protected paths. Each differing path must be covered by a named commit, or the owner names origin staging itself (`--accept-commit <staging sha>`) after reviewing its whole tree. Accept never returns an empty list while staging differs.
- **First start over history (F2).** With no reviewed base yet (a first start or a blind reset, no accept since), accept prints the older protected commits as a count plus one `--accept-through <sha>` line (the staging commit the guard saw at its start). Only later protected commits need `--accept-commit`. The through commit must be below origin staging, and the tree check runs from it.
- **Step deny (L2).** The deny after a plain reset prints the `--accept-commit` flags accept will ask for, once the commits are fetched.
- **Reset refusals (L4).** A refusal naming a process says "stop that process (pid N) or wait for it to exit", and the CLI checks it before printing any commit list.

### Round 40 changes

- **Guard-start base (N243).** `--accept-through` is offered or taken only strictly below a guard-start base a checked step recorded in the signed confirmed record. That is the staging the second checked step after a blind reset saw, never the reset's base or the first step's. With none, every protected commit needs its own `--accept-commit`, or the owner names origin staging alone (`--accept-commit=<staging sha>`) after reviewing its whole tree.
- **Agent pushes (N244).** The agent-pushed refusal runs over origin staging minus the accepted base (the whole history when there is none), never minus `--accept-through`. The through commit must also be strictly below every commit an agent step pushed.
- **Runners (L-b2).** cargo r, test, build and bench, an attached `-C<dir>`, `uvx --from`, `uv tool run --from`, `just`, and a script or folder path inside an unchecked worktree count as running code there.
- **Decoded paths (L-c2).** An inline script that builds a file path from hex, base64 or chr codes next to a file call asks.
- **Naming origin staging (doc).** `--accept-commit=<staging sha>` (origin staging itself) clears every unnamed protected commit, not only the paths the tree check finds; the owner uses it only after reviewing the whole tree at origin staging. Agent-pushed commits still refuse.
- **Clean merges (N1).** A clean 2-parent merge counts only the protected paths where it differs from git's own merge of its parents (`git merge-tree --write-tree`), so a stale src-only branch merged after a protected change lists nothing. Conflicted merges and merges with 3 or more parents still compare against every parent. The base-to-staging tree check stays.
- **Through limit (T1).** `--accept-through` is refused at origin staging itself and past the staging the guard saw at its start.

### Round 41 changes

- **Wiped or blind start (N243).** The guard records origin staging at the blind reset. `--accept-through` never covers a commit at or below it: each is listed by sha and paths with its own `--accept-commit`, since after a wipe the guard cannot tell an agent's push from the owner's. A first start looks the same as a wiped one, so over long history (more than 40 commits) the printed route is one pasteable command that names origin staging alone after a whole-tree review. Naming origin staging alone still takes every unnamed commit, including an agent's from before the wipe; telling those apart needs a store an agent cannot roll back.
- **Merge drivers (N245).** The clean-merge check runs `git merge-tree` in a throwaway bare git folder (no hooks, no repo config, no info/attributes, attributes from the empty tree) that reads the repo's objects through an alternate, so a merge driver planted in the repo's config or `.gitattributes` never runs inside an owner's reset or a step's after-check.
- **README commands (B1).** `kojo lint skills` checks that every repo file a command in a README code block names exists.
- **Staging move deny (L2).** The drift deny for a staging move prints the flags accept asks for.
- **More runners and decoders.** cargo check, clippy, doc and install count as running code (build scripts). `bytes(`, `\x` escapes and `codecs` count as decoded paths.

### Round 42 changes

- **Nothing from a wiped start is hidden (N246).** When any unnamed protected commit was on origin staging at the wiped or blind start, every one of them is printed in full and never capped. Up to 40, each sha comes with its author and protected paths. Over 40, each protected path comes with every commit that changes it. The "and N more" cap covers only the other commits.
- **Naming origin staging alone after a wipe (N246).** `--accept-commit=<staging sha>` no longer takes commits from before a wiped or blind start that were not named one by one. The refusal lists them all with the wipe warning, and only `--accept-wiped-history` (owner only, printed only in a refusal that showed them) takes them. Step denies print `--accept-commit=<staging sha>` without that flag, so pasting one shows the list first. This supersedes the Round 41 note that naming staging alone takes every unnamed commit.
- **Over 40 with a boundary (Critic B1).** The `--accept-through` refusal uses the same whole-tree route over 40 unnamed commits (with `--accept-wiped-history` when commits from a wiped start are listed). Counts are singular when 1, and there is no "0 older" line.
- **Lows.** cargo fix, rustc, rustdoc, package and publish count as running code. `\u` and octal escapes, `fromCodePoint` and `decodeURIComponent` count as decoders. `codecs.open` no longer asks. Step denies keep the `--accept-commit=<sha>` form.

### Round 43 changes

- **Git text is shown escaped (N247).** Author names, protected paths and messages from git or hooks are printed with control and direction characters (C0, DEL, C1, U+202A to U+202E, U+2066 to U+2069) turned into visible escapes such as `\x1b` or `\u{202e}`, so an author name cannot move the cursor and paint a fake sha.
- **Such a commit is always named on its own (N247).** A protected commit whose author or protected path holds one of those characters is never taken by naming origin staging alone or by `--accept-wiped-history`, except the staging tip the owner names by sha. The refusal lists it escaped, and the owner names its sha.
- **Step-deny flags come from the guard's own data.** They are no longer read back from refusal text, so an author or path cannot add a flag. Up to 40 unnamed commits, each is named once (no second tip flag). Over 40, the deny names origin staging alone, which shows the full list first. This supersedes the Round 42 note on the deny form.
- **Lows.** No stray `): .` when every unnamed commit is from before the start. The capped list says "and N more". A non-ASCII `\u` escape such as `\u2713` no longer asks (`\u00` still counts as a decoder). A first start is called a blind start.

### Round 44 changes

- **A command that clears (Critic B1).** When a protected commit other than the tip has control or direction characters, every refusal prints a full `kojo guard reset` command. The whole-tree command names origin staging, each such commit with `--accept-commit`, and `--accept-wiped-history` when other commits from before the start are still open. Commands keep the commits already named, so two refusals never alternate. Step-deny flags name the same commits.
- **The staging tip (Sentinel L3).** The tip is taken when the owner names it by sha, even with control characters. Any refusal that offers `--accept-wiped-history` lists the tip escaped (sha, author, protected paths).
- **No refused route offered (Sentinel L2).** A refusal never offers `--accept-commit=<staging> --accept-wiped-history` alone while a flagged commit is open; it prints the full command instead.
- **Lows.** `\u{` (the JS code point escape) counts as a decoder. Zero-width characters (U+200B to U+200D, U+2060, U+FEFF) and the direction marks U+200E, U+200F and U+061C are escaped too, and a commit with one in its author or a protected path must be named by sha like any other flagged commit.

### Round 45 changes

- **A command names a flagged commit only after listing it (N248).** Every refusal whose printed command names a commit with control or direction characters first lists each such commit in full (sha, author, protected paths, escaped), never under the 40 cap. Step-deny flags never name one (nor a flagged staging tip, not even as origin staging alone), since the deny does not list it; pasting them prints a refusal that lists it and then a command that clears.
- **A full command when there is no recorded start.** The `--accept-through` refusal with no guard-start base prints `kojo guard reset --repo . --accept-staging <sha> --accept-commit=<sha>`, which names no flagged commit; accept then lists anything still to name.

### Round 46 changes

- **The boundary never covers a flagged commit (N249).** A protected commit with control, direction or zero-width characters in its author or a protected path is never taken by `--accept-through`: it stays in range, is listed in full (sha, author, protected paths, escaped) and must be named by sha. The printed boundary command names it.
- **Step denies drop such a boundary.** When a flagged commit sits at or below the suggested boundary, the step-deny flags leave `--accept-through` out (and never carry the flagged sha), so pasting them refuses and lists the commit first.
- **Lows.** The no-start `--accept-through` refusal and the "differs from the reviewed base" refusal list a flagged staging tip in full before naming it, and the latter puts no flag in the deny for it.
