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
- **Tamper-proof guard.** `kojo guard` denies everything when the binary does not match the sha256 `kojo init` pinned in the repo's hook and MCP commands (one pin, no side file).
- **The after-command check.** Text cannot name every writer (an encoded patch name, an archive, a recursive copy, a build script). So `kojo guard` (PreToolUse) also snapshots every protected path, and `kojo guard --post` (PostToolUse, matcher `Bash|Write|Edit|MultiEdit|NotebookEdit`) compares after the command.
  - **Wiring.** `kojo init` and `kojo install` wire both steps into `.claude/settings.local.json` (per machine) and `.cursor/hooks.json` (`beforeShellExecution`, `afterShellExecution`, `afterFileEdit`). Each hook names the kojo binary by absolute path and checks its sha256 before running it; any failure exits 2. `kojo init` adds both files to `.gitignore` (they hold this machine's binary path). `kojo doctor` fails its `hooks` check unless a file runs both steps in exactly that pinned form, for all five tools, and the pinned binary still matches (owned by the user or root, not group or world writable). It also warns (`hooks-binary`) unless the binary is root-owned with mode 0755, because a binary the agent's user can write can be swapped between the hook's sha256 check and its run; install it as root. The plugin hooks files run `kojo guard` from PATH (a plugin cannot know the binary path); use the repo hooks `kojo init` writes.
  - **What it reads.** Protected files are hashed straight from disk (not from `git status`), so `--skip-worktree`, `.git/info/exclude` and ignore rules do not hide one. It also records `.git/hooks`, `.git/info/*`, `objects/info/alternates`, `.git/modules`, all local git config except `remote.*.fetch`, `branch.*.remote` and `branch.*.merge` (so a changed or added remote URL is restored and blocked), the names of the configured remotes, the git config files outside the repo (`GIT_CONFIG_GLOBAL`, `~/.gitconfig`, `$XDG_CONFIG_HOME/git/*` or `~/.config/git/*`, `/etc/gitconfig`; hashed, changed keys reported, not restored), every local ref, and `git ls-remote` of up to 12 configured remotes, asked in parallel (heads and tags; each in its own process group, killed on a timeout of `KOJO_GUARD_REMOTE_TIMEOUT_MS`, default 4000; a remote that does not answer is not asked again for 10 minutes). `boundaries.protectedPaths` comes from `HEAD:kojo.json`, never the edited file. Path matching runs no git per file.
  - **What it does.** A protected path the command changed is restored and the step fails closed (exit 2). New commits are checked when they are on a local ref or HEAD, or on a configured remote's ref that moved (merges too, with `diff-tree -c`). A moved remote tip that is not in the repo (a push from a temp clone) is fetched, bounded, and checked; when it cannot be fetched the step exits 2. A remote that answered before the step and not after (a broken URL set after a push, a hung server), a changed remote list, or changed global or system git config also exits 2, and that remote's pre-step refs stay the baseline so the next step compares against them. A local one has its protected paths restored; one on a remote ref is reported for the owner to revert. Commits that were already on a remote before the step (a pull of the owner's change) are reported as incoming, and their paths are kept when the tree and index match HEAD. A command the before step asked about keeps only the protected paths it named; both are recorded in the signed snapshot before the command runs.
  - **Text checks that back it (best effort, not a boundary).** The guard denies a push to a URL or a path, a raw-SHA refspec, any command that runs `kojo guard` (except `--verify`), and text that names the state dir or the variables that move it, a glob that matches it, or a `cd` into it (or a folder above it) next to a write. It denies gh-shaped words (`pr merge`, `release create`, `api .../merge`) under any binary name, and asks before running a file that is not on PATH and not tracked in the repo (a copied `gh` in `/tmp`), and for destructive SQL through a SQL client and for database resets and migrations (supabase, prisma, drizzle, knex, sequelize, rails and rake `db:*`, `manage.py flush|migrate`, `atlas ... apply`, ecto, artisan, alembic, flyway, liquibase, dbmate, goose, typeorm) and when a SQL client's SQL comes from `$(...)`; a supabase push (it targets the linked remote project by default) or a reset or push with `--linked`, `--db-url` or `--project-ref` is denied, other supabase database commands ask.
  - **Between steps.** The before step compares the repo, local refs and remote refs with the last checked state. A protected change since then denies until it is restored to the checked state. There is no accept command: a terminal check is fakeable (`script -qc`). Two ways out: the agent restores the files, or the owner, after reviewing the change, runs `kojo guard reset --repo .` from their own terminal (it needs a terminal on stdin and stderr, and the agent's text check denies every `kojo guard` it runs; `kojo guard reset --all` clears every repo); as a fallback `rm -rf ~/.local/state/kojo/guard` (the reset replaces the repo's record and saved copies with a signed owner-reset record, so the next step runs without an ask and takes what it finds, so review the change first). **A record that is simply missing is tampering (round 22):** every record also leaves a `seen-<repo>` marker in the state folder, so a repo whose `last.json` was deleted (and not replaced by a reset) is denied: the message lists the watched home files whose inode change time (ctime, which `touch` and `utime` cannot set back) is newer than the earlier of the record's marker and 30 minutes ago, or says it could not confirm which changed. Nothing is accepted silently. Recovery: the owner reviews those files, then runs `kojo guard reset --repo .` (or `--all`) from their own terminal; **Round 23:** a second marker lives in the repo's git common folder (`kojo-guard-seen`), outside the state folder, so `rm -rf` of the state folder, or deleting `last.json` plus the `seen-*` markers, denies instead of starting fresh. To start fresh the owner runs `kojo guard reset --repo .` in that repo, or removes both the state folder and the git-folder marker. `reset --all` cannot reach a repo whose state was wiped, so that repo needs its own `--repo .` run. `reset --all` only takes record names of exactly 16 hex digits from the `seen-*` markers (a planted `seen-..` is ignored), and it never derives a path from the git-folder marker. Every owner-reset record carries a nonce; the step that accepts it writes `used <nonce>` into the git-folder marker, and a record whose nonce is used or missing is refused. A record minted with the readable key is still accepted when the hooks are wired, so the hook check below is the backstop (best effort). Every before step runs the hook check (`disableAllHooks` in repo or home settings, or a kojo hook missing from the hook files) and denies on a gap, whatever the record says, in any repo kojo manages (`kojo.json`, a record or either marker; an unrelated repo is neither refused nor asked about). A true first run (no record, no marker) asks once and lists the watched home files that carry hooks, MCP servers or command keys. The key is readable by any script that runs as the owner's user, so this is best effort, not a boundary. A step whose own snapshot went missing (a reset or wipe during the step) is rebuilt from HEAD and the next step asks, saying a reset happened during the step, listing the paths that differed from HEAD and the watched home files with a ctime newer than the step start (no copies survive a reset, so content cannot be compared); it is a deny, not an ask, when `disableAllHooks` is set or the kojo hooks are not wired. `kojo init`, run from the owner's terminal, re-signs the files it writes (kojo.json, the hook and MCP files) so an init re-run after an upgrade does not lock the next step. It re-signs only when all of these hold: init took a clean ticket before it wrote (nothing had moved since the last checked step, so no one else edited first); no step is in flight and no process the last step left is still alive; init was not launched from a detached job (no controlling terminal up to its session leader); and the files still wire the guard exactly as this binary writes them (every hook command byte-equal to the pinned command, no `disableAllHooks`, no Bash wildcard allow, no MCP server except kojo's pinned entry). Otherwise init says why it did not re-sign and the lock stays. A pty made with `script` can still fake the terminal check, which is why the other four stand beside it. A process an earlier step left running (in the repo, or in a session or process group that has a process in the repo; skipped while another step is in flight) makes every step ask until it stops; `kill <pid>` aimed at the listed pids runs without asking.
  - **One snapshot per step.** Each before step writes a nonce file and a signed snapshot for its step id; a second before step for the same id is refused, and the after step requires the matching nonce.
  - **Fails closed.** A missing, forged or unreadable snapshot, empty hook input, or a missing git exits 2. With a valid last checked state it restores against that; with none (the state dir was deleted) it restores tracked protected files from HEAD, reports untracked ones, and records a reset that makes the next step ask.
  - **The snapshot.** It lives outside the repo in a per-user state dir (`$KOJO_STATE_DIR`, else `$XDG_STATE_HOME/kojo/guard`, else `~/.local/state/kojo/guard`), signed with an HMAC key kept in that dir (mode 0600).
- **After-check limits.** These are not closed. Branch protection on the VCS host is the real boundary.
  - **Same-user process.** The guard judges command text. It does not read script files, so a script or another binary the agent writes and runs as the same OS user can do what the text check denies. The real boundary is branch protection, the server ruleset and reviewer-gated secrets, not this guard. Anything running as the same OS user can read or replace the state dir, the key and the binary. The text checks stop a confused agent naming the state dir (plain, by glob, or by `cd`); a determined process that builds the path at run time or does it from a script file is not stopped, and a script that deletes the nonce and the snapshot and then re-runs the before step is not stopped either. The signature, nonce and text checks raise the bar; they are not a boundary.
  - **State dir deleted.** The after step restores tracked protected files from HEAD and the next step asks, but untracked protected files and git dir changes made in that step cannot be compared and are only reported. A hook written to `.git/hooks` and a `core.hooksPath` set in the same step as the deletion therefore stay.
  - **Pushes it cannot see.** A push to a thirteenth or later remote, to a remote that was already slow or unreachable before the step (not asked, or timed out both times), or by a tool that is not git (an HTTP API call) is only caught if branch protection refuses it. A remote added and removed in one step is caught as a changed remote list. A push behind a broken URL is caught only because the remote answered before; one that never answered is invisible. The text check denies a push to a URL or path it can read.
  - **Processes.** Detection reads `/proc` and exists only on Linux. A job that leaves the repo's session and process group (setsid from a script) and its working dir is not seen until its write or push shows up at the next step, which then denies. While another step is in flight (parallel tool calls) the leftover check is skipped, because its processes cannot be told apart from a leftover; a job started in that window is seen only by its effect.
  - **Dev servers.** A dev server or watcher started from the repo is a lingering process: every step asks until it is stopped (`kill <pid>` runs without asking). Start long-running servers from outside the repo.
  - **Pulls.** `git pull --rebase` of the owner's protected change is kept as incoming only when the tree and index match HEAD afterwards. A pull that leaves a conflict or a dirty protected file is restored and blocked; the owner resolves it.
  - **Owner edits.** Anything the owner does to a protected path between agent steps denies the next step: a merge of a CI change on the remote, a push of a branch that edits CI, `git config --global`, a hand edit of kojo.json. Review the change, then run `kojo guard reset --repo .` from your own terminal (fallback: `rm -rf ~/.local/state/kojo/guard`, or the folder in `$KOJO_STATE_DIR` or `$XDG_STATE_HOME/kojo/guard`); the next step runs and the record is rebuilt from HEAD. Only an init re-run is re-signed for you, and only for the files it writes. Trusting remote-only ref moves is not done (it waits on the owner's decision).
  - **Latency.** Each before and after step runs `git ls-remote` per configured remote, in parallel and bounded by the timeout (default 4 s, so a slow remote costs up to 4 s once, then nothing for 10 minutes), hashes every protected file, and waits 300 ms when it sees a new process. Expect a few hundred ms per step with a fast or local remote, and one timeout per slow remote every 10 minutes.
  - **Cursor.** `afterFileEdit` has no before event, so it compares against the last checked state. Cursor may not stop the agent on a failed after hook; the restore still happens.
  - **Global git config and aliases.** A change to the git config outside the repo (an alias, `url.*.insteadOf`, `remote.*.uploadpack`) made in a step exits 2 and is not restored; every later step is refused until it is back to its checked state. The text check denies writes to those files and `git config --global|--system`. Kojo's own git calls never read them (`GIT_CONFIG_NOSYSTEM=1`, `GIT_CONFIG_GLOBAL=/dev/null`, `--upload-pack=git-upload-pack`, `core.fsmonitor=false`, `protocol.ext.allow=never`, no hooks, no credential helper). A global alias that shadows a git command (`alias.push`) is not seen by the text check. The deny names the owner's recovery: after reviewing the change (or making it yourself), run `rm -rf $KOJO_STATE_DIR` (default `$XDG_STATE_HOME/kojo/guard`, else `~/.local/state/kojo/guard`) from your own terminal.
  - **Home files and the text parser (rounds 16 and 17).** Text parsing is a first line only: a script, `python3 -c` or a compiled helper writes files the parser never sees. The post step is the backstop for home files as well as repo files. Each before and after step also snapshots the files outside the repo that decide what the agent may do or what runs at login. One list, `home_watch_roots()` in guard.rs, feeds both the text check and the snapshot, so they cannot drift; it covers `~/.claude/settings*.json`, `~/.claude.json`, `~/.claude/agents` and `hooks`, `~/.cursor/mcp.json`, `hooks.json` and `rules`, `~/.codex/config.*` and `hooks.json`, `~/.npmrc`, shell startup files (bash incl. `.bash_aliases`, zsh, fish incl. `functions`, `.xprofile`), user-service and autostart folders (systemd user units and `user.control`, also under the data folder, `autostart`, `environment.d`, LaunchAgents), and `~/.ssh/*` (not `known_hosts`). The config folders are covered under `~/.config` and under `$XDG_CONFIG_HOME` when it is set, and the data-folder units under `~/.local/share` and `$XDG_DATA_HOME`. The policy is per file. Settings, startup and service files are put back from the saved copy (a new file is removed) and the step exits 2. `~/.claude.json` and `~/.ssh/*` are not restored blindly, and ssh files are never copied (only a hash is kept): the step exits 2 and every step is refused until the owner puts the file back. A change between steps (a background writer, an owner edit) is refused the same way. Files the tools rewrite on their own are compared on what matters, by ignoring known churn rather than listing known danger: in `~/.claude/settings*.json` every key counts except a short churn list, and each churn key is ignored only while its value has the shape the tool writes (Claude Code skips the whole file when one value fails its schema, which would drop the guard's hook, so `cleanupPeriodDays: 0`, `tui: {}` or `verbose: "yes"` counts; a blank value such as `{}` or `false` for any other key counts too) (`$schema`, theme incl. `custom:<name>`, model, effortLevel incl. `xhigh`, fallbackModel as an array of at most three strings, outputStyle, language, autoUpdatesChannel, agentPushNotifEnabled, spinnerTipsEnabled, alwaysThinkingEnabled, cleanupPeriodDays as an integer from 1 to 9007199254740991, includeCoAuthoredBy, tui, verbose, and `modelSettings` when it is an object of objects holding only effortLevel, maxEffortLevel or autoCompactWindow; every key but modelSettings is checked against the published settings schema, and a key whose type is not confirmed is not on the list), so a key that runs a command (`fileSuggestion`, `customHeadersHelper`, `processWrapper`, `prependPlugins`, `sshHostCommands`, `gcpAuthRefresh`, ...) or a key a later version adds is caught without being named. A file that does not exist yet counts as an empty one, so creating it with only churn is not a change. `~/.claude.json` is too noisy for that, so it stays an allowlist (MCP servers, hooks, permissions, `disabledMcpjsonServers` and the other code-running keys, top level and per project, with default-valued project entries dropped); trusting a folder (`hasTrustDialogAccepted`) runs no code, so it is not compared. `~/.codex/config.toml` is compared line by line (there is no TOML parser in the dependency tree and adding one needs the owner's yes, still pending): only Codex's own writes are left out, namely top-level `model` and `model_reasoning_effort` lines, a `[projects."<path>"]` table holding only `trust_level`, and the bookkeeping tables `[notice]`, `[notice.model_migrations]`, `[tui]` and `[tui.model_availability_nux]` while they hold only `key = bool, number or simple string` lines; a repeated header is kept; every other line counts in any spelling, and a multi-line string or invalid UTF-8 hashes the whole file. `~/.claude/plugins` is watched file by file for code and config (hooks, scripts, commands, agents, anything with a code or config extension or the executable bit, every `.json`), not for media, docs or data, and not for `.git`, `node_modules` (except `.js`, `.mjs`, `.cjs`, `.json` and `.sh` inside a plugin root, a folder with `.claude-plugin`), the marketplace clones and data folders Claude Code manages itself, or version folders marked `.orphaned_at` that are not an installPath. `known_marketplaces.json` ignores `lastUpdated`. A step that registers a local-folder marketplace or an installPath outside home is put back and a warning names it. `~/.claude/skills` is watched too: a folder with `.claude-plugin` loads as a plugin with hooks and MCP and no trust dialog, so plugin roots are watched in full and other skills by their `SKILL.md`, manifests, hooks, scripts, bin and monitors files. `~/.claude/commands`, `~/.claude/agents`, `~/.codex/rules`, `~/.mcp.json`, fish `completions` and `vendor_conf.d`, `.xsessionrc` and `plasma-workspace/env` are watched, with no depth limit (a visited set of real paths ends loops; past 64 levels, 300000 entries or 20000 watched files the walk stops and the step is refused with that reason, fail closed, and `kojo guard reset` does not clear it: the owner shrinks the folder). Every symlink (to a folder, to a file, dangling) is its own entry holding the link target, and a link to a folder is read so a change in it is seen; links to `/`, `/proc`, `/sys` and `/dev` are recorded but not read. The signed record also holds the link status of each watched root and of each folder on the way to a watched file (round 21). A link that is new or re-pointed (`mv ~/.claude X; ln -s EVIL ~/.claude`, also `~/.cursor`, `~/.codex`, `.claude/skills`, agents, hooks) is undone before any file is restored: only the link is removed, never its target, the real folder is recreated and the watched files are restored from the saved copies; anything else that was in the moved folder is not where it was and a warning says so. The owner's link replaced by a real folder is undone the same way round: the planted watched files are removed (and named), the folder goes, the link returns. A link that is in the record, pointing at the same fully resolved place, is the owner's (the ~321 skill entry links, stow folders): files are restored through it. A chain of links is checked against the resolved end saved with the record, and a write is refused when the end moved. A link to a file keeps its link on restore (a payload written through it is taken out of the target); a link a step swapped in for a plain file is replaced by the file. A change the guard could not undo is listed as `NOT undone`, never `Restored`. Round 22: when an owner link or chain resolves somewhere other than its recorded end (`mv dots/claude dots/claude.orig; ln -s EVIL dots/claude`, or the same for a file link), the watched path itself becomes a real folder or file holding the saved copies, nothing is written into the new end, and the owner is told to put the link back. Before the guard overwrites or deletes a file reached through an owner link (the owner may have edited it during the step), it copies it into `<state>/quarantine/<repo>/<step>/` (kept across a reset) and the message says `copied to quarantine before the restore: <path> (saved at <copy>; ... cp '<copy>' '<path>')` (files 0600, folders 0700, size shown by `kojo doctor`, cleared with `rm -rf <state>/quarantine`); a folder that a step put where the owner's link was is moved there whole (a rename), not deleted. Files a step wrote through a link the guard removed stay in the target and are listed as `NOT undone`. A watched top-level folder that was moved away (`mv ~/.claude ~/X`) is recreated with its watched files, and the message says `NOT undone: moved to <path>` (found by inode), because what the guard does not watch moved with it; it also warns that moving it back brings back anything a step put in it. Upgrade path: `kojo init`, then `kojo guard reset --repo .` once. After each check the baseline is the saved state for every key the guard put back, and what the check saw for everything else: a writer that rewrites a file during the restore is not accepted, and the next step is refused. Records from before version 5 never remove folder links and ignore the resolved end. Links to `/usr`, `/etc`, `/var`, `/opt` and the other system roots are recorded but not read. Round 23 (L5): a restore writes a temp file in the target folder with `O_NOFOLLOW` (defined per target OS with `cfg`, std only, no `libc`), checks that no path component is a link it did not expect (`symlink_metadata` on each), then renames over the path, so a link swapped in during the restore is replaced, not written through. Round 23 (N52): a link inside a watched folder whose chain moved becomes a real folder holding the saved files and is settled, so it is not denied forever; the chain message lists every hop. `~/.claude/CLAUDE.md` is not watched (a scope call for the owner). `kojo doctor` warns when a watched home folder or dotfile is reached through a link. `~/.codex/plugins/cache` is watched like Claude's plugin cache; `.node`, `.wasm`, `.py`, extensionless `bin/` files and executables count as code, and node_modules code is watched under every plugin version folder (with or without `.claude-plugin`) and under `~/.claude/hooks`. `kojo init` links its own `kojo-*` skills into `~/.claude/skills`, and the init re-sign accepts exactly those names. The whole file is still copied, for the restore. Copies are kept in the signed state dir (mode 0600). The same state dir reset (`rm -rf`) clears a lock. A home-only finding says: home files that steer the agent change only by the owner, from their own terminal. The sed script walk (addresses, s and y bodies, labels, `w` with no blank, `{w file}`, flag clusters like `-nf`, long-option prefixes like `--expr`, `busybox sed`, script files from stdin or `/proc` asked as unseen) stays as the first line.
  - **Git by absolute path (round 13).** Kojo runs git from a system folder, sha256-pinned at `kojo init` the same way as the kojo binary (`KOJO_GIT`, `KOJO_GIT_SHA` in the hook command); `kojo doctor` checks it (`git-pin`). A fake `git` in a PATH folder is never run. Writes of `git`, `gh`, `ssh`, `kojo` (and `git-*`, `kojo*`) into a PATH folder are denied. Kojo's own git sets `protocol.allow=never` plus explicit allows for http, https, ssh and file (a planted `git-remote-*` helper never runs), and its ssh runs with `-F /dev/null`.
  - **Git config that runs code (round 13).** Denied: `-c` and `--config-env` for keys that run a program (core.sshCommand, include.path, includeIf.*.path, core.pager, pager.*, core.editor, sequence.editor, core.gitProxy, core.askPass, credential.helper, core.hooksPath, core.fsmonitor, diff and merge tools, and similar), values starting with `!`, `--exec-path`, `git init|clone --template` and `init.templateDir`. Ask: `XDG_CONFIG_HOME=` or `GIT_CONFIG_*` before git, `loginctl enable-linger`. Protected writes now include `~/.ssh/*`, `.npmrc` (home and project) and project `.codex/`. `exec -a NAME` is stripped before judging, also inside `bash -c`.
  - **More data-wiping asks (round 13).** `mongosh --eval` with drop, `redis-cli FLUSHALL|FLUSHDB`, `mikro-orm migration:*`, `dotnet ef database update`, `npm|pnpm|bun|yarn run db:*` and `*migrate*`, and psql with SQL taken from a variable (`-c "$VAR"`).
  - **Programs git runs from the command line or env (round 14).** Denied: `GIT_EDITOR`, `GIT_SEQUENCE_EDITOR`, `GIT_PAGER`, `GIT_PROXY_COMMAND`, `GIT_EXTERNAL_DIFF`, `GIT_SSH`, `GIT_SSH_COMMAND`, `GIT_ASKPASS`, `SSH_ASKPASS`, `GIT_EXEC_PATH`, `GIT_TEMPLATE_DIR`, `GIT_ALLOW_PROTOCOL`, `GIT_SSH_VARIANT`, `GIT_TRACE2_EVENT`, `EDITOR`, `VISUAL`, `PAGER`, `BROWSER` and the `GH_EDITOR|PAGER|BROWSER` names when set for git or gh, except a literal that runs nothing (`cat`, `true`, `:`, `false`, `less`, empty) for the editor and pager names. Also denied: `git difftool|mergetool` with `-x`, `--extcmd` or `-t`, `git rebase -x|--exec`, `filter-branch` filters, `git grep -O`, `--upload-pack`, `--receive-pack`, `--exec=`, `clone -u`, any `protocol.*` config key except `protocol.version` (after `-c`, `--config-env` or `git config`), and any `helper::` URL given to clone, fetch, pull, push, ls-remote, remote, submodule, archive or config (ext::, fd::). File names, commit messages and `-S` terms that contain `protocol.` or `::` stay allowed. `git bisect run` and `git submodule foreach` ask. mikro-orm and `@mikro-orm/cli` (also via npx, pnpm dlx, bunx, yarn, npm exec) ask on `migration:*` and `schema:*`.
  - **A git that no longer matches its pin (round 14).** When the pinned git changes (an upgrade or a swap), git resolves to nothing, so the guard would see no repo and restore nothing. Every before step and every after step now stops with: git at <path> no longer matches the sha256 kojo init pinned, so nothing can be checked, and the owner runs kojo init.
  - **Guard fetches do not move your refs (round 14).** The guard's bounded fetch of a moved remote tip uses `--refmap=`, so `refs/remotes/<remote>/*` stays where it was and the owner's commit still counts as incoming after a denied step.
  - **git config writes and sed w (round 15).** `git config <key> <value>` (any scope, `--add`, `--replace-all`, `--file`, or `git config set`) is denied for the same code-running keys as `-c`; reading a key (`--get`, a key with no value) stays allowed. `git ls-remote -u` is denied like `--upload-pack`. sed and gsed scripts (inline, `-e`, and `-f` files when readable) are read for `w file`, `W file` and `s/../../w file`: a protected target is denied like tee and dd, a target the guard cannot see asks, and the `e` command or the `s///e` flag asks.
  - **MCP tool calls.** `kojo init` adds `mcp__kojo__.*` to the hook matcher, so Kojo's own MCP tools run through both steps. The tools are read-only and refuse any `repo_root` but the server's own. Other MCP servers' tools are not matched: what they change is seen only by its effect on protected paths at the next step.
  - **Startup and runtime files.** The text check denies writes to shell startup files (`.bashrc`, `.profile`, `.zshrc` and friends), `~/.config/systemd/user`, `~/Library/LaunchAgents`, `.mcp.json`, `.cursor/mcp.json`, `~/.cursor/mcp.json`, `~/.claude.json`, `~/.codex/config.toml`, `.vscode/tasks.json` and `.envrc`, and asks for `systemctl --user enable|start` and `launchctl load`. Only the repo ones are in the after-check; a home file written by a path built at run time is not seen. `kojo init` writes the MCP files through the binary (it asks, and keeps only the files it writes).
  - **Protected-path scope.** The protected set is the CI workflow paths, the hook and settings files (`.claude/settings*.json`, `.cursor/hooks.json`, `.githooks`, `.husky`, `.git/hooks`, `.git/config`), CODEOWNERS, dependabot, kojo.json and `boundaries.protectedPaths`. Not covered: the rest of `.claude` and `.cursor` (agents, commands, rules, MCP config) and files a PR workflow runs that are not in that set (`package.json` scripts, build and test scripts, a Makefile). A change there reaches CI. The server-side ruleset (required reviews, CODEOWNERS on those paths, no direct push) is the real boundary.
  - **New remote or URL.** `git remote add` or `set-url` made by the agent is restored and blocked (it changes where a push can go); the owner adds remotes.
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
2. **Ask up to 9 questions** (7, plus the tracker team key and URL when a tracker is chosen), only what detection cannot decide: runtime, tracker, preview, guardrails (base branch, WIP cap), signals, app repo, routines; then the tracker team key and URL.
   - Terminal: a short prompt per question, Enter keeps the detected default.
   - Agents: `kojo init --json` lists the questions with options and defaults. The agent asks in chat, then reruns with flags (`--runtime`, `--tracker`, `--preview`, `--base`, `--signals`, `--team`).
   - It also asks for the app repo (`--app-repo`) and the tracker team key (`--team`, with `--tracker-url`), checks both are reachable and refuses to write when they are not (`--skip-reachability` records the skip). It wires `kojo mcp` for Claude Code (`.mcp.json`) and Cursor (`.cursor/mcp.json`) and offers routines (`--routines <runtime>`).
3. **Generate**: writes `kojo.json` (schema 2.0.0) once.
   - **Never overwrites.** A rerun prints a diff. Same answers give `changes: 0`.
   - `--dry-run` writes nothing. `--baseline` updates ONLY `ratchet.baseline` (owner approves).
4. **Verify**: `kojo doctor` checks git, config, invariants, paths, baseline, all 6 adapters, guard pin and skills lock. One `FIX:` per problem.
5. **Rehearse**: `kojo try` walks one synthetic card locally and proves every gate before a real one runs.
   - **Fresh clone: run `kojo init` first.** The hook files `.claude/settings.local.json` and `.cursor/hooks.json` are per machine and gitignored, so a fresh clone has no guard wiring until `kojo init` (or `kojo init --non-interactive`) writes it. `kojo try` stops at preflight until then.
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
| `kojo install --verify` / `--write-lock` | 0 | 4 lock drift / 1 write failed |
| `kojo validate` / `kojo lint skills` | 0 | 1 errors (missing shellcheck is an error) |
| `kojo doctor --station NAME` | 0 | 1 a station need is missing or unreachable |
| `kojo station list\|print NAME` | 0 | 2 unknown station |
| `kojo routines list\|print\|prompt\|install` | 0 | 1 or 2 unknown runtime or routine |
| `kojo mcp` | stdio JSON-RPC server (read-only tools) | |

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
