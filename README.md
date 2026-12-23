# ![Kojo software factory](assets/kojo-header.svg)

**Kojo turns a bug report or feature idea into a reviewed pull request.** Separate AI agents write the code, review the diff and test the preview. You decide whether to merge.

[Quick start](#quick-start) · [CLI](#cli) · [Gates](#gates) · [Skills](#skills) · [Edge](#kojo-edge) · [Docs](#docs)

## How it works

1. **Desk** turns your request into a card. It assigns the work and is the only station that brings you questions.
2. **Spec** freezes numbered pass criteria before any code exists.
3. **Maker** builds the change on its own branch and opens a PR.
4. **Critic** reviews the diff. **Sentinel** joins when the PR carries a risk flag.
5. **Witness** tests each criterion on the preview without reading the diff.
6. **You** get a one-page packet with proof, risks and gaps. You merge or decline.

**Every verdict belongs to one commit.** A new push voids the old verdicts and the checks start again.

**Kojo never merges.** It has no merge command, and `allowAutoMerge` can only be `false`.

See one fix go through each step: [spec](plugins/kojo-skills/skills/kojo-spec-freeze/references/worked-example.md), [test](plugins/kojo-skills/skills/kojo-witness-proof/references/worked-example.md), [packet](plugins/kojo-skills/skills/kojo-merge-packet/references/worked-example.md).

## Quick start

You need Git and Rust 1.89 or newer.

### Install the CLI and guard

Run this from the root of a clone of this repo:

```sh
cargo build --release
sudo install -m 0755 target/release/kojo /usr/local/bin/kojo
```

The root-owned binary stops an agent from replacing its own guard.

### Set up your app repo

1. **Create the config.** Run this in your app repo:

   ```sh
   kojo init
   ```

2. **Review it.** Set `repo.name` and `repo.ownerHandle` in `kojo.json`, and fill in the commands in `AGENTS.md`.
3. **Commit it.** Merge the new files into your base branch. Gates read their rules from the base.
4. **Start the guard.** Run this once from your own terminal:

   ```sh
   kojo guard reset --repo .
   ```

5. **Check the setup.** Look for `READY`, then `TRY PASS`:

   ```sh
   kojo doctor
   kojo try
   ```

`kojo try` rehearses one card in a temporary clone. It never pushes or merges.

<details>
<summary><strong>Fresh clones, agents and trackers</strong></summary>

- **Fresh clone.** Run `kojo init` again. Hook and MCP files are per machine and gitignored.
- **No prompts.** `kojo init --non-interactive` uses flags and detected defaults. `kojo init --json` lists the questions for an agent to ask you.
- **Existing config.** `kojo init` never overwrites `kojo.json`.
- **No tracker.** The default is `none`. Each PR is the card.
- **Tracker.** Pass `--tracker <kind> --team <KEY> --tracker-url <url>`.
- **Routines.** `kojo init` writes routine files under `.kojo/routines/`. It never schedules them.

</details>

### Install the skills

For Claude Code, run each line separately. Replace `<owner>` with the GitHub account that hosts this repo.

```text
/plugin marketplace add <owner>/kojo
/plugin install kojo-skills@kojo
```

For another agent, run this from your app repo:

```sh
kojo install --harness codex --source <kojo-clone>/plugins/kojo-skills
```

Cursor has its own [marketplace steps](plugins/kojo-skills/README.md#install).

**Next:** run `/kojo-intake` with a bug report. You get a draft card and decide whether to file it.

## CLI

Run `kojo <command> --help` for all flags. Most failures print a `FIX:` line.

| Command | What it does |
| --- | --- |
| `kojo init` | Detects your stack and writes `kojo.json`. |
| `kojo doctor` | Checks the repo, config, adapters, guard and skills. |
| `kojo try` | Runs the core gates on one sample card in a temp clone. |
| `kojo config` | Validates `kojo.json`, including [station access and models](#optional-settings). |
| `kojo context compile` | Lists the [instruction files](#instruction-files) that apply to the repo, with one digest. |
| `kojo check <gate>` | Runs one [gate](#gates). |
| `kojo guard` | Runs as an agent hook. Allows, asks about or denies each step. |
| `kojo install` | Installs the hash-pinned skills. |
| `kojo station print <name>` | Prints the instructions for one station. |
| `kojo routines print <runtime>` | Prints routines for `cron`, `claude-code`, `grok-bot` or `github-actions`. |
| `kojo mcp` | Starts a read-only MCP server on stdio. |
| `kojo cmux-runtime` | Starts one station run in [cmux](#run-stations-on-cmux). |
| `kojo sandbox` | Runs a station's steps in a [scratch folder](guardrails.md#local-runs), then removes its processes and files. |
| `kojo validate`, `kojo lint skills` | Check the content of this repo. |

### The guard

The guard runs before and after each agent step. It blocks merges, pushes to `main` or `staging` and edits to protected files. It restores a protected file that a step changed.

- **Agent locked?** Review the change, then run `kojo guard reset --repo .` from your own terminal.
- **On macOS?** The process checks work only on Linux. File checks and gates work on every OS.
- **Need a hard boundary?** Turn on branch protection. The guard can be bypassed by a determined process.

**Next:** read the [guard reference](guard-reference.md) for recovery steps, limits and the change log.

### Optional settings

Add any of these blocks to `kojo.json`, then run `kojo config`. Each error names the field and prints a `FIX:` line.

| Block | What it sets | What `kojo config` refuses |
| --- | --- | --- |
| `governance` | The station that assigns work. Default: `desk`. | Any change to the owner-only list |
| `connectors` | The outside systems a station can use, by kind | A mode the kind does not allow |
| `stationProfiles` | What each station may do with each connector | A run that reads raw outside text and can also write |
| `stations` | Model, fallbacks and banned models per station | A model that matches `bannedModels` |
| `context` | The files that hold your rules | An entry with no `path`, any extra key such as `text`, or multi-line text |

**Next:** copy a working block from [connectors and station access](ARCHITECTURE.md#connectors-and-station-access) or [models per station](ARCHITECTURE.md#models-per-station).

### Instruction files

`kojo context compile` shows which rule files agents should follow. It takes the list from your base branch, so a PR cannot drop a rule that applies to it.

```sh
kojo context compile --base origin/<base>
```

- **Exit 0.** The list is complete. Warnings do not change the exit code.
- **Exit 1.** A listed file is missing, or the branch dropped a required one.
- **Exit 3.** Kojo could not find a trusted base or read the config.

<details>
<summary><strong>Choose files and read warnings</strong></summary>

Kojo finds common files such as `AGENTS.md` by itself. List others in `kojo.json`:

```json
"context": {
  "sources": [
    { "path": "DESIGN.md", "required": true, "tracksPaths": ["src/ui/**"] }
  ]
}
```

- **`aliases=`.** Copies, links and one-line `@<path>` stubs of one file share one row.
- **`context-stale`.** Code under `tracksPaths` changed, but the doc did not. Update the doc or narrow the globs.
- **`context-dupes`.** Two files share a paragraph of 200 or more characters. Keep it in one and link to it.

`context` replaces `docs`, which still works but is deprecated.

</details>

## Gates

Gates are deterministic checks with fixed exit codes. Exit `0` always means pass. Unknown never passes.

| `kojo check` | Passes when | Fails with |
| --- | --- | --- |
| `branch-name` | The branch matches `<prefix><KEY>-<id>-<slug>`. | 1 |
| `fresh` | `HEAD` contains the latest base. | 10 |
| `slice-size` | The diff is under the line cap. | 12 |
| `tier0` | Code confirms the change is low risk. | 13 |
| `pr-body` | The PR body has every required part. | 14 |
| `scope` | Changed files stay inside the allowed paths. | 15 |
| `cap` | The station is under its daily card cap. | 16 |
| `tokens` | Added lines use design tokens and no forbidden patterns. | 19 |
| `failsig` | This failure is new for this commit. | 20 |
| `ratchet` | No new skips, suppressions, deleted tests or looser thresholds. | 21 |
| `protected-paths` | The diff touches no protected path. | 22 |
| `ready` | Every required verdict and check passes on the head commit. | 1, or 3 if unknown |

`kojo check hash` prints the SHA-256 of a frozen spec or contract. It exits 1 when the markers are missing.

<details>
<summary><strong>What a ready PR needs</strong></summary>

- Witness records `PASS` for every criterion. A live preview alone is not a pass.
- Critic approves. Sentinel clears any PR with a `flag:*` label.
- Each verdict names the head commit and comes from its own session.
- The branch contains the latest base, and required checks are green.
- The PR has no conflicts, unresolved threads or stop label.

Pass the verdicts as a file:

```sh
kojo check ready --pr <number> --sha <head-sha> --verdicts <file>
```

`--pr` reads GitHub through the `gh` CLI. For another host, pass `--snapshot <file>`.

Some skills call an older Python gate script. See its [commands and exit codes](plugins/kojo-skills/README.md#deterministic-gates).

</details>

## Skills

The [plugin](plugins/kojo-skills/README.md) has 19 skills, 8 subagents and 4 commands: `/kojo-init`, `/kojo-ask`, `/kojo-intake` and `/kojo-packet`.

**Not sure which skill fits?** Run `/kojo-ask`.

<details>
<summary><strong>All 19 skills</strong></summary>

| Job | Skills |
| --- | --- |
| Set up a repo | `kojo-setup` |
| Shape a request | `kojo-intake-triage`, `kojo-grill`, `kojo-inquiry` |
| Write the spec | `kojo-spec-freeze`, `kojo-card-split` |
| Build and debug | `kojo-build`, `kojo-diagnose` |
| Design | `kojo-design-system`, `kojo-ui-craft`, `kojo-design-review` |
| Review and prove | `kojo-review`, `kojo-witness-proof`, `kojo-merge-packet` |
| Run work | `kojo-handoff`, `kojo-fanout` |
| Improve | `kojo-lessons`, `kojo-architecture-sweep`, `kojo-docs-pr` |

</details>

## kojo-edge

[`packages/kojo-edge`](packages/kojo-edge/README.md) is an optional Node service. It receives webhooks, queues jobs and starts station runs. The `kojo` binary makes every decision.

You need Node 22.18 or newer. Run it from the root of this repo:

```sh
export KOJO_RELAY_SECRET=<your-secret>
node packages/kojo-edge/src/index.ts serve --repo-root <app-repo>
node packages/kojo-edge/src/index.ts worker --once --repo-root <app-repo>
```

| Slot | Built in | Anything else |
| --- | --- | --- |
| Queue | `local` files, `upstash` (QStash) | Your `command` or HTTPS `webhook` |
| Runtime | `manual`, `cmux` | Your `command` or HTTPS `webhook` |
| Tracker | `none`, `local`, `linear` | Your `command` or HTTPS `webhook` |

**Only Desk assigns work.** If you publish jobs yourself, set `"requestedBy": "desk"` (or your `interfaceStation`) on each job for another station. The worker sends any other job back to Desk, unless it came from the webhook relay (`"origin": "relay"`). Spec and Maker jobs also need [evidence](packages/kojo-edge/README.md#safety).

**Handoffs can be typed.** `kojo.handoff/v1` is an optional packet that cites commits. Its [blind view](ARCHITECTURE.md#typed-handoff-packet-optional) hides the sender's story from Critic and Witness.

**Two hosted clients are built in.** `kojo-edge` ships a QStash queue client (`upstash`) and a Linear tracker client (`linear`) and deploys to Vercel ([deploy notes](packages/kojo-edge/README.md#deploy-to-vercel)). Kojo Core stays vendor-free. Other names such as `vercel` or `jira` still need your own `command` or `webhook`.

### Run stations on cmux

Set `"runtime": {"kind": "cmux"}` under `adapters` in `kojo.json`. The edge worker then starts one fresh cmux session per station run.

Preview a run without starting it:

```sh
echo '{"slot":"runtime","op":"dispatch","payload":{"station":"critic","workItemId":"KEY-12","sha":"<sha>","freshContext":true}}' | kojo cmux-runtime --dry-run
```

<details>
<summary><strong>Stations, identity and options</strong></summary>

| Stations | Agent | Access |
| --- | --- | --- |
| Maker, Scribe, Foreman | Claude Code | `approve-edits`, in their own worktree |
| Spec, Witness | Claude Code | `approve-reads` |
| Critic, Sentinel, Recorder, Inquiry, Watch | Codex | `review`, which denies writes |

Desk is your own chat, so cmux never starts it.

- **Session name.** The name is `<card>-<station>-<sha7>`. A rerun adds `-2`, then `-3`.
- **Worktree.** Writers start from `origin/<base>`. The base must contain `kojo.json`.
- **Card.** Kojo reads the card and spec from `.kojo/cards/<ID>.md`.
- **Identity.** Kojo looks for a harness profile in `KOJO_CMUX_PROFILE_<STATION>`, then `options.profiles.<station>`, then `<harness>-kojo-<bot>`. With none, it uses your own sign-in.
- **Shared bots.** Sentinel acts as Critic, Inquiry as Spec, and Watch as Recorder. Scribe and Foreman act as Maker.
- **New profile.** Run `cmux harness add claude-kojo-maker --example claude`, with `--env` flags for the Git author and committer.
- **Tokens.** Store `GH_TOKEN` with `cmux harness secret set <profile> GH_TOKEN`. Never put a token in `kojo.json`.

Set these under `adapters.runtime.options`:

| Option | Environment variable | Purpose |
| --- | --- | --- |
| `cardsDir` | `KOJO_CMUX_CARDS_DIR` | Card folder |
| `workspace` | `KOJO_CMUX_WORKSPACE` | cmux workspace that shows each chat |
| `makerFork` | `KOJO_CMUX_MAKER_FORK` | Fork that writers push to |
| `worktreesDir` | None | Worktree folder |
| None | `KOJO_CMUX_REHEARSAL=1` | Commit locally and never push |
| None | `KOJO_CMUX_START_REF` | Start the worktree from another ref |

The edge passes only `PATH`, `HOME` and `LANG` to the adapter. To use these variables with the edge, list their names in `options.envPassthrough`.

</details>

## Docs

| I want to | Read |
| --- | --- |
| Set up a team | [Setup checklist](SETUP.md) |
| Understand the design | [Architecture](ARCHITECTURE.md) |
| Fix a locked agent | [Guard reference](guard-reference.md) |
| See who does what | [Handoffs](conventions.md) and [permissions](station-security-matrix.md) |
| Read the rules | [Standing rules](KOJO-RULES.md) and [guardrails](guardrails.md) |
| Copy a config | [Examples](examples/) and [schema](crates/kojo-core/schema/kojo.schema.json) |
| Schedule routines | [Routines](routines/README.md) |
| Contribute | [Contributing](CONTRIBUTING.md) and [design language](DESIGN.md) |
